//! Turning the right stick into a scroll wheel.
//!
//! InputPlumber can map a stick to a wheel notch, but an axis crossing its
//! deadzone is one press and one release, and a wheel notch does not repeat
//! while it is held. One flick gave one imperceptible notch. Arrow keys
//! repeat, but in a terminal an arrow key is command history, not scrolling.
//!
//! So the stick stays an axis, and this turns how far it is pushed into how
//! fast the wheel turns.

use console_core_geometry::Point;
use console_core_number_conversion::toward_zero_u32;
use console_core_state_machine::{Never, SingleEffectMachine, SingleTransition, effect_services};
use console_input_event_devices::RelativeAxisCode;
use console_input_gamepad::axis::{self, Range};

use crate::clock::Seconds;
use crate::effect::{Effect, Output};

pub const DEADZONE: f64 = 0.20;

pub const MAX_HZ: f64 = 14.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Thumbstick {
  pub value: i32,
  pub range: Range,
}

pub fn pushed(stick: Thumbstick) -> Result<f64, Never> {
  let Thumbstick { value, range } = stick;
  let Ok(part) = axis::part(value, range);

  match ::core::cmp::PartialOrd::partial_cmp(&(part.abs()), &(DEADZONE)) {
    Some(::core::cmp::Ordering::Less) => return Ok(0.0),
    Some(::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater) | None => {}
  }

  let past = (part.abs() - DEADZONE) / (1.0 - DEADZONE);

  Ok(
    match ::core::cmp::PartialOrd::partial_cmp(&(part), &(0.0)) {
      Some(::core::cmp::Ordering::Greater) => past * past,
      Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) | None => -(past * past),
    },
  )
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "the inner value is a signed fractional count of wheel notches"
  )
)]
pub struct WheelNotches(pub f64);

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Wheel {
  pub x: WheelNotches,
  pub y: WheelNotches,
}

struct Axis;

struct Steps {
  count: u32,
  direction: i32,
}

effect_services! {
  Steps { Self { .. } => [] }
}

type Movement = SingleTransition<WheelNotches, Steps>;

#[doc = "Owner = one wheel axis owns its fractional remainder"]
#[doc = "Lifetime = 1 turn per motion sample"]
#[doc = "Cost = 1 step count per sample"]
#[doc = "Failure = retain fractions until a whole step is reached"]
#[doc = "Recovery = accumulate subsequent wheel motion"]
#[doc = "Late events = process samples in device order"]
#[doc = "Authorize Initialize by wheel driver -> none"]
#[doc = "Authorize WheelNotches by motion sampler -> Steps"]
impl SingleEffectMachine for Axis {
  type State = WheelNotches;
  type Input = ();
  type Request = WheelNotches;
  type Effect = Steps;

  fn initialize(_: &(), _: Option<WheelNotches>) -> Result<Movement, Never> {
    Ok(Movement {
      state: WheelNotches::default(),
      effect: None,
    })
  }

  fn handle(mut amount: WheelNotches, added: WheelNotches) -> Result<Movement, Never> {
    amount.0 += added.0;
    let whole = amount.0.trunc();
    amount.0 -= whole;
    let Ok(count) = toward_zero_u32(whole.abs());
    let effect = match count {
      0 => None,
      1.. => {
        let direction = match whole.partial_cmp(&0.0) {
          Some(core::cmp::Ordering::Greater) => 1,
          Some(core::cmp::Ordering::Less | core::cmp::Ordering::Equal) | None => -1,
        };
        Some(Steps { count, direction })
      }
    };
    Ok(Movement {
      state: amount,
      effect,
    })
  }
}

struct Scroll;

struct Frame(Vec<Output>);

effect_services! {
  Frame { Self(_) => [Input] }
}

type Turn = SingleTransition<Wheel, Frame>;

#[doc = "Owner = the scroll driver owns both wheel axes"]
#[doc = "Lifetime = 1 turn per scroll sample"]
#[doc = "Cost = 1 output frame per turn"]
#[doc = "Failure = retain fractional movement without emitting a frame"]
#[doc = "Recovery = continue from the saved remainders"]
#[doc = "Late events = consume motion in device order"]
#[doc = "Authorize Initialize by wheel driver -> none"]
#[doc = "Authorize Request by motion sampler -> Frame"]
impl SingleEffectMachine for Scroll {
  type Input = ();
  type State = Wheel;
  type Request = (Point<f64>, Seconds);
  type Effect = Frame;

  fn initialize(_: &(), _: Option<Wheel>) -> Result<Turn, Never> {
    Ok(Turn {
      state: Wheel::default(),
      effect: None,
    })
  }

  fn handle(mut state: Wheel, (by, seconds): Self::Request) -> Result<Turn, Never> {
    let vertical = WheelNotches(-by.y * MAX_HZ * seconds.0);
    let horizontal = WheelNotches(by.x * MAX_HZ * seconds.0);
    let Ok(down) = Axis::apply_to(&mut state.y, vertical);
    let Ok(across) = Axis::apply_to(&mut state.x, horizontal);
    let mut frame = Vec::new();
    let Ok(()) = append(&mut frame, RelativeAxisCode::REL_WHEEL, down);
    let Ok(()) = append(&mut frame, RelativeAxisCode::REL_HWHEEL, across);
    let effect = match frame.as_slice() {
      [] => None,
      [_, ..] => Some(Frame(frame)),
    };
    Ok(Turn { state, effect })
  }
}

fn append(
  frame: &mut Vec<Output>,
  axis: RelativeAxisCode,
  steps: Option<Steps>,
) -> Result<(), Never> {
  let Steps { count, direction } = match steps {
    Some(movement) => movement,
    None => return Ok(()),
  };
  let Ok(output) = Output::relative(axis.0, direction);
  frame.extend((0..count).map(|_| output));
  Ok(())
}

