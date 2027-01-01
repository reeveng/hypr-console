//! Two independent block reads. The driver admits the batch together and
//! feeds back each completion as it arrives. Slots belong to this batch until
//! the transport has retired it.

use console_core_state_machine::pair::{Completions, DuplicateCompletion};
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

pub use console_core_state_machine::pair::Slot;

pub mod recovery;
pub mod split_queue;

#[derive(Clone, Copy)]
pub struct Sectors {
  pub first: u64,
  pub second: u64,
}

pub struct Batch;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockError {
  Completion,
  Device,
  Timeout,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
  Submitting,
  Reading(Completions),
  Complete,
  Failed(BlockError),
}

pub enum Request {
  Submitted,
  Received(Slot),
  Failed(BlockError),
}

pub struct Read(pub Sectors);

impl EffectDependencies for Read {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::BlockDevice])
  }
}

#[doc = "Owner = The block driver reserves both read slots for the batch."]
#[doc = "Lifetime = 1 batch through the second distinct completion or driver failure"]
#[doc = "Cost = 2 sectors in one read effect"]
#[doc = "Failure = A submission, device or timeout fault ends the batch without resubmission."]
#[doc = "Recovery = Retire both transport slots before starting another batch."]
#[doc = "Late events = Duplicate replies cannot count twice and terminal batches ignore later reports."]
#[doc = "Authorize Initialize by driver admitting both sectors -> Read"]
#[doc = "Authorize Submitted by transport -> none"]
#[doc = "Authorize Received by transport owning the batch slot -> none"]
#[doc = "Authorize Failed by transport or driver deadline -> none"]
impl SingleEffectMachine for Batch {
  type Input = Sectors;
  type State = State;
  type Request = Request;
  type Effect = Read;

  fn initialize(
    sectors: &Sectors,
    _: Option<State>,
  ) -> Result<SingleTransition<State, Read>, Never> {
    Ok(SingleTransition {
      state: State::Submitting,
      effect: Some(Read(*sectors)),
    })
  }

  fn handle(state: State, request: Request) -> Result<SingleTransition<State, Read>, Never> {
    let next = match (state, request) {
      (State::Submitting, Request::Submitted) => State::Reading(Completions::Waiting),
      (State::Reading(completed), Request::Received(slot)) => {
        let Ok(selected_record) = Self::handle_record(completed, slot);
        selected_record
      }
      (State::Submitting | State::Reading(_), Request::Failed(fault)) => State::Failed(fault),
      (State::Submitting, Request::Received(_)) => State::Submitting,
      (State::Reading(completed), Request::Submitted) => State::Reading(completed),
      (
        terminal @ (State::Complete | State::Failed(_)),
        Request::Submitted | Request::Received(_) | Request::Failed(_),
      ) => terminal,
    };

    Ok(SingleTransition {
      state: next,
      effect: None,
    })
  }
}

impl Batch {
  fn handle_record(completed: Completions, slot: Slot) -> Result<State, Never> {
    Ok(match completed.record(slot) {
      Ok(Completions::Both) => State::Complete,
      Ok(recorded) => State::Reading(recorded),
      Err(DuplicateCompletion) => State::Reading(completed),
    })
  }
}

#[cfg(kani)]
#[path = "../proofs/block.rs"]
mod proofs;

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn both_read_completions_are_required_and_their_order_does_not_change_the_result() {
    let input = Sectors {
      first: 0,
      second: 1,
    };

    for order in [[Slot::First, Slot::Second], [Slot::Second, Slot::First]] {
      let Ok(start) = Batch::initialize(&input, None);
      assert_eq!(
        start.effect.map(|Read(pair)| (pair.first, pair.second)),
        Some((0, 1))
      );
      let Ok(submitted) = Batch::handle(start.state, Request::Submitted);
      let [earlier, later] = order;
      let expected = match earlier {
        Slot::First => State::Reading(Completions::First),
        Slot::Second => State::Reading(Completions::Second),
      };
      let Ok(half) = Batch::handle(submitted.state, Request::Received(earlier));
      let Ok(duplicate) = Batch::handle(half.state, Request::Received(earlier));
      assert_eq!(duplicate.state, expected);
      let Ok(complete) = Batch::handle(duplicate.state, Request::Received(later));
      assert_eq!(complete.state, State::Complete);
      assert_eq!(
        complete.effect.map(|Read(pair)| (pair.first, pair.second)),
        None
      );
    }
  }
}
