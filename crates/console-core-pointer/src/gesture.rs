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
//! Leaving the radius and reporting a hold both rule out another tap or hold.

use console_core_time::Duration;
use console_core_time::DurationArithmetic;
use core::cmp::Ordering;

use super::PointerEvent;
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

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

  threshold.direction(LogicalPixels(distance), direction)
}

struct LogicalPixels<Number = f64>(Number);

impl SwipeThreshold {
  fn direction(
    self,
    LogicalPixels(distance): LogicalPixels,
    [negative, positive]: [Swipe; 2],
  ) -> Result<Option<Swipe>, Never> {
    let direction = match distance.partial_cmp(&0.0) {
      Some(Ordering::Less) => negative,
      Some(Ordering::Greater) => positive,
      Some(Ordering::Equal) | None => return Ok(None),
    };

    let minimum = match self {
      Self::AtLeast(value) | Self::MoreThan(value) => value,
    };

    Ok(match distance.abs().partial_cmp(&minimum) {
      Some(Ordering::Greater) => Some(direction),
      Some(Ordering::Equal) => match self {
        Self::AtLeast(_) => Some(direction),
        Self::MoreThan(_) => None,
      },
      Some(Ordering::Less) | None => None,
    })
  }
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

  let comparison = match scale.partial_cmp(&0.0) {
    Some(Ordering::Greater) => {
      let x = across / scale;
      let y = down / scale;
      let limit = radius / scale;
      (x * x + y * y).partial_cmp(&(limit * limit))
    }
    Some(Ordering::Equal) => (across + down).partial_cmp(&0.0),
    Some(Ordering::Less) | None => None,
  };

  Travel::from_radius_comparison(comparison)
}

impl Travel {
  fn from_radius_comparison(comparison: Option<Ordering>) -> Result<Self, Never> {
    Ok(match comparison {
      Some(Ordering::Less | Ordering::Equal) => Self::Within,
      Some(Ordering::Greater) => Self::Outside,
      None => Self::Unknown,
    })
  }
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

impl EffectDependencies for Gesture {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Tap { .. } | Self::Hold { .. } | Self::Released { .. } | Self::Cancelled => &[],
    })
  }
}

#[derive(Clone, Copy)]
struct Contact {
  from: (f64, f64),
  at: (f64, f64),
}

#[derive(Clone, Copy)]
enum Press {
  Idle,
  Pending { contact: Contact, since: Duration },
  Tracking(Contact),
}

enum Request {
  Pointer(PointerEvent, Duration),
  Poll(Duration),
  Reset,
}

type Turn = SingleTransition<Press, Gesture>;

#[doc = "Owner = Press recognizer"]
#[doc = "Lifetime = 1 press from contact to release, reset or cancellation"]
#[doc = "Cost = 1 gesture at most per pointer event or hold poll"]
#[doc = "Failure = Cancellation ends the contact without a tap."]
#[doc = "Recovery = A new down starts fresh tracking."]
#[doc = "Late events = Idle polls and releases produce no gesture."]
#[doc = "Authorize Initialize by recognizer -> none"]
#[doc = "Authorize Request by pointer and hold timer -> Cancelled, Hold, Released, Tap"]
impl SingleEffectMachine for Press {
  type Input = ();
  type State = Self;
  type Request = (Request, PressThresholds);
  type Effect = Gesture;

  fn initialize(_: &(), _: Option<Self>) -> Result<Turn, Never> {
    Self::Idle.emit(None)
  }

  fn handle(state: Self, (request, thresholds): Self::Request) -> Result<Turn, Never> {
    match request {
      Request::Pointer(event, now) => state.pointer(event, now, thresholds),
      Request::Poll(now) => state.poll(now, thresholds.hold_after),
      Request::Reset => Self::Idle.emit(None),
    }
  }
}

impl Press {
  fn emit(self, effect: Option<Gesture>) -> Result<Turn, Never> {
    Ok(Turn {
      state: self,
      effect,
    })
  }

  fn pointer(
    self,
    event: PointerEvent,
    now: Duration,
    thresholds: PressThresholds,
  ) -> Result<Turn, Never> {
    match event {
      PointerEvent::Down { at } => Self::Pending {
        contact: Contact { from: at, at },
        since: now,
      }
      .emit(None),
      PointerEvent::Moved { at } => self.moved(at, thresholds.tap_radius),
      PointerEvent::Up => self.released(now, thresholds.hold_after),
      PointerEvent::Cancelled | PointerEvent::Left | PointerEvent::Pinched { .. } => {
        self.cancelled()
      }
      PointerEvent::Scrolled { .. } => self.emit(None),
    }
  }

