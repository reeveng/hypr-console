//! Check the production mechanisms on every report run. A failed contract
//! stops publication. Only a closed search can establish a finite proof.

use super::Never;
use console_core_iteration::reject::*;
use console_core_state_machine::exploration::{self, Limits, Model, Verdict};
use console_core_state_machine::{SingleEffectMachine, SingleTransition};
use console_kernel::handles::{Boot, ByteCount, HandleError, Kernel, Right, Rights, Share};
use console_kernel::interprocess_communication::{
  Call, Effect, Event, OperationIdentifier, Outcome, Packet, QueueCleanup, Receipt,
  RequestIdentifier, Slot, State,
};

#[derive(Debug)]
pub(crate) enum Law {
  Rights,
  SharedByte,
  UnrelatedReader,
  WriteDenied,
  Revoked,
  OwnerByte,
  Initialize,
  Rejected,
  Delivery,
  Credit,
}

#[derive(Debug)]
pub(crate) enum Failure {
  Handles(HandleError),
  Grant(Law),
  Message(Vec<Event>, Law),
}

impl From<HandleError> for Failure {
  fn from(error: HandleError) -> Self {
    Self::Handles(error)
  }
}

impl std::fmt::Display for Failure {
  fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Self::Handles(error) => write!(out, "kernel grant setup or access failed with {error:?}"),
      Self::Grant(reason) => write!(out, "kernel grant contract failed at {reason:?}"),
      Self::Message(events, reason) => {
        write!(out, "IPC contract failed at {reason:?} after {events:?}")
      }
    }
  }
}

fn check_grant(marker: u8) -> Result<(), Failure> {
  let Boot {
    mut kernel,
    root,
    root_job,
    ..
  } = Kernel::boot(ByteCount(65_536))?;
  let reader = kernel.create_process(root, root_job)?;
  let observer = kernel.create_process(root, root_job)?;
  let source = kernel.create_memory(root, ByteCount(1))?;
  let bytes = kernel.write_memory(root, source)?;
  bytes.fill(marker);
  let Ok(rights) = Rights::from_rights(&[Right::Read]);
  let handle = kernel.share(
    root,
    Share {
      source,
      target: reader.process,
      rights,
    },
  )?;

  let assigned = kernel.handle_rights(reader.id, handle)?;
  (assigned == rights)
    .then_some(())
    .ok_or(Failure::Grant(Law::Rights))?;
  let shared = kernel.read_memory(reader.id, handle)?;
  (shared == [marker])
    .then_some(())
    .ok_or(Failure::Grant(Law::SharedByte))?;
  (kernel.read_memory(observer.id, handle) == Err(HandleError::BadHandle))
    .then_some(())
    .ok_or(Failure::Grant(Law::UnrelatedReader))?;
  (kernel.write_memory(reader.id, handle) == Err(HandleError::AccessDenied(Right::Write)))
    .then_some(())
    .ok_or(Failure::Grant(Law::WriteDenied))?;

  kernel.revoke(root, source)?;
  (kernel.read_memory(reader.id, handle) == Err(HandleError::BadHandle))
    .then_some(())
    .ok_or(Failure::Grant(Law::Revoked))?;
  let retained = kernel.read_memory(root, source)?;
  (retained == [marker])
    .then_some(())
    .ok_or(Failure::Grant(Law::OwnerByte))
}

const LIMITS: Limits = Limits {
  states: 1024,
  transitions: 65_536,
};

fn alphabet() -> Result<Vec<Event>, Never> {
  let mut actions = vec![Event::ServerExit, Event::ClientExit];
  let Ok(tag) = OperationIdentifier::from_wire(1);

  for identifier in [
    RequestIdentifier(0),
    RequestIdentifier(1),
    RequestIdentifier(2),
  ] {
    actions.extend([Event::Cancel(identifier), Event::Take(identifier)]);

    for value in [0, 1] {
      actions.push(Event::Reply { identifier, value });

      for operation in [None, tag] {
        let packet = Packet {
          identifier,
          operation,
          value,
        };
        actions.extend([Event::Submit(packet), Event::Receive(packet)]);
      }
    }
  }

  Ok(actions)
}

