//! Debounces queries and keeps one worker outstanding per package manager.

use console_core_computer_concepts::Equality;
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::time::Instant;

use console_core_state_machine::deadline::{self, Deadline};
use console_core_state_machine::{
  EffectDependencies, Machine, Never, Queue, Service, SingleEffectMachine,
};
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

#[derive(Clone, Copy)]
struct Dispatch;

impl EffectDependencies for Dispatch {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[])
  }
}

#[doc = "An unarmed set waits for its busy workers. An empty set has no work."]
#[derive(Default)]
struct Pending {
  managers: BTreeSet<Manager>,
  timer: Deadline<Instant, Dispatch>,
}

impl Pending {
  fn schedule(&mut self, managers: BTreeSet<Manager>, at: Instant) -> Result<(), Never> {
    self.managers = managers;
    self.expedite(at)
  }

  fn sources(
    &mut self,
    active: BTreeSet<Manager>,
    added: BTreeSet<Manager>,
    now: Instant,
  ) -> Result<(), Never> {
    let Ok(due) = self.timer.due();
    let at = match due {
      Some(at) => *at,
      None => now,
    };
    self.managers.retain(|manager| active.contains(manager));
    self.managers.extend(added);

    self.expedite(at)
  }

  fn expedite(&mut self, at: Instant) -> Result<(), Never> {
    let request = match self.managers.len() {
      0 => deadline::Request::Cancel,
      1.. => deadline::Request::Arm { at, work: Dispatch },
    };
    let Ok(_) = self.timer.observe(request);
    Ok(())
  }

  fn released(&mut self, manager: Manager, now: Instant) -> Result<(), Never> {
    let Ok(due) = self.timer.due();

    match (due, self.managers.get(&manager)) {
      (None, Some(_)) => self.expedite(now),
      (Some(_), _) | (None, None) => Ok(()),
    }
  }
}

impl Schedule {
  #[must_use]
  pub fn status(&self) -> Result<super::SearchStatus, Never> {
    use super::SearchStatus;

    Ok(match self.pending.managers.len() {
      0 => self
        .running
        .values()
        .find(|id| **id == self.id)
        .map_or(SearchStatus::Ready, |_| SearchStatus::Searching),
      1.. => SearchStatus::Searching,
    })
  }

  fn poll(&mut self, now: Instant, effects: &mut Queue<Effect>) -> Result<(), Never> {
    let Ok(due) = self.pending.timer.observe(deadline::Request::Poll(now));

    match due {
      Some(Dispatch) => {
        let managers = std::mem::take(&mut self.pending.managers);
        self.start_available(managers, effects)
      }
      None => Ok(()),
    }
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

    self.pending.managers = blocked;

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
        let Ok(()) = Self::handle_sources(&state, &mut added);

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

impl Search {
  fn handle_sources(state: &Schedule, added: &mut BTreeSet<Manager>) -> Result<(), Never> {
    match state.query.as_str() {
      "" => added.clear(),
      _ => {}
    }

    Ok(())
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
  fn releasing_a_busy_manager_does_not_skip_debounce_for_a_new_query() {
    let Ok(now) =
      console_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time());
    let previous = SearchId(1);
    let state = Schedule {
      id: previous,
      running: BTreeMap::from([(Manager::Aur, previous)]),
      ..Schedule::default()
    };
    let Ok(edit) = Search::transition(
      state,
      Request::Edit {
        query: "new".to_owned(),
        managers: BTreeSet::from([Manager::Aur]),
        now,
      },
    );
    let Ok(done) = Search::transition(
      edit.state,
      Request::Finished {
        manager: Manager::Aur,
        id: previous,
        now,
        result: Ok(Matches::default()),
      },
    );
    assert!(done.effects.is_empty());
    let Ok(early) = Search::transition(done.state, Request::Poll(now));
    assert!(early.effects.is_empty());
    assert_eq!(
      early.state.pending.timer.due(),
      Ok(now.checked_add(DEBOUNCE).as_ref())
    );
  }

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
    assert!(matches!(early.state.pending.timer, Deadline::Armed { .. }));

    let Ok(removed) = Search::transition(
      early.state,
      Request::Sources {
        active: BTreeSet::new(),
        added: BTreeSet::new(),
        now,
      },
    );
    assert!(removed.state.pending.managers.is_empty());
    assert_eq!(removed.state.pending.timer.due(), Ok(None));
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
      pending: Pending {
        managers: BTreeSet::from([Manager::Aur]),
        timer: Deadline::Idle,
      },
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
      matches!(next.effects.as_slice(), [Effect::Query { manager: Manager::Aur, id, query }] if (*id, query.as_str()) == (current, "zen"))
    );
    assert_eq!(next.state.running.get(&Manager::Nix), Some(&current));
    assert_eq!(next.state.running.get(&Manager::Aur), Some(&current));
  }
}
