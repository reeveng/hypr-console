//! One ordered reader, one reply per accepted read and at most one follow-up.
//! A rejected submission must never deliver a reply. Workers that can overlap
//! must correlate replies before passing them to this machine.

use core::marker::PhantomData;

use crate::{EffectCollector, EffectDependencies, MultiEffectMachine, Never, Service};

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
enum Phase {
  Idle,
  Reading,
  RefreshPending,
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
      Phase::Reading | Phase::RefreshPending => Activity::InFlight,
      Phase::Stopped => Activity::Stopped,
    })
  }
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(
  dylint_lib = "explicit116_no_unscoped_completion",
  expect(
    explicit116_no_unscoped_completion,
    reason = "one ordered reader delivers exactly one reply per accepted read, with no overlapping or replaceable slot"
  )
)]
pub enum Request<T> {
  Refresh,
  Completed(T),
  Rejected,
  Stop,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect<T> {
  Read(&'static [Service]),
  Publish(&'static [Service], T),
}

impl<T> EffectDependencies for Effect<T> {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Read(services) | Self::Publish(services, _) => services,
    })
  }
}

pub struct Refresh<T>(PhantomData<fn() -> T>);

#[doc = "Reject unknown services."]
#[doc = "Owner = One ordered reader owns the active read and the parent retains one follow-up flag."]
#[doc = "Lifetime = 1 read per submission through its reply or queue rejection"]
#[doc = "Cost = 2 effects at most per turn, publishing before the next read"]
#[doc = "Failure = Rejection clears the pending read without publishing."]
#[doc = "Recovery = Start idle with a fresh reader and submit a new refresh."]
#[doc = "Late events = Stop ignores all replies and the driver serializes reads with exactly one reply each."]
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
      Request::Refresh => refresh(state.phase, policy, effects),
      Request::Completed(value) => completed(state.phase, policy, value, effects),
      Request::Rejected => rejected(state.phase),
    };

    Ok(State { policy, phase })
  }
}

fn refresh<T>(
  phase: Phase,
  policy: Policy,
  effects: &mut impl EffectCollector<Effect<T>>,
) -> Result<Phase, Never> {
  match phase {
    Phase::Stopped => Ok(Phase::Stopped),
    Phase::Idle => {
      let Ok(()) = effects.offer(Effect::Read(policy.reading));
      Ok(Phase::Reading)
    }
    Phase::Reading | Phase::RefreshPending => Ok(Phase::RefreshPending),
  }
}

fn completed<T>(
  phase: Phase,
  policy: Policy,
  value: T,
  effects: &mut impl EffectCollector<Effect<T>>,
) -> Result<Phase, Never> {
  match phase {
    Phase::Stopped => Ok(Phase::Stopped),
    Phase::Idle => Ok(Phase::Idle),
    Phase::Reading => {
      let Ok(()) = effects.offer(Effect::Publish(policy.publishing, value));
      Ok(Phase::Idle)
    }
    Phase::RefreshPending => follow_up(policy, value, effects),
  }
}

fn follow_up<T>(
  policy: Policy,
  value: T,
  effects: &mut impl EffectCollector<Effect<T>>,
) -> Result<Phase, Never> {
  match policy.publish {
    Publish::Each => {
      let Ok(()) = effects.offer(Effect::Publish(policy.publishing, value));
    }
    Publish::Latest => {}
  }

  let Ok(()) = effects.offer(Effect::Read(policy.reading));
  Ok(Phase::Reading)
}

fn rejected(phase: Phase) -> Result<Phase, Never> {
  match phase {
    Phase::Stopped => Ok(Phase::Stopped),
    Phase::Idle | Phase::Reading | Phase::RefreshPending => Ok(Phase::Idle),
  }
}

#[cfg(all(test, feature = "alloc"))]
mod tests {
  use super::*;

  type Reader = Refresh<u32>;

  const POLICY: Policy = Policy {
    publish: Publish::Latest,
    reading: &[Service::Compositor],
    publishing: &[],
  };

