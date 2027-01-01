//! A handled request can change the snapshot. Poll until the queue runs dry,
//! save once, then wait. Reading the state preserves the pending save decision.
//! Ownership of both the request and its reply passes to one worker action.

use super::{Arrivals, Envelope, Read, ReplyTo};
use console_core_state_machine::{
  EffectDependencies, MultiEffectMachine, Never, Service, SingleEffectMachine, SingleTransition,
};
use std::sync::mpsc::TryRecvError;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Phase {
  #[default]
  Polling,
  Waiting,
  Closed,
}

pub(super) enum Action<M: MultiEffectMachine> {
  Handle(M::Request, ReplyTo<M::Effect>),
  Project(Read<M::State>),
  Idle,
  Save,
  Close(Option<Envelope<M>>),
}

impl<M: MultiEffectMachine> EffectDependencies for Action<M> {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Idle => &[],
      Self::Handle(..) | Self::Project(_) => &[Service::Channels],
      Self::Save => &[Service::FileSystem],
      Self::Close(_) => &[Service::Channels, Service::FileSystem],
    })
  }
}

type Turn<M> = SingleTransition<Phase, Action<M>>;

#[doc = "Owner = The actor worker owns the receiver and the one envelope taken from it."]
#[doc = "Lifetime = 1 worker until scope end, terminal failure or sender disconnection"]
#[doc = "Cost = 1 envelope or one save per turn, with no queue beyond the supplied channel"]
#[doc = "Failure = A terminal decision ends the worker without publishing effects or saving invalid state."]
#[doc = "Recovery = A handler defect can reinitialize within budget. Only a validated restart resumes polling."]
#[doc = "Late events = Closed never dispatches more work. The driver drops rejected envelopes to release their replies."]
#[doc = "Authorize Initialize by actor boot -> none"]
#[doc = "Authorize Ok by mailbox receiver -> Handle, Project, Close"]
#[doc = "Authorize Err by mailbox receiver -> Idle, Save, Close"]
impl<M: MultiEffectMachine> SingleEffectMachine for Arrivals<M> {
  type Input = ();
  type State = Phase;
  type Request = Result<Envelope<M>, TryRecvError>;
  type Effect = Action<M>;

  fn initialize((): &(), previous: Option<Phase>) -> Result<Turn<M>, Never> {
    Ok(Turn {
      state: match previous {
        Some(saved) => saved,
        None => Phase::Polling,
      },
      effect: None,
    })
  }

  fn handle(phase: Phase, arrival: Self::Request) -> Result<Turn<M>, Never> {
    let (state, effect) = match (phase, arrival) {
      (Phase::Closed, Ok(Envelope::End) | Err(TryRecvError::Disconnected)) => (phase, None),
      (Phase::Closed, Ok(envelope)) => (Phase::Closed, Some(Action::Close(Some(envelope)))),
      (Phase::Polling | Phase::Waiting | Phase::Closed, Err(TryRecvError::Empty)) => {
        return phase.empty();
      }
      (Phase::Polling | Phase::Waiting, Err(TryRecvError::Disconnected)) => {
        (Phase::Closed, Some(Action::Close(None)))
      }
      (Phase::Polling | Phase::Waiting, Ok(envelope)) => return phase.dispatch(envelope),
    };

    Ok(Turn { state, effect })
  }
}

impl Phase {
  fn empty<M: MultiEffectMachine>(self) -> Result<Turn<M>, Never> {
    let (state, effect) = match self {
      Self::Polling => (Self::Waiting, Some(Action::Save)),
      Self::Waiting => (Self::Waiting, Some(Action::Idle)),
      Self::Closed => (Self::Closed, None),
    };
    Ok(Turn { state, effect })
  }

  fn dispatch<M: MultiEffectMachine>(self, envelope: Envelope<M>) -> Result<Turn<M>, Never> {
    let (state, action) = match envelope {
      Envelope::Send(request, reply) => (Self::Polling, Action::Handle(request, reply)),
      Envelope::Read(read) => (self, Action::Project(read)),
      Envelope::End => (Self::Closed, Action::Close(None)),
    };
    Ok(Turn {
      state,
      effect: Some(action),
    })
  }
}
