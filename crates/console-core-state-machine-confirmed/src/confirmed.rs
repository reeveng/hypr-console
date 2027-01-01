//! Apply a setting only when it differs from the last confirmed value.
//! The parent supplies a comparison key and a separately owned effect, so
//! neither the key nor the work needs cloning. Use fresh IDs even on retries.
//!
//! Offers while busy are ignored. Re-sample after completion if the desired
//! setting can change in flight. Invalidation (for example a display hotplug)
//! forgets the baseline, but still waits for the old writer to finish.

use core::marker::PhantomData;

use console_core_state_machine_contract::identity::Tagged;
use console_core_state_machine_contract::{
  EffectDependencies, Fit, Never, SingleEffectMachine, SingleTransition,
};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum State<Id, Key> {
  #[default]
  Unknown,
  Current(Key),
  Applying {
    id: Id,
    previous: Option<Key>,
    proposed: Key,
  },
  Invalidated(Id),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
  Applied,
  #[doc = "The attempt made no change, including a rejected submission."]
  Rejected,
  #[doc = "The attempt ended but its effect on the target is unknown."]
  Uncertain,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request<Id, Key, Work> {
  Offer { key: Key, work: Tagged<Id, Work> },
  Finished { id: Id, outcome: Outcome },
  Invalidate,
}

pub struct Confirmed<Id, Key, Work>(PhantomData<(Id, Key, Work)>);

type Turn<Id, Key, Work> = SingleTransition<State<Id, Key>, Tagged<Id, Work>>;

#[doc = "Owner = The setting controller retains one comparison key and one outstanding operation."]
#[doc = "Lifetime = 1 provider attempt until the matching outcome or session teardown"]
#[doc = "Cost = 1 comparison and at most one tagged operation per offer"]
#[doc = "Failure = Rejection preserves the previous key and uncertainty clears it."]
#[doc = "Recovery = Restart unknown and resample with fresh identities after invalidation."]
#[doc = "Late events = Only the pending ID can settle and invalidated replies cannot confirm a key."]
#[doc = "Authorize Initialize by setting controller -> none"]
#[doc = "Authorize Offer by setting controller -> Tagged"]
#[doc = "Authorize Invalidate by device monitor -> none"]
#[doc = "Authorize Finished by setting provider -> none"]
impl<Id: Copy + Eq, Key: Eq, Work: EffectDependencies> SingleEffectMachine
  for Confirmed<Id, Key, Work>
{
  type Input = ();
  type State = State<Id, Key>;
  type Request = Request<Id, Key, Work>;
  type Effect = Tagged<Id, Work>;

  #[doc = "A fresh session must establish what is applied on the current target."]
  fn initialize(_: &(), _: Option<Self::State>) -> Result<Turn<Id, Key, Work>, Never> {
    Ok(SingleTransition {
      state: State::Unknown,
      effect: None,
    })
  }

  fn handle(state: Self::State, request: Self::Request) -> Result<Turn<Id, Key, Work>, Never> {
    let next = match request {
      Request::Offer { key, work } => return offer(state, key, work),
      Request::Invalidate => match state {
        State::Unknown | State::Current(_) => State::Unknown,
        State::Applying { id, .. } | State::Invalidated(id) => State::Invalidated(id),
      },
      Request::Finished { id, outcome } => {
        let Ok(next) = finish(state, id, outcome);
        next
      }
    };

    Ok(SingleTransition {
      state: next,
      effect: None,
    })
  }
}

fn offer<Id: Copy, Key: Eq, Work>(
  state: State<Id, Key>,
  key: Key,
  work: Tagged<Id, Work>,
) -> Result<Turn<Id, Key, Work>, Never> {
  let next = match state {
    State::Unknown => return issue(None, key, work),
    State::Current(current) => {
      let Ok(fit) = Fit::between(&current, &key);

      match fit {
        Fit::Same => State::Current(current),
        Fit::Different => return issue(Some(current), key, work),
      }
    }
    State::Applying { .. } | State::Invalidated(_) => state,
  };

  Ok(SingleTransition {
    state: next,
    effect: None,
  })
}

fn issue<Id: Copy, Key, Work>(
  previous: Option<Key>,
  proposed: Key,
  work: Tagged<Id, Work>,
) -> Result<Turn<Id, Key, Work>, Never> {
  Ok(SingleTransition {
    state: State::Applying {
      id: work.id,
      previous,
      proposed,
    },
    effect: Some(work),
  })
}

fn finish<Id: Copy + Eq, Key>(
  state: State<Id, Key>,
  receipt: Id,
  outcome: Outcome,
) -> Result<State<Id, Key>, Never> {
  let active = match state {
    State::Unknown | State::Current(_) => return Ok(state),
    State::Invalidated(id) | State::Applying { id, .. } => id,
  };

  let Ok(fit) = Fit::between(&active, &receipt);

  match fit {
    Fit::Different => Ok(state),
    Fit::Same => settle(state, outcome),
  }
}

fn settle<Id, Key>(state: State<Id, Key>, outcome: Outcome) -> Result<State<Id, Key>, Never> {
  match state {
    State::Unknown | State::Current(_) => Ok(state),
    State::Invalidated(_) => Ok(State::Unknown),
    State::Applying {
      previous, proposed, ..
    } => applied_value(previous, proposed, outcome),
  }
}

fn applied_value<Id, Key>(
  previous: Option<Key>,
  proposed: Key,
  outcome: Outcome,
) -> Result<State<Id, Key>, Never> {
  Ok(match outcome {
    Outcome::Applied => State::Current(proposed),
    Outcome::Rejected => previous.map_or(State::Unknown, State::Current),
    Outcome::Uncertain => State::Unknown,
  })
}
