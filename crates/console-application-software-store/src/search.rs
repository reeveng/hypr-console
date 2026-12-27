//! Debounces queries and keeps one worker outstanding per package manager.

use console_core_computer_concepts::Equality;
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::time::Instant;

use console_core_state_machine::{EffectDependencies, Machine, Never, Queue, Service};
use console_package_manager::catalogue::{Manager, Matches};

use crate::DEBOUNCE;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SearchId(u64);

#[derive(Default)]
pub struct Schedule {
  query: String,
  id: SearchId,
  pending: Pending,
  running: BTreeMap<Manager, SearchId>,
}

#[doc = "Only the previous query for the same manager can unblock a due query."]
#[derive(Default)]
enum Pending {
  #[default]
  Idle,
  Scheduled(Instant, BTreeSet<Manager>),
  WaitingForWorkers(BTreeSet<Manager>),
}

impl Pending {
  fn schedule(&mut self, managers: BTreeSet<Manager>, at: Instant) -> Result<(), Never> {
    *self = match managers.len() {
      0 => Self::Idle,
      1.. => Self::Scheduled(at, managers),
    };

    Ok(())
  }

  fn sources(
    &mut self,
    active: BTreeSet<Manager>,
    added: BTreeSet<Manager>,
    now: Instant,
  ) -> Result<(), Never> {
    let (at, mut managers) = match std::mem::take(self) {
      Self::Idle => (now, BTreeSet::new()),
      Self::Scheduled(at, managers) => (at, managers),
      Self::WaitingForWorkers(managers) => (now, managers),
    };
    managers.retain(|manager| active.contains(manager));
    managers.extend(added);

    self.schedule(managers, at)
  }

  fn expedite(&mut self, now: Instant) -> Result<(), Never> {
    *self = match std::mem::take(self) {
      Self::Idle => Self::Idle,
      Self::Scheduled(_, managers) | Self::WaitingForWorkers(managers) => {
        Self::Scheduled(now, managers)
      }
    };

    Ok(())
  }

  fn released(&mut self, manager: Manager, now: Instant) -> Result<(), Never> {
    match self {
      Self::WaitingForWorkers(managers) => {
        let ready = managers.get(&manager).map(|_| now);

        match ready {
          Some(at) => self.expedite(at),
          None => Ok(()),
        }
      }
      Self::Idle | Self::Scheduled(..) => Ok(()),
    }
  }
}

impl Schedule {
  #[must_use]
  pub fn status(&self) -> Result<super::SearchStatus, Never> {
    use super::SearchStatus;

    Ok(match self.pending {
      Pending::Idle => self
        .running
        .values()
        .find(|id| **id == self.id)
        .map_or(SearchStatus::Ready, |_| SearchStatus::Searching),
      Pending::Scheduled(..) | Pending::WaitingForWorkers(_) => SearchStatus::Searching,
    })
  }

  fn poll(&mut self, now: Instant, effects: &mut Queue<Effect>) -> Result<(), Never> {
    use std::cmp::Ordering::{Equal, Greater, Less};

    let managers = match &mut self.pending {
      Pending::Scheduled(at, managers) => match now.cmp(at) {
        Equal | Greater => std::mem::take(managers),
        Less => return Ok(()),
      },
      Pending::Idle | Pending::WaitingForWorkers(_) => return Ok(()),
    };

    self.start_available(managers, effects)
  }

  fn start_available(
    &mut self,
    managers: BTreeSet<Manager>,
    effects: &mut Queue<Effect>,
  ) -> Result<(), Never> {
    let mut blocked = BTreeSet::new();

    for manager in managers {
      match self.running.entry(manager) {
        std::collections::btree_map::Entry::Occupied(_) => {
          let _waiting = blocked.insert(manager);
        }
        std::collections::btree_map::Entry::Vacant(slot) => {
          let _ticket = slot.insert(self.id);
          let Ok(()) = effects.offer(Effect::Query {
            manager,
            id: self.id,
            query: self.query.clone(),
          });
        }
      }
    }

    self.pending = match blocked.len() {
      0 => Pending::Idle,
      1.. => Pending::WaitingForWorkers(blocked),
    };

    Ok(())
  }
}

pub enum Failure {
  Launch(io::Error),
  Search(io::Error),
}

pub enum Request {
  Edit {
    query: String,
    managers: BTreeSet<Manager>,
    now: Instant,
  },
  Sources {
    active: BTreeSet<Manager>,
    added: BTreeSet<Manager>,
    now: Instant,
  },
  Expedite(Instant),
  Poll(Instant),
  Finished {
    manager: Manager,
    id: SearchId,
    now: Instant,
    result: Result<Matches, Failure>,
  },
}

