//! Immediate controls use stable identities and an input snapshot for each frame.
//! Callers can rebuild the controls whenever state changes. A held control
//! gives feedback before release, and release activates the same control only.

#![no_std]
#![forbid(unsafe_code)]

use console_core_computer_concepts::Equality;
use console_core_geometry::{Containment, Point, Rectangle};
use console_core_never::Never;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input<Id> {
  Resting,
  Pressed(Id),
  Released(Id),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Feedback {
  Idle,
  Hovered,
  Pressed,
  Activated,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frame<Id> {
  pub pointer: Option<Point<i32>>,
  pub input: Input<Id>,
}

impl<Id: PartialEq> Frame<Id> {
  pub fn button(&self, id: &Id, bounds: Rectangle<i32>) -> Result<Feedback, Never> {
    let under = match self.pointer {
      Some(pointer) => {
        let Ok(containment) = bounds.contains(pointer);

        match containment {
          Containment::Inside => Some(id),
          Containment::Outside => None,
        }
      }
      None => None,
    };

    self.response(under)
  }

  pub fn response(&self, under: Option<&Id>) -> Result<Feedback, Never> {
    Ok(match (&self.input, under) {
      (Input::Resting, Some(_)) => Feedback::Hovered,
      (Input::Pressed(active), Some(hit)) => {
        let Ok(selected_active) = Self::response_active(active, hit);
        selected_active
      }
      (Input::Released(active), Some(hit)) => {
        let Ok(selected_active) = Self::response_for_active(active, hit);
        selected_active
      }
      (_, None) => Feedback::Idle,
    })
  }

  fn response_active(active: &Id, hit: &Id) -> Result<Feedback, Never> {
    Ok(match Equality::from(active == hit) {
      Equality::Equal => Feedback::Pressed,
      Equality::Unequal => Feedback::Idle,
    })
  }

  fn response_for_active(active: &Id, hit: &Id) -> Result<Feedback, Never> {
    Ok(match Equality::from(active == hit) {
      Equality::Equal => Feedback::Activated,
      Equality::Unequal => Feedback::Idle,
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Active {
  Yes,
  No,
}

impl From<bool> for Active {
  fn from(active: bool) -> Self {
    match active {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Alignment {
  #[default]
  Leading,
  Trailing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonStyle {
  Gray,
  Tinted,
  Filled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placed {
  Among,
  Frame,
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn rebuilding_a_frame_keeps_a_held_control_and_release_requires_the_same_identity() {
    let held = Frame {
      pointer: None,
      input: Input::Pressed("save"),
    };

    assert_eq!(held.response(Some(&"save")), Ok(Feedback::Pressed));
    assert_eq!(held.response(Some(&"discard")), Ok(Feedback::Idle));

    let released = Frame {
      pointer: None,
      input: Input::Released("save"),
    };

    assert_eq!(released.response(Some(&"discard")), Ok(Feedback::Idle));
    assert_eq!(released.response(Some(&"save")), Ok(Feedback::Activated));
  }
}
