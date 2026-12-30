use super::*;
use crate::interprocess_communication::OperationIdentifier;
use console_core_state_machine::SingleTransition;

const FIRST: RequestIdentifier = RequestIdentifier(7);
const RETRY: RequestIdentifier = RequestIdentifier(8);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Failure {
  Invalid,
  Denied,
  Revoked,
  Interrupted,
  Damaged,
}

impl From<Damaged> for Failure {
  fn from(_: Damaged) -> Self {
    Self::Damaged
  }
}

type Session = Machine<Failure>;

fn document() -> Result<Document, Failure> {
  let Ok(number) = OperationIdentifier::from_wire(42);
  let operation = number.ok_or(Failure::Invalid)?;
  Ok(Document {
    operation,
    bytes: *b"document",
  })
}

#[test]
fn the_receipt_schema_rejects_an_empty_identifier_with_hidden_bytes() -> Result<(), Failure> {
  let vacant = Record.decode_effect(&[0; 16]).run(&mut ())?;
  assert_eq!(vacant, Store::default());
  let mut store = Store::default();
  let request = document()?;
  let Ok(_commit) = store.commit(request);
  let bytes = Record.encode_effect(&store).run(&mut ())?;
  assert_eq!(Record.decode_effect(&bytes).run(&mut ()), Ok(store));
  let malformed = *b"\0\0\0\0\0\0\0\0document";
  assert_eq!(Record.decode_effect(&malformed).run(&mut ()), Err(Damaged));
  Ok(())
}

fn ignored(state: Session, reply: Completion<Failure>) -> Result<(), Never> {
  let Ok(turn) = Session::handle(state, reply);
  assert_eq!(
    turn,
    SingleTransition {
      state,
      effect: None
    }
  );
  Ok(())
}

#[test]
fn each_barrier_belongs_to_one_phase_and_attempt() -> Result<(), Failure> {
  let value = document()?;
  let Ok((body, selector)) = Image::pair(value);
  let Ok(start) = Session::initialize(&Attempt::Persist(RETRY, value), None);
  assert_eq!(start.effect, Some(BlockRequest::Write(RETRY, body)));

  let Ok(old) = Completion::written(FIRST, Sector::Body, Ok(()));
  let Ok(()) = ignored(start.state, old);
  let Ok(body_written) = Completion::written(RETRY, Sector::Body, Ok(()));
  let Ok(first_barrier) = Session::handle(start.state, body_written);
  assert_eq!(
    first_barrier.effect,
    Some(BlockRequest::Flush(RETRY, Barrier::Body))
  );

  let Ok(late) = Completion::flushed(FIRST, Barrier::Body, Err(Failure::Interrupted));
  let Ok(()) = ignored(first_barrier.state, late);
  let Ok(body_flushed) = Completion::flushed(RETRY, Barrier::Body, Ok(()));
  let Ok(select) = Session::handle(first_barrier.state, body_flushed);
  assert_eq!(select.effect, Some(BlockRequest::Write(RETRY, selector)));

  let Ok(()) = ignored(select.state, body_written);
  let Ok(written) = Completion::written(RETRY, Sector::Selector, Ok(()));
  let Ok(final_barrier) = Session::handle(select.state, written);
  assert_eq!(
    final_barrier.effect,
    Some(BlockRequest::Flush(RETRY, Barrier::Selector))
  );

  let Ok(()) = ignored(final_barrier.state, body_flushed);
  let Ok(flushed) = Completion::flushed(RETRY, Barrier::Selector, Ok(()));
  let Ok(done) = Session::handle(final_barrier.state, flushed);
  assert_eq!(done.state, Machine::Finished(Ok(Outcome::Persisted)));
  assert_eq!(done.effect, None);
  let Ok(()) = ignored(done.state, flushed);

  Ok(())
}

#[test]
fn refusal_or_interruption_at_any_write_boundary_ends_the_attempt() -> Result<(), Failure> {
  let value = document()?;
  let Ok(start) = Session::initialize(&Attempt::Persist(FIRST, value), None);
  let mut state = start.state;

  for (sector, barrier) in [
    (Sector::Body, Barrier::Body),
    (Sector::Selector, Barrier::Selector),
  ] {
    let Ok(failed) = Completion::written(FIRST, sector, Err(Failure::Denied));
    let Ok(stopped) = Session::handle(state, failed);
    assert_eq!(stopped.state, Machine::Finished(Err(Failure::Denied)));
    assert_eq!(stopped.effect, None);
    let Ok(written) = Completion::written(FIRST, sector, Ok(()));
    let Ok(()) = ignored(stopped.state, written);

    let Ok(sync) = Session::handle(state, written);
    let Ok(lost) = Completion::flushed(FIRST, barrier, Err(Failure::Interrupted));
    let Ok(uncertain) = Session::handle(sync.state, lost);
    assert_eq!(
      uncertain.state,
      Machine::Finished(Err(Failure::Interrupted))
    );
    assert_eq!(uncertain.effect, None);
    let Ok(flushed) = Completion::flushed(FIRST, barrier, Ok(()));
    let Ok(()) = ignored(uncertain.state, flushed);
    let Ok(next) = Session::handle(sync.state, flushed);
    state = next.state;
  }

  Ok(())
}

