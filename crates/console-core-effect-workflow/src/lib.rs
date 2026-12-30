//! One recoverable stage per turn. Persist the initial intent before dispatch.
//! Providers recover receipts by operation and stage before reissuing work.
//! A lost checkpoint acknowledgement must be resolved by loading the record again.

#![no_std]
#![forbid(unsafe_code)]

use console_core_effect_persistence::{Failure, Store, Stored, commit, load, next_revision};
pub use console_core_state_machine::identity::Operation;
pub use console_core_state_machine::sequence::{Completion, Issued, Sequence, Stage, State};
use console_core_state_machine::{SingleEffectMachine, portable::Effect};

#[derive(Debug, PartialEq, Eq)]
pub enum Fault<E, D = E> {
  Storage(Failure<E>),
  Dispatch(D),
  MismatchedOperation,
  StaleReply,
}

pub type Progress<S> = State<S, <S as Stage>::Output>;

#[doc = "Use an immutable operation identity and a provider with bounded calls."]
#[doc = "One turn reads once, dispatches at most once and commits at most once."]
#[doc = "A fresh record is written before the first call. Dropping the unrun effect does nothing."]
#[doc = "Dispatch checks live authority and resolves any earlier receipt for this exact stage."]
#[doc = "After a conflict or failure, start a new turn from storage with the original operation."]
#[must_use = "this effect does nothing until it is run"]
pub fn step<S: Stage, P: Store<Operation, Progress<S>>, Work, D>(
  first: Issued<S>,
  dispatch: impl FnOnce(Issued<S>) -> Work,
) -> impl Effect<Progress<S>, Fault<P::Error, D>, P>
where
  S::Output: Copy,
  Work: Effect<Completion<S, S::Reply>, D, P>,
{
  move |provider: &mut P| {
    let key = first.operation;
    let saved = load(&key).run(provider).map_err(Fault::Storage)?;

    match saved {
      None => {
        let Ok(initial) = Sequence::initialize(&first, None);
        commit(&key, None, initial.state)
          .run(provider)
          .map_err(Fault::Storage)?;
        Ok(initial.state)
      }
      Some(stored) => resume(first, stored, dispatch, provider),
    }
  }
}

fn resume<S: Stage, P: Store<Operation, Progress<S>>, Work, D>(
  first: Issued<S>,
  Stored { revision, value }: Stored<Progress<S>>,
  dispatch: impl FnOnce(Issued<S>) -> Work,
  provider: &mut P,
) -> Result<Progress<S>, Fault<P::Error, D>>
where
  S::Output: Copy,
  Work: Effect<Completion<S, S::Reply>, D, P>,
{
  let Ok(restored) = Sequence::initialize(&first, Some(value));
  let request = match restored.state {
    State::MismatchedOperation => return Err(Fault::MismatchedOperation),
    State::Finished(..) => return Ok(restored.state),
    State::Pending(pending) => pending,
  };
  let reply = checked_reply(revision, request, dispatch, provider)?;
  let Ok(next) = Sequence::handle(restored.state, reply);
  commit(&first.operation, Some(revision), next.state)
    .run(provider)
    .map_err(Fault::Storage)?;
  Ok(next.state)
}

fn checked_reply<S: Stage, P: Store<Operation, Progress<S>>, Work, D>(
  revision: u64,
  request: Issued<S>,
  dispatch: impl FnOnce(Issued<S>) -> Work,
  provider: &mut P,
) -> Result<Completion<S, S::Reply>, Fault<P::Error, D>>
where
  S::Output: Copy,
  Work: Effect<Completion<S, S::Reply>, D, P>,
{
  let _available = next_revision(Some(revision)).map_err(Fault::Storage)?;
  let reply = dispatch(request).run(provider).map_err(Fault::Dispatch)?;
  (reply.request == request)
    .then_some(reply)
    .ok_or(Fault::StaleReply)
}
