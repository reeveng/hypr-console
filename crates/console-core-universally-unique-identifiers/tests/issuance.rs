use console_core_universally_unique_identifiers::{Claim, Full, IssueError, Registry, Uuid};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Job {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Worker {}

fn sample(bytes: &mut [u8; 16], byte: u8) -> Result<(), ()> {
  *bytes = [byte; 16];
  Ok(())
}

#[test]
fn v4_preserves_every_random_bit_outside_the_version_and_variant() -> Result<(), ()> {
  assert_eq!(size_of::<Uuid<Job>>(), 16);
  let zero = Uuid::<Job>::v4(|bytes| sample(bytes, 0))?;
  let ones = Uuid::<Job>::v4(|bytes| sample(bytes, 255))?;
  assert_eq!(zero.to_string(), "00000000-0000-4000-8000-000000000000");
  assert_eq!(ones.to_string(), "ffffffff-ffff-4fff-bfff-ffffffffffff");
  let Ok(one_bits) = ones.bits();
  let Ok(zero_bits) = zero.bits();
  assert_eq!((one_bits ^ zero_bits).count_ones(), 122);
  assert_eq!(format!("{zero:032x}"), "00000000000040008000000000000000");
  Ok(())
}

#[test]
fn one_scope_rejects_reuse_across_kinds_and_fails_closed_when_full()
-> Result<(), IssueError<(), Full>> {
  let mut scope = Registry::<2>::EMPTY;
  let first = scope.issue::<Job, _>(|bytes| sample(bytes, 1))?;
  assert_eq!(
    scope.issue::<Worker, _>(|bytes| sample(bytes, 1)),
    Err(IssueError::Collisions)
  );
  let mut draws = [1, 2].into_iter();
  let second = scope.issue::<Worker, _>(move |bytes| {
    let next = draws.next().ok_or(())?;
    sample(bytes, next)
  })?;
  assert_ne!(first.bits(), second.bits());
  assert_eq!(
    scope.issue::<Job, _>(|bytes| sample(bytes, 3)),
    Err(IssueError::Storage(Full))
  );
  assert_eq!(
    scope.issue::<Job, _>(|bytes| sample(bytes, 1)),
    Err(IssueError::Collisions)
  );
  Ok(())
}

#[test]
fn entropy_and_storage_failures_stop_immediately() {
  let error = Uuid::<Job>::reserve(|_| Err("entropy"), |_| Ok::<_, ()>(Claim::Reserved));
  assert_eq!(error, Err(IssueError::Source("entropy")));
  let storage = Uuid::<Job>::reserve(|bytes| sample(bytes, 3), |_| Err("offline"));
  assert_eq!(storage, Err(IssueError::Storage("offline")));
}

#[test]
fn a_batch_reserves_before_delivery_and_retries_only_the_collision()
-> Result<(), IssueError<(), Full>> {
  let mut scope = Registry::<4>::EMPTY;
  let mut requests = [32, 16].into_iter();
  let mut batch = scope.batch::<Worker, _, 2>(move |bytes| {
    let size = u8::try_from(bytes.len()).map_err(|_| ())?;
    assert_eq!(requests.next(), Some(size));
    bytes.fill(size);
    Ok(())
  })?;
  assert_eq!(
    scope.issue::<Job, _>(|bytes| sample(bytes, 32)),
    Err(IssueError::Collisions)
  );
  let first = batch.next().ok_or(IssueError::Storage(Full))?;
  let second = batch.next().ok_or(IssueError::Storage(Full))?;
  assert_ne!(first, second);
  assert_eq!(batch.next(), None);
  assert_eq!(batch.next(), None);
  Ok(())
}

#[test]
fn running_out_of_space_never_publishes_a_partial_batch() {
  let mut scope = Registry::<1>::EMPTY;
  let attempt = scope.batch::<Job, _, 2>(|bytes| {
    for (field, value) in bytes.chunks_mut(16).zip([1, 2]) {
      field.fill(value);
    }

    Ok::<_, ()>(())
  });
  assert!(matches!(attempt, Err(IssueError::Storage(Full))));
  assert_eq!(
    scope.issue::<Job, _>(|bytes| sample(bytes, 1)),
    Err(IssueError::Collisions)
  );
}

#[test]
fn stream_only_reads_on_demand_and_never_reserves_past_the_request()
-> Result<(), IssueError<(), Full>> {
  use console_core_universally_unique_identifiers::Delivery;
  use core::cell::Cell;

  for (delivery, first_read) in [(Delivery::Immediate, 1), (Delivery::Buffered, 16)] {
    let mut scope = Registry::<33>::EMPTY;
    let draws = Cell::new(0_u8);
    let Ok(mut stream) = scope.stream::<Worker, _>(33, delivery, |bytes| {
      for field in bytes.chunks_mut(16) {
        let value = draws.get().checked_add(1).ok_or(())?;
        field.fill(value);
        draws.set(value);
      }

      Ok(())
    });
    assert_eq!(draws.get(), 0);
    assert!(matches!(stream.next(), Some(Ok(_))));
    assert_eq!(draws.get(), first_read);
    let delivered = stream.collect::<Result<Vec<_>, _>>()?;
    assert_eq!(delivered.len(), 32);
    assert_eq!(draws.get(), 33);
  }

  Ok(())
}

#[test]
fn a_repeating_source_ends_the_stream_after_one_error() {
  use console_core_universally_unique_identifiers::Delivery;

  let mut scope = Registry::<3>::EMPTY;
  let Ok(mut stream) = scope.stream::<Worker, _>(3, Delivery::Immediate, |bytes| {
    bytes.fill(7);
    Ok::<_, ()>(())
  });
  assert!(matches!(stream.next(), Some(Ok(_))));
  assert_eq!(stream.next(), Some(Err(IssueError::Collisions)));
  assert_eq!(stream.next(), None);
}

#[test]
fn cancelling_a_buffered_stream_retires_only_the_chunk_already_read() {
  use console_core_universally_unique_identifiers::Delivery;

  let mut scope = Registry::<17>::EMPTY;

  {
    let Ok(mut stream) = scope.stream::<Worker, _>(32, Delivery::Buffered, |bytes| {
      for (field, value) in bytes.chunks_mut(16).zip(1_u8..=16) {
        field.fill(value);
      }

      Ok::<_, ()>(())
    });
    assert!(matches!(stream.next(), Some(Ok(_))));
  }

  assert_eq!(
    scope.issue::<Job, _>(|bytes| sample(bytes, 16)),
    Err(IssueError::Collisions)
  );
  assert!(matches!(
    scope.issue::<Job, _>(|bytes| sample(bytes, 17)),
    Ok(_)
  ));
}

#[test]
fn buffered_delivery_draws_a_short_final_group_in_one_request() -> Result<(), IssueError<(), Full>>
{
  use console_core_universally_unique_identifiers::Delivery;

  let mut scope = Registry::<19>::EMPTY;
  let mut fields = 1_u8..=19;
  let mut sizes = [256_u16, 48].into_iter();
  let Ok(stream) = scope.stream::<Worker, _>(19, Delivery::Buffered, move |bytes| {
    let size = u16::try_from(bytes.len()).map_err(|_| ())?;
    assert_eq!(sizes.next(), Some(size));

    for field in bytes.chunks_mut(16) {
      let value = fields.next().ok_or(())?;
      field.fill(value);
    }

    Ok(())
  });
  let ids = stream.collect::<Result<Vec<_>, _>>()?;
  assert_eq!(ids.len(), 19);

  for (id, value) in ids.into_iter().zip(1_u8..=19) {
    let expected = Uuid::v4(|bytes| sample(bytes, value));
    assert_eq!(Ok(id), expected);
  }

  assert_eq!(
    scope.issue::<Job, _>(|bytes| sample(bytes, 19)),
    Err(IssueError::Collisions)
  );
  Ok(())
}
