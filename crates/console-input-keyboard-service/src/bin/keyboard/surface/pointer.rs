//! The keyboard reports pointer motion only while a key is held. Leaving
//! releases the key. Hiding clears the hold along with the queued events.

use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PointerEvent {
  Down { x: f64, y: f64 },
  Moved { x: f64, y: f64 },
  Up,
}

impl EffectDependencies for PointerEvent {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Down { .. } => &[Service::Input],
      Self::Moved { .. } => &[Service::Input],
      Self::Up => &[Service::Input],
    })
  }
}

#[derive(Clone, Copy, Default)]
enum Button {
  #[default]
  Released,
  Pressed,
}

#[derive(Clone, Copy, Default)]
pub(super) struct State {
  at: (f64, f64),
  button: Button,
}

pub(super) enum Request {
  Enter(f64, f64),
  Move(f64, f64),
  Press,
  Release,
  Leave,
  Hide,
}

type Turn = SingleTransition<State, PointerEvent>;

#[doc = "Owner = keyboard surface"]
#[doc = "Lifetime = 1 pointer hold until release, leave or hide"]
#[doc = "Cost = 1 pointer event per request at most"]
#[doc = "Failure = Hide discards the queued events and clears the hold"]
#[doc = "Recovery = A new press starts another hold"]
#[doc = "Late events = Motion after cancellation updates the position without dragging"]
#[doc = "Authorize Initialize by keyboard surface -> none"]
#[doc = "Authorize Enter by compositor -> none"]
#[doc = "Authorize Move by compositor -> Moved"]
#[doc = "Authorize Press by compositor -> Down"]
#[doc = "Authorize Release by compositor -> Up"]
#[doc = "Authorize Leave by compositor -> Up"]
#[doc = "Authorize Hide by keyboard surface -> none"]
impl SingleEffectMachine for State {
  type State = Self;
  type Input = ();
  type Request = Request;
  type Effect = PointerEvent;

  fn initialize(_: &(), _: Option<Self>) -> Result<Turn, Never> {
    Ok(Turn {
      state: Self::default(),
      effect: None,
    })
  }

  fn handle(mut state: Self, request: Request) -> Result<Turn, Never> {
    let effect = match request {
      Request::Enter(x, y) => {
        state.at = (x, y);
        None
      }
      Request::Move(x, y) => {
        state.at = (x, y);

        match state.button {
          Button::Pressed => Some(PointerEvent::Moved { x, y }),
          Button::Released => None,
        }
      }
      Request::Press => {
        state.button = Button::Pressed;
        let (x, y) = state.at;
        Some(PointerEvent::Down { x, y })
      }
      Request::Leave => match std::mem::take(&mut state.button) {
        Button::Released => None,
        Button::Pressed => Some(PointerEvent::Up),
      },
      Request::Release => {
        state.button = Button::Released;
        Some(PointerEvent::Up)
      }
      Request::Hide => {
        state.button = Button::Released;
        None
      }
    };

    Ok(Turn { state, effect })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn leaving_releases_a_drag_once_and_the_next_press_uses_the_latest_position() {
    let mut state = State::default();
    assert_eq!(state.observe(Request::Enter(2.0, 3.0)), Ok(None));
    assert_eq!(
      state.observe(Request::Press),
      Ok(Some(PointerEvent::Down { x: 2.0, y: 3.0 }))
    );
    assert_eq!(
      state.observe(Request::Move(5.0, 8.0)),
      Ok(Some(PointerEvent::Moved { x: 5.0, y: 8.0 }))
    );
    assert_eq!(state.observe(Request::Leave), Ok(Some(PointerEvent::Up)));
    assert_eq!(state.observe(Request::Leave), Ok(None));
    assert_eq!(state.observe(Request::Move(7.0, 4.0)), Ok(None));
    assert_eq!(
      state.observe(Request::Press),
      Ok(Some(PointerEvent::Down { x: 7.0, y: 4.0 }))
    );
    assert_eq!(state.observe(Request::Release), Ok(Some(PointerEvent::Up)));
  }

  #[test]
  fn hiding_cancels_the_drag_without_queueing_a_release_for_the_next_surface() {
    let mut state = State::default();
    let Ok(_) = state.observe(Request::Press);
    assert_eq!(state.observe(Request::Hide), Ok(None));
    assert_eq!(state.observe(Request::Move(2.0, 3.0)), Ok(None));
    assert_eq!(state.observe(Request::Leave), Ok(None));
  }
}
