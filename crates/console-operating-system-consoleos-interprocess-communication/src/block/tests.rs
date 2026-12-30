use super::{Completion, Failure, Invalid, Operation, Reply, Request, RequestIdentifier, Tag};

const TAG: Tag = Tag {
  generation: 3,
  request: RequestIdentifier(9),
};

#[test]
fn identifiers_must_be_live_on_both_sides() {
  for (tag, fault) in [
    (
      Tag {
        generation: 0,
        ..TAG
      },
      Invalid::Generation,
    ),
    (
      Tag {
        request: RequestIdentifier(0),
        ..TAG
      },
      Invalid::RequestNumber,
    ),
  ] {
    assert_eq!(Request::new(tag, Operation::Flush, &[], 1), Err(fault));
    assert_eq!(
      Reply::new(tag, Operation::Flush, Completion::Flushed),
      Err(fault)
    );
  }
}

#[test]
fn no_partial_or_extra_payload_can_enter_the_slot() {
  let invalid: [&[u8]; 3] = [&[], &[1; 511], &[2; 513]];

  for bytes in invalid {
    assert_eq!(
      Request::new(TAG, Operation::Write(0), bytes, 1),
      Err(Invalid::Length)
    );
  }

  for operation in [Operation::Read(0), Operation::Flush] {
    assert_eq!(Request::new(TAG, operation, &[7], 1), Err(Invalid::Length));
    assert_eq!(
      Request::new(TAG, operation, &[7; 512], 1),
      Err(Invalid::Length)
    );
  }
}

#[test]
fn the_receiver_rechecks_its_own_volume_and_uses_the_copied_sector() -> Result<(), Invalid> {
  let mut supplied = [7; 512];
  let write = Request::new(TAG, Operation::Write(1), &supplied, 2)?;
  supplied.fill(0);
  assert_eq!(write.payload(), Ok(Some(&[7; 512])));
  let live = super::Volume {
    generation: TAG.generation,
    sectors: 2,
  };
  assert_eq!(write.check_volume(live), Ok(()));
  assert_eq!(
    write.check_volume(super::Volume {
      generation: 4,
      ..live
    }),
    Err(Invalid::Generation)
  );
  assert_eq!(u32::try_from(supplied.len()), Ok(super::SECTOR_BYTES));
  assert_eq!(
    write.check_volume(super::Volume { sectors: 1, ..live }),
    Err(Invalid::OutOfRange)
  );
  assert_eq!(write.tag(), Ok(TAG));
  assert_eq!(write.operation(), Ok(Operation::Write(1)));
  let read = Request::new(TAG, Operation::Read(1), &[], 2)?;
  assert_eq!(read.payload(), Ok(None));
  assert_eq!(
    read.check_volume(super::Volume { sectors: 1, ..live }),
    Err(Invalid::OutOfRange)
  );
  assert_eq!(
    Request::new(TAG, Operation::Flush, &[], 0),
    Err(Invalid::OutOfRange)
  );

  for end in [0, 1, u64::MAX] {
    assert_eq!(
      Request::new(TAG, Operation::Read(end), &[], end),
      Err(Invalid::OutOfRange)
    );
    assert_eq!(
      Request::new(TAG, Operation::Write(end), &supplied, end),
      Err(Invalid::OutOfRange)
    );
  }

  Ok(())
}

#[test]
fn only_the_exact_pending_request_can_accept_a_reply() -> Result<(), Invalid> {
  let read = Operation::Read(1);
  let request = Request::new(TAG, read, &[], 2)?;
  let stale = Reply::new(
    Tag {
      generation: 2,
      ..TAG
    },
    read,
    Completion::Read([1; 512]),
  )?;
  let earlier = Reply::new(
    Tag {
      request: RequestIdentifier(8),
      ..TAG
    },
    read,
    Completion::Failed(Failure::Io),
  )?;
  let elsewhere = Reply::new(TAG, Operation::Read(0), Completion::Read([1; 512]))?;
  let wrong_kind = Reply::new(
    TAG,
    Operation::Write(1),
    Completion::Failed(Failure::Refused),
  )?;
  assert_eq!(request.validate(&stale), Err(Invalid::Generation));
  assert_eq!(request.validate(&earlier), Err(Invalid::RequestNumber));
  assert_eq!(request.validate(&elsewhere), Err(Invalid::Operation));
  assert_eq!(request.validate(&wrong_kind), Err(Invalid::Operation));
  let reply = Reply::new(TAG, read, Completion::Read([2; 512]))?;
  assert_eq!(request.validate(&reply), Ok(Completion::Read([2; 512])));
  Ok(())
}

#[test]
fn transfer_and_durability_are_distinct_and_failures_are_preserved() -> Result<(), Invalid> {
  let write = Request::new(TAG, Operation::Write(0), &[1; 512], 1)?;
  let flush = Request::new(TAG, Operation::Flush, &[], 1)?;
  let Ok(write_operation) = write.operation();
  let Ok(flush_operation) = flush.operation();
  let written = Reply::new(TAG, write_operation, Completion::Written)?;
  let durable = Reply::new(TAG, flush_operation, Completion::Flushed)?;
  assert_eq!(written.tag(), write.tag());
  assert_eq!(written.operation(), write.operation());
  assert_eq!(write.validate(&written), Ok(Completion::Written));
  assert_eq!(flush.validate(&durable), Ok(Completion::Flushed));
  assert_eq!(write.validate(&durable), Err(Invalid::Operation));
  assert_eq!(flush.validate(&written), Err(Invalid::Operation));

  for (operation, result) in [
    (Operation::Read(0), Completion::Flushed),
    (Operation::Read(0), Completion::Written),
    (write_operation, Completion::Flushed),
    (write_operation, Completion::Read([0; 512])),
    (flush_operation, Completion::Written),
    (flush_operation, Completion::Read([0; 512])),
  ] {
    assert_eq!(Reply::new(TAG, operation, result), Err(Invalid::Operation));
  }

  for failure in [Failure::Refused, Failure::Unavailable, Failure::Io] {
    let reply = Reply::new(TAG, flush_operation, Completion::Failed(failure))?;
    assert_eq!(flush.validate(&reply), Ok(Completion::Failed(failure)));
  }

  Ok(())
}
