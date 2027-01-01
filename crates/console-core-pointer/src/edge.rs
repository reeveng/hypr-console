//! An edge panel consumes a swipe as soon as the movement crosses its
//! threshold in the requested direction. Until then the original press is
//! available for a button activation on release.

use super::{EDGE_SWIPE, PointerEvent, Swipe, swipe};
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct EdgeSwipe(Option<(f64, f64)>);

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EdgeAction {
  Swiped,
  Released { from: (f64, f64) },
}

impl EffectDependencies for EdgeAction {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Swiped | Self::Released { .. } => &[],
    })
  }
}

#[doc = "Owner = Edge gesture recognizer"]
#[doc = "Lifetime = 1 contact until swipe, release or cancellation"]
#[doc = "Cost = 1 direction check and at most one action per event"]
#[doc = "Failure = Leaving the surface cancels the contact."]
#[doc = "Recovery = The next down replaces the starting point."]
#[doc = "Late events = Motion and release without a starting point are ignored."]
#[doc = "Authorize Initialize by edge recognizer -> none"]
#[doc = "Authorize Request by pointer source -> Released, Swiped"]
impl SingleEffectMachine for EdgeSwipe {
  type Input = ();
  type State = Self;
  type Request = (Swipe, PointerEvent);
  type Effect = EdgeAction;

  fn initialize((): &(), _: Option<Self>) -> Result<SingleTransition<Self, EdgeAction>, Never> {
    Ok(SingleTransition {
      state: Self::default(),
      effect: None,
    })
  }

  fn handle(
    mut state: Self,
    (toward, event): Self::Request,
  ) -> Result<SingleTransition<Self, EdgeAction>, Never> {
    let effect = match (state.0, event) {
      (None | Some(_), PointerEvent::Down { at }) => {
        state.0 = Some(at);
        None
      }
      (Some(from), PointerEvent::Moved { at }) => {
        let Ok(direction) = swipe(from, at, EDGE_SWIPE);
        direction.and_then(|actual| match (toward, actual) {
          (Swipe::Up, Swipe::Up)
          | (Swipe::Down, Swipe::Down)
          | (Swipe::Left, Swipe::Left)
          | (Swipe::Right, Swipe::Right) => Some(EdgeAction::Swiped),
          (Swipe::Up, Swipe::Left | Swipe::Right | Swipe::Down)
          | (Swipe::Down, Swipe::Left | Swipe::Right | Swipe::Up)
          | (Swipe::Left, Swipe::Up | Swipe::Down | Swipe::Right)
          | (Swipe::Right, Swipe::Up | Swipe::Down | Swipe::Left) => None,
        })
      }
      (Some(from), PointerEvent::Up) => Some(EdgeAction::Released { from }),
      (None | Some(_), PointerEvent::Cancelled | PointerEvent::Left) => {
        state.0 = None;
        None
      }
      (None, PointerEvent::Moved { .. } | PointerEvent::Up)
      | (None | Some(_), PointerEvent::Scrolled { .. } | PointerEvent::Pinched { .. }) => None,
    };

    let next = effect.map_or(state, |_| Self::default());
    Ok(SingleTransition {
      state: next,
      effect,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_swipe_consumes_the_press_once_in_either_direction() {
    for (toward, y) in [(Swipe::Up, 52.0), (Swipe::Down, 148.0)] {
      let mut edge = EdgeSwipe::default();
      let down = PointerEvent::Down { at: (0.0, 100.0) };
      let moved = PointerEvent::Moved { at: (0.0, y) };
      let sideways = PointerEvent::Moved { at: (100.0, 100.0) };
      assert_eq!(edge.observe((toward, down)), Ok(None));
      assert_eq!(edge.observe((toward, sideways)), Ok(None));
      assert_eq!(edge.observe((toward, moved)), Ok(Some(EdgeAction::Swiped)));
      assert_eq!(edge.observe((toward, moved)), Ok(None));
      assert_eq!(edge.observe((toward, PointerEvent::Up)), Ok(None));
    }
  }

  #[test]
  fn releasing_reports_the_original_position_unless_interrupted() {
    let mut edge = EdgeSwipe::default();
    let from = (10.0, 15.0);
    let down = (Swipe::Up, PointerEvent::Down { at: from });
    let up = (Swipe::Up, PointerEvent::Up);

    for event in [PointerEvent::Left, PointerEvent::Cancelled] {
      assert_eq!(edge.observe(down), Ok(None));
      assert_eq!(edge.observe((Swipe::Up, event)), Ok(None));
      assert_eq!(edge.observe(up), Ok(None));
    }

    assert_eq!(edge.observe(down), Ok(None));
    assert_eq!(
      edge.observe((Swipe::Up, PointerEvent::Moved { at: (11.0, 70.0) })),
      Ok(None)
    );
    assert_eq!(edge.observe(up), Ok(Some(EdgeAction::Released { from })));
    assert_eq!(edge.observe(up), Ok(None));
  }
}
