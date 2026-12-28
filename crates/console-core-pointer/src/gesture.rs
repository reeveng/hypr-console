//! Swipes follow the dominant axis and ignore diagonal ties. Callers supply
//! a distance in logical pixels. The edge panels share a 48-pixel threshold.
//!
//! Press recognition takes monotonic timestamps from the caller. Movement
//! outside the tap radius disqualifies a tap or hold for the rest of the
//! press. The radius calculation normalizes before squaring to avoid overflow
//! and underflow at extreme scales.
//!
//! Taps and holds carry their starting position. A release after movement or
//! a reported hold carries both endpoints. `hold_in` gives the caller its
//! next deadline, and `poll` reports a hold while the pointer is still down.
//! Releasing at or after the deadline reports a hold that has yet to be
//! reported.

use console_core_time::Duration;
use console_core_time::DurationArithmetic;
use core::cmp::Ordering;

use super::PointerEvent;
use console_core_state_machine::Never;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Swipe {
  Up,
  Down,
  Left,
  Right,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SwipeThreshold {
  AtLeast(f64),
  MoreThan(f64),
}

pub const EDGE_SWIPE: SwipeThreshold = SwipeThreshold::AtLeast(48.0);

pub fn swipe(
  from: (f64, f64),
  at: (f64, f64),
  threshold: SwipeThreshold,
) -> Result<Option<Swipe>, Never> {
  let across = at.0 - from.0;
  let down = at.1 - from.1;
  let (distance, direction) = match across.abs().partial_cmp(&down.abs()) {
    Some(Ordering::Less) => (down, [Swipe::Up, Swipe::Down]),
    Some(Ordering::Greater) => (across, [Swipe::Left, Swipe::Right]),
    Some(Ordering::Equal) | None => return Ok(None),
  };
  let [negative, positive] = direction;
  let minimum = match threshold {
    SwipeThreshold::AtLeast(minimum) | SwipeThreshold::MoreThan(minimum) => minimum,
  };

  Ok(match (distance.abs().partial_cmp(&minimum), threshold) {
    (Some(Ordering::Greater), _) | (Some(Ordering::Equal), SwipeThreshold::AtLeast(_)) => {
      match distance.partial_cmp(&0.0) {
        Some(Ordering::Less) => Some(negative),
        Some(Ordering::Greater) => Some(positive),
        Some(Ordering::Equal) | None => None,
      }
    }
    (Some(Ordering::Equal), SwipeThreshold::MoreThan(_)) | (Some(Ordering::Less) | None, _) => {
      None
    }
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Travel {
  Within,
  Outside,
  Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LogicalPixelRadius<Number = f64>(pub Number);

pub fn travel(
  from: (f64, f64),
  at: (f64, f64),
  LogicalPixelRadius(radius): LogicalPixelRadius<f64>,
) -> Result<Travel, Never> {
  match radius.partial_cmp(&0.0) {
    Some(Ordering::Less) | None => return Ok(Travel::Unknown),
    Some(Ordering::Equal | Ordering::Greater) => {}
  }

  let across = (at.0 - from.0).abs();
  let down = (at.1 - from.1).abs();

  let scale = across.max(down).max(radius);
  Ok(match scale.partial_cmp(&0.0) {
    Some(Ordering::Greater) => {
      let x = across / scale;
      let y = down / scale;
      let limit = radius / scale;

      match (x * x + y * y).partial_cmp(&(limit * limit)) {
        Some(Ordering::Less | Ordering::Equal) => Travel::Within,
        Some(Ordering::Greater) => Travel::Outside,
        None => Travel::Unknown,
      }
    }
    Some(Ordering::Equal) => match (across + down).partial_cmp(&radius) {
      Some(Ordering::Equal) => Travel::Within,
      Some(Ordering::Less | Ordering::Greater) | None => Travel::Unknown,
    },
    Some(Ordering::Less) | None => Travel::Unknown,
  })
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PressThresholds {
  pub tap_radius: LogicalPixelRadius<f64>,
  pub hold_after: Duration,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Gesture {
  Tap { at: (f64, f64) },
  Hold { at: (f64, f64) },
  Released { from: (f64, f64), at: (f64, f64) },
  Cancelled,
}

#[derive(Debug, Clone, Copy)]
enum Press {
  Pending { since: Duration },
  Moved,
  Prolonged,
}

#[derive(Debug, Clone, Copy)]
struct Contact {
  from: (f64, f64),
  at: (f64, f64),
  press: Press,
}

impl Contact {
  fn moved(&mut self, at: (f64, f64), radius: LogicalPixelRadius<f64>) -> Result<(), Never> {
    self.at = at;

    match self.press {
      Press::Pending { .. } => {
        let Ok(travelled) = travel(self.from, at, radius);

        match travelled {
          Travel::Within => {}
          Travel::Outside | Travel::Unknown => self.press = Press::Moved,
        }
      }
      Press::Moved | Press::Prolonged => {}
    }

    Ok(())
  }
}

pub struct PressRecognizer {
  thresholds: PressThresholds,
  contact: Option<Contact>,
}

impl PressRecognizer {
  pub const fn new(thresholds: PressThresholds) -> Result<Self, Never> {
    Ok(Self {
      thresholds,
      contact: None,
    })
  }

  pub fn reset(&mut self) -> Result<(), Never> {
    self.contact = None;
    Ok(())
  }

  pub fn hold_in(&self, now: Duration) -> Result<Option<Duration>, Never> {
    let remaining = match self.contact {
      Some(Contact {
        press: Press::Pending { since },
        ..
      }) => self
        .thresholds
        .hold_after
        .within_limits_subtract(now.within_limits_subtract(since)),
      Some(Contact {
        press: Press::Moved | Press::Prolonged,
        ..
      })
      | None => return Ok(None),
    };

    Ok(Some(remaining))
  }

  pub fn poll(&mut self, now: Duration) -> Result<Option<Gesture>, Never> {
    let Ok(remaining) = self.hold_in(now);

    Ok(match (remaining, &mut self.contact) {
      (Some(Duration::ZERO), Some(contact)) => {
        contact.press = Press::Prolonged;
        Some(Gesture::Hold { at: contact.from })
      }
      (Some(_) | None, _) => None,
    })
  }

  pub fn observe(
    &mut self,
    event: PointerEvent,
    now: Duration,
  ) -> Result<Option<Gesture>, Never> {
    Ok(match event {
      PointerEvent::Down { at } => {
        self.contact = Some(Contact {
          from: at,
          at,
          press: Press::Pending { since: now },
        });
        None
      }
      PointerEvent::Moved { at } => {
        let Ok(()) = self.observe_for_moved(at);

        None
      }
      PointerEvent::Up => {
        let Ok(hold) = self.poll(now);

        {
          let Ok(selected) = self.observe_for_up(hold);
          selected
        }
      }
      PointerEvent::Cancelled | PointerEvent::Left | PointerEvent::Pinched { .. } => {
        self.contact.take().map(|_| Gesture::Cancelled)
      }
      PointerEvent::Scrolled { .. } => None,
    })
  }

  fn observe_for_up(&mut self, hold: Option<Gesture>) -> Result<Option<Gesture>, Never> {
    Ok(match (self.contact.take(), hold) {
      (Some(contact), None) => Some(match contact.press {
        Press::Pending { .. } => Gesture::Tap { at: contact.from },
        Press::Moved | Press::Prolonged => Gesture::Released {
          from: contact.from,
          at: contact.at,
        },
      }),
      (_, Some(gesture)) => Some(gesture),
      (None, None) => None,
    })
  }

  fn observe_for_moved(&mut self, at: (f64, f64)) -> Result<(), Never> {
    match self.contact.as_mut() {
      Some(contact) => {
        let Ok(()) = contact.moved(at, self.thresholds.tap_radius);
      }
      None => {}
    }

    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_time::DurationArithmetic;

  const HOLD: Duration = Duration::from_millis(500);
  const THRESHOLDS: PressThresholds = PressThresholds {
    tap_radius: LogicalPixelRadius(24.0),
    hold_after: HOLD,
  };
  const START: (f64, f64) = (100.0, 100.0);
  const DOWN: PointerEvent = PointerEvent::Down { at: START };

  #[test]
  fn swipes_use_the_dominant_axis_and_the_callers_threshold() {
    assert_eq!(swipe(START, (110.0, 52.0), EDGE_SWIPE), Ok(Some(Swipe::Up)));
    assert_eq!(
      swipe(START, (90.0, 148.0), EDGE_SWIPE),
      Ok(Some(Swipe::Down))
    );
    assert_eq!(swipe(START, (100.0, 147.0), EDGE_SWIPE), Ok(None));
    assert_eq!(swipe(START, (148.0, 148.0), EDGE_SWIPE), Ok(None));
    assert_eq!(
      swipe(START, (148.0, 149.0), EDGE_SWIPE),
      Ok(Some(Swipe::Down))
    );
    assert_eq!(
      swipe(START, (160.0, 99.0), SwipeThreshold::MoreThan(60.0)),
      Ok(None)
    );
    assert_eq!(
      swipe(START, (40.0, 99.0), SwipeThreshold::AtLeast(60.0)),
      Ok(Some(Swipe::Left))
    );
  }

  #[test]
  fn a_short_press_within_the_radius_taps_its_starting_point() {
    let Ok(mut recognizer) = PressRecognizer::new(THRESHOLDS);
    let now = Duration::from_millis(30);

    assert_eq!(recognizer.observe(DOWN, Duration::ZERO), Ok(None));
    assert_eq!(
      recognizer.observe(PointerEvent::Moved { at: (108.0, 94.0) }, now),
      Ok(None)
    );
    assert_eq!(
      recognizer.observe(PointerEvent::Up, now),
      Ok(Some(Gesture::Tap { at: START }))
    );
    assert_eq!(recognizer.observe(PointerEvent::Up, now), Ok(None));
  }

  #[test]
  fn leaving_the_radius_disqualifies_a_tap_or_hold_even_after_returning() {
    let Ok(mut recognizer) = PressRecognizer::new(THRESHOLDS);
    let movement = PointerEvent::Moved { at: (125.0, 100.0) };

    assert_eq!(recognizer.observe(DOWN, Duration::ZERO), Ok(None));
    assert_eq!(recognizer.observe(movement, HOLD / 4), Ok(None));
    assert_eq!(
      recognizer.observe(PointerEvent::Moved { at: START }, HOLD / 2),
      Ok(None)
    );
    assert_eq!(recognizer.hold_in(HOLD), Ok(None));
    assert_eq!(recognizer.poll(HOLD), Ok(None));
    assert_eq!(
      recognizer.observe(PointerEvent::Up, HOLD),
      Ok(Some(Gesture::Released {
        from: START,
        at: START
      }))
    );
  }

  #[test]
  fn holding_is_reported_once_and_release_does_not_tap() {
    let Ok(mut recognizer) = PressRecognizer::new(THRESHOLDS);
    let down_at = Duration::from_secs(3);
    let halfway = down_at.within_limits_add(HOLD / 2);
    let deadline = down_at.within_limits_add(HOLD);

    assert_eq!(recognizer.observe(DOWN, down_at), Ok(None));
    assert_eq!(recognizer.poll(halfway), Ok(None));
    assert_eq!(recognizer.hold_in(halfway), Ok(Some(HOLD / 2)));
    assert_eq!(
      recognizer.poll(deadline),
      Ok(Some(Gesture::Hold { at: START }))
    );
    assert_eq!(recognizer.poll(deadline), Ok(None));
    assert_eq!(
      recognizer.observe(PointerEvent::Up, deadline),
      Ok(Some(Gesture::Released {
        from: START,
        at: START
      }))
    );
  }

  #[test]
  fn cancellation_ends_the_press_and_the_next_press_starts_fresh() {
    for event in [
      PointerEvent::Cancelled,
      PointerEvent::Left,
      PointerEvent::Pinched { by: 1.0 },
    ] {
      let Ok(mut recognizer) = PressRecognizer::new(THRESHOLDS);

      assert_eq!(recognizer.observe(DOWN, Duration::ZERO), Ok(None));
      assert_eq!(
        recognizer.observe(event, HOLD / 2),
        Ok(Some(Gesture::Cancelled))
      );
      assert_eq!(recognizer.poll(HOLD), Ok(None));
      assert_eq!(recognizer.observe(PointerEvent::Up, HOLD), Ok(None));
      assert_eq!(recognizer.observe(DOWN, HOLD), Ok(None));
      assert_eq!(
        recognizer.observe(PointerEvent::Up, HOLD),
        Ok(Some(Gesture::Tap { at: START }))
      );
    }
  }
}
