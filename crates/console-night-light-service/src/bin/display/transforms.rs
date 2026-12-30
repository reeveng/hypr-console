//! A display commit returns synchronously before dispatching more Wayland
//! events. Output changes invalidate the temperature on the previous outputs.

use super::Temperature;
use console_core_state_machine::confirmed::{self, Confirmed, Outcome};
use console_core_state_machine::identity::Tagged;
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum State {
  Active {
    desired: Temperature,
    applied: confirmed::State<(), Temperature>,
  },
  Blocked,
}

pub(super) enum Request {
  OutputsChanged,
  Blocked,
  Refresh(Option<i64>),
  ScheduledTemperature(Temperature),
  Committed,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Work {
  Resolve(i64),
  Commit(Temperature),
  Stop,
}

type Setting = Confirmed<(), Temperature, Work>;

pub(super) struct Transforms;

impl EffectDependencies for Work {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Work::Resolve(_) => &[Service::Configuration, Service::FileSystem],
      Work::Commit(_) => &[Service::Display, Service::Compositor],
      Work::Stop => &[],
    })
  }
}

#[doc = "Owner = the display connection owns the desired and confirmed temperatures"]
#[doc = "Lifetime = 1 turn per display event"]
#[doc = "Cost = 1 operation per turn"]
#[doc = "Failure = block changes on refusal"]
#[doc = "Recovery = invalidate the confirmation on output changes"]
#[doc = "Late events = blocked displays discard commit confirmations"]
#[doc = "Authorize Initialize by display driver -> none"]
#[doc = "Authorize Blocked by display driver -> none"]
#[doc = "Authorize Committed by display driver -> none"]
#[doc = "Authorize OutputsChanged by display driver -> none"]
#[doc = "Authorize Refresh by clock driver -> Resolve, Commit, Stop"]
#[doc = "Authorize ScheduledTemperature by schedule reader -> Commit, Stop"]
impl SingleEffectMachine for Transforms {
  type Input = Temperature;
  type State = State;
  type Request = Request;
  type Effect = Work;

  fn initialize(
    input: &Self::Input,
    _previous: Option<Self::State>,
  ) -> Result<SingleTransition<Self::State, Self::Effect>, Never> {
    Ok(SingleTransition {
      state: State::Active {
        desired: *input,
        applied: confirmed::State::Unknown,
      },
      effect: None,
    })
  }

  fn handle(
    state: Self::State,
    request: Self::Request,
  ) -> Result<SingleTransition<Self::State, Self::Effect>, Never> {
    match (state, request) {
      (State::Blocked, event) | (_, event @ Request::Blocked) => blocked(event),
      (_, Request::Refresh(Some(now))) => Ok(SingleTransition {
        state,
        effect: Some(Work::Resolve(now)),
      }),
      (State::Active { applied, desired }, Request::Refresh(None))
      | (State::Active { applied, .. }, Request::ScheduledTemperature(desired)) => {
        let work = Tagged {
          id: (),
          value: Work::Commit(desired),
        };
        update(
          applied,
          desired,
          confirmed::Request::Offer { key: desired, work },
        )
      }
      (State::Active { desired, applied }, Request::OutputsChanged) => {
        update(applied, desired, confirmed::Request::Invalidate)
      }
      (State::Active { desired, applied }, Request::Committed) => update(
        applied,
        desired,
        confirmed::Request::Finished {
          id: (),
          outcome: Outcome::Applied,
        },
      ),
    }
  }
}

fn update(
  mut applied: confirmed::State<(), Temperature>,
  desired: Temperature,
  event: confirmed::Request<(), Temperature, Work>,
) -> Result<SingleTransition<State, Work>, Never> {
  let Ok(effect) = Setting::apply_to(&mut applied, event);

  Ok(SingleTransition {
    state: State::Active { desired, applied },
    effect: effect.map(|job| job.value),
  })
}

fn blocked(request: Request) -> Result<SingleTransition<State, Work>, Never> {
  let effect = match request {
    Request::Blocked | Request::OutputsChanged | Request::Committed => None,
    Request::Refresh(_) | Request::ScheduledTemperature(_) => Some(Work::Stop),
  };

  Ok(SingleTransition {
    state: State::Blocked,
    effect,
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_clock_tick_resolves_the_temperature_before_committing() {
    let current = Temperature::Neutral;
    let Ok(initial) = Transforms::initialize(&current, None);
    let Ok(tick) = Transforms::handle(initial.state, Request::Refresh(Some(42)));
    assert_eq!(tick.effect, Some(Work::Resolve(42)));
    let Ok(reapply) = Transforms::handle(tick.state, Request::Refresh(None));
    assert_eq!(reapply.effect, Some(Work::Commit(current)));
    let Ok(done) = Transforms::handle(reapply.state, Request::Committed);
    assert_eq!(
      done.state,
      State::Active {
        desired: current,
        applied: confirmed::State::Current(current)
      }
    );
    let Ok(idle) = Transforms::handle(done.state, Request::Refresh(None));
    assert_eq!(idle.effect, None);
  }

  #[test]
  fn a_commit_for_removed_outputs_cannot_confirm_the_new_outputs() {
    let current = Temperature::Neutral;
    let Ok(initial) = Transforms::initialize(&current, None);
    let Ok(first) = Transforms::handle(initial.state, Request::Refresh(None));
    let Ok(hotplug) = Transforms::handle(first.state, Request::OutputsChanged);
    let Ok(late) = Transforms::handle(hotplug.state, Request::Committed);
    let Ok(refresh) = Transforms::handle(late.state, Request::Refresh(None));
    assert_eq!(refresh.effect, Some(Work::Commit(current)));
  }

  #[test]
  fn hotplug_resends_an_unchanged_temperature_but_blocked_outputs_stay_blocked() {
    let current = Temperature::Neutral;
    let Ok(steady) = Transforms::handle(
      State::Active {
        desired: current,
        applied: confirmed::State::Current(current),
      },
      Request::ScheduledTemperature(current),
    );
    assert_eq!(steady.effect, None);
    let Ok(hotplug) = Transforms::handle(steady.state, Request::OutputsChanged);
    let Ok(refresh) = Transforms::handle(hotplug.state, Request::ScheduledTemperature(current));
    assert_eq!(refresh.effect, Some(Work::Commit(current)));
    let Ok(blocked) = Transforms::handle(refresh.state, Request::Blocked);
    let Ok(late) = Transforms::handle(blocked.state, Request::Committed);
    let Ok(next) = Transforms::handle(late.state, Request::Refresh(None));
    assert_eq!(next.effect, Some(Work::Stop));
  }
}
