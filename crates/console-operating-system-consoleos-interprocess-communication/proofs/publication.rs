use super::*;
use crate::document_store::{Commit, Document, Store};

fn operation() -> Option<OperationIdentifier> {
  let Ok(operation) = OperationIdentifier::from_wire(kani::any());
  operation
}

#[kani::proof]
fn retry_preserves_publication() {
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
fn registers_cannot_gain_authority() {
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
fn any_record_decodes() {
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
fn reviews_are_channel_local() {
  use super::storage::{Binding, Channel, Dispatch, Submission};
  use console_core_state_machine::SingleEffectMachine;
  let owner: u64 = kani::any();
  let stranger: u64 = kani::any();
  kani::assume(owner != stranger);
  let Ok(source) = Channel::new(Binding::Local(owner));
  let Ok(other) = Channel::new(Binding::Local(stranger));
  let packet = Packet {
    identifier: RequestIdentifier(kani::any()),
    operation: operation(),
    value: kani::any(),
  };
  let Ok(review) = source.review(packet);
  if let Submission::Document(request) = review {
    let Ok(rejected) = other.submit(Dispatch::Approved(request));
    assert_eq!(rejected.state, other);
    assert_eq!(rejected.effect, None);
    let Ok(accepted) = source.submit(Dispatch::Approved(request));
    assert_eq!(accepted.effect, Some(Effect::Reserved));
    let Ok(received) = Channel::handle(accepted.state, Event::Receive(packet));
    let mut channel = received.state;
    assert!(channel.claim(request.access).is_ok());
    assert!(channel.claim(request.access).is_err());
  }
}

#[kani::proof]
fn direct_writes_preserve_the_queued_approval_and_single_refund() {
  use super::storage::{
    Access, Binding, Channel, Dispatch, Submission,
    transport::{Delivery, prepare},
  };
  use console_core_state_machine::SingleEffectMachine;
  let Ok(source) = Channel::new(Binding::Local(kani::any()));
  let packet = Packet {
    identifier: RequestIdentifier(kani::any()),
    operation: operation(),
    value: kani::any(),
  };
  kani::assume(packet.identifier.0 > 0 && packet.operation.is_some());
  let Ok(Submission::Document(review)) = source.review(packet) else {
    panic!("write must require review")
  };
  let approved = Dispatch::Approved(review);
  let (queued, path) = prepare(source, approved, Delivery::Queued)
    .unwrap()
    .unwrap();
  assert_eq!(path, Delivery::Queued);
  let Ok(arrived) = Channel::handle(queued, Event::Receive(packet));
  let (mut direct, path) = prepare(source, approved, Delivery::Direct)
    .unwrap()
    .unwrap();
  assert_eq!(path, Delivery::Direct);
  assert_eq!(arrived.state, direct);
  let Ok(held) = direct.reserved();
  assert_eq!(held, 1);
  assert!(direct.claim(Access::Read).is_err());
  if kani::any() {
    assert!(direct.claim(Access::Write).is_ok());
    assert!(direct.claim(Access::Write).is_err());
  }
  let end = match kani::any::<u8>() {
    0 => Event::Cancel(packet.identifier),
    1 => Event::ServerExit,
    2 => Event::ClientExit,
    _ => Event::Reply {
      identifier: packet.identifier,
      value: kani::any(),
    },
  };
  let Ok(settled) = direct.observe(end);
  assert!(matches!(settled, Some(Effect::Refunded { .. })));
  let Ok(released) = direct.reserved();
  assert_eq!(released, 0);
  assert!(direct.claim(Access::Write).is_err());
  let Ok(replay) = direct.observe(end);
  assert_eq!(replay, None);
  assert_eq!(prepare(direct, approved, Delivery::Direct), Ok(None));
}

#[kani::proof]
fn waiting_services_cannot_skip_the_read_revocation_window() {
  use super::storage::{
    Access, Binding, Channel, Dispatch, Submission,
    transport::{Delivery, prepare},
  };
  use console_core_state_machine::SingleEffectMachine;
  let Ok(source) = Channel::new(Binding::Local(kani::any()));
  let packet = Packet {
    identifier: RequestIdentifier(kani::any()),
    operation: None,
    value: system_call::OPEN_DOCUMENT,
  };
  kani::assume(packet.identifier.0 > 0);
  let Ok(Submission::Document(review)) = source.review(packet) else {
    panic!("read must require review")
  };
  let (mut state, path) = prepare(source, Dispatch::Approved(review), Delivery::Direct)
    .unwrap()
    .unwrap();
  assert_eq!(path, Delivery::Queued);
  let Ok(slot) = state.slot();
  assert_eq!(slot, Slot::Queued(packet));
  assert!(state.claim(Access::Read).is_err());
  assert!(state.revoke(packet).is_ok());
  let Ok(received) = state.observe(Event::Receive(packet));
  assert_eq!(received, Some(Effect::Received));
  assert!(state.claim(Access::Read).is_err());
  let Ok(cancelled) = state.observe(Event::Cancel(packet.identifier));
  assert!(matches!(cancelled, Some(Effect::Refunded { .. })));
  let Ok(released) = state.reserved();
  assert_eq!(released, 0);
}
