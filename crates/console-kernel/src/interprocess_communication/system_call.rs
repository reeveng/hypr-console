//! Decodes the scheduled system call boundary using only register values and
//! capabilities selected by the kernel for the interrupted context.

use console_core_computer_concepts::Equality;
use console_core_never::Never;

use crate::document_store::OperationIdentifier;

use super::{Packet, RequestIdentifier};

pub const EXIT: u64 = 0;
pub const CALL: u64 = 1;
pub const SUBMIT: u64 = 2;
pub const TAKE: u64 = 3;
pub const CANCEL: u64 = 4;
pub const RECEIVE: u64 = 5;
pub const REPLY: u64 = 6;
pub const COMMIT: u64 = 7;
pub const HEARTBEAT: u64 = 8;
pub const REQUEST_LIVE: u64 = 9;
pub const REPLY_AND_RECEIVE: u64 = 12;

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
  Server { channel: u64, publication: u64 },
  Worker,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Client {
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
  let Arguments {
    number,
    handle,
    identifier: identifier_word,
    value,
    ..
  } = arguments;
  let identifier = RequestIdentifier(identifier_word);
  Ok(match (number, caller) {
    (EXIT, _) => Command::Exit(handle),
    (HEARTBEAT, Caller::Worker) => Command::Heartbeat,
    (COMMIT, Caller::Server { publication, .. }) => match Equality::from(handle == publication) {
      Equality::Equal => Command::Server(Server::Commit(identifier)),
      Equality::Unequal => Command::Rejected,
    },
    (CALL | SUBMIT | TAKE | CANCEL, Caller::Client { channel }) => {
      let Ok(command) = decode_client(arguments, channel);
      command
    }
    (RECEIVE | REPLY | REPLY_AND_RECEIVE | REQUEST_LIVE, Caller::Server { channel, .. }) => {
      match Equality::from(handle == channel) {
        Equality::Equal => match number {
          RECEIVE => Command::Server(Server::Receive),
          REPLY => Command::Server(Server::Reply { identifier, value }),
          REPLY_AND_RECEIVE => Command::Server(Server::ReplyAndReceive { identifier, value }),
          REQUEST_LIVE => Command::Server(Server::RequestLive(identifier)),
          _ => Command::Rejected,
        },
        Equality::Unequal => Command::Rejected,
      }
    }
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
