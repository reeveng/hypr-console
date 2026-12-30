//! The remote owner checks the live channel, grant, target and sequence on
//! every delivery. Release retires the operation even during attachment.
//! Losing contact expires the remote lease and releases held keys locally
//! there, without depending on a final message from the controller.

use console_core_computer_concepts::Equality;
use console_core_effect::portable::Effect;
pub use console_core_state_machine::control::{
  Access, Action, Attachment, Control, Destination, Event, Fault, Lease, State, Target,
};
use console_core_state_machine::identity::{Device, Grant, Operation, Session};
use console_core_state_machine::{Never, SingleEffectMachine};
use core::cmp::Ordering;

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Candidate(pub u128);

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Consent {
  pub candidate: Candidate,
  pub confirmation: Grant,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Scope {
  Collection(Grant),
  Work(Grant),
  Desktop(Target, Access),
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Cursor(pub u64);

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct SequenceNumber(pub u64);

pub trait PeerDiscovery {
  fn discover(&mut self, cursor: Cursor) -> Result<Option<(Candidate, Cursor)>, Fault>;
}

pub trait PeerReconnection {
  fn reconnect(&mut self, device: Device) -> Result<Grant, Fault>;
}

pub trait TargetDiscovery {
  fn targets(&mut self, peer: Grant, cursor: Cursor) -> Result<Option<(Target, Cursor)>, Fault>;
}

pub trait PeerRemoval {
  fn forget(&mut self, device: Device) -> Result<(), Fault>;
}

#[must_use = "discover peers without granting access"]
pub fn discover<P: PeerDiscovery>(
  cursor: Cursor,
) -> impl Effect<Option<(Candidate, Cursor)>, Fault, P> {
  move |provider: &mut P| provider.discover(cursor)
}

#[must_use = "authenticate a known device again"]
pub fn reconnect<P: PeerReconnection>(device: Device) -> impl Effect<Grant, Fault, P> {
  move |provider: &mut P| provider.reconnect(device)
}

#[must_use = "enumerate visible sessions and surfaces"]
pub fn targets<P: TargetDiscovery>(
  peer: Grant,
  cursor: Cursor,
) -> impl Effect<Option<(Target, Cursor)>, Fault, P> {
  move |provider: &mut P| provider.targets(peer, cursor)
}

#[must_use = "withdraw the peer's authority"]
pub fn forget<P: PeerRemoval>(device: Device) -> impl Effect<(), Fault, P> {
  move |provider: &mut P| provider.forget(device)
}

pub trait SessionAttachment {
  fn attach(&mut self, request: Attachment) -> Result<Grant, Fault>;

  fn release(&mut self, request: Attachment) -> Result<(), Fault>;

  fn renew(&mut self, lease: Lease) -> Result<(), Fault>;
}

pub trait RemoteViewing {
  type Frame;

  fn frame(&mut self, lease: Lease, after: SequenceNumber) -> Result<Frame<Self::Frame>, Fault>;
}

pub trait RemoteInput {
  type Input;

  fn forward(
    &mut self,
    lease: Lease,
    sequence: SequenceNumber,
    input: Self::Input,
  ) -> Result<(), Fault>;
}

pub trait ResultRouting {
  fn route_result(
    &mut self,
    operation: Operation,
    peer: Grant,
    session: Session,
  ) -> Result<(), Fault>;
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub struct Frame<T> {
  pub lease: Lease,
  pub sequence: SequenceNumber,
  pub contents: T,
}

#[must_use = "apply this attachment or release on its owner"]
pub fn perform<P: SessionAttachment>(action: Action) -> impl Effect<Event, Never, P> {
  move |provider: &mut P| {
    Ok(match action {
      Action::Attach(request) => Event::Attached(request, provider.attach(request)),
      Action::Release(request) => Event::Released(request, provider.release(request)),
    })
  }
}

#[must_use = "run the control transition and its release and attachment effects"]
pub fn transition<P: SessionAttachment>(
  state: State,
  event: Event,
) -> impl Effect<State, Never, P> {
  Control::respond(state, event, 2, perform)
    .result()
    .map(|turn| match turn {
      Ok(done) => done,
      Err(pending) => pending.state,
    })
}

fn active(state: &State) -> Result<Lease, Fault> {
  match state {
    State::Active(lease) => Ok(*lease),
    State::Blocked(_, fault) | State::Refused(fault) => Err(*fault),
    State::Local | State::Attaching(_) | State::Releasing(..) => Err(Fault::Stale),
  }
}

#[must_use = "renew only the live attachment"]
pub fn renew<P: SessionAttachment>(state: &State) -> impl Effect<(), Fault, P> {
  move |provider: &mut P| {
    let lease = active(state)?;
    provider.renew(lease)
  }
}

#[must_use = "read a newer frame from the selected target"]
pub fn frame<P: RemoteViewing>(
  state: &State,
  after: SequenceNumber,
) -> impl Effect<Frame<P::Frame>, Fault, P> {
  move |provider: &mut P| {
    let lease = active(state)?;
    let frame = provider.frame(lease, after)?;

    match (
      Equality::from(frame.lease == lease),
      frame.sequence.0.cmp(&after.0),
    ) {
      (Equality::Equal, Ordering::Greater) => Ok(frame),
      (Equality::Unequal, _) | (_, Ordering::Equal | Ordering::Less) => Err(Fault::Stale),
    }
  }
}

#[must_use = "deliver ordered input to the current interactive target"]
pub fn forward<P: RemoteInput>(
  state: &State,
  sequence: SequenceNumber,
  input: P::Input,
) -> impl Effect<(), Fault, P> {
  move |provider: &mut P| {
    let lease = active(state)?;

    match lease.attachment.access {
      Access::View => Err(Fault::Denied),
      Access::Interactive => provider.forward(lease, sequence, input),
    }
  }
}

#[must_use = "route completed work to the active authorized session"]
pub fn route_result<P: ResultRouting>(
  operation: Operation,
  peer: Grant,
  session: Session,
) -> impl Effect<(), Fault, P> {
  move |provider: &mut P| provider.route_result(operation, peer, session)
}