impl Wheel {
  pub fn scroll(&mut self, by: Point<f64>, seconds: Seconds) -> Result<Vec<Output>, Never> {
    let Ok(frame) = Scroll::apply_to(self, (by, seconds));
    Ok(match frame {
      Some(Frame(events)) => events,
      None => Vec::new(),
    })
  }

  pub(crate) fn frame(
    &mut self,
    by: Point<f64>,
    seconds: Seconds,
  ) -> Result<Option<Effect>, Never> {
    let Ok(frame) = Scroll::apply_to(self, (by, seconds));
    Ok(frame.map(|Frame(events)| Effect::Frame(events)))
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::WithinLimitsAdd;

  const EITHER_SIDE: Range = Range {
    low: -32767,
    high: 32767,
  };

  #[test]
  fn both_axes_share_one_frame_and_keep_independent_remainders() {
    let mut wheel = Wheel::default();
    let by = Point { x: -0.5, y: -1.0 };
    let half_notch = Seconds(0.5 / MAX_HZ);
    let Ok(up) = Output::relative(RelativeAxisCode::REL_WHEEL.0, 1);
    let Ok(left) = Output::relative(RelativeAxisCode::REL_HWHEEL.0, -1);
    assert_eq!(wheel.frame(by, half_notch), Ok(None));
    assert_eq!(
      wheel.frame(by, half_notch),
      Ok(Some(Effect::Frame(vec![up])))
    );
    assert_eq!(wheel.frame(by, half_notch), Ok(None));
    assert_eq!(
      wheel.frame(by, half_notch),
      Ok(Some(Effect::Frame(vec![up, left])))
    );
    assert_eq!(wheel, Wheel::default());
  }

  #[test]
  fn reversing_a_partial_notch_cancels_the_debt_without_sending_input() {
    let mut wheel = Wheel::default();
    let tick = Seconds(0.5 / MAX_HZ);
    assert_eq!(wheel.frame(Point { x: 1.0, y: 1.0 }, tick), Ok(None));
    assert_eq!(wheel.frame(Point { x: -1.0, y: -1.0 }, tick), Ok(None));
    assert_eq!(wheel, Wheel::default());
  }

  #[test]
  fn a_stick_at_rest_is_at_rest() {
    assert_eq!(
      pushed(Thumbstick {
        value: 0,
        range: EITHER_SIDE
      }),
      Ok(0.0)
    );
    assert_eq!(
      pushed(Thumbstick {
        value: 6000,
        range: EITHER_SIDE
      }),
      Ok(0.0),
      "inside the deadzone"
    );
  }

  #[test]
  fn a_stick_that_rests_in_the_middle_of_a_range_from_zero_does_not_scroll() {
    assert_eq!(
      pushed(Thumbstick {
        value: 128,
        range: Range { low: 0, high: 255 }
      }),
      Ok(0.0)
    );
  }

  #[test]
  fn a_stick_pushed_all_the_way_is_all_the_way() {
    let Ok(right) = pushed(Thumbstick {
      value: 32767,
      range: EITHER_SIDE,
    });
    let Ok(left) = pushed(Thumbstick {
      value: -32767,
      range: EITHER_SIDE,
    });

    assert!((right - 1.0).abs() < 1e-12);
    assert!((left + 1.0).abs() < 1e-12);
  }

  #[test]
  fn a_small_push_is_slower_than_its_share() {
    let Ok(half) = pushed(Thumbstick {
      value: 16383,
      range: EITHER_SIDE,
    });
    assert!(half > 0.0, "half a push is {half}");
    assert!(half < 0.5, "half a push is {half}");
  }

  #[test]
  fn a_stick_held_for_a_second_turns_the_wheel_as_far_as_the_arithmetic_says() {
    let mut wheel = Wheel::default();
    let mut notches: Vec<Output> = Vec::new();

    for _ in 0..50 {
      let Ok(turned) = wheel.scroll(Point { x: 0.0, y: -1.0 }, Seconds(0.02));

      notches.extend(turned);
    }

    let Ok(turned) = console_core_number_conversion::fitted::<_, u32>(notches.len());
    let Ok(most) = console_core_number_conversion::toward_zero_u32(MAX_HZ);

    assert_eq!(turned.within_limits_add(u32::from(wheel.y.0 >= 0.5)), most);
    assert!(wheel.y.0 < 1.0, "nothing whole is left unturned");

    for notch in notches {
      assert_eq!(
        (notch.value, notch.code),
        (1, RelativeAxisCode::REL_WHEEL.0)
      );
    }
  }

  #[test]
  fn pushing_up_scrolls_up_and_pushing_down_scrolls_down() {
    let mut wheel = Wheel::default();
    let Ok(up) = wheel.scroll(Point { x: 0.0, y: -1.0 }, Seconds(1.0));
    let mut other = Wheel::default();
    let Ok(down) = other.scroll(Point { x: 0.0, y: 1.0 }, Seconds(1.0));

    assert_eq!(up.first().map(|out| out.value), Some(1));
    assert_eq!(down.first().map(|out| out.value), Some(-1));
  }

  #[test]
  fn what_is_owed_is_kept_until_it_is_a_whole_notch() {
    let mut wheel = Wheel::default();
    let Ok(first) = wheel.scroll(Point { x: 0.0, y: -0.1 }, Seconds(0.02));

    assert!(first.is_empty());

    let mut over: Vec<Output> = Vec::new();

    for _ in 0..100 {
      let Ok(turned) = wheel.scroll(Point { x: 0.0, y: -0.1 }, Seconds(0.02));

      over.extend(turned);
    }

    assert!(!over.is_empty(), "a slow push still scrolls, eventually");
  }
}
