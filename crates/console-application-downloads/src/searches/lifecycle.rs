//! Search replies are routed by tab and search ID. Process handles stay with
//! the interpreter, which cancels and reaps them when the card closes.

use std::collections::{BTreeMap, btree_map::Entry};

use console_core_concurrency_actors::Actor;
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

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
      Self::Publish { .. } => &[Service::FileSystem, Service::Panels],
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
      (State::Open(pending), _) => Self::required(pending, effect)?,
      (State::Closed, _) => return Err(Denied),
    };

    (self == &required).then_some(()).ok_or(Denied)
  }

  fn required(pending: &BTreeMap<Key, Pending>, effect: &Effect) -> Result<Self, Denied> {
    match effect {
      Effect::Launch { key, kind, .. } => Self::check_launch(pending, key, kind),
      Effect::Interrupt(key) => Self::check_interrupt(pending, key),
      Effect::Publish {
        key, destination, ..
      } => pending
        .get(key)
        .is_none()
        .then_some(Self::Publish(*key, destination.kind))
        .ok_or(Denied),
      Effect::ReapAll => Err(Denied),
    }
  }

  fn check_interrupt(pending: &BTreeMap<Key, Pending>, key: &Key) -> Result<Self, Denied> {
    let job = pending.get(key).ok_or(Denied)?;

    match job.status {
      Status::Cancelling => Ok(Self::Interrupt(*key)),
      Status::Running => Err(Denied),
    }
  }

  fn check_launch(
    pending: &BTreeMap<Key, Pending>,
    key: &Key,
    kind: &Kind,
  ) -> Result<Self, Denied> {
    let job = pending.get(key).ok_or(Denied)?;

    match job.status {
      Status::Running => (job.destination.kind == *kind)
        .then_some(())
        .ok_or(Denied)?,
      Status::Cancelling => return Err(Denied),
    }

    Ok(Self::Launch(*key, *kind))
  }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Denied;

pub(super) struct Lifecycle;

#[doc = "Owner = Download search worker"]
#[doc = "Lifetime = 1 search owner session"]
#[doc = "Cost = 1 pending job per tab and search identifier"]
#[doc = "Failure = Launch failures return through Finished."]
#[doc = "Recovery = Cancel the active process or close and reap all children."]
#[doc = "Late events = Only registered completions publish. Closed workers ignore later requests."]
#[doc = "Authorize Initialize by search owner -> none"]
#[doc = "Authorize Start by search coordinator -> Launch"]
#[doc = "Authorize Cancel by search coordinator -> Interrupt"]
#[doc = "Authorize Finished by process observer -> Publish"]
#[doc = "Authorize Close by search owner -> ReapAll"]
impl SingleEffectMachine for Lifecycle {
  type Input = ();
  type State = State;
  type Request = Request;
  type Effect = Effect;

  fn initialize(
    _input: &(),
    _previous: Option<State>,
  ) -> Result<SingleTransition<State, Effect>, Never> {
    Ok(SingleTransition {
      state: State::Open(BTreeMap::new()),
      effect: None,
    })
  }

  fn handle(state: State, request: Request) -> Result<SingleTransition<State, Effect>, Never> {
    let (next, effect) = match (state, request) {
      (State::Closed, _) => (State::Closed, None),
      (State::Open(_), Request::Close) => (State::Closed, Some(Effect::ReapAll)),
      (State::Open(mut pending), input) => {
        let Ok(work) = update(&mut pending, input);
        (State::Open(pending), work)
      }
    };

    Ok(SingleTransition {
      state: next,
      effect,
    })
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
    } => return start_pending(pending, key, destination, word),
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

fn start_pending(
  pending: &mut BTreeMap<Key, Pending>,
  key: Key,
  destination: Destination,
  word: String,
) -> Result<Option<Effect>, Never> {
  Ok(match pending.entry(key) {
    Entry::Occupied(_) => None,
    Entry::Vacant(entry) => {
      let kind = destination.kind;
      entry.insert(Pending {
        destination,
        status: Status::Running,
      });
      Some(Effect::Launch { key, kind, word })
    }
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
