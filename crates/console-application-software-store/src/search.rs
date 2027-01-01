//! Debounces queries and keeps one worker outstanding per package manager.

use console_core_operation_slots::{InsertError, ReplyStatus, SerialOperation};
use console_operating_system_waiting::clock::Instant;
use std::collections::{BTreeMap, BTreeSet};
use std::io;

use console_core_state_machine::deadline::{self, Deadline};
use console_core_state_machine::{
  EffectCollector, EffectDependencies, MultiEffectMachine, Never, Service, SingleEffectMachine,
};
use console_package_manager::catalogue::{Manager, Matches};

use crate::DEBOUNCE;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SearchId(u64);

#[derive(Default)]
pub struct Schedule {
  query: String,
  pending: Pending,
  #[doc = "Keep the last generation for each manager even while its source is disabled."]
  workers: BTreeMap<Manager, SerialOperation>,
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
    self.managers.extend(added);
    self.managers = &self.managers & &active;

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
  fn edit(
    &mut self,
    query: String,
    managers: BTreeSet<Manager>,
    now: Instant,
  ) -> Result<(), Never> {
    for worker in self.workers.values_mut() {
      let Ok(()) = worker.supersede();
    }

    self.query = query;
    let at = match now.checked_add(DEBOUNCE) {
      Some(at) => at,
      None => now,
    };

    self.pending.schedule(managers, at)
  }

  fn sources(
    &mut self,
    active: BTreeSet<Manager>,
    mut added: BTreeSet<Manager>,
    now: Instant,
  ) -> Result<(), Never> {
    match self.query.as_str() {
      "" => added.clear(),
      _ => {}
    }

    for (manager, worker) in &mut self.workers {
      match (active.get(manager), added.get(manager)) {
        (Some(_), None) => {}
        (None, _) | (Some(_), Some(_)) => {
          let Ok(()) = worker.supersede();
        }
      }
    }

    self.pending.sources(active, added, now)
  }

  #[must_use]
  pub fn status(&self) -> Result<super::SearchStatus, Never> {
    use super::SearchStatus;

    match self.pending.managers.len() {
      1.. => return Ok(SearchStatus::Searching),
      0 => {}
    }

    for worker in self.workers.values() {
      let Ok(pending) = worker.pending();

      match pending {
        Some(ReplyStatus::Current) => return Ok(SearchStatus::Searching),
        None | Some(ReplyStatus::Stale) => {}
      }
    }

    Ok(SearchStatus::Ready)
  }

