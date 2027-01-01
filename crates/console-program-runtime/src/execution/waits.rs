//! Own the registrations for one program run. The same transition chooses
//! the next wake for a live platform and a scripted one. Only the driver
//! reads time, blocks for an arrival, or invokes a timer callback.

use alloc::collections::{BTreeMap, BTreeSet, btree_map::Entry};
use console_core_iteration::reject::*;
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use console_program_contract::{Elapsed, EventGroup, Timer};
use core::cmp::Ordering;

use crate::Subscribed;

type Key = (&'static str, Elapsed);

#[derive(Default)]
pub(super) struct Waits {
  groups: BTreeSet<EventGroup>,
  by_timer: BTreeMap<Key, Elapsed>,
  by_deadline: BTreeMap<(Elapsed, Key), Cadence>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Cadence {
  Once,
  Repeating,
}

pub(super) enum Request {
  Schedule {
    timer: Timer,
    cadence: Cadence,
    now: Elapsed,
  },
  Cancel(Timer),
  Subscribe(EventGroup),
  Unsubscribe(EventGroup),
  Poll {
    now: Elapsed,
    mode: Mode,
  },
}

pub(super) enum Mode {
  Busy,
  Idle {
    cutoff: Option<Elapsed>,
    platform: Subscribed,
    jobs: Subscribed,
  },
}

#[derive(Debug, Eq, PartialEq)]
pub(super) enum Action {
  InvalidTimer(Timer),
  Tick(Timer, Elapsed),
  Receive(Option<Elapsed>),
  Disconnect,
}

impl EffectDependencies for Action {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::InvalidTimer(_) | Self::Disconnect => &[],
      Self::Tick(..) => &[Service::Clock],
      Self::Receive(Some(_)) => &[Service::Events, Service::Clock],
      Self::Receive(None) => &[Service::Events],
    })
  }
}

#[doc = "Owner = Each program execution owns its subscriptions and both timer indexes."]
#[doc = "Lifetime = 1 run, ending on exit or a platform or execution failure."]
#[doc = "Cost = 2 keys per timer, 1 per event group, logarithmic updates and at most 1 action per turn."]
#[doc = "Failure = An invalid interval reserves nothing. Failed waits and ticks end the run."]
#[doc = "Recovery = A new platform run starts empty and the program subscribes again."]
#[doc = "Late events = Poll checks the earliest live deadline. Cancel removes both keys before any later wake."]
#[doc = "Authorize Initialize by execution driver -> none"]
#[doc = "Authorize Schedule by program timer subscription -> InvalidTimer"]
#[doc = "Authorize Cancel by program timer removal -> none"]
#[doc = "Authorize Subscribe by program event subscription -> none"]
#[doc = "Authorize Unsubscribe by program event removal -> none"]
#[doc = "Authorize Poll by execution driver -> Tick, Receive, Disconnect"]
impl SingleEffectMachine for Waits {
  type Input = ();
  type State = Self;
  type Request = Request;
  type Effect = Action;

  fn initialize(
    _: &(),
    _previous: Option<Self>,
  ) -> Result<SingleTransition<Self, Action>, Never> {
    Ok(SingleTransition {
      state: Self::default(),
      effect: None,
    })
  }

  fn handle(mut state: Self, request: Request) -> Result<SingleTransition<Self, Action>, Never> {
    let effect = match request {
      Request::Schedule {
        timer,
        cadence,
        now,
      } => {
        let Ok(refusal) = state.schedule(timer, cadence, now);
        refusal
      }
      Request::Cancel(timer) => {
        let Ok(()) = state.cancel((timer.name, timer.interval));
        None
      }
      Request::Subscribe(group) => {
        let _added = state.groups.insert(group);
        None
      }
      Request::Unsubscribe(group) => {
        let _removed = state.groups.remove(&group);
        None
      }
      Request::Poll { now, mode } => {
        let Ok(next) = state.poll(now, mode);
        next
      }
    };
    Ok(SingleTransition { state, effect })
  }
}

impl Waits {
  fn schedule(
    &mut self,
    timer: Timer,
    cadence: Cadence,
    now: Elapsed,
  ) -> Result<Option<Action>, Never> {
    let key = (timer.name, timer.interval);
    let entry = match self.by_timer.entry(key) {
      Entry::Occupied(_) => return Ok(None),
      Entry::Vacant(entry) => entry,
    };
    let due = match now
      .checked_add(timer.interval)
      .reject(|_| timer.interval.is_zero())
    {
      Some(due) => due,
      None => return Ok(Some(Action::InvalidTimer(timer))),
    };

    let _registered = entry.insert(due);
    let _previous = self.by_deadline.insert((due, key), cadence);
    Ok(None)
  }

  fn cancel(&mut self, key: Key) -> Result<(), Never> {
    match self.by_timer.remove(&key) {
      Some(due) => {
        let _removed = self.by_deadline.remove(&(due, key));
      }
      None => {}
    }

    Ok(())
  }

  fn poll(&mut self, now: Elapsed, mode: Mode) -> Result<Option<Action>, Never> {
    let (&(due, key), &cadence) = match self.by_deadline.first_key_value() {
      Some(first) => first,
      None => return self.early(mode, None),
    };

    match now.cmp(&due) {
      Ordering::Less => self.early(mode, Some(due)),
      Ordering::Equal | Ordering::Greater => self.tick(key, cadence, now).map(Some),
    }
  }

