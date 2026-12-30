use console_core_arithmetic::WithinLimitsAdd;
use console_core_state_machine::portable::Effect;
use console_operating_system_consoleos_interprocess_communication::document_store::{
  Commit, Document, OperationIdentifier, Publication, Recovery, publish, reopen,
};

#[derive(Debug, PartialEq, Eq)]
enum Failure {
  Unavailable,
  LostReply,
  InvalidOperation,
}

#[derive(Clone, Copy)]
enum Interruption {
  Read,
  BeforeCommit,
  AfterCommit,
  None,
}

struct Disk {
  record: Option<Document>,
  interruption: Interruption,
  writes: u32,
}

impl Recovery for Disk {
  type Error = Failure;

  fn reopen(&mut self) -> Result<Option<Document>, Failure> {
    match self.interruption {
      Interruption::Read => Err(Failure::Unavailable),
      Interruption::BeforeCommit | Interruption::AfterCommit | Interruption::None => {
        Ok(self.record)
      }
    }
  }
}

impl Publication for Disk {
  fn persist(&mut self, document: Document) -> Result<(), Failure> {
    self.writes = self.writes.within_limits_add(1);

    match self.interruption {
      Interruption::BeforeCommit | Interruption::Read => Err(Failure::Unavailable),
      Interruption::AfterCommit => {
        self.record = Some(document);
        Err(Failure::LostReply)
      }
      Interruption::None => {
        self.record = Some(document);
        Ok(())
      }
    }
  }
}

fn document(number: u64) -> Result<Document, Failure> {
  let Ok(operation) = OperationIdentifier::from_wire(number);

  let valid = operation.ok_or(Failure::InvalidOperation)?;

  Ok(Document {
    operation: valid,
    bytes: *b"Console\n",
  })
}

#[test]
fn retry_reconciles_either_side_of_publication() -> Result<(), Failure> {
  let request = document(9001)?;

  for (interruption, failure, retried, writes) in [
    (
      Interruption::Read,
      Failure::Unavailable,
      Commit::Published,
      1,
    ),
    (
      Interruption::BeforeCommit,
      Failure::Unavailable,
      Commit::Published,
      2,
    ),
    (
      Interruption::AfterCommit,
      Failure::LostReply,
      Commit::Recovered,
      1,
    ),
  ] {
    let mut disk = Disk {
      record: None,
      interruption,
      writes: 0,
    };
    assert_eq!(publish(request).run(&mut disk), Err(failure));
    disk.interruption = Interruption::None;
    assert_eq!(publish(request).run(&mut disk), Ok(retried));
    assert_eq!(publish(request).run(&mut disk), Ok(Commit::Recovered));
    let store = reopen().run(&mut disk)?;
    assert_eq!(store.published(), Ok(Some(request)));
    assert_eq!(disk.writes, writes);
  }

  Ok(())
}

#[test]
fn another_body_or_operation_cannot_replace_the_receipt() -> Result<(), Failure> {
  let request = document(9001)?;
  let mut disk = Disk {
    record: Some(request),
    interruption: Interruption::None,
    writes: 0,
  };
  let different = Document {
    bytes: *b"replaced",
    ..request
  };

  let other = document(9002)?;

  for conflict in [different, other] {
    assert_eq!(publish(conflict).run(&mut disk), Ok(Commit::Conflict));
  }

  assert_eq!(disk.record, Some(request));
  assert_eq!(disk.writes, 0);
  Ok(())
}

#[test]
fn reading_requires_the_current_servers_publication_grant() {
  use console_operating_system_consoleos_interprocess_communication::{
    RequestIdentifier, system_call::*,
  };

  let arguments = Arguments {
    number: READ_DOCUMENT,
    handle: 12,
    identifier: 7,
    operation: 0,
    value: 0,
  };
  let owner = Caller::Server {
    channel: 9,
    publication: 12,
  };
  let Ok(command) = decode(owner, arguments);
  assert_eq!(
    command,
    Command::Server(Server::ReadDocument(RequestIdentifier(7)))
  );

  for caller in [
    Caller::Client { channel: 12 },
    Caller::Supervisor {
      channel: 9,
      service: 12,
    },
    Caller::Server {
      channel: 12,
      publication: 13,
    },
    Caller::Worker,
  ] {
    let Ok(denied) = decode(caller, arguments);
    assert_eq!(denied, Command::Rejected);
  }
}
