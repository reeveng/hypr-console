//! Output belongs to one playback turn. The owner checks the turn before
//! dispatching an observation and runs sleep effects after releasing its lock.

use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Output {
  Available,
  Recovering,
  Ended,
}

#[derive(Clone, Copy)]
pub(super) enum Observation {
  Lost,
  Audio,
  End,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Work {
  UpdateSleep,
}

impl EffectDependencies for Work {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Power, Service::Process])
  }
}

#[doc = "Reject unknown services."]
#[doc = "Owner = audio output owns the sleep inhibition decision"]
#[doc = "Lifetime = 1 turn per output observation"]
#[doc = "Cost = 1 sleep update per transition"]
#[doc = "Failure = release inhibition on loss"]
#[doc = "Recovery = reacquire when audio resumes"]
#[doc = "Late events = ended output ignores further observations"]
#[doc = "Authorize Initialize by player -> none"]
#[doc = "Authorize Audio by audio driver -> UpdateSleep"]
#[doc = "Authorize End by audio driver -> UpdateSleep"]
#[doc = "Authorize Lost by audio driver -> UpdateSleep"]
impl SingleEffectMachine for Output {
  type State = Self;
  type Input = ();
  type Request = Observation;
  type Effect = Work;

  fn initialize(_: &(), _: Option<Self>) -> Result<SingleTransition<Self, Work>, Never> {
    Ok(SingleTransition {
      state: Self::Available,
      effect: None,
    })
  }

  fn handle(state: Self, request: Observation) -> Result<SingleTransition<Self, Work>, Never> {
    let (next, effect) = match (state, request) {
      (Self::Available, Observation::Lost) => (Self::Recovering, Some(Work::UpdateSleep)),
      (Self::Recovering, Observation::Audio) => (Self::Available, Some(Work::UpdateSleep)),
      (Self::Available, Observation::End) => (Self::Ended, Some(Work::UpdateSleep)),
      (Self::Recovering, Observation::End) => (Self::Ended, None),
      (Self::Available, Observation::Audio)
      | (Self::Recovering, Observation::Lost)
      | (Self::Ended, _) => (state, None),
    };

    Ok(SingleTransition {
      state: next,
      effect,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn repeated_interruptions_and_late_progress_cannot_toggle_sleep() {
    let Ok(initial) = Output::initialize(&(), None);
    let mut output = initial.state;
    assert_eq!(
      output.observe(Observation::Lost),
      Ok(Some(Work::UpdateSleep))
    );
    assert_eq!(output.observe(Observation::Lost), Ok(None));
    assert_eq!(
      output.observe(Observation::Audio),
      Ok(Some(Work::UpdateSleep))
    );
    assert_eq!(output.observe(Observation::Audio), Ok(None));
    assert_eq!(
      output.observe(Observation::End),
      Ok(Some(Work::UpdateSleep))
    );
    assert_eq!(output.observe(Observation::Audio), Ok(None));
    assert_eq!(output.observe(Observation::Lost), Ok(None));
    assert_eq!(output, Output::Ended);
  }
}