  #[test]
  fn only_the_last_sample_is_published_after_a_burst() {
    let Ok(initial) = Reader::initial_transition(&POLICY, None);
    let Ok(first) = Reader::transition(initial.state, Request::Refresh);
    assert_eq!(first.effects, [Effect::Read(POLICY.reading)]);
    let Ok(changed) = Reader::transition(first.state, Request::Refresh);
    let Ok(again) = Reader::transition(changed.state, Request::Refresh);
    assert!(changed.effects.is_empty());
    assert!(again.effects.is_empty());
    let Ok(old) = Reader::transition(again.state, Request::Completed(1));
    assert_eq!(old.effects, [Effect::Read(POLICY.reading)]);
    assert_eq!(old.state.activity(), Ok(Activity::InFlight));
    let Ok(newest) = Reader::transition(old.state, Request::Completed(2));
    assert_eq!(newest.effects, [Effect::Publish(&[], 2)]);
    assert_eq!(newest.state.activity(), Ok(Activity::Idle));
  }

  #[test]
  fn a_queue_failure_leaves_the_next_refresh_free_to_start() {
    let reading = State {
      policy: POLICY,
      phase: Phase::Reading,
    };
    let Ok(failed) = Reader::transition(reading, Request::Rejected);
    assert_eq!(failed.state.phase, Phase::Idle);
    assert!(failed.effects.is_empty());
    let Ok(stale) = Reader::transition(failed.state, Request::Completed(1));
    assert!(stale.effects.is_empty());
    let Ok(retried) = Reader::transition(stale.state, Request::Refresh);
    assert_eq!(retried.effects, [Effect::Read(POLICY.reading)]);
  }

  #[test]
  fn racing_a_completion_with_changes_and_shutdown() -> Result<(), crate::ExplorationError> {
    let orders = crate::interleavings(
      &[
        &[Request::Refresh, Request::Refresh],
        &[Request::Completed(1)],
        &[Request::Stop],
      ],
      12,
    )?;
    assert_eq!(orders.len(), 12);

    for publish in [Publish::Each, Publish::Latest] {
      let policy = Policy { publish, ..POLICY };
      let reading = State {
        policy,
        phase: Phase::Reading,
      };

      for requests in &orders {
        let Ok(trace) = crate::run_from::<Reader>(reading, requests);
        assert_eq!(trace.state.phase, Phase::Stopped);
        let mut after_stop = trace
          .steps
          .iter()
          .skip_while(|step| !matches!(step.request, Request::Stop));
        assert!(after_stop.all(|step| step.effects.is_empty()));
        let Ok(effects) = trace.effects();
        assert!(
          matches!(
            effects.as_slice(),
            [] | [Effect::Read(_)]
              | [Effect::Publish(_, 1)]
              | [Effect::Publish(_, 1), Effect::Read(_)]
          ),
          "{requests:?}"
        );
        let mut before_stop = requests
          .iter()
          .take_while(|request| !matches!(request, Request::Stop));
        let expected = match publish {
          Publish::Each => before_stop.any(|request| matches!(request, Request::Completed(_))),
          Publish::Latest => matches!(requests.first(), Some(Request::Completed(_))),
        };
        assert_eq!(
          effects.contains(&Effect::Publish(&[], 1)),
          expected,
          "{requests:?}"
        );
      }
    }

    Ok(())
  }

  #[test]
  fn stopping_discards_follow_ups_and_is_terminal() {
    for phase in [
      Phase::Idle,
      Phase::Reading,
      Phase::RefreshPending,
      Phase::Stopped,
    ] {
      let state = State {
        policy: POLICY,
        phase,
      };
      let Ok(stopped) = Reader::transition(state, Request::Stop);
      assert_eq!(stopped.state.phase, Phase::Stopped);
      assert!(stopped.effects.is_empty());

      for request in [
        Request::Refresh,
        Request::Completed(1),
        Request::Rejected,
        Request::Stop,
      ] {
        let Ok(late) = Reader::transition(stopped.state, request);
        assert_eq!(late.state.phase, Phase::Stopped);
        assert!(late.effects.is_empty());
      }
    }
  }
}
