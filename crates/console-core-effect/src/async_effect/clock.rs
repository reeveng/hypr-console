//! Runtime timers share deadlines and use the same registration for live and test time.

use console_core_time::Duration;
use core::future::Future;
use core::pin::Pin;
use core::task::{Context, Poll, Waker};
use std::sync::{Arc, Condvar};
use std::thread;
use std::vec::Vec;

use console_core_never::Never;
use console_core_synchronization::nonpoison::{Mutex, unpoison};

use crate::LiveClock;

struct Timer {
  deadline: Duration,
  waker: Waker,
}

#[derive(Default)]
#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "sleep futures retain stable registration identities while the timer driver owns the pending queue"
  )
)]
pub(super) struct Timers {
  now: Duration,
  sleepers: Vec<Arc<Timer>>,
}

#[doc = "A shared virtual clock. Sleepers wake when an explicit adjustment reaches their deadline."]
#[derive(Clone, Default)]
#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the test mutates virtual time while async roots on separate threads wait for it"
  )
)]
pub struct TestClock(Arc<(Mutex<Timers>, Condvar)>);

impl TestClock {
  #[must_use]
  #[cfg_attr(
    dylint_lib = "explicit002_infallible_result",
    expect(
      explicit002_infallible_result,
      reason = "reading a clock snapshot conforms to the async clock interface"
    )
  )]
  pub fn elapsed(&self) -> Duration {
    self.0.0.lock().now
  }

  #[cfg_attr(
    dylint_lib = "explicit002_infallible_result",
    expect(
      explicit002_infallible_result,
      reason = "advancing the virtual clock and waking due sleepers is an immediate test input"
    )
  )]
  pub fn adjust(&self, by: Duration) {
    let elapsed: Vec<_> = {
      let mut timers = self.0.0.lock();
      timers.now = timers.now.saturating_add(by);
      let now = timers.now;
      let elapsed = timers
        .sleepers
        .extract_if(.., |timer| timer.deadline <= now)
        .collect();

      elapsed
    };

    for timer in elapsed {
      timer.waker.wake_by_ref();
    }
  }

  #[doc = "Wait for a test to reach at least this many parked sleeps."]
  pub fn wait_for_sleepers(&self, count: u32, limit: Duration) -> std::io::Result<()> {
    let (timers, changed) = &*self.0;
    let below_target = |state: &Timers| match u32::try_from(state.sleepers.len()) {
      Ok(registered) => registered < count,
      Err(_too_many_to_fit) => false,
    };
    let (ready, _) =
      unpoison(changed.wait_timeout_while(timers.lock(), limit, |state| below_target(state)));

    (!below_target(&ready))
      .then_some(())
      .ok_or(std::io::Error::from(std::io::ErrorKind::TimedOut))
  }
}

#[derive(Clone)]
#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "a root and its sleep futures share one timer registry for that root"
  )
)]
pub(super) enum Clock {
  Live(LiveClock, Arc<Mutex<Timers>>),
  Test(TestClock),
}

impl Clock {
  pub(super) fn live() -> Result<Self, Never> {
    let Ok(clock) = LiveClock::started();

    Self::with_live(clock)
  }

  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "the driver and its timer futures access a single registry until the root exits"
    )
  )]
  pub(super) fn with_live(clock: LiveClock) -> Result<Self, Never> {
    Ok(Self::Live(clock, Arc::new(Mutex::new(Timers::default()))))
  }

  pub(super) fn for_root(&self) -> Result<Self, Never> {
    match self {
      Self::Live(clock, _) => Self::with_live(*clock),
      Self::Test(clock) => Ok(Self::Test(clock.clone())),
    }
  }

  pub(super) fn elapsed(&self) -> Result<Duration, Never> {
    match self {
      Self::Live(clock, _) => crate::Clock::elapsed(clock),
      Self::Test(clock) => Ok(clock.elapsed()),
    }
  }

  pub(super) fn sleep(self, gap: Duration) -> Result<Sleep, Never> {
    let Ok(now) = self.elapsed();

    self.sleep_until(now.saturating_add(gap))
  }

  pub(super) fn sleep_until(self, deadline: Duration) -> Result<Sleep, Never> {
    Ok(Sleep {
      clock: self,
      deadline,
      registration: Registration::Unregistered,
    })
  }

  fn timers(&self) -> Result<&Mutex<Timers>, Never> {
    Ok(match self {
      Self::Live(_, timers) => timers,
      Self::Test(clock) => &clock.0.0,
    })
  }

  pub(super) fn park(&self) -> Result<(), Never> {
    let deadline = match self {
      Self::Live(_, timers) => timers
        .lock()
        .sleepers
        .iter()
        .map(|timer| timer.deadline)
        .min(),
      Self::Test(_) => None,
    };

    match deadline {
      Some(at) => {
        let Ok(now) = self.elapsed();

        #[cfg_attr(
          dylint_lib = "explicit021_no_sleeping",
          expect(
            explicit021_no_sleeping,
            reason = "the executor parks until the actual timer deadline or until a future wakes the driver earlier"
          )
        )]
        match at.checked_sub(now) {
          Some(gap) => thread::park_timeout(gap),
          None => {}
        }
      }
      None => thread::park(),
    }

    Ok(())
  }
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "a pending sleep holds an identity to deregister on cancellation"
  )
)]
enum Registration {
  Unregistered,
  Registered(Arc<Timer>),
}

pub(super) struct Sleep {
  clock: Clock,
  deadline: Duration,
  registration: Registration,
}

impl Future for Sleep {
  type Output = ();

  fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
    let sleep = self.get_mut();
    let Ok(registry) = sleep.clock.timers();
    let mut timers = registry.lock();
    let now = match &sleep.clock {
      Clock::Live(clock, _) => {
        let Ok(elapsed) = crate::Clock::elapsed(clock);
        elapsed
      }
      Clock::Test(_) => timers.now,
    };

    match ::core::cmp::PartialOrd::partial_cmp(&(sleep.deadline), &(now)) {
      Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) => Poll::Ready(()),
      Some(::core::cmp::Ordering::Greater) | None => {
        let Ok(()) = Sleep::register(
          &sleep.clock,
          sleep.deadline,
          &mut sleep.registration,
          &mut timers,
          cx.waker(),
        );

        Poll::Pending
      }
    }
  }
}

impl Sleep {
  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "the returned sleep and registry share a stable cancellation identity until the deadline"
    )
  )]
  fn register(
    clock: &Clock,
    deadline: Duration,
    registration: &mut Registration,
    timers: &mut Timers,
    waker: &Waker,
  ) -> Result<(), Never> {
    match registration {
      Registration::Registered(_) => {}
      Registration::Unregistered => {
        let timer = Arc::new(Timer {
          deadline,
          waker: waker.clone(),
        });
        timers.sleepers.push(Arc::clone(&timer));
        *registration = Registration::Registered(timer);

        match clock {
          Clock::Test(test) => test.0.1.notify_all(),
          Clock::Live(_, _) => {}
        }
      }
    }

    Ok(())
  }
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the recorded timer identity deregisters only this sleep when the future is dropped"
  )
)]
impl Drop for Sleep {
  fn drop(&mut self) {
    match &self.registration {
      Registration::Registered(timer) => {
        let Ok(registry) = self.clock.timers();
        registry
          .lock()
          .sleepers
          .retain(|active| !Arc::ptr_eq(active, timer));
      }
      Registration::Unregistered => {}
    }
  }
}
