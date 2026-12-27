//! Compose background job operations with other host effects. The platform
//! supplies the session manager, launch policy and source of job activity.
//! These callbacks are synchronous. Run a blocking provider on the job worker.
//! The caller owns admission and the lifetime of that worker.

use console_core_effect::Effect;
use console_program_contract::background_job::{Action, Activity, Name, Status};


pub trait Platform: Send + Sync + 'static {
  type Error: Send + 'static;

  fn apply(&self, action: &Action) -> Result<(), Self::Error>;

  fn activity(&self, job: Name) -> Result<Activity, Self::Error>;

  fn status(&self, job: Name) -> Result<Status, Self::Error> {
    self.activity(job).map(|activity| match activity {
      Activity::Idle => Status::Idle,
      Activity::Running => Status::Running(None),
    })
  }
}

pub fn action<JobPlatform: Platform>(
  request: Action,
) -> Effect<(), JobPlatform::Error, JobPlatform> {
  Effect::from_sync(move |platform| JobPlatform::apply(platform, &request))
}

pub fn activity<JobPlatform: Platform>(
  job: Name,
) -> Effect<Activity, JobPlatform::Error, JobPlatform> {
  Effect::from_sync(move |platform| JobPlatform::activity(platform, job))
}

pub fn status<JobPlatform: Platform>(
  job: Name,
) -> Effect<Status, JobPlatform::Error, JobPlatform> {
  Effect::from_sync(move |platform| JobPlatform::status(platform, job))
}

#[cfg(test)]
mod tests {
  use alloc::string::ToString;
  use std::io;
  use std::sync::Mutex;

  use console_core_effect::{Exit, Runtime};
  use console_core_external_programs::Program;
  use console_program_contract::Command;

  use super::*;
  use console_program_contract::background_job::Pausable;

  fn managed(
    control: &console_program_contract::background_job::Control,
  ) -> Result<Activity, console_core_never::Never> {
    Ok(match control {
      console_program_contract::background_job::Control::Resume => Activity::Running,
      console_program_contract::background_job::Control::Pause
      | console_program_contract::background_job::Control::Cancel => Activity::Idle,
    })
  }

  fn next_activity(
    current: Activity,
    request: &Action,
  ) -> Result<Activity, console_core_never::Never> {
    match request {
      Action::Pausable(Pausable::Recover) => Ok(current),
      Action::Batch(_) | Action::Start { .. } | Action::Pausable(Pausable::Schedule(_)) => {
        Ok(Activity::Running)
      }
      Action::Pausable(Pausable::Manage { control, .. }) => managed(control),
      Action::Stop(_) | Action::StopRun { .. } => Ok(Activity::Idle),
    }
  }

  struct Fixture(Mutex<Activity>);

  impl Platform for Fixture {
    type Error = io::Error;

    fn apply(&self, request: &Action) -> io::Result<()> {
      let mut observed = self
        .0
        .try_lock()
        .map_err(|fault| io::Error::other(fault.to_string()))?;
      let current = *observed;
      let Ok(next) = next_activity(current, request);
      *observed = next;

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
    let start = action::<Fixture>(Action::Start { job, command });
    let observe = activity(job);
    let stop = action(Action::Stop(job));
    let work = start
      .and_then(move |()| observe.clone())
      .and_then(move |before| {
        let after = activity(job);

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