  fn moved(self, at: (f64, f64), radius: LogicalPixelRadius) -> Result<Turn, Never> {
    match self {
      Self::Idle => self.emit(None),
      Self::Tracking(contact) => Self::Tracking(Contact { at, ..contact }).emit(None),
      Self::Pending {
        contact: prior,
        since,
      } => {
        let contact = Contact { at, ..prior };
        let Ok(distance) = travel(contact.from, at, radius);

        match distance {
          Travel::Within => Self::Pending { contact, since }.emit(None),
          Travel::Outside | Travel::Unknown => Self::Tracking(contact).emit(None),
        }
      }
    }
  }

  fn hold_in(self, now: Duration, after: Duration) -> Result<Option<Duration>, Never> {
    Ok(match self {
      Self::Pending { since, .. } => {
        Some(after.within_limits_subtract(now.within_limits_subtract(since)))
      }
      Self::Idle | Self::Tracking(_) => None,
    })
  }

  fn poll(self, now: Duration, after: Duration) -> Result<Turn, Never> {
    let Ok(left) = self.hold_in(now, after);

    match (self, left) {
      (Self::Pending { contact, .. }, Some(Duration::ZERO)) => {
        Self::Tracking(contact).emit(Some(Gesture::Hold { at: contact.from }))
      }
      (Self::Pending { .. }, Some(_) | None)
      | (Self::Idle | Self::Tracking(_), Some(_) | None) => self.emit(None),
    }
  }

  fn released(self, now: Duration, after: Duration) -> Result<Turn, Never> {
    let Ok(due) = self.poll(now, after);
    let gesture = due.effect.or_else(|| match self {
      Self::Pending { contact, .. } => Some(Gesture::Tap { at: contact.from }),
      Self::Tracking(Contact { from, at }) => Some(Gesture::Released { from, at }),
      Self::Idle => None,
    });
    Self::Idle.emit(gesture)
  }

  fn cancelled(self) -> Result<Turn, Never> {
    match self {
      Self::Idle => self.emit(None),
      Self::Pending { .. } | Self::Tracking(_) => Self::Idle.emit(Some(Gesture::Cancelled)),
    }
  }
}

pub struct PressRecognizer {
  thresholds: PressThresholds,
  press: Press,
}

impl PressRecognizer {
  pub const fn new(thresholds: PressThresholds) -> Result<Self, Never> {
    Ok(Self {
      thresholds,
      press: Press::Idle,
    })
  }

  pub fn reset(&mut self) -> Result<(), Never> {
    let Ok(_) = self.press.observe((Request::Reset, self.thresholds));
    Ok(())
  }

  pub fn hold_in(&self, now: Duration) -> Result<Option<Duration>, Never> {
    self.press.hold_in(now, self.thresholds.hold_after)
  }

  pub fn poll(&mut self, now: Duration) -> Result<Option<Gesture>, Never> {
    self.press.observe((Request::Poll(now), self.thresholds))
  }

  pub fn observe(
    &mut self,
    event: PointerEvent,
    now: Duration,
  ) -> Result<Option<Gesture>, Never> {
    self
      .press
      .observe((Request::Pointer(event, now), self.thresholds))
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
  fn zero_radius_distinguishes_stationary_motion_from_unknown_coordinates() {
    let origin = (0.0, 0.0);
    let zero = LogicalPixelRadius(0.0);
    assert_eq!(travel(origin, origin, zero), Ok(Travel::Within));
    assert_eq!(travel(origin, (f64::NAN, 0.0), zero), Ok(Travel::Unknown));
    assert_eq!(
      travel(origin, (0.0, f64::MIN_POSITIVE), zero),
      Ok(Travel::Outside)
    );
  }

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
  fn releasing_at_the_deadline_delivers_an_unpolled_hold_once() {
    let Ok(mut recognizer) = PressRecognizer::new(THRESHOLDS);
    assert_eq!(recognizer.observe(DOWN, Duration::ZERO), Ok(None));
    assert_eq!(
      recognizer.observe(PointerEvent::Up, HOLD),
      Ok(Some(Gesture::Hold { at: START }))
    );
    assert_eq!(recognizer.poll(HOLD), Ok(None));
    assert_eq!(recognizer.observe(PointerEvent::Up, HOLD), Ok(None));
  }

  #[test]
  fn replacing_and_resetting_a_press_retire_its_deadline() {
    let Ok(mut recognizer) = PressRecognizer::new(THRESHOLDS);
    assert_eq!(recognizer.observe(DOWN, Duration::ZERO), Ok(None));
    assert_eq!(recognizer.observe(DOWN, HOLD), Ok(None));
    assert_eq!(recognizer.hold_in(HOLD), Ok(Some(HOLD)));
    assert_eq!(recognizer.reset(), Ok(()));
    assert_eq!(recognizer.poll(Duration::from_secs(2)), Ok(None));
    assert_eq!(recognizer.observe(PointerEvent::Up, HOLD), Ok(None));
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
