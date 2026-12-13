//! Repeat the latest held key or control from the time its first repeat is due.
//! A wait that falls behind the cadence emits at most one repeat.

use std::time::Instant;

use console_core_never::Never;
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
  pub(crate) fn from_repeat_info(info: RepeatInfo) -> Result<Option<Self>, Never> {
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
  pub fn pressed(
    &mut self,
    source: S,
    key: T,
    cadence: Cadence,
    now: Instant,
  ) -> Result<Press, Never> {
    let again = self
      .pressed
      .is_some_and(|pressed| pressed.source == source && pressed.key == key);

    Ok(match Press::from(again) {
      Press::AlreadyDown => Press::AlreadyDown,
      Press::New => {
        self.pressed = now.checked_add(cadence.delay).map(|due| Pressed {
          source,
          key,
          cadence,
          due,
        });

        Press::New
      }
    })
  }

  pub fn released(&mut self, source: S) -> Result<(), Never> {
    self.pressed = self.pressed.filter(|pressed| !(pressed.source == source));

    Ok(())
  }

  pub fn stop(&mut self) -> Result<(), Never> {
    self.pressed = None;

    Ok(())
  }

  pub fn until(&self, now: Instant) -> Result<Option<Duration>, Never> {
    Ok(
      self
        .pressed
        .map(|pressed| pressed.due.saturating_duration_since(now)),
    )
  }

  pub fn due(&mut self, now: Instant) -> Result<Option<T>, Never> {
    let pressed = match self.pressed.as_mut() {
      Some(pressed) => pressed,
      None => return Ok(None),
    };

    match ::core::cmp::PartialOrd::partial_cmp(&(now), &(pressed.due)) {
      Some(::core::cmp::Ordering::Less) => return Ok(None),
      Some(::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater) | None => {}
    }

    let key = pressed.key;
    let counted = pressed.due.checked_add(pressed.cadence.interval);
    let from_now = now.checked_add(pressed.cadence.interval);

    let next = match counted {
      Some(on_time) => match ::core::cmp::PartialOrd::partial_cmp(&(on_time), &(now)) {
        Some(::core::cmp::Ordering::Greater) => Some(on_time),
        Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) | None => from_now,
      },
      None => from_now,
    };

    match next {
      Some(then) => pressed.due = then,
      None => self.pressed = None,
    }

    Ok(Some(key))
  }
}

#[cfg(all(test, feature = "surface"))]
mod tests {
  use super::*;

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
