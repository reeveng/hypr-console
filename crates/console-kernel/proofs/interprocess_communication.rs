use super::*;
use crate::document_store::{Commit, Document, Store};

fn operation() -> Option<OperationIdentifier> {
  let Ok(operation) = OperationIdentifier::from_wire(kani::any());
  operation
}

#[kani::proof]
fn request_settles_and_refunds_once() {
  let packet = Packet {
    identifier: RequestIdentifier(kani::any()),
    operation: operation(),
    value: kani::any(),
  };
  kani::assume(packet.identifier.0 > 0);
  let Ok(start) = Call::handle(State::EMPTY, Event::Submit(packet));
  let Ok(admitted) = start.state.reserved();
  assert!(start.effect == Some(Effect::Reserved));
  assert!(admitted == 1);

  let outcome = match kani::any::<u8>() % 3 {
    0 => Outcome::Reply(kani::any()),
    1 => Outcome::Cancelled,
    _ => Outcome::PeerExited,
  };
  let slot = match kani::any::<u8>() % 4 {
    0 => Slot::Free,
    1 => Slot::Queued(packet),
    2 => Slot::Received(packet),
    _ => Slot::Ready(Receipt { packet, outcome }),
  };
  let state = State {
    last: packet.identifier,
    slot,
  };

  let identifier = RequestIdentifier(kani::any());
  let event = match kani::any::<u8>() % 7 {
    0 => Event::Submit(packet),
    1 => Event::Receive(Packet {
      identifier,
      ..packet
    }),
    2 => Event::Reply {
      identifier,
      value: kani::any(),
    },
    3 => Event::Cancel(identifier),
    4 => Event::ServerExit,
    5 => Event::ClientExit,
    _ => Event::Take(identifier),
  };
  let Ok(before) = state.reserved();
  let Ok(next) = Call::handle(state, event);
  let Ok(after) = next.state.reserved();

  let should_settle = match (event, slot) {
    (Event::Reply { identifier, .. }, Slot::Received(_))
    | (Event::Cancel(identifier), Slot::Queued(_) | Slot::Received(_)) => {
      identifier == packet.identifier
    }
    (Event::ClientExit | Event::ServerExit, Slot::Queued(_) | Slot::Received(_)) => true,
    _ => false,
  };
  assert!(after <= before);
  assert!((before > after) == should_settle);
  assert!(matches!(next.effect, Some(Effect::Refunded { .. })) == (before > after));
  if matches!(event, Event::ServerExit | Event::ClientExit) {
    assert!(after == 0);
  }

  match next.effect {
    Some(Effect::Refunded { receipt, cleanup }) => {
      assert!(receipt.packet == packet);
      let discard_expected = matches!(
        (event, slot),
        (Event::Cancel(_) | Event::ClientExit, Slot::Queued(_))
      );
      assert!((cleanup == QueueCleanup::DiscardRequest) == discard_expected);
      let expected = match event {
        Event::Reply { value, .. } => Outcome::Reply(value),
        Event::Cancel(_) => Outcome::Cancelled,
        Event::ServerExit | Event::ClientExit => Outcome::PeerExited,
        Event::Submit(_) | Event::Receive(_) | Event::Take(_) => {
          assert!(false);
          return;
        }
      };
      assert!(receipt.outcome == expected);
      let Ok(next_slot) = next.state.slot();
      assert!(
        next_slot
          == if matches!(event, Event::ClientExit) {
            Slot::Free
          } else {
            Slot::Ready(receipt)
          }
      );
    }
    Some(Effect::Claimed(receipt)) => {
      assert!(slot == Slot::Ready(receipt));
      assert!(event == Event::Take(packet.identifier));
      let Ok(next_slot) = next.state.slot();
      assert!(next_slot == Slot::Free);
      let Ok(repeated) = Call::handle(next.state, event);
      assert!(repeated.effect.is_none());
    }
    Some(Effect::Reserved) => assert!(false),
    Some(Effect::Received) | None => {}
  }

  kani::cover!(matches!(
    next.effect,
    Some(Effect::Refunded {
      receipt: Receipt {
        outcome: Outcome::Reply(_),
        ..
      },
      ..
    })
  ));
  kani::cover!(matches!(
    next.effect,
    Some(Effect::Refunded {
      receipt: Receipt {
        outcome: Outcome::Cancelled,
        ..
      },
      ..
    })
  ));
  kani::cover!(matches!(
    next.effect,
    Some(Effect::Refunded {
      receipt: Receipt {
        outcome: Outcome::PeerExited,
        ..
      },
      ..
    })
  ));
  kani::cover!(matches!(
    next.effect,
    Some(Effect::Refunded {
      cleanup: QueueCleanup::DiscardRequest,
      ..
    })
  ));
}

