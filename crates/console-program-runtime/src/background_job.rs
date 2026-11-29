//! Compose background job operations with other host effects. The platform
//! supplies the session manager, launch policy and source of job activity.

use console_core_effect::Effect;
use console_core_never::Never;
use console_program_contract::background_job::{Action, Activity, Name};
use core::future::ready;

pub trait Platform: Send + Sync + 'static {
  type Error: Send + 'static;

  fn apply(&self, action: &Action) -> Result<(), Self::Error>;

  fn activity(&self, job: Name) -> Result<Activity, Self::Error>;
}

pub fn action<P: Platform>(request: Action) -> Result<Effect<(), P::Error, P>, Never> {
  Ok(Effect::from_async(move |platform| {
    ready(P::apply(&platform, &request))
  }))
}

pub fn activity<P: Platform>(job: Name) -> Result<Effect<Activity, P::Error, P>, Never> {
  Ok(Effect::from_async(move |platform| {
    ready(P::activity(&platform, job))
  }))
}

#[cfg(test)]
mod tests {
  use std::io;
  use std::sync::Mutex;

  use console_core_effect::{Exit, Runtime};
  use console_core_external_programs::Program;
  use console_program_contract::Command;

  use super::*;

  struct Fixture(Mutex<Activity>);

  impl Platform for Fixture {
    type Error = io::Error;

    fn apply(&self, request: &Action) -> io::Result<()> {
      let mut observed = self
        .0
        .try_lock()
        .map_err(|fault| io::Error::other(fault.to_string()))?;
      *observed = match request {
        Action::Start { .. } => Activity::Running,
        Action::Stop(_) => Activity::Idle,
      };

      Ok(())
    }

    fn activity(&self, _job: Name) -> io::Result<Activity> {
      let observed = self
        .0
        .try_lock()
        .map_err(|fault| io::Error::other(fault.to_string()))?;

      Ok(*observed)
    }
  }

  #[test]
  fn a_job_can_be_started_observed_and_stopped_with_the_same_effect_service() {
    let job = Name("fixture");
    let Ok(command) = Command::external(Program::True, &[]);
    let Ok(start) = action::<Fixture>(Action::Start { job, command });
    let Ok(observe) = activity(job);
    let Ok(stop) = action(Action::Stop(job));
    let work = start
      .and_then(move |()| observe.clone())
      .and_then(move |before| {
        let Ok(after) = activity(job);

        stop
          .clone()
          .and_then(move |()| after.clone())
          .map(move |settled| (before, settled))
      });
    let exit = Runtime::default().run(work, Fixture(Mutex::new(Activity::Idle)));

    assert!(matches!(
      exit,
      Exit::Success((Activity::Running, Activity::Idle))
    ));
  }
}
