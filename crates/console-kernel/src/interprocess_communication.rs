//! One reserved request per capability pair. A request keeps its credit until
//! one terminal event wins. Taking the result consumes only the result.

#![forbid(unsafe_code)]

pub mod supervised;

use console_core_computer_concepts::Equality;
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

#[doc = "An opaque, nonzero operation tag carried across retries."]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct OperationIdentifier(u64);

impl OperationIdentifier {
  pub fn from_wire(value: u64) -> Result<Option<Self>, Never> {
    Ok(match value {
      0 => None,
      1.. => Some(Self(value)),
    })
  }

  pub fn wire_number(self) -> Result<u64, Never> {
    Ok(self.0)
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct RequestIdentifier(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Packet {
  pub identifier: RequestIdentifier,
  pub operation: Option<OperationIdentifier>,
  pub value: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Outcome {
  Reply(u64),
  Cancelled,
  PeerExited,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Receipt {
  pub packet: Packet,
  pub outcome: Outcome,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Slot {
  Free,
  Queued(Packet),
  Received(Packet),
  Ready(Receipt),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct State {
  last: RequestIdentifier,
  slot: Slot,
}

impl State {
  pub const EMPTY: Self = Self {
    last: RequestIdentifier(0),
    slot: Slot::Free,
  };

  pub fn slot(self) -> Result<Slot, Never> {
    Ok(self.slot)
  }

  pub fn reserved(self) -> Result<u8, Never> {
    Ok(match self.slot {
      Slot::Queued(_) | Slot::Received(_) => 1,
      Slot::Free | Slot::Ready(_) => 0,
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
  Submit(Packet),
  Receive(Packet),
  Reply {
    identifier: RequestIdentifier,
    value: u64,
  },
  Cancel(RequestIdentifier),
  ServerExit,
  ClientExit,
  Take(RequestIdentifier),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueueCleanup {
  None,
  DiscardRequest,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
  Reserved,
  Received,
  Refunded {
    receipt: Receipt,
    cleanup: QueueCleanup,
  },
  Claimed(Receipt),
}

impl EffectDependencies for Effect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Process])
  }
}

pub struct Call;

#[doc = "Owner = One channel reserves one client credit for a queued or received packet."]
#[doc = "Lifetime = 1 call through reply, cancellation or peer exit"]
#[doc = "Cost = 1 fixed packet or receipt per slot and at most one effect per turn"]
#[doc = "Failure = Mismatched packets leave state and credit unchanged."]
#[doc = "Recovery = Cancellation or exit refunds once. Discard queued work when the client abandons it."]
#[doc = "Late events = Require fresh submission identifiers and match the packet, reply and receipt before use."]
#[doc = "Authorize Initialize by channel supervisor -> none"]
#[doc = "Authorize Submit by authenticated client -> Reserved"]
#[doc = "Authorize Receive by bound server -> Received"]
#[doc = "Authorize Reply by bound server with the live request identifier -> Refunded"]
#[doc = "Authorize Cancel by submitting client -> Refunded"]
#[doc = "Authorize ServerExit by server supervisor -> Refunded"]
#[doc = "Authorize ClientExit by client supervisor -> Refunded"]
#[doc = "Authorize Take by submitting client -> Claimed"]
impl SingleEffectMachine for Call {
  type Input = ();
  type State = State;
  type Request = Event;
  type Effect = Effect;

  fn initialize(
    _: &(),
    previous: Option<State>,
  ) -> Result<SingleTransition<State, Effect>, Never> {
    Ok(SingleTransition {
      state: match previous {
        Some(saved) => saved,
        None => State::EMPTY,
      },
      effect: None,
    })
  }

  fn handle(mut state: State, event: Event) -> Result<SingleTransition<State, Effect>, Never> {
    let Ok(effect) = state.apply(event);

    Ok(SingleTransition { state, effect })
  }
}

impl State {
  fn submit(&mut self, packet: Packet) -> Result<Option<Effect>, Never> {
    Ok(
      match ::core::cmp::PartialOrd::partial_cmp(&(packet.identifier.0), &(self.last.0)) {
        Some(::core::cmp::Ordering::Greater) => {
          self.last = packet.identifier;
          self.slot = Slot::Queued(packet);
          Some(Effect::Reserved)
        }
        Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) | None => None,
      },
    )
  }

  fn receive(&mut self, wire: Packet, queued: Packet) -> Result<Option<Effect>, Never> {
    Ok(match Equality::from(wire == queued) {
      Equality::Equal => {
        self.slot = Slot::Received(queued);
        Some(Effect::Received)
      }
      Equality::Unequal => None,
    })
  }

  fn settle(
    &mut self,
    candidate: Option<Receipt>,
    cleanup: QueueCleanup,
  ) -> Result<Option<Effect>, Never> {
    Ok(match candidate {
      Some(receipt) => {
        self.slot = Slot::Ready(receipt);
        Some(Effect::Refunded { receipt, cleanup })
      }
      None => None,
    })
  }

  fn abandon(&mut self, packet: Packet, cleanup: QueueCleanup) -> Result<Option<Effect>, Never> {
    self.slot = Slot::Free;
    let receipt = Receipt {
      packet,
      outcome: Outcome::PeerExited,
    };
    Ok(Some(Effect::Refunded { receipt, cleanup }))
  }

  fn take(
    &mut self,
    identifier: RequestIdentifier,
    receipt: Receipt,
  ) -> Result<Option<Effect>, Never> {
    Ok(
      match Equality::from(identifier == receipt.packet.identifier) {
        Equality::Equal => {
          self.slot = Slot::Free;
          Some(Effect::Claimed(receipt))
        }
        Equality::Unequal => None,
      },
    )
  }
}

#[cfg(kani)]
#[path = "../proofs/interprocess_communication.rs"]
mod proofs;

impl State {
  fn apply(&mut self, event: Event) -> Result<Option<Effect>, Never> {
    match (event, self.slot) {
      (Event::Submit(packet), Slot::Free) => self.submit(packet),
      (Event::Receive(wire), Slot::Queued(packet)) => self.receive(wire, packet),
      (Event::Reply { identifier, value }, Slot::Received(packet)) => {
        let receipt = (identifier == packet.identifier).then_some(Receipt {
          packet,
          outcome: Outcome::Reply(value),
        });
        self.settle(receipt, QueueCleanup::None)
      }
      (Event::Take(identifier), Slot::Ready(receipt)) => self.take(identifier, receipt),
      (
        Event::Submit(_)
        | Event::Receive(_)
        | Event::Reply { .. }
        | Event::Cancel(_)
        | Event::ServerExit
        | Event::ClientExit
        | Event::Take(_),
        Slot::Free | Slot::Queued(_) | Slot::Received(_) | Slot::Ready(_),
      ) => self.cancel_or_exit(event),
    }
  }

  fn cancel_or_exit(&mut self, event: Event) -> Result<Option<Effect>, Never> {
    match (event, self.slot) {
      (Event::Cancel(identifier), Slot::Queued(packet)) => {
        let receipt = (identifier == packet.identifier).then_some(Receipt {
          packet,
          outcome: Outcome::Cancelled,
        });
        self.settle(receipt, QueueCleanup::DiscardRequest)
      }
      (Event::Cancel(identifier), Slot::Received(packet)) => {
        let receipt = (identifier == packet.identifier).then_some(Receipt {
          packet,
          outcome: Outcome::Cancelled,
        });
        self.settle(receipt, QueueCleanup::None)
      }
      (
        Event::Submit(_)
        | Event::Receive(_)
        | Event::Reply { .. }
        | Event::Cancel(_)
        | Event::ServerExit
        | Event::ClientExit
        | Event::Take(_),
        Slot::Free | Slot::Queued(_) | Slot::Received(_) | Slot::Ready(_),
      ) => self.exit_effect(event),
    }
  }

  fn exit_effect(&mut self, event: Event) -> Result<Option<Effect>, Never> {
    match (event, self.slot) {
      (Event::ServerExit, Slot::Queued(packet) | Slot::Received(packet)) => self.settle(
        Some(Receipt {
          packet,
          outcome: Outcome::PeerExited,
        }),
        QueueCleanup::None,
      ),
      (Event::ClientExit, Slot::Queued(packet)) => {
        self.abandon(packet, QueueCleanup::DiscardRequest)
      }
      (Event::ClientExit, Slot::Received(packet)) => self.abandon(packet, QueueCleanup::None),
      (Event::ClientExit, Slot::Ready(_)) => {
        self.slot = Slot::Free;
        Ok(None)
      }
      (
        Event::Submit(_)
        | Event::Receive(_)
        | Event::Reply { .. }
        | Event::Cancel(_)
        | Event::ServerExit
        | Event::ClientExit
        | Event::Take(_),
        Slot::Free | Slot::Queued(_) | Slot::Received(_) | Slot::Ready(_),
      ) => Ok(None),
    }
  }
}
