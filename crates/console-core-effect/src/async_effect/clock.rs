//! Runtime timers share deadlines and use the same registration for live and test time.

use console_core_iteration::reject::*;
use console_core_time::{Duration, DurationArithmetic};
use core::future::Future;
use core::pin::Pin;
use core::task::{Context, Poll, Waker};
use std::sync::{Arc, Condvar, Weak};
use std::thread;
use std::vec::Vec;

use console_core_never::Never;
use console_core_synchronization::nonpoison::{Mutex, unpoison};

use crate::LiveClock;

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "only the sleeping future owns its waker, so cancelling it never locks the timer queue"
  )
)]
struct Timer {
  deadline: Duration,
  waker: Weak<Waker>,
}

#[derive(Default)]
pub(super) struct Timers {
  now: Duration,
  sleepers: Vec<Timer>,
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

impl Timers {
  fn next_deadline(&self) -> Result<Option<Duration>, Never> {
    Ok(
      self
        .sleepers
        .iter()
        .reject(|timer| timer.waker.strong_count() == 0)
        .map(|timer| timer.deadline)
        .min(),
    )
  }
}

impl TestClock {
  pub(super) fn next_deadline(&self) -> Result<Option<Duration>, Never> {
    self.0.0.lock().next_deadline()
  }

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
      timers.now = timers.now.within_limits_add(by);
      let now = timers.now;

      timers
        .sleepers
        .extract_if(.., |timer| timer.deadline <= now)
        .collect()
    };

    for timer in elapsed {
      match timer.waker.upgrade() {
        Some(waker) => waker.wake_by_ref(),
        None => {}
      }
    }
  }

  #[doc = "Wait for a test to reach at least this many parked sleeps."]
  pub fn wait_for_sleepers(&self, count: u32, limit: Duration) -> std::io::Result<()> {
    let (timers, changed) = &*self.0;
    let below_target = |state: &Timers| match u32::try_from(
      state
        .sleepers
        .iter()
        .reject(|timer| timer.waker.strong_count() == 0)
        .count(),
    ) {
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

    self.sleep_until(now.within_limits_add(gap))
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

  fn now_locked(&self, timers: &Timers) -> Result<Duration, Never> {
    match self {
      Self::Live(clock, _) => crate::Clock::elapsed(clock),
      Self::Test(_) => Ok(timers.now),
    }
  }

  fn register(&self, timers: &mut Timers, timer: Timer) -> Result<(), Never> {
    timers
      .sleepers
      .retain(|entry| entry.waker.strong_count() > 0);
    timers.sleepers.push(timer);

    match self {
      Self::Test(test) => test.0.1.notify_all(),
      Self::Live(_, _) => {}
    }

    Ok(())
  }

  fn next_deadline(&self) -> Result<Option<Duration>, Never> {
    match self {
      Self::Live(_, timers) => timers.lock().next_deadline(),
      Self::Test(_) => Ok(None),
    }
  }

  pub(super) fn park(&self) -> Result<(), Never> {
    let Ok(deadline) = self.next_deadline();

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
  Registered(Arc<Waker>),
}

pub(super) struct Sleep {
  clock: Clock,
  deadline: Duration,
  registration: Registration,
}

impl Registration {
  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "only the sleeper owns the waker and the registry observes a weak handle"
    )
  )]
  fn update(&mut self, waker: &Waker) -> Result<Option<Weak<Waker>>, Never> {
    let changed = match self {
      Self::Registered(previous) => !previous.will_wake(waker),
      Self::Unregistered => true,
    };
    let next = changed.then(|| Arc::new(waker.clone()));

    match next {
      None => Ok(None),
      Some(owner) => {
        let registration = Arc::downgrade(&owner);
        *self = Self::Registered(owner);

        Ok(Some(registration))
      }
    }
  }
}

impl Future for Sleep {
  type Output = ();

  fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
    let sleep = self.get_mut();
    let Ok(registration) = sleep.registration.update(cx.waker());
    let Ok(registry) = sleep.clock.timers();
    let mut timers = registry.lock();
    let Ok(now) = sleep.clock.now_locked(&timers);

    match sleep.deadline.cmp(&now) {
      core::cmp::Ordering::Less | core::cmp::Ordering::Equal => return Poll::Ready(()),
      core::cmp::Ordering::Greater => {}
    }

    match registration {
      Some(waker) => {
        let timer = Timer {
          deadline: sleep.deadline,
          waker,
        };
        let Ok(()) = sleep.clock.register(&mut timers, timer);
      }
      None => {}
    }

    Poll::Pending
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn cancelled_timers_stop_counting_without_waiting_for_the_registry() -> std::io::Result<()> {
    let test = TestClock::default();
    let clock = Clock::Test(test.clone());
    let Ok(mut sleep) = clock.sleep(Duration::from_secs(1));
    let mut context = Context::from_waker(Waker::noop());
    assert_eq!(Pin::new(&mut sleep).poll(&mut context), Poll::Pending);
    test.wait_for_sleepers(1, Duration::ZERO)?;
    let registry = test.0.0.lock();
    drop(sleep);
    drop(registry);
    assert!(
      matches!(test.wait_for_sleepers(1, Duration::ZERO), Err(fault) if fault.kind() == std::io::ErrorKind::TimedOut)
    );
    test.adjust(Duration::from_secs(1));
    assert!(test.0.0.lock().sleepers.is_empty());

    Ok(())
  }
}
