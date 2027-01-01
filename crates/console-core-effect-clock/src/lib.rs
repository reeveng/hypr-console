//! Runtime timers share deadlines and use the same registration for live and test time.

#![forbid(unsafe_code)]

use console_core_effect_latch::{Interrupted, Listener, Trigger, notification};
use console_core_iteration::reject::*;
use console_core_time::{Duration, DurationArithmetic};
use core::future::Future;
use core::pin::Pin;
use core::task::{Context, Poll, Waker};
use std::sync::{Arc, Condvar};
use std::vec::Vec;

use console_core_never::Never;
use console_core_synchronization::nonpoison::{Mutex, unpoison};

use console_operating_system_waiting::clock::LiveClock;

struct Timer {
  deadline: Duration,
  trigger: Trigger,
}

#[derive(Default)]
pub struct Timers {
  now: Duration,
  sleepers: Vec<Timer>,
}

#[doc = "A shared virtual clock. Sleepers wake when an explicit adjustment reaches their deadline."]
#[derive(Clone, Default)]
pub struct TestClock(Arc<(Mutex<Timers>, Condvar)>);

impl Timers {
  fn next_deadline(&self) -> Result<Option<Duration>, Never> {
    Ok(
      self
        .sleepers
        .iter()
        .reject(|timer| matches!(timer.trigger.pending(), Err(Interrupted)))
        .map(|timer| timer.deadline)
        .min(),
    )
  }
}

impl TestClock {
  pub fn next_deadline(&self) -> Result<Option<Duration>, Never> {
    self.0.0.lock().next_deadline()
  }

  pub fn elapsed(&self) -> Result<Duration, Never> {
    Ok(self.0.0.lock().now)
  }

  pub fn adjust(&self, by: Duration) -> Result<(), Never> {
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
      let Ok(()) = timer.trigger.notify();
    }