#[doc = "Track the high-water mark independently while retaining every field of the real state."]
struct Messages;

impl Model for Messages {
  type State = (State, u64);
  type Action = Event;
  type Fault = Law;

  fn initial(&self) -> Result<Self::State, Self::Fault> {
    let Ok(turn) = Call::initialize(&(), None);
    let Ok(slot) = turn.state.slot();
    ((slot, turn.effect) == (Slot::Free, None))
      .then_some((turn.state, 0))
      .ok_or(Law::Initialize)
  }

  fn step(
    &self,
    &(state, last): &Self::State,
    &event: &Event,
  ) -> Result<Self::State, Self::Fault> {
    let Ok(turn) = Call::handle(state, event);
    let next = check_message(state, last, event, &turn)?;
    Ok((turn.state, next))
  }
}

type Expected = (Slot, Option<Effect>);

fn settlement(
  packet: Packet,
  outcome: Outcome,
  cleanup: QueueCleanup,
) -> Result<Expected, Never> {
  let receipt = Receipt { packet, outcome };
  Ok((
    Slot::Ready(receipt),
    Some(Effect::Refunded { receipt, cleanup }),
  ))
}

fn pending(slot: Slot) -> Result<Option<(Packet, QueueCleanup)>, Never> {
  Ok(match slot {
    Slot::Queued(packet) => Some((packet, QueueCleanup::DiscardRequest)),
    Slot::Received(packet) => Some((packet, QueueCleanup::None)),
    Slot::Ready(_) | Slot::Free => None,
  })
}

fn exit(slot: Slot, event: Event) -> Result<Option<Expected>, Never> {
  let Ok(active) = pending(slot);

  Ok(match (event, active) {
    (Event::ServerExit, Some((packet, _))) => {
      let Ok(pair) = settlement(packet, Outcome::PeerExited, QueueCleanup::None);
      Some(pair)
    }
    (Event::ClientExit, Some((packet, cleanup))) => {
      let Ok((_, refund)) = settlement(packet, Outcome::PeerExited, cleanup);
      Some((Slot::Free, refund))
    }
    (Event::ClientExit, None) => Some((Slot::Free, None)),
    (Event::ServerExit, None) => None,
    (
      Event::Submit(_)
      | Event::Receive(_)
      | Event::Cancel(_)
      | Event::Reply { .. }
      | Event::Take(_),
      _,
    ) => None,
  })
}

fn expected(slot: Slot, last: u64, event: Event) -> Result<Option<Expected>, Never> {
  Ok(match event {
    Event::Submit(packet) => (slot == Slot::Free)
      .then_some(packet)
      .reject(|candidate| candidate.identifier.0 <= last)
      .map(|fresh| (Slot::Queued(fresh), Some(Effect::Reserved))),
    Event::Receive(wire) => {
      (slot == Slot::Queued(wire)).then_some((Slot::Received(wire), Some(Effect::Received)))
    }
    Event::Reply { identifier, value } => {
      let Ok(active) = pending(slot);
      active
        .reject(|(packet, _)| slot != Slot::Received(*packet))
        .reject(|(packet, _)| packet.identifier != identifier)
        .map(|(packet, cleanup)| {
          let Ok(pair) = settlement(packet, Outcome::Reply(value), cleanup);
          pair
        })
    }
    Event::Cancel(id) => {
      let Ok(active) = pending(slot);
      active
        .reject(|(packet, _)| packet.identifier != id)
        .map(|(packet, cleanup)| {
          let Ok(pair) = settlement(packet, Outcome::Cancelled, cleanup);
          pair
        })
    }
    Event::Take(id) => match slot {
      Slot::Ready(receipt) => {
        (receipt.packet.identifier == id).then_some((Slot::Free, Some(Effect::Claimed(receipt))))
      }
      Slot::Queued(_) | Slot::Received(_) | Slot::Free => None,
    },
    Event::ClientExit | Event::ServerExit => return exit(slot, event),
  })
}