#[kani::proof]
fn repeated_service_replacement_preserves_the_first_terminal_outcome() {
  let identifier = RequestIdentifier(kani::any());
  kani::assume(identifier.0 > 0);
  let packet = Packet {
    identifier,
    operation: operation(),
    value: kani::any(),
  };
  let Ok(queued) = Call::handle(State::EMPTY, Event::Submit(packet));
  let Ok(received) = Call::handle(queued.state, Event::Receive(packet));
  let value = kani::any();
  let Ok(replied) = Call::handle(received.state, Event::Reply { identifier, value });
  let Ok(cancelled) = Call::handle(received.state, Event::Cancel(identifier));
  let (before, outcome) = match kani::any::<u8>() % 4 {
    0 => (queued.state, Outcome::PeerExited),
    1 => (received.state, Outcome::PeerExited),
    2 => (replied.state, Outcome::Reply(value)),
    _ => (cancelled.state, Outcome::Cancelled),
  };
  let receipt = Receipt { packet, outcome };
  let Ok(exit) = Call::handle(before, Event::ServerExit);
  let Ok(repeated) = Call::handle(exit.state, Event::ServerExit);
  assert_eq!(repeated.effect, None);
  assert_eq!(repeated.state, exit.state);
  let Ok(taken) = Call::handle(repeated.state, Event::Take(identifier));
  assert_eq!(taken.effect, Some(Effect::Claimed(receipt)));
  let Ok(duplicate) = Call::handle(taken.state, Event::Take(identifier));
  assert_eq!(duplicate.effect, None);
  let Ok(replay) = Call::handle(taken.state, Event::Submit(packet));
  assert_eq!(replay.effect, None);
}

#[kani::proof]
fn old_reply_cannot_settle_the_next_request() {
  let first = RequestIdentifier(kani::any());
  let next = RequestIdentifier(kani::any());
  kani::assume(first.0 > 0 && next.0 > first.0);
  let a = Packet {
    identifier: first,
    operation: operation(),
    value: kani::any(),
  };
  let b = Packet {
    identifier: next,
    ..a
  };
  let Ok(queued) = Call::handle(State::EMPTY, Event::Submit(a));
  let Ok(cancelled) = Call::handle(queued.state, Event::Cancel(first));
  let Ok(taken) = Call::handle(cancelled.state, Event::Take(first));
  let Ok(reused) = Call::handle(taken.state, Event::Submit(b));
  let Ok(received) = Call::handle(reused.state, Event::Receive(b));
  let Ok(late) = Call::handle(
    received.state,
    Event::Reply {
      identifier: first,
      value: kani::any(),
    },
  );
  assert_eq!(
    late,
    SingleTransition {
      state: received.state,
      effect: None
    }
  );
  let Ok(reserved) = late.state.reserved();
  assert_eq!(reserved, 1);
}

#[kani::proof]
fn save_retry_preserves_the_publication() {
  let identifier = operation();
  kani::assume(identifier.is_some());
  let document = Document {
    operation: identifier.unwrap(),
    bytes: kani::any(),
  };
  let mut store = Store::default();
  let published_before_exit: bool = kani::any();
  if published_before_exit {
    let Ok(result) = store.commit(document);
    assert_eq!(result, Commit::Published);
  }
  let Ok(record) = store.record();
  let Ok(mut store) = Store::recover(record);
  let expected = if published_before_exit {
    Commit::Recovered
  } else {
    Commit::Published
  };
  let Ok(result) = store.commit(document);
  assert_eq!(result, expected);
  let Ok(repeated) = store.commit(document);
  assert_eq!(repeated, Commit::Recovered);

  let other = operation();
  kani::assume(other.is_some());
  let conflict = Document {
    operation: other.unwrap(),
    bytes: kani::any(),
  };
  kani::assume(conflict != document);
  let Ok(rejected) = store.commit(conflict);
  assert_eq!(rejected, Commit::Conflict);
  let Ok(published) = store.published();
  assert_eq!(published, Some(document));
}

