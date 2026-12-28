//! Repeat the latest held key or control from the time its first repeat is due.
//! A wait that falls behind the cadence emits at most one repeat.
//! Count the initial deletion once. Only delivered repeats advance the count.

use console_core_arithmetic::WithinLimitsAdd;
use console_core_iteration::reject::*;
use console_core_time::ElapsedTime;
use std::time::Instant;

use console_core_never::Never;
use console_core_state_machine::{
  EffectDependencies, Service, SingleEffectMachine, SingleTransition,
};
use console_core_time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cadence {
  pub delay: Duration,
  pub interval: Duration,
}

#[cfg(feature = "surface")]
#[derive(Clone, Copy)]
pub struct RepeatInfo {
  pub rate: i32,
  pub delay: i32,
}

#[cfg(feature = "surface")]
impl Cadence {
  pub fn from_repeat_info(info: RepeatInfo) -> Result<Option<Self>, Never> {
    let (rate, delay) = match (info.rate, info.delay) {
      (1.., 0..) => (info.rate.unsigned_abs(), info.delay.unsigned_abs()),
      _ => return Ok(None),
    };

    Ok(
      1_000_000_000_u64
        .checked_div(u64::from(rate))
        .map(|nanos| Self {
          delay: Duration::from_millis(u64::from(delay)),
          interval: Duration::from_nanos(nanos.max(1)),
        }),
    )
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Press {
  New,
  AlreadyDown,
}

impl From<bool> for Press {
  fn from(already_down: bool) -> Self {
    match already_down {
      true => Self::AlreadyDown,
      false => Self::New,
    }
  }
}

#[derive(Debug, Clone, Copy)]
struct Pressed<S, T> {
  source: S,
  key: T,
  cadence: Cadence,
  due: Instant,
  pace: Pace,
}

#[derive(Debug, Clone, Copy)]
enum Pace {
  Steady,
  Deleting { presses: u8 },
}

impl Pace {
  fn next_interval(&mut self, interval: Duration) -> Result<Duration, Never> {
    let presses = match self {
      Self::Steady => return Ok(interval),
      Self::Deleting { presses } => presses,
    };
    *presses = presses.within_limits_add(1);

    Self::next_interval_with_presses(interval, presses)
  }

  fn next_interval_with_presses(interval: Duration, presses: &mut u8) -> Result<Duration, Never> {
    Ok(match *presses {
      0..=9 => interval,
      10.. => match interval.checked_div(2) {
        Some(faster) => faster.max(Duration::from_nanos(1)),
        None => interval,
      },
    })
  }
}

enum Request<S, T> {
  Press {
    source: S,
    key: T,
    cadence: Cadence,
    now: Instant,
  },
  Deleting,
  Interrupt,
  Release(S),
  Stop,
  Wait(Instant),
  Tick(Instant),
}

#[derive(Debug, PartialEq, Eq)]
enum Effect<T> {
  Start,
  Wait(Duration),
  Repeat(T),
}

impl<T> EffectDependencies for Effect<T> {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Start | Self::Repeat(_) => &[Service::Input],
      Self::Wait(_) => &[Service::Clock],
    })
  }
}

type Turn<S, T> = SingleTransition<Option<Pressed<S, T>>, Effect<T>>;

impl<S: Copy + PartialEq, T: Copy + PartialEq> SingleEffectMachine for Pressed<S, T> {
  type Input = ();
  type State = Option<Self>;
  type Request = Request<S, T>;
  type Effect = Effect<T>;

  fn initialize(_: &(), _: Option<Self::State>) -> Result<Turn<S, T>, Never> {
    Ok(Turn {
      state: None,
      effect: None,
    })
  }

  fn handle(mut state: Self::State, request: Self::Request) -> Result<Turn<S, T>, Never> {
    let effect = match request {
      Request::Press {
        source,
        key,
        cadence,
        now,
      } => {
        let again = state.is_some_and(|held| (&held.source, &held.key) == (&source, &key));

        match Press::from(again) {
          Press::AlreadyDown => None,
          Press::New => {
            state = now.checked_add(cadence.delay).map(|due| Self {
              source,
              key,
              cadence,
              due,
              pace: Pace::Steady,
            });
            Some(Effect::Start)
          }
        }
      }
      Request::Deleting => {
        match state.as_mut().map(|held| &mut held.pace) {
          Some(pace @ Pace::Steady) => *pace = Pace::Deleting { presses: 1 },
          Some(Pace::Deleting { .. }) | None => {}
        }

        None
      }
      Request::Interrupt => {
        match state.as_mut() {
          Some(held) => held.pace = Pace::Steady,
          None => {}
        }

        None
      }
      Request::Release(source) => {
        state = state.reject(|held| held.source == source);
        None
      }
      Request::Stop => {
        state = None;
        None
      }
      Request::Wait(now) => state.map(|held| Effect::Wait(held.due.time_since_or_zero(now))),
      Request::Tick(now) => match state.reject(|held| now < held.due) {
        Some(mut held) => {
          let Ok(interval) = held.pace.next_interval(held.cadence.interval);
          let next = held
            .due
            .checked_add(interval)
            .reject(|due| *due <= now)
            .or_else(|| now.checked_add(interval));
          state = next.map(|due| Self { due, ..held });
          Some(Effect::Repeat(held.key))
        }
        None => None,
      },
    };
    Ok(Turn { state, effect })
  }
}

