//! One storage channel serves one document. Only a fresh request can trigger
//! review. Each authorization is for one exact packet on that channel and
//! can be consumed only after the service has received it.
//!
//! Only the trusted supervisor installs an approval, never a syscall.

mod reads;
pub mod transport;
pub use reads::ReadQueue;

use super::{Call, Effect, Event, Packet, Slot, State, system_call::OPEN_DOCUMENT};
use console_core_never::Never;
use console_core_state_machine::{SingleEffectMachine, SingleTransition, single_flight};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Access {
  Read,
  Write,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Admission {
  Allowed,
  Denied,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Submission {
  Invalid,
  Message,
  Document(Request),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Binding {
  #[doc = "One process and its current client endpoint. Replacement requires"]
  #[doc = "a fresh endpoint. Neither value comes from the submitted packet."]
  Client {
    process: console_kernel::handles::ProcessId,
    channel: console_kernel::handles::HandleValue,
  },
  #[doc = "A supervisor-local queue with no user endpoint."]
  Local(u64),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Request {
  binding: Binding,
  packet: Packet,
  pub access: Access,
}

pub fn storage_request(
  binding: Binding,
  state: State,
  packet: Packet,
) -> Result<Submission, Never> {
  let Ok(next) = Call::handle(state, Event::Submit(packet));

  Ok(match next.effect {
    Some(Effect::Reserved) => {
      let Ok(submission) = classify(binding, packet);
      submission
    }
    None | Some(Effect::Claimed(_) | Effect::Received | Effect::Refunded { .. }) => {
      Submission::Invalid
    }
  })
}

fn classify(binding: Binding, packet: Packet) -> Result<Submission, Never> {
  let access = match (packet.operation, packet.value) {
    (None, OPEN_DOCUMENT) => Access::Read,
    (None, _) => return Ok(Submission::Message),
    (Some(_), _) => Access::Write,
  };
  Ok(Submission::Document(Request {
    binding,
    packet,
    access,
  }))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
  binding: Binding,
  approval: single_flight::State<Request>,
}

#[derive(Debug, Eq, PartialEq)]
pub struct Denied;

impl Window {
  pub const fn new(binding: Binding) -> Result<Self, Never> {
    Ok(Self {
      binding,
      approval: single_flight::State::Idle,
    })
  }

  pub fn approve(&mut self, request: Request) -> Result<(), Denied> {
    let Ok(expected) = classify(self.binding, request.packet);
    (expected == Submission::Document(request))
      .then_some(())
      .ok_or(Denied)?;
    let Ok(admitted) = self.approval.admit(request);
    admitted.map(|_| ()).ok_or(Denied)
  }

  pub fn clear(&mut self) -> Result<(), Never> {
    self.approval = single_flight::State::Idle;
    Ok(())
  }

  #[doc = "Withdraw only the matching queued approval. A late withdrawal must leave a replacement intact."]
  pub fn revoke(&mut self, slot: Slot) -> Result<(), Denied> {
    let packet = queued(slot)?;
    let Ok(submission) = classify(self.binding, packet);

    match submission {
      Submission::Document(request) => self.consume(request),
      Submission::Invalid | Submission::Message => Err(Denied),
    }
  }

  pub fn claim(&mut self, slot: Slot, access: Access) -> Result<(), Denied> {
    let packet = match slot {
      Slot::Received(packet) => packet,
      Slot::Free | Slot::Queued(_) | Slot::Ready(_) => return Err(Denied),
    };
    self.consume(Request {
      binding: self.binding,
      packet,
      access,
    })
  }

  fn consume(&mut self, request: Request) -> Result<(), Denied> {
    let Ok(completed) = self.approval.complete(request);
    completed.map(|_matched| ()).ok_or(Denied)
  }
}

fn queued(slot: Slot) -> Result<Packet, Denied> {
  match slot {
    Slot::Queued(packet) => Ok(packet),
    Slot::Free | Slot::Received(_) | Slot::Ready(_) => Err(Denied),
  }
}

#[doc = "The trusted supervisor can approve only the packet it reviewed."]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dispatch {
  Plain(Packet),
  Approved(Request),
}

impl Dispatch {
  pub fn packet(self) -> Result<Packet, Never> {
    Ok(match self {
      Self::Plain(packet) => packet,
      Self::Approved(request) => request.packet,
    })
  }
}

#[doc = "A capability pair owns its call and its one-use permission together."]
#[doc = "Only the call records whether the packet is queued, received or settled."]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Channel {
  call: State,
  window: Window,
}

impl Channel {
  pub const fn new(binding: Binding) -> Result<Self, Never> {
    let Ok(window) = Window::new(binding);
    Ok(Self {
      call: State::EMPTY,
      window,
    })
  }

  pub fn authorize_client(
    &self,
    caller: console_kernel::handles::ProcessId,
  ) -> Result<(), Denied> {
    match self.window.binding {
      Binding::Client { process, .. } => (process == caller).then_some(()).ok_or(Denied),
      Binding::Local(_) => Err(Denied),
    }
  }

  pub fn slot(&self) -> Result<Slot, Never> {
    self.call.slot()
  }

  pub fn reserved(&self) -> Result<u8, Never> {
    self.call.reserved()
  }

  pub fn review(&self, packet: Packet) -> Result<Submission, Never> {
    storage_request(self.window.binding, self.call, packet)
  }

  #[doc = "Commit the proposed state only after the transport accepts the packet."]
  pub fn submit(self, dispatch: Dispatch) -> Result<SingleTransition<Self, Effect>, Never> {
    let Ok(packet) = dispatch.packet();
    let Ok(mut next) = Self::handle(self, Event::Submit(packet));

    match (dispatch, next.effect) {
      (Dispatch::Approved(request), Some(Effect::Reserved)) => {
        match next.state.window.approve(request) {
          Ok(()) => {}
          Err(Denied) => {
            return Ok(SingleTransition {
              state: self,
              effect: None,
            });
          }
        }
      }
      _ => {}
    }

    Ok(next)
  }

  pub fn claim(&mut self, access: Access) -> Result<(), Denied> {
    let Ok(slot) = self.call.slot();
    self.window.claim(slot, access)
  }

  pub fn revoke(&mut self, packet: Packet) -> Result<(), Denied> {
    let Ok(slot) = self.call.slot();
    (slot == Slot::Queued(packet)).then_some(()).ok_or(Denied)?;
    self.window.revoke(slot)
  }
}

#[doc = "Owner = one capability pair owns the packet, approval and credit"]
#[doc = "Lifetime = 1 synchronous transition per event, the supervisor must signal peer exit"]
#[doc = "Cost = 1 outstanding packet and its credit"]
#[doc = "Failure = the caller discards the proposal when delivery fails"]
#[doc = "Recovery = settle a pending packet on server exit and retain retired identifiers"]
#[doc = "Late events = ignore consumed receipts and requests for retired identifiers"]
#[doc = "Authorize Initialize by supervisor -> Refunded"]
#[doc = "Authorize Submit by client endpoint -> Reserved"]
#[doc = "Authorize Receive by server endpoint -> Received"]
#[doc = "Authorize Reply by receiving server -> Refunded"]
#[doc = "Authorize Cancel by requesting client -> Refunded"]
#[doc = "Authorize ServerExit by supervisor -> Refunded"]
#[doc = "Authorize ClientExit by supervisor -> Refunded"]
#[doc = "Authorize Take by requesting client -> Claimed"]
impl SingleEffectMachine for Channel {
  type Input = Binding;
  type State = Self;
  type Request = Event;
  type Effect = Effect;

  fn initialize(
    binding: &Binding,
    previous: Option<Self>,
  ) -> Result<SingleTransition<Self, Effect>, Never> {
    match previous {
      Some(saved) => Self::handle(saved, Event::ServerExit),
      None => {
        let Ok(state) = Self::new(*binding);
        Ok(SingleTransition {
          state,
          effect: None,
        })
      }
    }
  }

  fn handle(mut state: Self, event: Event) -> Result<SingleTransition<Self, Effect>, Never> {
    let Ok(next) = Call::handle(state.call, event);
    state.call = next.state;

    match next.effect {
      Some(Effect::Refunded { .. }) => {
        let Ok(()) = state.window.clear();
      }
      None | Some(Effect::Reserved | Effect::Received | Effect::Claimed(_)) => {}
    }

    Ok(SingleTransition {
      state,
      effect: next.effect,
    })
  }
}