pub enum Effect {
  Query {
    manager: Manager,
    id: SearchId,
    query: String,
  },
  Present {
    manager: Manager,
    result: Result<Matches, Failure>,
  },
}

impl EffectDependencies for Effect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Query { .. } => &[Service::Process],
      Self::Present { .. } => &[Service::Display],
    })
  }
}

pub struct Search;

impl Machine for Search {
  type Input = ();
  type State = Schedule;
  type Request = Request;
  type Effect = Effect;

  fn initialize(
    _input: &(),
    _previous: Option<Schedule>,
    _effects: &mut Queue<Effect>,
  ) -> Result<Schedule, Never> {
    Ok(Schedule::default())
  }

  fn handle(
    mut state: Schedule,
    event: Request,
    effects: &mut Queue<Effect>,
  ) -> Result<Schedule, Never> {
    let Ok(()) = match event {
      Request::Edit {
        query,
        managers,
        now,
      } => {
        state.id = SearchId(state.id.0.wrapping_add(1));
        state.query = query;
        let at = match now.checked_add(DEBOUNCE) {
          Some(at) => at,
          None => now,
        };

        state.pending.schedule(managers, at)
      }
      Request::Sources {
        active,
        mut added,
        now,
      } => {
        match state.query.as_str() {
          "" => added.clear(),
          _ => {}
        }

        state.pending.sources(active, added, now)
      }
      Request::Expedite(now) => state.pending.expedite(now),
      Request::Poll(now) => state.poll(now, effects),
      Request::Finished {
        manager,
        id,
        now,
        result,
      } => finish(&mut state, manager, id, now, result, effects),
    };
    Ok(state)
  }
}

fn finish(
  state: &mut Schedule,
  manager: Manager,
  id: SearchId,
  now: Instant,
  result: Result<Matches, Failure>,
  effects: &mut Queue<Effect>,
) -> Result<(), Never> {
  match Equality::from(state.running.get(&manager) == Some(&id)) {
    Equality::Equal => {
      let _removed = state.running.remove(&manager);
    }
    Equality::Unequal => return Ok(()),
  }

  let Ok(()) = state.pending.released(manager, now);

  match Equality::from(state.id == id) {
    Equality::Equal => effects.offer(Effect::Present { manager, result }),
    Equality::Unequal => Ok(()),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn removing_the_last_source_cancels_the_debounce() {
    let Ok(now) =
      console_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time());
    let Ok(edit) = Search::transition(
      Schedule::default(),
      Request::Edit {
        query: "zen".to_owned(),
        managers: BTreeSet::from([Manager::Aur]),
        now,
      },
    );
    let Ok(early) = Search::transition(edit.state, Request::Poll(now));
    assert!(early.effects.is_empty());
    assert!(matches!(early.state.pending, Pending::Scheduled(..)));

    let Ok(removed) = Search::transition(
      early.state,
      Request::Sources {
        active: BTreeSet::new(),
        added: BTreeSet::new(),
        now,
      },
    );
    assert!(matches!(removed.state.pending, Pending::Idle));
    let Ok(added) = Search::transition(
      removed.state,
      Request::Sources {
        active: BTreeSet::from([Manager::Nix]),
        added: BTreeSet::from([Manager::Nix]),
        now,
      },
    );
    let Ok(next) = Search::transition(added.state, Request::Poll(now));
    assert!(matches!(
      next.effects.as_slice(),
      [Effect::Query {
        manager: Manager::Nix,
        ..
      }]
    ));
  }

  #[test]
  fn an_old_reply_releases_only_its_manager_and_never_presents_results() {
    let Ok(now) =
      console_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time());
    let previous = SearchId(1);
    let current = SearchId(2);
    let state = Schedule {
      query: "zen".to_owned(),
      id: current,
      pending: Pending::WaitingForWorkers(BTreeSet::from([Manager::Aur])),
      running: BTreeMap::from([(Manager::Aur, previous), (Manager::Nix, current)]),
    };
    let Ok(done) = Search::transition(
      state,
      Request::Finished {
        manager: Manager::Aur,
        id: previous,
        now,
        result: Ok(Matches::default()),
      },
    );
    assert!(done.effects.is_empty());
    let Ok(next) = Search::transition(done.state, Request::Poll(now));
    assert!(
      matches!(next.effects.as_slice(), [Effect::Query { manager: Manager::Aur, id, query }] if *id == current && query == "zen")
    );
    assert_eq!(next.state.running.get(&Manager::Nix), Some(&current));
    assert_eq!(next.state.running.get(&Manager::Aur), Some(&current));
  }
}
