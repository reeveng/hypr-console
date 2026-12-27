//! A surface cannot replace the visible panel until its first frame is presented.
//! A private drawing receiver ties replies to one opening, including discarded frames.

use super::{Again, DrawingError, Duration};
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Owner {
  StandIn,
  Resident,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum State {
  Visible(Option<Owner>),
  Drawing {
    visible: Option<Owner>,
    incoming: Owner,
  },
}

pub(super) enum Request {
  Toggle(Option<Again>),
  Started(Owner),
  TimeLeft(Duration),
  Frame(Result<(), DrawingError>),
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Recovery {
  Report,
  Launch,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Work {
  Acquire,
  Duplicate,
  Dismiss,
  Launch,
  Wait(Duration),
  Replace,
  Reject(DrawingError, Recovery),
}

impl EffectDependencies for Work {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Acquire | Self::Duplicate => &[Service::Panels],
      Self::Launch => &[Service::Process],
      Self::Wait(_) => &[Service::Clock, Service::Display],
      Self::Replace | Self::Dismiss | Self::Reject(..) => &[
        Service::Panels,
        Service::Display,
        Service::Clock,
        Service::FileSystem,
        Service::Process,
      ],
    })
  }
}

pub(super) struct Opening;

#[doc = "Reject unknown services."]
impl SingleEffectMachine for Opening {
  type Input = Option<Owner>;
  type State = State;
  type Request = Request;
  type Effect = Work;

  fn initialize(
    visible: &Self::Input,
    _: Option<State>,
  ) -> Result<SingleTransition<State, Work>, Never> {
    Ok(SingleTransition {
      state: State::Visible(*visible),
      effect: None,
    })
  }

  fn handle(state: State, request: Request) -> Result<SingleTransition<State, Work>, Never> {
    let (next_state, effect) = match (state, request) {
      (State::Visible(None), Request::Toggle(_)) => (state, Some(Work::Acquire)),
      (State::Visible(Some(Owner::StandIn)), Request::Toggle(_)) => (state, Some(Work::Launch)),
      (State::Visible(Some(Owner::Resident)), Request::Toggle(None)) => {
        (state, Some(Work::Duplicate))
      }
      (State::Visible(Some(Owner::Resident)), Request::Toggle(Some(Again::Keeps))) => {
        (state, None)
      }
      (State::Visible(Some(Owner::Resident)), Request::Toggle(Some(Again::Closes))) => {
        (State::Visible(None), Some(Work::Dismiss))
      }
      (State::Visible(visible), Request::Started(incoming)) => {
        (State::Drawing { visible, incoming }, None)
      }
      (
        State::Drawing { visible, incoming },
        Request::TimeLeft(Duration::ZERO) | Request::Frame(Err(DrawingError::Timeout)),
      ) => reject(visible, incoming, DrawingError::Timeout)?,
      (State::Drawing { .. }, Request::TimeLeft(remaining)) => {
        (state, Some(Work::Wait(remaining)))
      }
      (State::Drawing { .. }, Request::Frame(Err(DrawingError::Discarded))) => (state, None),
      (State::Drawing { incoming, .. }, Request::Frame(Ok(()))) => {
        (State::Visible(Some(incoming)), Some(Work::Replace))
      }
      (State::Drawing { visible, incoming }, Request::Frame(Err(fault))) => {
        reject(visible, incoming, fault)?
      }
      (State::Visible(_), Request::TimeLeft(_) | Request::Frame(_))
      | (State::Drawing { .. }, Request::Toggle(_) | Request::Started(_)) => (state, None),
    };
    Ok(SingleTransition {
      state: next_state,
      effect,
    })
  }
}

fn reject(
  visible: Option<Owner>,
  incoming: Owner,
  fault: DrawingError,
) -> Result<(State, Option<Work>), Never> {
  let recovery = match incoming {
    Owner::Resident => Recovery::Launch,
    Owner::StandIn => Recovery::Report,
  };
  Ok((State::Visible(visible), Some(Work::Reject(fault, recovery))))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn timeout_preserves_the_previous_panel_and_ignores_late_frames() {
    let visible = State::Visible(Some(Owner::StandIn));
    let Ok(start) = Opening::handle(visible, Request::Started(Owner::Resident));
    let Ok(discard) = Opening::handle(start.state, Request::Frame(Err(DrawingError::Discarded)));
    let Ok(timeout) = Opening::handle(discard.state, Request::TimeLeft(Duration::ZERO));
    assert_eq!(
      timeout.effect,
      Some(Work::Reject(DrawingError::Timeout, Recovery::Launch))
    );
    let Ok(late) = Opening::handle(timeout.state, Request::Frame(Ok(())));
    assert_eq!(late.state, visible);
    assert_eq!(late.effect, None);
  }

  #[test]
  fn toggling_the_same_panel_honors_its_door() {
    for (again, expected) in [(Again::Keeps, None), (Again::Closes, Some(Work::Dismiss))] {
      let Ok(turn) = Opening::handle(
        State::Visible(Some(Owner::Resident)),
        Request::Toggle(Some(again)),
      );
      assert_eq!(turn.effect, expected);
    }
  }
}
