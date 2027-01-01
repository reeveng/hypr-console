//! One ordered reader, one reply per accepted read and at most one follow-up.
//! A rejected submission must never deliver a reply. Workers that can overlap
//! must carry the issued read ID through to every reply. Supply a fresh ID
//! for each refresh. An ordered driver can retain it alongside its receiver.

use core::marker::PhantomData;

use console_core_state_machine_contract::{
  EffectCollector, EffectDependencies, Fit, MultiEffectMachine, Never, Service,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Publish {
  Each,
  Latest,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Policy {
  pub publish: Publish,
  pub reading: &'static [Service],
  pub publishing: &'static [Service],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ReadId(pub u64);

#[derive(Default)]
pub struct ReadIds(u64);

impl ReadIds {
  #[doc = "Issue a fresh request for this reader. Stop before reusing an ID."]
  pub fn request<T>(&mut self) -> Result<Request<T>, Never> {
    match self.0.checked_add(1) {
      Some(id) => {
        self.0 = id;
        Ok(Request::Refresh(ReadId(id)))
      }
      None => Ok(Request::Stop),
    }
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Phase {
  Idle,
  Reading(ReadId),
  RefreshPending { active: ReadId, next: ReadId },
  Stopped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct State {
  policy: Policy,
  phase: Phase,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activity {
  Idle,
  InFlight,
  Stopped,
}

impl State {
  pub fn activity(&self) -> Result<Activity, Never> {
    Ok(match self.phase {
      Phase::Idle => Activity::Idle,
      Phase::Reading(_) | Phase::RefreshPending { .. } => Activity::InFlight,
      Phase::Stopped => Activity::Stopped,
    })
  }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request<T> {
  Refresh(ReadId),
  Completed(ReadId, T),
  Rejected(ReadId),
  Stop,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect<T> {
  Read(ReadId, &'static [Service]),
  Publish(&'static [Service], T),
}

impl<T> EffectDependencies for Effect<T> {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Read(_, services) | Self::Publish(services, _) => services,
    })
  }
}

pub struct Refresh<T>(PhantomData<fn() -> T>);

#[doc = "Reject unknown services."]
#[doc = "Owner = One ordered reader owns the active read and the parent retains one follow-up ID."]
#[doc = "Lifetime = 1 read per submission through its reply or queue rejection"]
#[doc = "Cost = 2 effects at most per turn, publishing before the next read"]
#[doc = "Failure = Rejection clears the pending read without publishing."]
#[doc = "Recovery = Start idle with a fresh reader and submit a new refresh."]
#[doc = "Late events = Stop ignores all replies. Only a matching read ID can settle an active read."]
#[doc = "Authorize Initialize by reader owner -> none"]
#[doc = "Authorize Refresh by observer -> Read"]
#[doc = "Authorize Completed by ordered reader -> Publish, Read"]
#[doc = "Authorize Rejected by submission queue -> none"]
#[doc = "Authorize Stop by reader owner -> none"]
impl<T> MultiEffectMachine for Refresh<T> {
  type Input = Policy;
  type State = State;
  type Request = Request<T>;
  type Effect = Effect<T>;

  fn initialize(
    policy: &Policy,
    _previous: Option<State>,
    _effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<State, Never> {
    Ok(State {
      policy: *policy,
      phase: Phase::Idle,
    })
  }

  fn handle(
    state: State,
    request: Request<T>,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<State, Never> {
    let policy = state.policy;
    let Ok(phase) = match request {
      Request::Stop => Ok(Phase::Stopped),
      Request::Refresh(id) => refresh(state.phase, id, policy, effects),
      Request::Completed(id, value) => settle(state.phase, id, Some(value), policy, effects),
      Request::Rejected(id) => settle(state.phase, id, None, policy, effects),
    };

    Ok(State { policy, phase })
  }
}

fn refresh<T>(
  phase: Phase,
  id: ReadId,
  policy: Policy,
  effects: &mut impl EffectCollector<Effect<T>>,
) -> Result<Phase, Never> {
  match phase {
    Phase::Stopped => Ok(Phase::Stopped),
    Phase::Idle => {
      let Ok(()) = effects.offer(Effect::Read(id, policy.reading));
      Ok(Phase::Reading(id))
    }
    Phase::Reading(active) | Phase::RefreshPending { active, .. } => {
      Ok(Phase::RefreshPending { active, next: id })
    }
  }
}

fn settle<T>(
  phase: Phase,
  id: ReadId,
  result: Option<T>,
  policy: Policy,
  effects: &mut impl EffectCollector<Effect<T>>,
) -> Result<Phase, Never> {
  let (active, next) = match phase {
    Phase::Idle | Phase::Stopped => return Ok(phase),
    Phase::Reading(active) => (active, None),
    Phase::RefreshPending { active, next } => (active, Some(next)),
  };
  let Ok(fit) = Fit::between(&active, &id);
  let value = match (fit, result) {
    (Fit::Different, Some(_) | None) => return Ok(phase),
    (Fit::Same, None) => return Ok(Phase::Idle),
    (Fit::Same, Some(value)) => value,
  };

  match (next, policy.publish) {
    (None, Publish::Each | Publish::Latest) | (Some(_), Publish::Each) => {
      let Ok(()) = effects.offer(Effect::Publish(policy.publishing, value));
    }
    (Some(_), Publish::Latest) => {}
  }

  match next {
    Some(follow_up) => refresh(Phase::Idle, follow_up, policy, effects),
    None => Ok(Phase::Idle),
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_state_machine_replay::{ExplorationError, Step, interleavings, run_from};

  type Reader = Refresh<u32>;
  const FIRST: ReadId = ReadId(1);
  const SECOND: ReadId = ReadId(2);
  const THIRD: ReadId = ReadId(3);

  const POLICY: Policy = Policy {
    publish: Publish::Latest,
    reading: &[Service::Compositor],
    publishing: &[],
  };

  #[test]
  fn only_the_last_sample_is_published_after_a_burst() {
    let Ok(initial) = Reader::initial_transition(&POLICY, None);
    let Ok(first) = Reader::transition(initial.state, Request::Refresh(FIRST));
    assert_eq!(first.effects, [Effect::Read(FIRST, POLICY.reading)]);
    let Ok(changed) = Reader::transition(first.state, Request::Refresh(SECOND));
    let Ok(again) = Reader::transition(changed.state, Request::Refresh(THIRD));
    assert_eq!(changed.effects, []);
    assert_eq!(again.effects, []);
    let Ok(old) = Reader::transition(again.state, Request::Completed(FIRST, 1));
    assert_eq!(old.effects, [Effect::Read(THIRD, POLICY.reading)]);
    assert_eq!(old.state.activity(), Ok(Activity::InFlight));
    let Ok(newest) = Reader::transition(old.state, Request::Completed(THIRD, 2));
    assert_eq!(newest.effects, [Effect::Publish(&[], 2)]);
    assert_eq!(newest.state.activity(), Ok(Activity::Idle));
  }

  #[test]
  fn a_queue_failure_leaves_the_next_refresh_free_to_start() {
    let reading = State {
      policy: POLICY,
      phase: Phase::Reading(FIRST),
    };
    let Ok(failed) = Reader::transition(reading, Request::Rejected(FIRST));
    assert_eq!(failed.state.phase, Phase::Idle);
    assert_eq!(failed.effects, []);
    let Ok(stale) = Reader::transition(failed.state, Request::Completed(FIRST, 1));
    assert_eq!(stale.effects, []);
    let Ok(retried) = Reader::transition(stale.state, Request::Refresh(SECOND));
    assert_eq!(retried.effects, [Effect::Read(SECOND, POLICY.reading)]);
  }

  #[test]
  fn racing_a_completion_with_changes_and_shutdown() -> Result<(), ExplorationError> {
    let orders = interleavings(
      &[
        &[Request::Refresh(SECOND), Request::Refresh(THIRD)],
        &[Request::Completed(FIRST, 1)],
        &[Request::Stop],
      ],
      12,
    )?;
    assert_eq!(orders.len(), 12);

    for publish in [Publish::Each, Publish::Latest] {
      let policy = Policy { publish, ..POLICY };
      let reading = State {
        policy,
        phase: Phase::Reading(FIRST),
      };

      for requests in &orders {
        let Ok(trace) = run_from::<Reader>(reading, requests);
        assert_eq!(trace.state.phase, Phase::Stopped);
        let Ok(()) = assert_quiet_after_stop(&trace.steps);
        let Ok(effects) = trace.effects();
        let Ok(expected) = expected_effects(requests, publish);
        assert_eq!(effects, expected, "{requests:?}");
      }
    }

    Ok(())
  }

  fn assert_quiet_after_stop(steps: &[Step<Request<u32>, Effect<u32>>]) -> Result<(), Never> {
    for step in steps.iter().rev() {
      assert_eq!(step.effects, [], "{steps:?}");

      match step.request {
        Request::Stop => break,
        Request::Refresh(_) | Request::Completed(..) | Request::Rejected(_) => {}
      }
    }

    Ok(())
  }

  const PUBLISH: Effect<u32> = Effect::Publish(POLICY.publishing, 1);

  fn expected_effects(
    requests: &[Request<u32>],
    publish: Publish,
  ) -> Result<&'static [Effect<u32>], Never> {
    use Request::{Completed, Refresh, Stop};
    const READ_SECOND: Effect<u32> = Effect::Read(SECOND, POLICY.reading);
    const READ_THIRD: Effect<u32> = Effect::Read(THIRD, POLICY.reading);

    Ok(match requests {
      [Completed(FIRST, 1), Stop, ..] => &[PUBLISH],
      [Completed(FIRST, 1), Refresh(SECOND), ..] => &[PUBLISH, READ_SECOND],
      [Refresh(SECOND), Completed(FIRST, 1), ..] => {
        return after_change(publish, &[PUBLISH, READ_SECOND], &[READ_SECOND]);
      }
      [Refresh(SECOND), Refresh(THIRD), Completed(FIRST, 1), ..] => {
        return after_change(publish, &[PUBLISH, READ_THIRD], &[READ_THIRD]);
      }
      _ => &[],
    })
  }

  fn after_change(
    publish: Publish,
    each: &'static [Effect<u32>],
    latest: &'static [Effect<u32>],
  ) -> Result<&'static [Effect<u32>], Never> {
    Ok(match publish {
      Publish::Each => each,
      Publish::Latest => latest,
    })
  }

  #[test]
  fn read_ids_stop_instead_of_wrapping() {
    let mut ids = ReadIds::default();
    assert_eq!(ids.request::<u32>(), Ok(Request::Refresh(FIRST)));
    assert_eq!(ids.request::<u32>(), Ok(Request::Refresh(SECOND)));

    let mut exhausted = ReadIds(u64::MAX);
    assert_eq!(exhausted.request::<u32>(), Ok(Request::Stop));
    assert_eq!(exhausted.request::<u32>(), Ok(Request::Stop));
  }

  #[test]
  fn stale_replies_cannot_settle_a_follow_up() {
    let Ok(start) = Reader::initial_transition(&POLICY, None);
    let Ok(reading) = Reader::transition(start.state, Request::Refresh(FIRST));
    let Ok(pending) = Reader::transition(reading.state, Request::Refresh(SECOND));
    let Ok(next) = Reader::transition(pending.state, Request::Completed(FIRST, 1));
    assert_eq!(next.effects, [Effect::Read(SECOND, POLICY.reading)]);

    for late in [Request::Rejected(FIRST), Request::Completed(FIRST, 1)] {
      let Ok(ignored) = Reader::transition(next.state, late);
      assert_eq!(ignored.state, next.state);
      assert_eq!(ignored.effects, []);
    }

    let Ok(done) = Reader::transition(next.state, Request::Completed(SECOND, 2));
    assert_eq!(done.effects, [Effect::Publish(POLICY.publishing, 2)]);
  }

  #[test]
  fn stopping_discards_follow_ups_and_is_terminal() {
    for phase in [
      Phase::Idle,
      Phase::Reading(FIRST),
      Phase::RefreshPending {
        active: FIRST,
        next: SECOND,
      },
      Phase::Stopped,
    ] {
      let state = State {
        policy: POLICY,
        phase,
      };
      let Ok(stopped) = Reader::transition(state, Request::Stop);
      assert_eq!(stopped.state.phase, Phase::Stopped);
      assert_eq!(stopped.effects, []);

      for request in [
        Request::Refresh(FIRST),
        Request::Completed(FIRST, 1),
        Request::Rejected(FIRST),
        Request::Stop,
      ] {
        let Ok(late) = Reader::transition(stopped.state, request);
        assert_eq!(late.state.phase, Phase::Stopped);
        assert_eq!(late.effects, []);
      }
    }
  }
}
