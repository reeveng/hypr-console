//! Repeat the latest held key or control from the time its first repeat is due.
//! A wait that falls behind the cadence emits at most one repeat.
//! Count the initial deletion once. Only delivered repeats advance the count.

use console_core_arithmetic::WithinLimitsAdd;
use console_core_time::ElapsedTime;
use console_operating_system_waiting::clock::Instant;
use core::cmp::Ordering;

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
  Change(Change<S>),
  Wait(Instant),
  Tick(Instant),
}

enum Change<S> {
  Deleting,
  Interrupt,
  Release(S),
  Stop,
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

#[doc = "Authorize Initialize by the input handler -> none"]
#[doc = "Authorize Press by the input source -> Start"]
#[doc = "Authorize Change by the input handler -> none"]
#[doc = "Authorize Wait by the event loop -> Wait"]
#[doc = "Authorize Tick by the event loop clock -> Repeat"]
#[doc = "Owner = The input handler stores only the most recent source, key and cadence."]
#[doc = "Lifetime = 1 held key until matching release, replacement or stop."]
#[doc = "Cost = 1 repeat at most per tick, skipping missed intervals."]
#[doc = "Failure = An unrepresentable deadline clears the held key."]
#[doc = "Recovery = A new press establishes a fresh deadline."]
#[doc = "Late events = Early ticks and releases from a different source leave the current key alone."]
impl<S: Copy + Ord, T: Copy + Ord> SingleEffectMachine for Pressed<S, T> {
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

  fn handle(state: Self::State, request: Self::Request) -> Result<Turn<S, T>, Never> {
    match request {
      Request::Press {
        source,
        key,
        cadence,
        now,
      } => Self::press(state, source, key, cadence, now),
      Request::Change(change) => Self::change(state, change),
      Request::Wait(now) => Ok(Turn {
        state,
        effect: state.map(|held| Effect::Wait(held.due.time_since_or_zero(now))),
      }),
      Request::Tick(now) => Self::tick(state, now),
    }
  }
}

impl<S: Copy + Ord, T: Copy + Ord> Pressed<S, T> {
  fn press(
    state: Option<Self>,
    source: S,
    key: T,
    cadence: Cadence,
    now: Instant,
  ) -> Result<Turn<S, T>, Never> {
    let held = state.map(|current| (current.source, current.key));

    Ok(match held.map(|pair| pair.cmp(&(source, key))) {
      Some(Ordering::Equal) => Turn {
        state,
        effect: None,
      },
      Some(Ordering::Less | Ordering::Greater) | None => Turn {
        state: now.checked_add(cadence.delay).map(|due| Self {
          source,
          key,
          cadence,
          due,
          pace: Pace::Steady,
        }),
        effect: Some(Effect::Start),
      },
    })
  }

  fn change(mut state: Option<Self>, change: Change<S>) -> Result<Turn<S, T>, Never> {
    match change {
      Change::Deleting => {
        let Ok(()) = Self::deleting(&mut state);
      }
      Change::Interrupt => {
        state = state.map(|held| Self {
          pace: Pace::Steady,
          ..held
        })
      }
      Change::Release(source) => match state.map(|held| held.source.cmp(&source)) {
        Some(Ordering::Equal) => state = None,
        Some(Ordering::Less | Ordering::Greater) | None => {}
      },
      Change::Stop => state = None,
    }

    Ok(Turn {
      state,
      effect: None,
    })
  }

  fn deleting(state: &mut Option<Self>) -> Result<(), Never> {
    match state.as_mut().map(|held| &mut held.pace) {
      Some(pace @ Pace::Steady) => *pace = Pace::Deleting { presses: 1 },
      Some(Pace::Deleting { .. }) | None => {}
    }

    Ok(())
  }

  fn tick(state: Option<Self>, now: Instant) -> Result<Turn<S, T>, Never> {
    let mut held = match state
      .and_then(|candidate| now.checked_duration_since(candidate.due).map(|_| candidate))
    {
      Some(held) => held,
      None => {
        return Ok(Turn {
          state,
          effect: None,
        });
      }
    };
    let Ok(interval) = held.pace.next_interval(held.cadence.interval);
    let next = held
      .due
      .checked_add(interval)
      .and_then(|due| match due.time_since_or_zero(now) {
        Duration::ZERO => None,
        _ => Some(due),
      })
      .or_else(|| now.checked_add(interval));
    Ok(Turn {
      state: next.map(|due| Self { due, ..held }),
      effect: Some(Effect::Repeat(held.key)),
    })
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

impl<S: Copy + Ord, T: Copy + Ord> KeyRepeat<S, T> {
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
    let Ok(_) = self.request(Request::Change(Change::Deleting));
    Ok(())
  }

  pub fn steady(&mut self) -> Result<(), Never> {
    let Ok(_) = self.request(Request::Change(Change::Interrupt));
    Ok(())
  }

  pub fn released(&mut self, source: S) -> Result<(), Never> {
    let Ok(_) = self.request(Request::Change(Change::Release(source)));
    Ok(())
  }

  pub fn stop(&mut self) -> Result<(), Never> {
    let Ok(_) = self.request(Request::Change(Change::Stop));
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
      console_operating_system_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time());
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
    let Ok(deleting) = Pressed::handle(started.state, Request::Change(Change::Deleting));
    let Ok(waiting) = Pressed::handle(deleting.state, Request::Wait(now));
    assert_eq!(waiting.effect, Some(Effect::Wait(Duration::ZERO)));
    let Ok(stopped) = Pressed::handle(waiting.state, Request::Change(Change::Stop));
    let Ok(late) = Pressed::handle(stopped.state, Request::Tick(now));
    assert_eq!(late.effect, None);
    let Ok(idle) = Pressed::handle(late.state, Request::Wait(now));
    assert_eq!(idle.effect, None);
  }

  #[test]
  fn a_replacement_keeps_its_own_deadline_and_skips_missed_ticks() -> Result<(), &'static str> {
    let Ok(now) =
      console_operating_system_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time());
    let cadence = Cadence {
      delay: Duration::from_millis(100),
      interval: Duration::from_millis(20),
    };
    let later = now.checked_add(cadence.interval).ok_or("later")?;
    let first = now.checked_add(cadence.delay).ok_or("first")?;
    let next = later.checked_add(cadence.delay).ok_or("next")?;
    let late = next.checked_add(cadence.delay).ok_or("late")?;
    let mut keys = KeyRepeat::default();
    assert_eq!(keys.pressed(1, 'a', cadence, now), Ok(Press::New));
    assert_eq!(keys.pressed(2, 'a', cadence, later), Ok(Press::New));
    assert_eq!(keys.released(1), Ok(()));
    assert_eq!(keys.pressed(2, 'a', cadence, first), Ok(Press::AlreadyDown));
    assert_eq!(keys.due(first), Ok(None));
    assert_eq!(keys.due(next), Ok(Some('a')));
    assert_eq!(keys.due(late), Ok(Some('a')));
    assert_eq!(keys.due(late), Ok(None));
    assert_eq!(keys.until(late), Ok(Some(cadence.interval)));
    assert_eq!(keys.pressed(2, 'b', cadence, late), Ok(Press::New));
    assert_eq!(keys.until(late), Ok(Some(cadence.delay)));
    Ok(())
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
