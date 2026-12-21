//! Compose background job operations with other host effects. The platform
//! supplies the session manager, launch policy and source of job activity.

use console_core_effect::Effect;
use console_program_contract::background_job::{Action, Activity, Name, Status};
use core::future::ready;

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
  Effect::from_async(move |platform| ready(JobPlatform::apply(&platform, &request)))
}

pub fn activity<JobPlatform: Platform>(
  job: Name,
) -> Effect<Activity, JobPlatform::Error, JobPlatform> {
  Effect::from_async(move |platform| ready(JobPlatform::activity(&platform, job)))
}

pub fn status<JobPlatform: Platform>(
  job: Name,
) -> Effect<Status, JobPlatform::Error, JobPlatform> {
  Effect::from_async(move |platform| ready(JobPlatform::status(&platform, job)))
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
  use console_core_effect::Pausable;

  struct Fixture(Mutex<Activity>);

  impl Platform for Fixture {
    type Error = io::Error;

    fn apply(&self, request: &Action) -> io::Result<()> {
      let mut observed = self
        .0
        .try_lock()
        .map_err(|fault| io::Error::other(fault.to_string()))?;
      *observed = match request {
        Action::Pausable(Pausable::Recover) => *observed,
        Action::Batch(_) | Action::Start { .. } | Action::Pausable(Pausable::Schedule(_)) => {
          Activity::Running
        }
        Action::Pausable(Pausable::Manage { control, .. }) => match control {
          console_program_contract::background_job::Control::Resume => Activity::Running,
          console_program_contract::background_job::Control::Pause
          | console_program_contract::background_job::Control::Cancel => Activity::Idle,
        },
        Action::Stop(_) | Action::StopRun { .. } => Activity::Idle,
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
