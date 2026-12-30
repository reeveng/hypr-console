//! One immutable revision. The selector is the only publication point.
//! Interrupted body writes are invisible. A torn selector or a mismatched
//! body is damage and must never be treated as permission to overwrite it.
//! Reopening must confirm even a selector left visible by an interrupted flush.
//!
//! The synchronous adapter drives [Machine] with an exclusive device borrow.
//! A scheduled filesystem owner can instead initialize one [Attempt], submit
//! each [BlockRequest] through its authorized volume endpoint, then pass the
//! corresponding [Completion] to [Machine::handle]. Every attempt needs a
//! fresh identifier in the endpoint's lifetime. Only [Machine::Finished]
//! settles the attempt. A pending turn without an effect is still waiting
//! for the original request. The transport owns its credit until retirement.

mod format;
mod machine;
mod record;

pub use format::VACANT;
pub use machine::{
  Attempt, Barrier, BlockRequest, Completion, Machine, Outcome, Pending, Sector,
};
pub use record::{Image, Record};

use crate::interprocess_communication::document_store::{
  Commit, Document, Publication, Recovery, Store, publish, reopen,
};
use crate::interprocess_communication::{RequestIdentifier, block};
use console_core_checksums::fnv1a;
use console_core_effect::channel_schema::{Equivalence, Schema};
use console_core_never::Never;
use console_core_state_machine::{SingleEffectMachine, portable::Effect};
use console_program_contract::services::storage::{
  BlockDevice, BlockReading, BlockSynchronization, flush, read_blocks, write_blocks,
};

#[doc = "Each synchronous borrow has its own reply scope. No completion can escape it."]
const LOCAL: RequestIdentifier = RequestIdentifier(1);

pub struct Volume<D>(pub D);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Damaged;

impl<D> Recovery for Volume<D>
where
  D: BlockReading + BlockSynchronization<Error = <D as BlockReading>::Error>,
  <D as BlockReading>::Error: From<Damaged>,
{
  type Error = <D as BlockReading>::Error;

  fn reopen(&mut self) -> Result<Option<Document>, Self::Error> {
    let state = Machine::program(Attempt::Reopen(LOCAL), None, 3, recover)
      .run(&mut self.0)
      .map_err(|_| Self::Error::from(Damaged))?;

    match state {
      Machine::Finished(Ok(Outcome::Reopened(document))) => Ok(document),
      Machine::Finished(Err(error)) => Err(error),
      Machine::Pending(_) | Machine::Finished(Ok(Outcome::Persisted)) => {
        Err(Self::Error::from(Damaged))
      }
    }
  }
}

impl<D: BlockDevice> Publication for Volume<D>
where
  <D as BlockReading>::Error: From<Damaged>,
{
  fn persist(&mut self, document: Document) -> Result<(), Self::Error> {
    let state = Machine::program(Attempt::Persist(LOCAL, document), None, 4, perform)
      .run(&mut self.0)
      .map_err(|_| Self::Error::from(Damaged))?;

    match state {
      Machine::Finished(Ok(Outcome::Persisted)) => Ok(()),
      Machine::Finished(Err(error)) => Err(error),
      Machine::Pending(_) | Machine::Finished(Ok(Outcome::Reopened(_))) => {
        Err(Self::Error::from(Damaged))
      }
    }
  }
}

#[must_use = "perform one block request on a read and synchronization grant"]
fn recover<D, E>(request: BlockRequest) -> impl Effect<Completion<E>, Never, D>
where
  D: BlockReading<Error = E> + BlockSynchronization<Error = E>,
  E: From<Damaged>,
{
  move |device: &mut D| match request {
    BlockRequest::Read(attempt, sector) => {
      let Ok(block) = sector.block();
      let mut bytes = [0; 512];
      let result = read_blocks(block, &mut bytes).run(device);
      Completion::read(attempt, sector, result.map(|()| &bytes))
    }
    BlockRequest::Flush(attempt, barrier) => {
      let result = flush().run(device);
      Completion::flushed(attempt, barrier, result)
    }
    BlockRequest::Write(attempt, image) => {
      let Ok(sector) = image.sector();
      Completion::written(attempt, sector, Err(E::from(Damaged)))
    }
  }
}

#[must_use = "run one authorized transfer and feed its completion back to the same attempt"]
pub fn perform<D, E>(request: BlockRequest) -> impl Effect<Completion<E>, Never, D>
where
  D: BlockDevice + BlockReading<Error = E>,
  E: From<Damaged>,
{
  move |device: &mut D| match request {
    BlockRequest::Read(_, _) | BlockRequest::Flush(_, _) => recover(request).run(device),
    BlockRequest::Write(attempt, image) => {
      let Ok(sector) = image.sector();
      let Ok(block) = sector.block();
      let mut bytes = [0; 512];
      let Ok(()) = image.encode(&mut bytes);
      let result = write_blocks(block, &bytes).run(device);
      Completion::written(attempt, sector, result)
    }
  }
}

#[must_use = "compare the confirmed slot with the retained version"]
pub fn verify<P: Recovery>(expected: &[u8]) -> impl Effect<(), P::Error, P>
where
  P::Error: From<Damaged>,
{
  move |slot: &mut P| {
    let store = reopen().run(slot)?;
    let bytes = <&[u8; 16]>::try_from(expected).map_err(|_| Damaged)?;
    let retained = Record.decode_effect(bytes).run(&mut ())?;
    let relation = Record.equivalent(&store, &retained)?;

    match relation {
      Equivalence::Equal => Ok(()),
      Equivalence::Different => Err(P::Error::from(Damaged)),
    }
  }
}

#[doc = r"One accepted request owns both the durable slot and its retained copy.
Only an acknowledged publication or a reconciled retry may update the
copy. A retained receipt cannot authorize a second write after media loss."]
#[must_use = "run with the exclusive publication slot"]
pub fn submit<P: Publication>(
  request: Document,
  retained: [u8; 16],
) -> impl Effect<(Commit, [u8; 16]), P::Error, P>
where
  P::Error: From<Damaged>,
{
  move |slot: &mut P| {
    let mut store = Record.decode_effect(&retained).run(&mut ())?;
    let Ok(expected) = store.commit(request);

    match expected {
      Commit::Conflict => Ok((Commit::Conflict, retained)),
      Commit::Recovered => {
        verify(&retained).run(slot)?;
        Ok((Commit::Recovered, retained))
      }
      Commit::Published => {
        let result = publish(request).run(slot)?;

        match result {
          Commit::Conflict => Err(P::Error::from(Damaged)),
          outcome @ (Commit::Published | Commit::Recovered) => {
            let record = Record.encode_effect(&store).run(&mut ())?;
            Ok((outcome, record))
          }
        }
      }
    }
  }
}

#[doc = r"The scheduler-only experiment has a volatile slot and no disk grant."]
pub fn submit_volatile(request: Document, record: &mut [u8; 16]) -> Result<Commit, Never> {
  let Ok(mut store) = Store::recover(*record);
  let Ok(outcome) = store.commit(request);

  match outcome {
    Commit::Published => {
      let Ok(next) = store.record();
      *record = next;
    }
    Commit::Conflict | Commit::Recovered => {}
  }

  Ok(outcome)
}

#[cfg(test)]
mod tests;