#[derive(Debug)]
pub struct KeyRepeat<S, T> {
  pressed: Option<Pressed<S, T>>,
}

impl<S, T> Default for KeyRepeat<S, T> {
  fn default() -> Self {
    KeyRepeat { pressed: None }
  }
}

impl<S: Copy + PartialEq, T: Copy + PartialEq> KeyRepeat<S, T> {
  fn request(&mut self, request: Request<S, T>) -> Result<Option<Effect<T>>, Never> {
    let Ok(turn) = Pressed::handle(self.pressed, request);
    self.pressed = turn.state;
    Ok(turn.effect)
  }

  pub fn pressed(
    &mut self,
    source: S,
    key: T,
    cadence: Cadence,
    now: Instant,
  ) -> Result<Press, Never> {
    let Ok(effect) = self.request(Request::Press {
      source,
      key,
      cadence,
      now,
    });
    Ok(match effect {
      Some(Effect::Start) => Press::New,
      Some(Effect::Wait(_) | Effect::Repeat(_)) | None => Press::AlreadyDown,
    })
  }

  pub fn deleting(&mut self) -> Result<(), Never> {
    let Ok(_) = self.request(Request::Deleting);
    Ok(())
  }

  pub fn steady(&mut self) -> Result<(), Never> {
    let Ok(_) = self.request(Request::Interrupt);
    Ok(())
  }

  pub fn released(&mut self, source: S) -> Result<(), Never> {
    let Ok(_) = self.request(Request::Release(source));
    Ok(())
  }

  pub fn stop(&mut self) -> Result<(), Never> {
    let Ok(_) = self.request(Request::Stop);
    Ok(())
  }

  pub fn until(&self, now: Instant) -> Result<Option<Duration>, Never> {
    let Ok(turn) = Pressed::handle(self.pressed, Request::Wait(now));
    Ok(match turn.effect {
      Some(Effect::Wait(delay)) => Some(delay),
      Some(Effect::Start | Effect::Repeat(_)) | None => None,
    })
  }

  pub fn due(&mut self, now: Instant) -> Result<Option<T>, Never> {
    let Ok(effect) = self.request(Request::Tick(now));
    Ok(match effect {
      Some(Effect::Repeat(key)) => Some(key),
      Some(Effect::Start | Effect::Wait(_)) | None => None,
    })
  }
}

#[cfg(all(test, feature = "surface"))]
mod tests {
  use super::*;

  #[test]
  fn a_focus_loss_cancels_both_the_wait_and_a_late_repeat() {
    let Ok(now) =
      console_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time());
    let Ok(started) = Pressed::handle(
      None,
      Request::Press {
        source: 1,
        key: 14,
        now,
        cadence: Cadence {
          delay: Duration::ZERO,
          interval: Duration::from_millis(40),
        },
      },
    );
    assert_eq!(started.effect, Some(Effect::Start));
    let Ok(deleting) = Pressed::handle(started.state, Request::Deleting);
    let Ok(waiting) = Pressed::handle(deleting.state, Request::Wait(now));
    assert_eq!(waiting.effect, Some(Effect::Wait(Duration::ZERO)));
    let Ok(stopped) = Pressed::handle(waiting.state, Request::Stop);
    let Ok(late) = Pressed::handle(stopped.state, Request::Tick(now));
    assert_eq!(late.effect, None);
    let Ok(idle) = Pressed::handle(late.state, Request::Wait(now));
    assert_eq!(idle.effect, None);
  }

  #[test]
  fn the_compositor_controls_the_hold_delay_and_rate() {
    assert_eq!(
      Cadence::from_repeat_info(RepeatInfo {
        rate: 25,
        delay: 300
      }),
      Ok(Some(Cadence {
        delay: Duration::from_millis(300),
        interval: Duration::from_millis(40),
      }))
    );

    for (rate, delay) in [(0, 300), (-1, 300), (25, -1)] {
      assert_eq!(
        Cadence::from_repeat_info(RepeatInfo { rate, delay }),
        Ok(None)
      );
    }
  }
}