  fn early(&self, mode: Mode, due: Option<Elapsed>) -> Result<Option<Action>, Never> {
    match mode {
      Mode::Busy => Ok(None),
      Mode::Idle {
        cutoff,
        platform,
        jobs,
      } => match due {
        Some(at) => Ok(Some(Action::Receive(Some(
          cutoff.map_or(at, |end| at.min(end)),
        )))),
        None => self.idle(cutoff, (platform, jobs)).map(Some),
      },
    }
  }

  fn idle(
    &self,
    cutoff: Option<Elapsed>,
    sources: (Subscribed, Subscribed),
  ) -> Result<Action, Never> {
    Ok(match (self.groups.len(), sources) {
      (0, (Subscribed::No, Subscribed::No)) => Action::Disconnect,
      (0, (Subscribed::Yes, _) | (_, Subscribed::Yes)) | (1.., _) => Action::Receive(cutoff),
    })
  }

  fn tick(&mut self, key: Key, cadence: Cadence, now: Elapsed) -> Result<Action, Never> {
    let Ok(()) = self.cancel(key);
    let timer = Timer {
      name: key.0,
      interval: key.1,
    };

    match cadence {
      Cadence::Once => {}
      Cadence::Repeating => {
        let Ok(_expired_at_clock_limit) = self.schedule(timer, cadence, now);
      }
    }

    Ok(Action::Tick(timer, now))
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_time::Duration;

  const FIRST: Timer = Timer {
    name: "a",
    interval: Duration::from_secs(2),
  };
  const LAST: Timer = Timer { name: "z", ..FIRST };

  fn poll(now: Elapsed) -> Result<Request, Never> {
    Ok(Request::Poll {
      now,
      mode: Mode::Idle {
        cutoff: None,
        platform: Subscribed::No,
        jobs: Subscribed::No,
      },
    })
  }

  #[test]
  fn equal_deadlines_keep_key_order_and_cancellation_removes_the_repeat() {
    let mut waits = Waits::default();

    for timer in [LAST, FIRST] {
      let request = Request::Schedule {
        timer,
        cadence: Cadence::Repeating,
        now: Duration::ZERO,
      };
      assert_eq!(Waits::apply_to(&mut waits, request), Ok(None));
    }

    let late = Duration::from_secs(15);

    for timer in [FIRST, LAST] {
      let Ok(observation) = poll(late);
      assert_eq!(
        Waits::apply_to(&mut waits, observation),
        Ok(Some(Action::Tick(timer, late)))
      );
    }

    let Ok(same) = poll(late);
    assert_eq!(
      Waits::apply_to(&mut waits, same),
      Ok(Some(Action::Receive(Some(Duration::from_secs(17)))))
    );

    for timer in [FIRST, LAST] {
      assert_eq!(
        Waits::apply_to(&mut waits, Request::Cancel(timer)),
        Ok(None)
      );
    }

    let Ok(stale) = poll(Duration::from_secs(17));
    assert_eq!(
      Waits::apply_to(&mut waits, stale),
      Ok(Some(Action::Disconnect))
    );
    assert!(waits.by_timer.is_empty());
    assert!(waits.by_deadline.is_empty());
  }

  #[test]
  fn overflowing_registration_reserves_nothing_and_a_final_tick_retires_both_keys() {
    let mut waits = Waits::default();
    let arm = |now| Request::Schedule {
      timer: FIRST,
      cadence: Cadence::Repeating,
      now,
    };
    assert_eq!(
      Waits::apply_to(&mut waits, arm(Duration::MAX)),
      Ok(Some(Action::InvalidTimer(FIRST)))
    );
    assert!(waits.by_timer.is_empty());
    assert!(waits.by_deadline.is_empty());
    assert_eq!(Waits::apply_to(&mut waits, arm(Duration::ZERO)), Ok(None));
    let Ok(last) = poll(Duration::MAX);
    assert_eq!(
      Waits::apply_to(&mut waits, last),
      Ok(Some(Action::Tick(FIRST, Duration::MAX)))
    );
    assert!(waits.by_timer.is_empty());
    assert!(waits.by_deadline.is_empty());
  }

  #[test]
  fn the_last_source_decides_whether_the_driver_waits() {
    let mut waits = Waits::default();
    let observe = |platform, jobs| Request::Poll {
      now: Duration::ZERO,
      mode: Mode::Idle {
        cutoff: Some(FIRST.interval),
        platform,
        jobs,
      },
    };
    let expected = Ok(Some(Action::Receive(Some(FIRST.interval))));
    let idle = || observe(Subscribed::No, Subscribed::No);

    for (platform, jobs) in [
      (Subscribed::Yes, Subscribed::No),
      (Subscribed::No, Subscribed::Yes),
    ] {
      assert_eq!(
        Waits::apply_to(&mut waits, observe(platform, jobs)),
        expected
      );
    }

    assert_eq!(
      Waits::apply_to(&mut waits, Request::Subscribe(EventGroup::Compositor)),
      Ok(None)
    );
    assert_eq!(Waits::apply_to(&mut waits, idle()), expected);
    assert_eq!(
      Waits::apply_to(&mut waits, Request::Unsubscribe(EventGroup::Compositor)),
      Ok(None)
    );
    assert_eq!(
      Waits::apply_to(&mut waits, idle()),
      Ok(Some(Action::Disconnect))
    );
  }
}