  fn poll(
    &mut self,
    now: Instant,
    effects: &mut impl EffectCollector<Effect>,
  ) -> Result<(), Never> {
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
    effects: &mut impl EffectCollector<Effect>,
  ) -> Result<(), Never> {
    for manager in managers {
      let worker = self.workers.entry(manager).or_default();

      match worker.begin() {
        Ok(generation) => {
          let Ok(()) = effects.offer(Effect::Query {
            manager,
            id: SearchId(generation),
            query: self.query.clone(),
          });
        }
        Err(InsertError::Occupied) => {
          self.pending.managers.extend([manager]);
        }
        Err(InsertError::Exhausted) => {
          let Ok(()) = effects.offer(Effect::Present {
            manager,
            result: Err(Failure::Launch(io::Error::other(
              "Search tickets are exhausted",
            ))),
          });
        }
      }
    }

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

#[doc = "Owner = Software Store catalogue"]
#[doc = "Lifetime = 1 catalogue search session"]
#[doc = "Cost = 1 worker slot per manager and at most one query per idle manager on a due poll"]
#[doc = "Failure = A current query failure is presented for its manager."]
#[doc = "Recovery = Editing, enabling a source or expediting schedules new work."]
#[doc = "Late events = An edited or disabled source can release its worker once without publishing."]
#[doc = "Authorize Initialize by catalogue -> none"]
#[doc = "Authorize Edit by catalogue controls -> none"]
#[doc = "Authorize Sources by catalogue controls -> none"]
#[doc = "Authorize Expedite by catalogue controls -> none"]
#[doc = "Authorize Poll by debounce timer -> Query, Present"]
#[doc = "Authorize Finished by source worker -> Present"]
impl MultiEffectMachine for Search {
  type Input = ();
  type State = Schedule;
  type Request = Request;
  type Effect = Effect;

  fn initialize(
    _input: &(),
    _previous: Option<Schedule>,
    _effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<Schedule, Never> {
    Ok(Schedule::default())
  }

  fn handle(
    mut state: Schedule,
    event: Request,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<Schedule, Never> {
    let Ok(()) = match event {
      Request::Edit {
        query,
        managers,
        now,
      } => state.edit(query, managers, now),
      Request::Sources { active, added, now } => state.sources(active, added, now),
      Request::Expedite(now) => state.pending.expedite(now),
      Request::Poll(now) => state.poll(now, effects),
      Request::Finished {
        manager,
        id,
        now,
        result,
      } => state.finish(
        Completion {
          manager,
          id,
          result,
        },
        now,
        effects,
      ),
    };
    Ok(state)
  }
}

struct Completion {
  manager: Manager,
  id: SearchId,
  result: Result<Matches, Failure>,
}

impl Schedule {
  fn finish(
    &mut self,
    Completion {
      manager,
      id,
      result,
    }: Completion,
    now: Instant,
    effects: &mut impl EffectCollector<Effect>,
  ) -> Result<(), Never> {
    let worker = match self.workers.get_mut(&manager) {
      Some(worker) => worker,
      None => return Ok(()),
    };
    let Ok(completed) = worker.complete(id.0);

    match completed {
      Some(ReplyStatus::Current) => effects.offer(Effect::Present { manager, result }),
      Some(ReplyStatus::Stale) => self.pending.released(manager, now),
      None => Ok(()),
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::SearchStatus;

  fn start(now: Instant) -> io::Result<(Schedule, SearchId)> {
    let Ok(edit) = Search::transition(
      Schedule::default(),
      Request::Edit {
        query: "zen".to_owned(),
        managers: BTreeSet::from([Manager::Aur]),
        now,
      },
    );
    let Ok(ready) = Search::transition(edit.state, Request::Expedite(now));
    poll_aur(ready.state, now)
  }

  fn poll_aur(state: Schedule, now: Instant) -> io::Result<(Schedule, SearchId)> {
    let Ok(turn) = Search::transition(state, Request::Poll(now));

    match turn.effects.as_slice() {
      [
        Effect::Query {
          manager: Manager::Aur,
          id,
          query,
        },
      ] => {
        assert_eq!(query, "zen");
        Ok((turn.state, *id))
      }
      _ => Err(io::Error::other("Expected exactly one AUR search")),
    }
  }

  fn disable(state: Schedule, now: Instant) -> Result<Schedule, Never> {
    let Ok(removed) = Search::transition(
      state,
      Request::Sources {
        active: BTreeSet::new(),
        added: BTreeSet::new(),
        now,
      },
    );
    assert!(removed.effects.is_empty());
    Ok(removed.state)
  }

  fn enable(state: Schedule, now: Instant) -> Result<Schedule, Never> {
    let Ok(added) = Search::transition(
      state,
      Request::Sources {
        active: BTreeSet::from([Manager::Aur]),
        added: BTreeSet::from([Manager::Aur]),
        now,
      },
    );
    assert!(added.effects.is_empty());
    Ok(added.state)
  }

  fn reply(
    id: SearchId,
    now: Instant,
    result: Result<Matches, Failure>,
  ) -> Result<Request, Never> {
    Ok(Request::Finished {
      manager: Manager::Aur,
      id,
      now,
      result,
    })
  }

  #[test]
  fn disabling_a_running_source_immediately_revokes_its_results() -> io::Result<()> {
    let Ok(now) =
      console_operating_system_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time());
    let (state, id) = start(now)?;
    let Ok(disabled) = disable(state, now);
    assert!(disabled.status() == Ok(SearchStatus::Ready));
    let Ok(success) = reply(id, now, Ok(Matches::default()));
    let Ok(late) = Search::transition(disabled, success);
    assert!(late.effects.is_empty());
    let Ok(idle) = Search::transition(late.state, Request::Poll(now));
    assert!(idle.effects.is_empty());
    Ok(())
  }

  #[test]
  fn re_enabling_a_busy_source_waits_for_the_old_reply_but_discards_its_failure() -> io::Result<()>
  {
    let Ok(now) =
      console_operating_system_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time());
    let (state, old) = start(now)?;
    let Ok(disabled) = disable(state, now);
    let Ok(enabled) = enable(disabled, now);
    let Ok(blocked) = Search::transition(enabled, Request::Poll(now));
    assert!(blocked.effects.is_empty());
    assert!(blocked.state.status() == Ok(SearchStatus::Searching));
    let Ok(failure) = reply(old, now, Err(Failure::Search(io::Error::other("old"))));
    let Ok(done) = Search::transition(blocked.state, failure);
    assert!(done.effects.is_empty());
    let (_state, new) = poll_aur(done.state, now)?;
    assert_ne!(old, new);
    Ok(())
  }

  #[test]
  fn re_enabling_a_completed_source_never_reuses_its_attempt() -> io::Result<()> {
    let Ok(now) =
      console_operating_system_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time());
    let (state, old) = start(now)?;
    let Ok(success) = reply(old, now, Ok(Matches::default()));
    let Ok(done) = Search::transition(state, success);
    assert!(matches!(
      done.effects.as_slice(),
      [Effect::Present { result: Ok(_), .. }]
    ));
    let Ok(disabled) = disable(done.state, now);
    let Ok(enabled) = enable(disabled, now);
    let (restarted, new) = poll_aur(enabled, now)?;
    assert_ne!(old, new);
    let Ok(duplicate) = reply(old, now, Ok(Matches::default()));
    let Ok(late) = Search::transition(restarted, duplicate);
    assert!(late.effects.is_empty());
    assert!(late.state.status() == Ok(SearchStatus::Searching));
    let Ok(current) = reply(new, now, Err(Failure::Launch(io::Error::other("refused"))));
    let Ok(failed) = Search::transition(late.state, current);
    assert!(matches!(
      failed.effects.as_slice(),
      [Effect::Present {
        result: Err(Failure::Launch(_)),
        ..
      }]
    ));
    assert!(failed.state.status() == Ok(SearchStatus::Ready));
    let Ok(again) = reply(new, now, Ok(Matches::default()));
    let Ok(ignored) = Search::transition(failed.state, again);
    assert!(ignored.effects.is_empty());
    Ok(())
  }

  #[test]
  fn releasing_a_busy_manager_does_not_skip_debounce_for_a_new_query() -> io::Result<()> {
    let Ok(now) =
      console_operating_system_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time());
    let (state, previous) = start(now)?;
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
    Ok(())
  }

  #[test]
  fn removing_the_last_source_cancels_the_debounce() {
    let Ok(now) =
      console_operating_system_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time());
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
  fn an_old_reply_releases_only_its_manager_and_never_presents_results() -> io::Result<()> {
    let Ok(now) =
      console_operating_system_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time());
    let (state, previous) = start(now)?;
    let Ok(edit) = Search::transition(
      state,
      Request::Edit {
        query: "zen".to_owned(),
        managers: BTreeSet::from([Manager::Aur, Manager::Nix]),
        now,
      },
    );
    let Ok(ready) = Search::transition(edit.state, Request::Expedite(now));
    let Ok(dispatch) = Search::transition(ready.state, Request::Poll(now));
    let nix = match dispatch.effects.as_slice() {
      [
        Effect::Query {
          manager: Manager::Nix,
          id,
          ..
        },
      ] => *id,
      _ => return Err(io::Error::other("Only Nix should be free to start")),
    };
    let Ok(old) = reply(previous, now, Ok(Matches::default()));
    let Ok(done) = Search::transition(dispatch.state, old);
    assert!(done.effects.is_empty());
    let (both_running, current) = poll_aur(done.state, now)?;
    assert_ne!(previous, current);
    let Ok(complete) = reply(current, now, Ok(Matches::default()));
    let Ok(aur) = Search::transition(both_running, complete);
    assert!(matches!(
      aur.effects.as_slice(),
      [Effect::Present {
        manager: Manager::Aur,
        result: Ok(_)
      }]
    ));
    assert!(aur.state.status() == Ok(SearchStatus::Searching));
    let Ok(late) = reply(current, now, Err(Failure::Search(io::Error::other("late"))));
    let Ok(duplicate) = Search::transition(aur.state, late);
    assert!(duplicate.effects.is_empty());
    let Ok(finished) = Search::transition(
      duplicate.state,
      Request::Finished {
        manager: Manager::Nix,
        id: nix,
        now,
        result: Ok(Matches::default()),
      },
    );
    assert!(matches!(
      finished.effects.as_slice(),
      [Effect::Present {
        manager: Manager::Nix,
        result: Ok(_)
      }]
    ));
    assert!(finished.state.status() == Ok(SearchStatus::Ready));
    Ok(())
  }
}