    Ok(())
  }

  #[doc = "Wait for a test to reach at least this many parked sleeps."]
  pub fn wait_for_sleepers(&self, count: u32, limit: Duration) -> std::io::Result<()> {
    let (timers, changed) = &*self.0;
    let below_target = |state: &Timers| match u32::try_from(
      state
        .sleepers
        .iter()
        .reject(|timer| matches!(timer.trigger.pending(), Err(Interrupted)))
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
pub enum Clock {
  Live(LiveClock, Arc<Mutex<Timers>>),
  Test(TestClock),
}

impl Clock {
  pub fn live() -> Result<Self, Never> {
    let Ok(clock) = LiveClock::started();

    Self::with_live(clock)
  }

  pub fn with_live(clock: LiveClock) -> Result<Self, Never> {
    Ok(Self::Live(clock, Arc::new(Mutex::new(Timers::default()))))
  }

  pub fn for_root(&self) -> Result<Self, Never> {
    match self {
      Self::Live(clock, _) => Self::with_live(*clock),
      Self::Test(clock) => Ok(Self::Test(clock.clone())),
    }
  }

  pub fn elapsed(&self) -> Result<Duration, Never> {
    match self {
      Self::Live(clock, _) => console_operating_system_waiting::clock::Clock::elapsed(clock),
      Self::Test(clock) => clock.elapsed(),
    }
  }

  pub fn sleep(self, gap: Duration) -> Result<Sleep, Never> {
    let Ok(now) = self.elapsed();

    self.sleep_until(now.within_limits_add(gap))
  }

  pub fn sleep_until(self, deadline: Duration) -> Result<Sleep, Never> {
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
      Self::Live(clock, _) => console_operating_system_waiting::clock::Clock::elapsed(clock),
      Self::Test(_) => Ok(timers.now),
    }
  }

  fn register(&self, timers: &mut Timers, timer: Timer) -> Result<(), Never> {
    timers
      .sleepers
      .retain(|entry| matches!(entry.trigger.pending(), Ok(())));
    timers.sleepers.push(timer);

    match self {
      Self::Test(test) => test.0.1.notify_all(),
      Self::Live(_, _) => {}
    }

    Ok(())
  }

  #[doc = "Claim the next live wakeup. Remove all expired registrations before asking the driver to poll, even if a completed sleep is retained."]
  pub fn next_delay(&self) -> Result<Option<Duration>, Never> {
    let registry = match self {
      Self::Live(_, timers) => timers,
      Self::Test(_) => return Ok(None),
    };
    let mut timers = registry.lock();
    let Ok(now) = self.now_locked(&timers);
    timers.delay_at(now)
  }
}

impl Timers {
  fn delay_at(&mut self, now: Duration) -> Result<Option<Duration>, Never> {
    let Ok(deadline) = self.next_deadline();
    self
      .sleepers
      .retain(move |timer| match timer.deadline.cmp(&now) {
        core::cmp::Ordering::Greater => matches!(timer.trigger.pending(), Ok(())),
        core::cmp::Ordering::Equal | core::cmp::Ordering::Less => false,
      });
    Ok(deadline.map(move |at| at.within_limits_subtract(now)))
  }
}

enum Registration {
  Unregistered,
  Registered(Listener),
}

pub struct Sleep {
  clock: Clock,
  deadline: Duration,
  registration: Registration,
}

impl Registration {
  #[doc = "Register only once per sleep. Moving the sleep to another task replaces the waker without duplicating its timer."]
  fn update(&mut self, waker: &Waker) -> Result<Option<Trigger>, Never> {
    match self {
      Self::Registered(listener) => {
        let Ok(_readiness) = listener.watch(waker);

        Ok(None)
      }
      Self::Unregistered => {
        let Ok((trigger, mut listener)) = notification();
        let Ok(_readiness) = listener.watch(waker);
        *self = Self::Registered(listener);

        Ok(Some(trigger))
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
      core::cmp::Ordering::Less | core::cmp::Ordering::Equal => {
        drop(timers);
        sleep.registration = Registration::Unregistered;

        return Poll::Ready(());
      }
      core::cmp::Ordering::Greater => {}
    }

    match registration {
      Some(trigger) => {
        let timer = Timer {
          deadline: sleep.deadline,
          trigger,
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
  fn a_retained_timer_can_trigger_one_immediate_poll_only() {
    let test = TestClock::default();
    let clock = Clock::Test(test.clone());
    let first = Duration::from_secs(1);
    let next = Duration::from_secs(2);
    let Ok(mut early) = clock.clone().sleep(first);
    let Ok(mut late) = clock.sleep(next);
    let mut cx = Context::from_waker(Waker::noop());
    assert_eq!(Pin::new(&mut early).poll(&mut cx), Poll::Pending);
    assert_eq!(Pin::new(&mut late).poll(&mut cx), Poll::Pending);

    let mut timers = test.0.0.lock();
    assert_eq!(timers.delay_at(first), Ok(Some(Duration::ZERO)));
    assert_eq!(timers.delay_at(first), Ok(Some(first)));
    assert_eq!(timers.delay_at(next), Ok(Some(Duration::ZERO)));
    assert_eq!(timers.delay_at(next), Ok(None));
  }

  #[test]
  fn moving_a_sleep_replaces_its_waker_without_adding_a_timer() {
    let test = TestClock::default();
    let Ok(mut sleep) = Clock::Test(test.clone()).sleep(Duration::from_secs(1));
    let Ok(first) = console_core_effect_latch::Readiness::new(|| {});
    let Ok(last) = console_core_effect_latch::Readiness::new(|| {});

    for task in [&first.waker, &last.waker] {
      let mut context = Context::from_waker(task);
      assert_eq!(Pin::new(&mut sleep).poll(&mut context), Poll::Pending);
    }

    assert_eq!(test.0.0.lock().sleepers.len(), 1);
    let Ok(()) = test.adjust(Duration::from_secs(1));
    assert_eq!(
      first.requests.try_recv(),
      Err(std::sync::mpsc::TryRecvError::Empty)
    );
    assert_eq!(last.requests.try_recv(), Ok(()));
  }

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
    let Ok(()) = test.adjust(Duration::from_secs(1));
    assert!(test.0.0.lock().sleepers.is_empty());

    Ok(())
  }
}
