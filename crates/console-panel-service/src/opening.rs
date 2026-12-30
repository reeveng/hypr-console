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
#[doc = "Owner = Panel service"]
#[doc = "Lifetime = 1 attempt to display a panel"]
#[doc = "Cost = 1 candidate surface alongside the current panel"]
#[doc = "Failure = A rejected frame or timeout leaves the visible panel in place."]
#[doc = "Recovery = Report failure to a stand-in or launch a resident request separately."]
#[doc = "Late events = Each opening has a private receiver. Visible panels ignore frame replies."]
#[doc = "Authorize Initialize by panel service -> none"]
#[doc = "Authorize Toggle by panel requester -> Acquire, Duplicate, Dismiss, Launch"]
#[doc = "Authorize Started by drawing worker owner -> none"]
#[doc = "Authorize TimeLeft by monotonic clock -> Wait, Reject"]
#[doc = "Authorize Frame by drawing receiver -> Replace, Reject"]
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
    let Ok((next_state, effect)) = match state {
      State::Visible(visible) => when_visible(visible, request),
      State::Drawing { visible, incoming } => when_drawing(visible, incoming, request),
    };

    Ok(SingleTransition {
      state: next_state,
      effect,
    })
  }
}

type Decision = Result<(State, Option<Work>), Never>;

fn when_visible(visible: Option<Owner>, request: Request) -> Decision {
  let state = State::Visible(visible);

  match request {
    Request::Toggle(again) => toggle(visible, again),
    Request::Started(incoming) => Ok((State::Drawing { visible, incoming }, None)),
    Request::TimeLeft(_) | Request::Frame(_) => Ok((state, None)),
  }
}

fn toggle(visible: Option<Owner>, again: Option<Again>) -> Decision {
  let state = State::Visible(visible);

  Ok(match (visible, again) {
    (None, _) => (state, Some(Work::Acquire)),
    (Some(Owner::StandIn), _) => (state, Some(Work::Launch)),
    (Some(Owner::Resident), None) => (state, Some(Work::Duplicate)),
    (Some(Owner::Resident), Some(Again::Keeps)) => (state, None),
    (Some(Owner::Resident), Some(Again::Closes)) => (State::Visible(None), Some(Work::Dismiss)),
  })
}

fn when_drawing(visible: Option<Owner>, incoming: Owner, request: Request) -> Decision {
  let state = State::Drawing { visible, incoming };

  match request {
    Request::TimeLeft(Duration::ZERO) => reject(visible, incoming, DrawingError::Timeout),
    Request::TimeLeft(remaining) => Ok((state, Some(Work::Wait(remaining)))),
    Request::Frame(frame) => after_frame(visible, incoming, frame),
    Request::Toggle(_) | Request::Started(_) => Ok((state, None)),
  }
}

fn after_frame(
  visible: Option<Owner>,
  incoming: Owner,
  frame: Result<(), DrawingError>,
) -> Decision {
  match frame {
    Err(DrawingError::Discarded) => Ok((State::Drawing { visible, incoming }, None)),
    Ok(()) => Ok((State::Visible(Some(incoming)), Some(Work::Replace))),
    Err(fault) => reject(visible, incoming, fault),
  }
}

fn reject(visible: Option<Owner>, incoming: Owner, fault: DrawingError) -> Decision {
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
