//! The touchpad on the right face, turned into pointer movement.
//!
//! InputPlumber cannot do this. Asked to, it answers "Translation not
//! implemented" once per event and drops them, so the pad did nothing at all
//! no matter how it was mapped. Handing it to the compositor instead makes it
//! an absolute device: touching the middle of the pad puts the cursor in the
//! middle of the screen, which is not what a pad under a thumb is for. So it
//! is read here, and what comes out is movement rather than position.

use console_core_arithmetic::{SignedValue, WithinLimitsAdd, WithinLimitsSubtract};
use core::cmp::Ordering;

use console_core_never::Never;
use console_core_number_conversion::toward_zero_i32;
use console_core_state_machine::{Machine, Queue};
use console_input_event_devices::{KeyCode, RelativeAxisCode};

use crate::actions::ButtonPress;
use crate::clock::Seconds;
use crate::effect::{Effect, Output};
use crate::reading::Wake;

pub const GAIN: f64 = 1.4;

pub const POLL: f64 = 0.008;

pub const SWAP: bool = false;
pub const FLIP_X: bool = false;
pub const FLIP_Y: bool = false;

pub const TAP_SECONDS: f64 = 0.25;

pub const TAP_TRAVEL: i32 = 40;

fn click() -> Result<[Effect; 2], Never> {
  let Ok(down) = Output::key(KeyCode::BTN_LEFT.0, 1);
  let Ok(up) = Output::key(KeyCode::BTN_LEFT.0, 0);

  Ok([Effect::Frame(vec![down]), Effect::Frame(vec![up])])
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Touch {
  contact: Contact,
  moved: (i32, i32),
  owed: (f64, f64),
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
enum Contact {
  #[default]
  Lifted,
  Tracking(Stroke),
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Stroke {
  was: (Option<i32>, Option<i32>),
  started: Seconds,
  travel: i32,
}

enum Release {
  Tap,
  Lift,
}

enum AxisOrder {
  SidewaysFirst,
  DownFirst,
}

impl From<bool> for AxisOrder {
  fn from(swap: bool) -> Self {
    match swap {
      true => Self::DownFirst,
      false => Self::SidewaysFirst,
    }
  }
}

enum Direction {
  Normal,
  Inverted,
}

impl From<bool> for Direction {
  fn from(flip: bool) -> Self {
    match flip {
      true => Self::Inverted,
      false => Self::Normal,
    }
  }
}

impl Direction {
  fn apply(self, distance: i32) -> Result<i32, Never> {
    Ok(match self {
      Self::Normal => distance,
      Self::Inverted => distance.within_limits_reverse_sign(),
    })
  }
}

impl From<bool> for Release {
  fn from(tapped: bool) -> Self {
    match tapped {
      true => Self::Tap,
      false => Self::Lift,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
  Sideways,
  Down,
}

pub enum TouchRequest {
  Contact {
    press: ButtonPress,
    observed: Seconds,
  },
  AxisSample {
    axis: Axis,
    value: i32,
  },
  Button(i32),
  FlushMotion,
}

impl Machine for Touch {
  type Input = ();
  type State = Self;
  type Request = TouchRequest;
  type Effect = Effect;

  fn initialize(_: &(), _: Option<Self>, _: &mut Queue<Effect>) -> Result<Self, Never> {
    Ok(Self::default())
  }

  fn handle(
    mut touch: Self,
    request: TouchRequest,
    effects: &mut Queue<Effect>,
  ) -> Result<Self, Never> {
    match request {
      TouchRequest::Contact { press, observed } => {
        let Ok(()) = touch.update_contact(press, observed, effects);
      }
      TouchRequest::AxisSample { axis, value } => {
        let Ok(()) = touch.update_axis(axis, value);
      }
      TouchRequest::Button(value) => {
        let Ok(button) = Output::key(KeyCode::BTN_LEFT.0, value);
        let Ok(()) = effects.offer(Effect::Frame(vec![button]));
      }
      TouchRequest::FlushMotion => {
        let Ok(()) = touch.emit_motion(effects);
      }
    };

    Ok(touch)
  }
}

impl Touch {
  pub fn apply(&mut self, request: TouchRequest) -> Result<Vec<Effect>, Never> {
    let Ok(next) = Self::transition(core::mem::take(self), request);
    *self = next.state;

    Ok(next.effects)
  }

  fn update_contact(
    &mut self,
    press: ButtonPress,
    now: Seconds,
    effects: &mut Queue<Effect>,
  ) -> Result<(), Never> {
    match press {
      ButtonPress::Down => {
        self.contact = Contact::Tracking(Stroke {
          was: (None, None),
          started: now,
          travel: 0,
        });
        self.moved = (0, 0);

        Ok(())
      }
      ButtonPress::Up => self.lift(now, effects),
    }
  }

  fn lift(&mut self, now: Seconds, effects: &mut Queue<Effect>) -> Result<(), Never> {
    match core::mem::take(&mut self.contact) {
      Contact::Lifted => Ok(()),
      Contact::Tracking(stroke) => tapped(stroke, now, effects),
    }
  }

  pub(crate) fn wake(&self) -> Result<Wake, Never> {
    Ok(match self.contact {
      Contact::Lifted => Wake::OnInput,
      Contact::Tracking(_) => Wake::Within(POLL),
    })
  }

  fn update_axis(&mut self, along: Axis, value: i32) -> Result<(), Never> {
    let stroke = match &mut self.contact {
      Contact::Lifted => return Ok(()),
      Contact::Tracking(stroke) => stroke,
    };

    let was = match along {
      Axis::Sideways => &mut stroke.was.0,
      Axis::Down => &mut stroke.was.1,
    };
    let step = was.map(|before| value.within_limits_subtract(before));

    *was = Some(value);
    self.apply_step(along, step)
  }

  fn apply_step(&mut self, along: Axis, step: Option<i32>) -> Result<(), Never> {
    match step {
      Some(step_2) => self.step_along(along, step_2),
      None => Ok(()),
    }
  }

  fn step_along(&mut self, along: Axis, step: i32) -> Result<(), Never> {
    match &mut self.contact {
      Contact::Lifted => Ok(()),
      Contact::Tracking(stroke) => {
        stroke.travel = stroke
          .travel
          .within_limits_add(step.within_limits_absolute_value());

        match along {
          Axis::Sideways => self.moved.0 = self.moved.0.within_limits_add(step),
          Axis::Down => self.moved.1 = self.moved.1.within_limits_add(step),
        }

        Ok(())
      }
    }
  }

  fn emit_motion(&mut self, effects: &mut Queue<Effect>) -> Result<(), Never> {
    let (x, y) = core::mem::take(&mut self.moved);
    let (horizontal, vertical) = match AxisOrder::from(SWAP) {
      AxisOrder::SidewaysFirst => (x, y),
      AxisOrder::DownFirst => (y, x),
    };
    let Ok(across) = Direction::from(FLIP_X).apply(horizontal);
    let Ok(down) = Direction::from(FLIP_Y).apply(vertical);

    self.owed.0 += f64::from(across) * GAIN;
    self.owed.1 += f64::from(down) * GAIN;

    match (
      self.owed.0.abs().partial_cmp(&1.0),
      self.owed.1.abs().partial_cmp(&1.0),
    ) {
      (Some(Ordering::Less), Some(Ordering::Less)) => return Ok(()),
      (Some(Ordering::Equal | Ordering::Greater) | None, _)
      | (Some(Ordering::Less), Some(Ordering::Equal | Ordering::Greater) | None) => {}
    };

    let Ok(whole_x) = toward_zero_i32(self.owed.0);
    let Ok(whole_y) = toward_zero_i32(self.owed.1);

    self.owed.0 -= f64::from(whole_x);
    self.owed.1 -= f64::from(whole_y);

    let Ok(across_2) = Output::relative(RelativeAxisCode::REL_X.0, whole_x);
    let Ok(down_2) = Output::relative(RelativeAxisCode::REL_Y.0, whole_y);

    effects.offer(Effect::Frame(vec![across_2, down_2]))
  }
}

fn tapped(stroke: Stroke, now: Seconds, effects: &mut Queue<Effect>) -> Result<(), Never> {
  match tap_or_lift(stroke, now) {
    Ok(Release::Tap) => {
      let Ok(clicked) = click();

      effects.offer_all(clicked)
    }
    Ok(Release::Lift) => Ok(()),
  }
}

fn tap_or_lift(stroke: Stroke, now: Seconds) -> Result<Release, Never> {
  let quick = now.0 - stroke.started.0 < TAP_SECONDS;
  let still = stroke.travel < TAP_TRAVEL;

  Ok(match (quick, still) {
    (true, true) => Release::Tap,
    (true, false) | (false, true) | (false, false) => Release::Lift,
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::WithinLimitsAdd;

  #[test]
  fn a_quick_touch_that_stayed_still_is_a_click() {
    let mut finger = Touch::default();

    assert_eq!(
      finger.apply(TouchRequest::Contact {
        press: ButtonPress::Down,
        observed: Seconds(1000.0)
      }),
      Ok(Vec::new())
    );
    assert_eq!(
      finger.apply(TouchRequest::Contact {
        press: ButtonPress::Up,
        observed: Seconds(1000.1)
      }),
      click().map(Vec::from)
    );
  }

  #[test]
  fn a_touch_that_lingered_is_not_a_click() {
    let mut finger = Touch::default();
    let Ok(_) = finger.apply(TouchRequest::Contact {
      press: ButtonPress::Down,
      observed: Seconds(1000.0),
    });

    assert_eq!(
      finger.apply(TouchRequest::Contact {
        press: ButtonPress::Up,
        observed: Seconds(1000.0 + TAP_SECONDS + 0.01)
      }),
      Ok(Vec::new())
    );
  }

  #[test]
  fn a_touch_that_travelled_is_not_a_click() {
    let mut finger = Touch::default();
    let Ok(_) = finger.apply(TouchRequest::Contact {
      press: ButtonPress::Down,
      observed: Seconds(1000.0),
    });
    let Ok(_) = finger.apply(TouchRequest::AxisSample {
      axis: Axis::Sideways,
      value: 0,
    });
    let Ok(_) = finger.apply(TouchRequest::AxisSample {
      axis: Axis::Sideways,
      value: TAP_TRAVEL.within_limits_add(1),
    });

    assert_eq!(
      finger.apply(TouchRequest::Contact {
        press: ButtonPress::Up,
        observed: Seconds(1000.1)
      }),
      Ok(Vec::new())
    );
  }

  #[test]
  fn the_first_report_of_a_touch_moves_nothing() {
    let mut finger = Touch::default();
    let Ok(_) = finger.apply(TouchRequest::Contact {
      press: ButtonPress::Down,
      observed: Seconds(1000.0),
    });
    let Ok(_) = finger.apply(TouchRequest::AxisSample {
      axis: Axis::Sideways,
      value: 800,
    });

    assert_eq!(finger.apply(TouchRequest::FlushMotion), Ok(Vec::new()));
  }

  #[test]
  fn a_finger_that_moved_moves_the_pointer_by_the_gain() {
    let mut finger = Touch::default();
    let Ok(_) = finger.apply(TouchRequest::Contact {
      press: ButtonPress::Down,
      observed: Seconds(1000.0),
    });
    let Ok(_) = finger.apply(TouchRequest::AxisSample {
      axis: Axis::Sideways,
      value: 100,
    });
    let Ok(_) = finger.apply(TouchRequest::AxisSample {
      axis: Axis::Sideways,
      value: 200,
    });
    let Ok(travelled) = console_core_number_conversion::toward_zero_i32(100.0 * GAIN);
    let Ok(across) = Output::relative(RelativeAxisCode::REL_X.0, travelled);
    let Ok(down) = Output::relative(RelativeAxisCode::REL_Y.0, 0);

    assert_eq!(
      finger.apply(TouchRequest::FlushMotion),
      Ok(vec![Effect::Frame(vec![across, down])])
    );
  }

  #[test]
  fn what_the_gain_leaves_behind_is_kept() {
    let mut finger = Touch::default();
    let Ok(_) = finger.apply(TouchRequest::Contact {
      press: ButtonPress::Down,
      observed: Seconds(1000.0),
    });
    let Ok(_) = finger.apply(TouchRequest::AxisSample {
      axis: Axis::Sideways,
      value: 0,
    });
    let mut over: Vec<Effect> = Vec::new();

    for step in 1..=4 {
      let Ok(_) = finger.apply(TouchRequest::AxisSample {
        axis: Axis::Sideways,
        value: step,
      });
      let Ok(carried) = finger.apply(TouchRequest::FlushMotion);

      over.extend(carried);
    }

    assert!(
      !over.is_empty(),
      "four units at a gain of {GAIN} is more than one pixel"
    );
  }

  #[test]
  fn pressing_the_pad_in_holds_the_button_down() {
    let Ok(down) = Output::key(KeyCode::BTN_LEFT.0, 1);
    let Ok(up) = Output::key(KeyCode::BTN_LEFT.0, 0);

    let mut finger = Touch::default();
    assert_eq!(
      finger.apply(TouchRequest::Button(1)),
      Ok(vec![Effect::Frame(vec![down])])
    );
    assert_eq!(
      finger.apply(TouchRequest::Button(0)),
      Ok(vec![Effect::Frame(vec![up])])
    );
  }

  #[test]
  fn a_release_repeated_after_a_tap_sends_no_second_click() {
    let mut finger = Touch::default();
    let Ok(_effects) = finger.apply(TouchRequest::Contact {
      press: ButtonPress::Down,
      observed: Seconds(1000.0),
    });

    assert_eq!(
      finger.apply(TouchRequest::Contact {
        press: ButtonPress::Up,
        observed: Seconds(1000.1)
      }),
      click().map(Vec::from)
    );
    assert_eq!(
      finger.apply(TouchRequest::Contact {
        press: ButtonPress::Up,
        observed: Seconds(1000.2)
      }),
      Ok(Vec::new())
    );
  }

  #[test]
  fn a_report_with_no_finger_down_is_nothing() {
    let mut finger = Touch::default();
    let Ok(_) = finger.apply(TouchRequest::AxisSample {
      axis: Axis::Sideways,
      value: 500,
    });
    let Ok(_) = finger.apply(TouchRequest::AxisSample {
      axis: Axis::Sideways,
      value: 900,
    });

    assert_eq!(finger.apply(TouchRequest::FlushMotion), Ok(Vec::new()));
  }
}
