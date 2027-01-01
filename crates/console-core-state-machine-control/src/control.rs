//! One controller has at most one input destination. Switching, disconnecting
//! and revocation release held inputs before another destination can own them.
//! Each attachment uses a fresh operation, even when returning to a device.

use console_core_state_machine_contract::Fit;
use console_core_state_machine_contract::identity::{Device, Grant, Operation, Session, Surface};
use console_core_state_machine_contract::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Access {
  View,
  Interactive,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Target {
  pub device: Device,
  pub session: Session,
  pub surface: Surface,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Attachment {
  pub operation: Operation,
  pub controller: Session,
  pub target: Target,
  pub access: Access,
  pub grant: Grant,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Lease {
  pub attachment: Attachment,
  pub channel: Grant,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Fault {
  Denied,
  Stale,
  Offline,
  Busy,
  Unsupported,
  Lost,
  Revoked,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Destination {
  Local,
  Remote(Attachment),
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum State {
  Local,
  Attaching(Attachment),
  Active(Lease),
  Releasing(Attachment, Destination),
  Blocked(Attachment, Fault),
  Refused(Fault),
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Event {
  Select(Destination),
  Attached(Attachment, Result<Grant, Fault>),
  Released(Attachment, Result<(), Fault>),
  Disconnected(Operation),
  Revoked(Grant),
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Action {
  Attach(Attachment),
  Release(Attachment),
}

impl EffectDependencies for Action {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::RemoteDesktop])
  }
}

pub struct Control;

type Turn = SingleTransition<State, Action>;

#[doc = "Owner = The input router owns one attachment and its pending destination."]
#[doc = "Lifetime = 1 lease through release acknowledgement or blocked cleanup"]
#[doc = "Cost = 1 attach or release request per transition"]
#[doc = "Failure = A refused attachment owns no channel and failed release blocks reuse."]
#[doc = "Recovery = Restart by releasing the previous attachment before returning to local input."]
#[doc = "Late events = Match attachment operations and grants before accepting replies or revocation."]
#[doc = "Authorize Initialize by input router -> Release"]
#[doc = "Authorize Select by controller owner -> Attach, Release"]
#[doc = "Authorize Attached by attachment provider -> none"]
#[doc = "Authorize Released by attachment provider -> Attach"]
#[doc = "Authorize Disconnected by device monitor -> Release"]
#[doc = "Authorize Revoked by grant owner -> Release"]
impl SingleEffectMachine for Control {
  type Input = ();
  type State = State;
  type Request = Event;
  type Effect = Action;

  fn initialize((): &(), previous: Option<State>) -> Result<Turn, Never> {
    match previous {
      Some(State::Releasing(current, _)) => release(current, Destination::Local),
      Some(state) => select(state, Destination::Local),
      None => stay(State::Local),
    }
  }

  fn handle(state: State, event: Event) -> Result<Turn, Never> {
    match event {
      Event::Select(destination) => select(state, destination),
      Event::Attached(request, result) => attached(state, request, result),
      Event::Released(request, result) => released(state, request, result),
      Event::Disconnected(_) | Event::Revoked(_) => invalidate(state, event),
    }
  }
}

fn stay(state: State) -> Result<Turn, Never> {
  Ok(Turn {
    state,
    effect: None,
  })
}

fn begin(destination: Destination) -> Result<Turn, Never> {
  match destination {
    Destination::Local => stay(State::Local),
    Destination::Remote(request) => Ok(Turn {
      state: State::Attaching(request),
      effect: Some(Action::Attach(request)),
    }),
  }
}

fn select(state: State, destination: Destination) -> Result<Turn, Never> {
  let current = match state {
    State::Local | State::Refused(_) => return begin(destination),
    State::Releasing(current, _) => return stay(State::Releasing(current, destination)),
    State::Attaching(request) | State::Blocked(request, _) => request,
    State::Active(lease) => lease.attachment,
  };

  release(current, destination)
}

fn release(current: Attachment, destination: Destination) -> Result<Turn, Never> {
  Ok(Turn {
    state: State::Releasing(current, destination),
    effect: Some(Action::Release(current)),
  })
}

fn attached(
  state: State,
  request: Attachment,
  result: Result<Grant, Fault>,
) -> Result<Turn, Never> {
  let Ok(fit) = Fit::between(&state, &State::Attaching(request));

  match (fit, result) {
    (Fit::Different, Ok(_)) => stay(state),
    (Fit::Different, Err(_stale)) => stay(state),
    (Fit::Same, Ok(channel)) => stay(State::Active(Lease {
      attachment: request,
      channel,
    })),
    (Fit::Same, Err(fault)) => stay(State::Refused(fault)),
  }
}

fn released(state: State, request: Attachment, result: Result<(), Fault>) -> Result<Turn, Never> {
  let (current, destination) = match state {
    State::Releasing(current, destination) => (current, destination),
    State::Local
    | State::Attaching(_)
    | State::Active(_)
    | State::Blocked(..)
    | State::Refused(_) => {
      return stay(state);
    }
  };

  let Ok(fit) = Fit::between(&current, &request);

  match (fit, result) {
    (Fit::Different, Ok(_)) => stay(state),
    (Fit::Different, Err(_stale)) => stay(state),
    (Fit::Same, Err(fault)) => stay(State::Blocked(current, fault)),
    (Fit::Same, Ok(())) => begin(destination),
  }
}

fn invalidate(state: State, event: Event) -> Result<Turn, Never> {
  match state {
    State::Attaching(request) => invalidate_target(state, request, None, event),
    State::Active(lease) => {
      invalidate_target(state, lease.attachment, Some(lease.channel), event)
    }
    State::Releasing(_, Destination::Remote(next)) => invalidate_target(state, next, None, event),
    State::Releasing(_, Destination::Local)
    | State::Blocked(..)
    | State::Local
    | State::Refused(_) => stay(state),
  }
}

fn invalidate_target(
  state: State,
  request: Attachment,
  channel: Option<Grant>,
  event: Event,
) -> Result<Turn, Never> {
  let Ok(fit) = match event {
    Event::Disconnected(operation) => Fit::between(&request.operation, &operation),
    Event::Revoked(grant) => {
      let Ok(fit) = Fit::between(&request.grant, &grant);

      match fit {
        Fit::Same => Ok(Fit::Same),
        Fit::Different => Fit::between(&channel, &Some(grant)),
      }
    }
    Event::Select(_) | Event::Attached(..) | Event::Released(..) => return stay(state),
  };

  match fit {
    Fit::Same => select(state, Destination::Local),
    Fit::Different => stay(state),
  }
}