#[test]
fn recovery_waits_for_a_distinct_confirmation_and_preserves_a_revocation() -> Result<(), Failure>
{
  let value = document()?;
  let Ok((body, selector)) = Image::pair(value);
  let mut bytes = [0xff; 512];
  let Ok(()) = selector.encode(&mut bytes);
  let Ok(start) = Session::initialize(&Attempt::Reopen(RETRY), None);
  assert_eq!(
    start.effect,
    Some(BlockRequest::Read(RETRY, Sector::Selector))
  );
  let Ok(selected) = Completion::read(RETRY, Sector::Selector, Ok(&bytes));
  let Ok(read) = Session::handle(start.state, selected);
  assert_eq!(read.effect, Some(BlockRequest::Read(RETRY, Sector::Body)));
  let Ok(()) = body.encode(&mut bytes);
  assert!(bytes.starts_with(b"CONSDOC2*\0\0\0\0\0\0\0document"));

  let Ok(received) = Completion::read(RETRY, Sector::Body, Ok(&bytes));
  let Ok(confirm) = Session::handle(read.state, received);
  assert_eq!(
    confirm.effect,
    Some(BlockRequest::Flush(RETRY, Barrier::Confirmation))
  );
  let Ok(earlier) = Completion::flushed(RETRY, Barrier::Selector, Ok(()));
  let Ok(()) = ignored(confirm.state, earlier);

  let Ok(revoked) = Completion::flushed(RETRY, Barrier::Confirmation, Err(Failure::Revoked));
  let Ok(cancelled) = Session::handle(confirm.state, revoked);
  assert_eq!(cancelled.state, Machine::Finished(Err(Failure::Revoked)));
  assert_eq!(cancelled.effect, None);
  let Ok(confirmed) = Completion::flushed(RETRY, Barrier::Confirmation, Ok(()));
  let Ok(()) = ignored(cancelled.state, confirmed);

  let Ok(done) = Session::handle(confirm.state, confirmed);
  assert_eq!(
    done.state,
    Machine::Finished(Ok(Outcome::Reopened(Some(value))))
  );
  assert_eq!(done.effect, None);
  Ok(())
}

#[test]
fn only_the_vacant_marker_skips_the_body_read() -> Result<(), Failure> {
  let Ok(start) = Session::initialize(&Attempt::Reopen(FIRST), None);
  let Ok(vacant) = Completion::read(FIRST, Sector::Selector, Ok(&VACANT));
  let Ok(empty) = Session::handle(start.state, vacant);
  assert_eq!(empty.state, Machine::Finished(Ok(Outcome::Reopened(None))));
  assert_eq!(empty.effect, None);

  let Ok(torn) = Completion::read(FIRST, Sector::Selector, Ok(&[0; 512]));
  let Ok(read) = Session::handle(start.state, torn);
  assert_eq!(read.effect, Some(BlockRequest::Read(FIRST, Sector::Body)));
  let Ok(lost) = Completion::read(FIRST, Sector::Body, Err(Failure::Interrupted));
  let Ok(stopped) = Session::handle(read.state, lost);
  assert_eq!(stopped.state, Machine::Finished(Err(Failure::Interrupted)));

  let value = document()?;
  let Ok((body, _)) = Image::pair(value);
  let mut bytes = [0; 512];
  let Ok(()) = body.encode(&mut bytes);
  let Ok(found) = Completion::read(FIRST, Sector::Body, Ok(&bytes));
  let Ok(damaged) = Session::handle(read.state, found);
  assert_eq!(damaged.state, Machine::Finished(Err(Failure::Damaged)));
  assert_eq!(damaged.effect, None);
  Ok(())
}

#[test]
fn resuming_an_outstanding_read_never_spends_a_second_request() {
  let Ok(start) = Session::initialize(&Attempt::Reopen(FIRST), None);
  let Ok(saved) = Session::initialize(&Attempt::Reopen(FIRST), Some(start.state));
  assert_eq!(saved.state, start.state);
  assert_eq!(saved.effect, None);

  let Ok(cancelled) = Completion::read(FIRST, Sector::Selector, Err(Failure::Revoked));
  let Ok(stop) = Session::handle(saved.state, cancelled);
  assert_eq!(stop.state, Machine::Finished(Err(Failure::Revoked)));
  assert_eq!(stop.effect, None);

  let Ok(next) = Session::initialize(&Attempt::Reopen(RETRY), None);
  let Ok(late) = Completion::read(FIRST, Sector::Selector, Ok(&VACANT));
  let Ok(()) = ignored(next.state, late);
  let Ok(()) = ignored(stop.state, late);
}

#[test]
fn a_suspended_turn_and_its_reply_keep_no_sector_buffers() {
  assert!(
    core::mem::size_of::<SingleTransition<Session, BlockRequest>>()
      < core::mem::size_of::<block::Sector>()
  );
  assert!(core::mem::size_of::<Completion<Failure>>() < core::mem::size_of::<block::Sector>());
}
