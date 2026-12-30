//! Pointer input, gesture recognition, cursor shapes, and hover transitions.
//!
//! The caller resolves a position against its current layout. A changed target
//! requests one repaint without changing keyboard or controller focus.
//!
//! `PointerEvent::Up` reports a button or the last contact releasing.
//! `PointerEvent::Cancelled` interrupts the pending press. Its eventual
//! release cannot activate the target. `PointerEvent::Left` reports the
//! pointer leaving the surface.

#![no_std]
#![forbid(unsafe_code)]

#[cfg(feature = "std")]
extern crate std;

mod clicks;
mod edge;
#[cfg(feature = "std")]
mod fingers;
mod gesture;

pub use clicks::{Click, ClickMotion, ClickRecognizer, ClickThresholds};
pub use edge::{EdgeAction, EdgeSwipe};
#[cfg(feature = "std")]
pub use fingers::{Fingers, Touch};

pub use gesture::{
  EDGE_SWIPE, Gesture, LogicalPixelRadius, PressRecognizer, PressThresholds, Swipe,
  SwipeThreshold, Travel, swipe, travel,
};

use console_core_state_machine::distinct::{self, Changed, Distinct};
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PointerEvent {
  Down { at: (f64, f64) },
  Moved { at: (f64, f64) },
  Scrolled { by: f64 },
  Pinched { by: f64 },
  Up,
  Cancelled,
  Left,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerCursor {
  Default,
  Hand,
  Text,
}

pub struct Hover<T>(Option<T>);

impl<T> Default for Hover<T> {
  fn default() -> Self {
    Self(None)
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RepaintHover;

impl EffectDependencies for RepaintHover {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Display])
  }
}

impl<T: Copy + PartialEq> Hover<T> {
  pub fn target(&self) -> Result<Option<T>, Never> {
    Ok(self.0)
  }

  pub fn observe(&mut self, target: Option<T>) -> Result<Option<RepaintHover>, Never> {
    Self::apply_to(self, target)
  }
}

#[doc = "Owner = Hovered surface"]
#[doc = "Lifetime = 1 surface hover tracker"]
#[doc = "Cost = 1 target comparison and at most one repaint per observation"]
#[doc = "Failure = Missing targets clear hover."]
#[doc = "Recovery = Observe the next hit test to restore hover."]
#[doc = "Late events = Events are ordered by the surface. Repeating the current target does nothing."]
#[doc = "Authorize Initialize by surface -> none"]
#[doc = "Authorize None by surface hit test -> RepaintHover"]
#[doc = "Authorize Some by surface hit test -> RepaintHover"]
impl<T: PartialEq> SingleEffectMachine for Hover<T> {
  type Input = ();
  type State = Self;
  type Request = Option<T>;
  type Effect = RepaintHover;

  fn initialize(_: &(), _: Option<Self>) -> Result<SingleTransition<Self, RepaintHover>, Never> {
    Ok(SingleTransition {
      state: Self::default(),
      effect: None,
    })
  }

  fn handle(
    state: Self,
    target: Option<T>,
  ) -> Result<SingleTransition<Self, RepaintHover>, Never> {
    let Ok(next) = Distinct::handle(
      Distinct::Current(state.0),
      distinct::Request::Observe(target),
    );
    let current = match next.state {
      Distinct::Current(value) => value,
      Distinct::Unknown => None,
    };

    Ok(SingleTransition {
      effect: next.effect.map(|Changed| RepaintHover),
      state: Self(current),
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn only_target_changes_request_a_repaint() {
    let mut hover = Hover::default();
    assert_eq!(hover.observe(None), Ok(None));
    assert_eq!(hover.observe(Some("workspace")), Ok(Some(RepaintHover)));
    assert_eq!(hover.observe(Some("workspace")), Ok(None));
    assert_eq!(hover.observe(Some("sound")), Ok(Some(RepaintHover)));
    assert_eq!(hover.observe(None), Ok(Some(RepaintHover)));
    assert_eq!(hover.target(), Ok(None));
  }
}