fn check_message(
  before: State,
  last: u64,
  event: Event,
  turn: &SingleTransition<State, Effect>,
) -> Result<u64, Law> {
  let Ok(slot) = before.slot();
  let Ok(after) = turn.state.slot();
  let Ok(credit) = turn.state.reserved();
  let Ok(active) = pending(after);
  let outstanding = u8::from(active.is_some());
  (outstanding == credit).then_some(()).ok_or(Law::Credit)?;
  let Ok(change) = expected(slot, last, event);

  match change {
    None => ((before, None) == (turn.state, turn.effect))
      .then_some(last)
      .ok_or(Law::Rejected),
    Some(pair) => {
      (pair == (after, turn.effect))
        .then_some(())
        .ok_or(Law::Delivery)?;

      Ok(match event {
        Event::Submit(packet) => packet.identifier.0,
        Event::Receive(_)
        | Event::Cancel(_)
        | Event::Reply { .. }
        | Event::Take(_)
        | Event::ClientExit
        | Event::ServerExit => last,
      })
    }
  }
}

fn proof(actions: &[Event], limits: Limits) -> Result<String, Failure> {
  let Ok(outcome) = exploration::explore(&Messages, actions, limits);

  match outcome {
    Verdict::Proved(counts) => Ok(format!(
      "**Impossible in this model** to change a packet in transit, claim a mismatched reply or settle a request twice. Checked {} reachable states and {} transitions to closure.",
      counts.states, counts.transitions
    )),
    Verdict::Violated { trace, fault } => Err(Failure::Message(trace, fault)),
    incomplete @ (Verdict::Bounded(..) | Verdict::Sampled(_) | Verdict::Unknown(_)) => Ok(
      format!("**Unknown**. Search did not establish closure ({incomplete:?})."),
    ),
  }
}

pub(super) fn report() -> Result<String, Failure> {
  for marker in u8::MIN..=u8::MAX {
    check_grant(marker)?;
  }

  let Ok(actions) = alphabet();
  let messages = proof(&actions, LIMITS)?;
  Ok(format!(
    "## Checked contracts\n\n\
     - **console-kernel-handles**. **Protected in the exercised grant lifecycle**. For every one-byte value, only the designated reader among two children could read the shared byte. The reader could not write, revocation denied further reads and the owner retained the original value.\n\
     - **console-kernel**. {messages} One IPC slot, request IDs 0 through 2, operation tag absent or 1, packet and reply values 0 or 1, all event orders including cancellation and both exits. This assumes the caller has already authenticated each endpoint.\n\n\
     The [checks](../../crates/console-development-architecture/src/security/contracts.rs) run on the hosted kernel APIs during generation. These conclusions cover only the stated mechanisms and inputs. They do not transfer to callers, device memory or deployed services.\n"
  ))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn grant_and_message_contracts_run_to_completion() -> Result<(), Failure> {
    let output = report()?;
    assert!(output.contains("Impossible in this model"));
    assert!(output.contains("51 reachable states and 1938 transitions"));
    Ok(())
  }

  #[test]
  fn bounded_search_and_empty_input_cannot_certify_a_contract() -> Result<(), Failure> {
    let Ok(actions) = alphabet();
    let partial = proof(
      &actions,
      Limits {
        states: 1,
        ..LIMITS
      },
    )?;
    assert!(partial.contains("Unknown"));
    let empty = proof(&[], LIMITS)?;
    assert!(empty.contains("Unknown"));
    Ok(())
  }

  #[test]
  fn checker_rejects_an_altered_payload_or_a_second_refund() {
    let packet = Packet {
      identifier: RequestIdentifier(1),
      operation: None,
      value: 1,
    };
    let Ok(queued) = Call::handle(State::EMPTY, Event::Submit(packet));
    let Ok(delivered) = Call::handle(queued.state, Event::Receive(packet));
    let altered = Event::Receive(Packet { value: 0, ..packet });
    assert!(matches!(
      check_message(queued.state, 1, altered, &delivered),
      Err(Law::Rejected)
    ));
    let cancel = Event::Cancel(packet.identifier);
    let Ok(settled) = Call::handle(delivered.state, cancel);
    assert!(matches!(
      check_message(settled.state, 1, cancel, &settled),
      Err(Law::Rejected)
    ));
  }
}
