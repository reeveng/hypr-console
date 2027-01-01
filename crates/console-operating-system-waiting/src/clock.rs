//! Live time and sleeping for hosted wait drivers.
use console_core_never::Never;
use console_core_time::Duration;
use console_core_time::{ElapsedTime, MonotonicClock, monotonic_time};
pub use console_core_waiting::clock::{Clock, TestClock};

#[doc = "The instant observed by [`SystemMonotonicClock`]. Portable callers use their [`MonotonicClock`]'s associated instant."]
pub type Instant = std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LiveClock {
  began: Instant,
}

pub struct SystemMonotonicClock;

impl SystemMonotonicClock {
  pub fn observe() -> Result<Instant, Never> {
    Self::run(monotonic_time())
  }

  pub fn elapsed_since(began: Instant) -> Result<Duration, Never> {
    let Ok(now) = Self::observe();

    Ok(now.time_since_or_zero(began))
  }

  pub fn run<Value, Failure>(
    effect: impl crate::Effect<Value, Failure, &'static Self>,
  ) -> Result<Value, Failure> {
    crate::Effect::run(effect.provide(&Self), &mut ())
  }
}

impl MonotonicClock for SystemMonotonicClock {
  type Instant = Instant;

  fn now(&self) -> Result<Instant, Never> {
    Ok(Instant::now())
  }
}

impl LiveClock {
  pub fn run<Value, Failure>(
    effect: impl crate::Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    crate::Effect::run(effect.provide_with(Self::acquire()), &mut ())
  }

  #[must_use = "acquire the local provider when the program runs"]
  pub fn acquire<Failure>() -> impl crate::Effect<Self, Failure, ()> {
    |_: &mut ()| {
      let Ok(clock) = Self::started();

      Ok(clock)
    }
  }

  pub fn started() -> Result<LiveClock, Never> {
    let Ok(began) = SystemMonotonicClock::observe();
    Ok(LiveClock { began })
  }
}

impl Clock for LiveClock {
  fn elapsed(&self) -> Result<Duration, Never> {
    SystemMonotonicClock::elapsed_since(self.began)
  }

  fn pause(&mut self, gap: Duration) -> Result<(), Never> {
    std::thread::sleep(gap);

    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  #[test]
  fn the_live_clock_pauses_for_as_long_as_it_was_asked() {
    let Ok(mut clock) = LiveClock::started();
    let Ok(()) = clock.pause(Duration::from_millis(20));
    let Ok(elapsed) = clock.elapsed();

    assert!(
      elapsed >= Duration::from_millis(20),
      "it came back after {elapsed:?}"
    );
  }
}