#[kani::proof]
fn arbitrary_system_call_registers_cannot_gain_authority_or_fault_the_decoder() {
  use super::system_call::*;

  let channel: u64 = kani::any();
  let publication: u64 = kani::any();
  let service: u64 = kani::any();
  let caller = match kani::any::<u8>() % 4 {
    0 => Caller::Client { channel },
    1 => Caller::Server {
      channel,
      publication,
    },
    2 => Caller::Supervisor { channel, service },
    _ => Caller::Worker,
  };
  let arguments = Arguments {
    number: kani::any(),
    handle: kani::any(),
    identifier: kani::any(),
    operation: kani::any(),
    value: kani::any(),
  };
  let Ok(command) = decode(caller, arguments);
  let identifier = RequestIdentifier(arguments.identifier);
  let expected = match (caller, arguments.number) {
    (_, EXIT) => Command::Exit(arguments.handle),
    (Caller::Worker, HEARTBEAT) => Command::Heartbeat,
    (Caller::Supervisor { .. }, RESTART) if arguments.handle == service => {
      Command::Client(Client::Restart)
    }
    (Caller::Client { .. } | Caller::Supervisor { .. }, number)
      if arguments.handle == channel =>
    {
      let Ok(operation) = OperationIdentifier::from_wire(arguments.operation);
      let packet = Packet {
        identifier,
        operation,
        value: arguments.value,
      };
      match number {
        CALL => Command::Client(Client::Call(packet)),
        SUBMIT if arguments.operation == 0 => Command::Client(Client::Submit(packet)),
        CANCEL => Command::Client(Client::Cancel(identifier)),
        TAKE => Command::Client(Client::Take(identifier)),
        _ => Command::Rejected,
      }
    }
    (Caller::Server { .. }, READ_DOCUMENT) if arguments.handle == publication => {
      Command::Server(Server::ReadDocument(identifier))
    }
    (Caller::Server { .. }, COMMIT) if arguments.handle == publication => {
      Command::Server(Server::Commit(identifier))
    }
    (Caller::Server { .. }, number) if arguments.handle == channel => match number {
      RECEIVE => Command::Server(Server::Receive),
      REPLY => Command::Server(Server::Reply {
        identifier,
        value: arguments.value,
      }),
      REPLY_AND_RECEIVE => Command::Server(Server::ReplyAndReceive {
        identifier,
        value: arguments.value,
      }),
      REQUEST_LIVE => Command::Server(Server::RequestLive(identifier)),
      _ => Command::Rejected,
    },
    _ => Command::Rejected,
  };
  assert!(command == expected);
  kani::cover!(matches!(command, Command::Client(Client::Call(_))));
  kani::cover!(matches!(command, Command::Server(Server::Commit(_))));
  kani::cover!(matches!(command, Command::Server(Server::ReadDocument(_))));
  kani::cover!(matches!(
    command,
    Command::Server(Server::ReplyAndReceive { .. })
  ));
  kani::cover!(matches!(command, Command::Client(Client::Restart)));
  kani::cover!(matches!(command, Command::Rejected));
}

#[kani::proof]
fn arbitrary_publication_records_can_be_read_without_a_fault() {
  let record: [u8; 16] = kani::any();
  let Ok(store) = Store::recover(record);
  let Ok(document) = store.published();
  let Ok(encoded) = store.record();
  match document {
    Some(document) => {
      let Ok(identifier) = document.operation.wire_number();
      assert!(identifier != 0);
      assert!(encoded == record);
    }
    None => assert!(encoded == [0; 16]),
  }
}

