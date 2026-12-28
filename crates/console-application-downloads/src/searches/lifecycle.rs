//! Search replies are routed by tab and search ID. Process handles stay with
//! the interpreter, which cancels and reaps them when the card closes.

use std::collections::{BTreeMap, btree_map::Entry};

use console_actor::Actor;
use console_core_state_machine::{EffectDependencies, Machine, Never, Queue, Service};

use crate::looking::Looked;
use crate::standing::{Downloads, SearchFailure, SearchId};
use crate::store::Kind;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Key {
  pub(super) tab: u32,
  pub(super) id: SearchId,
}

pub(super) struct Destination {
  pub(super) panel: Actor<Downloads>,
  pub(super) kind: Kind,
}

enum Status {
  Running,
  Cancelling,
}

pub(super) struct Pending {
  destination: Destination,
  status: Status,
}

pub(super) enum State {
  Open(BTreeMap<Key, Pending>),
  Closed,
}

pub(super) enum Request {
  Start {
    key: Key,
    destination: Destination,
    word: String,
  },
  Cancel(Key),
  Finished {
    key: Key,
    result: Result<Looked, SearchFailure>,
  },
  Close,
}

pub(super) enum Effect {
  Launch {
    key: Key,
    kind: Kind,
    word: String,
  },
  Interrupt(Key),
  Publish {
    key: Key,
    destination: Destination,
    result: Result<Looked, SearchFailure>,
  },
  ReapAll,
}

impl EffectDependencies for Effect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Launch { .. } | Self::Interrupt(_) | Self::ReapAll => &[Service::Process],
      Self::Publish { .. } => &[],
    })
  }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Permission {
  Launch(Key, Kind),
  Interrupt(Key),
  Publish(Key, Kind),
  ReapAll,
  None,
}

impl Permission {
  pub(super) fn for_request(state: &State, input: &Request) -> Result<Self, Never> {
    Ok(match (state, input) {
      (State::Closed, _) => Self::None,
      (State::Open(_), Request::Close) => Self::ReapAll,
      (
        State::Open(pending),
        Request::Start {
          key, destination, ..
        },
      ) => pending
        .get(key)
        .map_or(Self::Launch(*key, destination.kind), |_| Self::None),
      (State::Open(pending), Request::Cancel(key)) => {
        let Ok(permission) = Self::interrupt_pending_job(pending, key);
        permission
      }
      (State::Open(pending), Request::Finished { key, .. }) => {
        let Ok(permission) = Self::for_request_pending(pending, key);
        permission
      }
    })
  }

  fn interrupt_pending_job(
    pending: &BTreeMap<Key, Pending>,
    key: &Key,
  ) -> Result<Permission, Never> {
    Ok(match pending.get(key) {
      Some(Pending {
        status: Status::Running,
        ..
      }) => Self::Interrupt(*key),
      Some(Pending {
        status: Status::Cancelling,
        ..
      })
      | None => Self::None,
    })
  }

  fn for_request_pending(
    pending: &BTreeMap<Key, Pending>,
    key: &Key,
  ) -> Result<Permission, Never> {
    Ok(match pending.get(key) {
      Some(job) => Self::Publish(*key, job.destination.kind),
      None => Self::None,
    })
  }

  pub(super) fn check(&self, state: &State, effect: &Effect) -> Result<(), Denied> {
    let required = match (state, effect) {
      (State::Closed, Effect::ReapAll) => Self::ReapAll,
      (State::Open(pending), Effect::Launch { key, kind, .. }) => {
        Self::check_launch(pending, key, kind)?;

        Self::Launch(*key, *kind)
      }
      (State::Open(pending), Effect::Interrupt(key)) => {
        let job = pending.get(key).ok_or(Denied)?;

        match job.status {
          Status::Cancelling => Self::Interrupt(*key),
          Status::Running => return Err(Denied),
        }
      }
      (
        State::Open(pending),
        Effect::Publish {
          key, destination, ..
        },
      ) => {
        pending.get(key).is_none().then_some(()).ok_or(Denied)?;

        Self::Publish(*key, destination.kind)
      }
      (State::Closed, _) | (State::Open(_), Effect::ReapAll) => return Err(Denied),
    };

    (self == &required).then_some(()).ok_or(Denied)
  }

  fn check_launch(
    pending: &BTreeMap<Key, Pending>,
    key: &Key,
    kind: &Kind,
  ) -> Result<(), Denied> {
    let job = pending.get(key).ok_or(Denied)?;

    match job.status {
      Status::Running => (job.destination.kind == *kind)
        .then_some(())
        .ok_or(Denied)?,
      Status::Cancelling => return Err(Denied),
    }

    Ok(())
  }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Denied;

pub(super) struct Lifecycle;

impl Machine for Lifecycle {
  type Input = ();
  type State = State;
  type Request = Request;
  type Effect = Effect;

  fn initialize(
    _input: &(),
    _previous: Option<State>,
    _effects: &mut Queue<Effect>,
  ) -> Result<State, Never> {
    Ok(State::Open(BTreeMap::new()))
  }

  fn handle(state: State, request: Request, effects: &mut Queue<Effect>) -> Result<State, Never> {
    match (state, request) {
      (State::Closed, _) => Ok(State::Closed),
      (State::Open(_), Request::Close) => {
        let Ok(()) = effects.offer(Effect::ReapAll);

        Ok(State::Closed)
      }
      (State::Open(mut pending), input) => {
        let Ok(effect) = update(&mut pending, input);
        let Ok(()) = effects.offer_all(effect);

        Ok(State::Open(pending))
      }
    }
  }
}

fn update(
  pending: &mut BTreeMap<Key, Pending>,
  request: Request,
) -> Result<Option<Effect>, Never> {
  Ok(match request {
    Request::Start {
      key,
      destination,
      word,
    } => match pending.entry(key) {
      Entry::Occupied(_) => None,
      Entry::Vacant(entry) => {
        let kind = destination.kind;
        entry.insert(Pending {
          destination,
          status: Status::Running,
        });

        Some(Effect::Launch { key, kind, word })
      }
    },
    Request::Cancel(key) => {
      let Ok(selected_pending) = update_pending(pending, key);
      selected_pending
    }
    Request::Finished { key, result } => pending.remove(&key).map(|job| Effect::Publish {
      key,
      destination: job.destination,
      result,
    }),
    Request::Close => None,
  })
}

fn update_pending(
  pending: &mut BTreeMap<Key, Pending>,
  key: Key,
) -> Result<Option<Effect>, Never> {
  Ok(match pending.get_mut(&key) {
    Some(Pending {
      status: status @ Status::Running,
      ..
    }) => {
      *status = Status::Cancelling;

      Some(Effect::Interrupt(key))
    }
    Some(Pending {
      status: Status::Cancelling,
      ..
    })
    | None => None,
  })
}
