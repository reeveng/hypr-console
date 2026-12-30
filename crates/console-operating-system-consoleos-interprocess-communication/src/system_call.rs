//! Decodes the scheduled system call boundary using only register values and
//! capabilities selected by the kernel for the interrupted context.

use console_core_computer_concepts::Equality;
use console_core_never::Never;

use crate::document_store::OperationIdentifier;

use super::{Packet, RequestIdentifier};

mod wire;
pub use wire::*;

const _: () = assert!(INTERRUPT == console_kernel::interrupts::USER_SYSCALL.0);

#[derive(Clone, Copy)]
pub struct Arguments {
  pub number: u64,
  pub handle: u64,
  pub identifier: u64,
  pub operation: u64,
  pub value: u64,
}

#[derive(Clone, Copy)]
pub enum Caller {
  Client { channel: u64 },
  Supervisor { channel: u64, service: u64 },
  Server { channel: u64, publication: u64 },
  Worker,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Client {
  Restart,
  Call(Packet),
  Submit(Packet),
  Cancel(RequestIdentifier),
  Take(RequestIdentifier),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Server {
  Receive,
  Reply {
    identifier: RequestIdentifier,
    value: u64,
  },
  ReplyAndReceive {
    identifier: RequestIdentifier,
    value: u64,
  },
  RequestLive(RequestIdentifier),
  Commit(RequestIdentifier),
  ReadDocument(RequestIdentifier),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
  Client(Client),
  Server(Server),
  Heartbeat,
  Exit(u64),
  Rejected,
}

pub fn decode(caller: Caller, arguments: Arguments) -> Result<Command, Never> {
  match (arguments.number, caller) {
    (EXIT, _) => Ok(Command::Exit(arguments.handle)),
    (HEARTBEAT, Caller::Worker) => Ok(Command::Heartbeat),
    (RESTART, Caller::Supervisor { service, .. }) => {
      authorize(arguments, service, Command::Client(Client::Restart))
    }
    _ => decode_channel(caller, arguments),
  }
}

fn authorize(arguments: Arguments, expected: u64, command: Command) -> Result<Command, Never> {
  Ok(match Equality::from(arguments.handle == expected) {
    Equality::Equal => command,
    Equality::Unequal => Command::Rejected,
  })
}

fn decode_channel(caller: Caller, arguments: Arguments) -> Result<Command, Never> {
  match caller {
    Caller::Client { channel } | Caller::Supervisor { channel, .. } => {
      decode_client(arguments, channel)
    }
    Caller::Server {
      channel,
      publication,
    } => {
      let Ok(command) = decode_server(arguments);
      let grant = match arguments.number {
        READ_DOCUMENT | COMMIT => publication,
        _ => channel,
      };
      authorize(arguments, grant, command)
    }
    Caller::Worker => Ok(Command::Rejected),
  }
}

fn decode_server(arguments: Arguments) -> Result<Command, Never> {
  let identifier = RequestIdentifier(arguments.identifier);

  match arguments.number {
    READ_DOCUMENT => Ok(Command::Server(Server::ReadDocument(identifier))),
    COMMIT => Ok(Command::Server(Server::Commit(identifier))),
    _channel => decode_server_channel(arguments, identifier),
  }
}

fn decode_server_channel(
  arguments: Arguments,
  identifier: RequestIdentifier,
) -> Result<Command, Never> {
  let value = arguments.value;
  Ok(match arguments.number {
    RECEIVE => Command::Server(Server::Receive),
    REPLY => Command::Server(Server::Reply { identifier, value }),
    REPLY_AND_RECEIVE => Command::Server(Server::ReplyAndReceive { identifier, value }),
    REQUEST_LIVE => Command::Server(Server::RequestLive(identifier)),
    _ => Command::Rejected,
  })
}

fn decode_client(arguments: Arguments, channel: u64) -> Result<Command, Never> {
  let Arguments {
    number,
    handle,
    identifier: identifier_word,
    operation: operation_word,
    value,
  } = arguments;
  let identifier = RequestIdentifier(identifier_word);
  let Ok(operation) = OperationIdentifier::from_wire(operation_word);

  Ok(
    match ((handle == channel).then_some(()), number, operation) {
      (Some(()), CALL, _) => Command::Client(Client::Call(Packet {
        identifier,
        operation,
        value,
      })),
      (Some(()), SUBMIT, None) => Command::Client(Client::Submit(Packet {
        identifier,
        operation,
        value,
      })),
      (Some(()), TAKE, _) => Command::Client(Client::Take(identifier)),
      (Some(()), CANCEL, _) => Command::Client(Client::Cancel(identifier)),
      _ => Command::Rejected,
    },
  )
}