#[kani::proof]
fn reply_and_receive_has_no_next_request_until_the_client_takes_the_reply() {
  let identifier = RequestIdentifier(kani::any());
  let next_identifier = RequestIdentifier(kani::any());
  kani::assume(identifier.0 > 0 && next_identifier.0 > identifier.0);
  let packet = Packet {
    identifier,
    operation: operation(),
    value: kani::any(),
  };
  let incoming = Packet {
    identifier: next_identifier,
    ..packet
  };
  let value = kani::any();
  let Ok(queued) = Call::handle(State::EMPTY, Event::Submit(packet));
  let Ok(received) = Call::handle(queued.state, Event::Receive(packet));
  let Ok(replied) = Call::handle(received.state, Event::Reply { identifier, value });
  assert!(
    matches!(replied.effect, Some(Effect::Refunded { receipt, cleanup: QueueCleanup::None })
    if receipt.packet == packet && receipt.outcome == Outcome::Reply(value))
  );

  let Ok(too_early) = Call::handle(replied.state, Event::Submit(incoming));
  assert!(too_early.state == replied.state);
  assert!(too_early.effect.is_none());
  let Ok(no_message) = Call::handle(replied.state, Event::Receive(incoming));
  assert!(no_message.state == replied.state);
  assert!(no_message.effect.is_none());

  let Ok(delivered) = Call::handle(replied.state, Event::Take(identifier));
  assert!(
    matches!(delivered.effect, Some(Effect::Claimed(receipt)) if receipt.outcome == Outcome::Reply(value))
  );
  let Ok(next) = Call::handle(delivered.state, Event::Submit(incoming));
  assert!(next.effect == Some(Effect::Reserved));
  let Ok(dequeued) = Call::handle(next.state, Event::Receive(incoming));
  assert!(dequeued.effect == Some(Effect::Received));
}

#[kani::proof]
fn client_exit_refunds_once_and_an_old_reply_cannot_settle_its_replacement() {
  let first = RequestIdentifier(kani::any());
  let next = RequestIdentifier(kani::any());
  kani::assume(first.0 > 0 && next.0 > first.0);
  let request = Packet {
    identifier: first,
    operation: operation(),
    value: kani::any(),
  };
  let replacement = Packet {
    identifier: next,
    value: kani::any(),
    ..request
  };

  let Ok(queued) = Call::handle(State::EMPTY, Event::Submit(request));
  let received: bool = kani::any();
  let active = match received {
    true => {
      let Ok(delivered) = Call::handle(queued.state, Event::Receive(request));
      delivered.state
    }
    false => queued.state,
  };
  let Ok(exited) = Call::handle(active, Event::ClientExit);
  let Ok(slot) = exited.state.slot();
  assert_eq!(slot, Slot::Free);
  let Ok(reserved) = exited.state.reserved();
  assert_eq!(reserved, 0);
  let cleanup = match received {
    true => QueueCleanup::None,
    false => QueueCleanup::DiscardRequest,
  };
  assert_eq!(
    exited.effect,
    Some(Effect::Refunded {
      receipt: Receipt {
        packet: request,
        outcome: Outcome::PeerExited
      },
      cleanup,
    })
  );
  let Ok(duplicate) = Call::handle(exited.state, Event::ClientExit);
  assert_eq!(duplicate.effect, None);

  let Ok(queued) = Call::handle(duplicate.state, Event::Submit(replacement));
  let Ok(active) = Call::handle(queued.state, Event::Receive(replacement));
  let Ok(late) = Call::handle(
    active.state,
    Event::Reply {
      identifier: first,
      value: kani::any(),
    },
  );
  assert_eq!(late.state, active.state);
  assert_eq!(late.effect, None);
  let Ok(reserved) = late.state.reserved();
  assert_eq!(reserved, 1);

  let value = kani::any();
  let Ok(settled) = Call::handle(
    late.state,
    Event::Reply {
      identifier: next,
      value,
    },
  );
  assert_eq!(
    settled.effect,
    Some(Effect::Refunded {
      receipt: Receipt {
        packet: replacement,
        outcome: Outcome::Reply(value)
      },
      cleanup: QueueCleanup::None,
    })
  );
  let Ok(reserved) = settled.state.reserved();
  assert_eq!(reserved, 0);
}
