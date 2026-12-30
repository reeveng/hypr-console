use crate::src::error::Rav1dResult;
use atomig::{Atom, Atomic};
use console_core_never::Never;
use console_core_state_machine::{
  EffectDependencies, Service, SingleEffectMachine, SingleTransition,
};

pub(super) struct DelayedGrain;

#[derive(Default)]
pub(super) enum State {
  #[default]
  Idle,
  Preparing,
  PreparationFailed,
  Applying {
    rows: Atomic<Rows>,
  },
}

#[derive(Clone, Copy, Default, Atom)]
#[repr(u8)]
pub(super) enum Rows {
  #[default]
  Valid,
  Failed,
}

pub(super) enum Request {
  Submit,
  Prepared(Rav1dResult),
}

#[derive(Clone, Copy)]
pub(super) enum Effect {
  SchedulePreparation,
  ScheduleRows,
  WakeCaller,
}

impl EffectDependencies for Effect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Compute])
  }
}

#[doc = "Owner = The frame worker owns the grain preparation and row counter."]
#[doc = "Lifetime = 1 frame through preparation failure or row application"]
#[doc = "Cost = 1 scheduling or wake action per request"]
#[doc = "Failure = Preparation failure wakes the caller without submitting any rows."]
#[doc = "Recovery = Restore the phase without submitting duplicate work."]
#[doc = "Late events = Only the preparing phase accepts the one frame-local preparation result."]
#[doc = "Authorize Initialize by frame driver -> none"]
#[doc = "Authorize Submit by frame driver -> SchedulePreparation"]
#[doc = "Authorize Prepared by preparation worker -> ScheduleRows, WakeCaller"]
impl SingleEffectMachine for DelayedGrain {
  type Input = ();
  type State = State;
  type Request = Request;
  type Effect = Effect;

  fn initialize(
    _: &(),
    previous: Option<State>,
  ) -> Result<SingleTransition<State, Effect>, Never> {
    let state = match previous {
      Some(resumed) => resumed,
      None => State::Idle,
    };

    Ok(SingleTransition {
      state,
      effect: None,
    })
  }

  fn handle(previous: State, request: Request) -> Result<SingleTransition<State, Effect>, Never> {
    let (state, effect) = match (previous, request) {
      (State::Idle, Request::Submit) => (State::Preparing, Some(Effect::SchedulePreparation)),
      (State::Preparing, Request::Prepared(Ok(()))) => (
        State::Applying {
          rows: Atomic::default(),
        },
        Some(Effect::ScheduleRows),
      ),
      (State::Preparing, Request::Prepared(Err(_invalid_grain))) => {
        (State::PreparationFailed, Some(Effect::WakeCaller))
      }
      (
        unchanged @ (State::Preparing | State::PreparationFailed | State::Applying { .. }),
        Request::Submit,
      )
      | (
        unchanged @ (State::Idle | State::PreparationFailed | State::Applying { .. }),
        Request::Prepared(_),
      ) => (unchanged, None),
    };

    Ok(SingleTransition { state, effect })
  }
}

impl State {
  pub(super) fn receive(&mut self, request: Request) -> Result<Option<Effect>, Never> {
    let previous = core::mem::take(self);
    let Ok(SingleTransition { state, effect }) = DelayedGrain::handle(previous, request);
    *self = state;
    Ok(effect)
  }
}
