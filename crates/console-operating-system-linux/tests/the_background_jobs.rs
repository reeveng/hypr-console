use std::io;

use console_device_external_programs::Program;
use console_device_locations::{LocalPlaces, application_runtime};
use console_core_time::Duration;
use console_operating_system_linux::program_runtime::background_job::BackgroundJobs;
use console_operating_system_linux::systemd::{LocalSystemd, Scopes, scopes};
use console_program_contract::Command;
use console_program_contract::background_job::{Action, Id, Name, Outcome, Status};
use console_program_runtime::background_job::Platform;
use console_operating_system_waiting::clock::LiveClock;
use console_operating_system_waiting::{Schedule, until_some};

fn finished(job: Name) -> io::Result<(Id, Outcome)> {
  let Ok(schedule) = Schedule::asking_every(Duration::from_secs(3), Duration::from_millis(10));
  let wait = until_some(schedule, || {
    Ok(match BackgroundJobs.status(job) {
      Ok(Status::Finished { id, outcome }) => Some(Ok((id, outcome))),
      Ok(Status::Idle | Status::Running(_)) => None,
      Err(fault) => Some(Err(fault)),
    })
  });
  let Ok(outcome) = LiveClock::run(wait);

  outcome.ok_or_else(|| io::Error::other("background job did not finish"))?
}

#[test]
fn a_named_job_keeps_its_outcome_and_only_cancels_the_matching_run() -> io::Result<()> {
  let Ok(runtime_dir) = LocalPlaces::run(application_runtime());
  let Ok(available) = LocalSystemd::run(scopes());

  match (available, runtime_dir) {
    (Scopes::Available, Some(_)) => {}
    (Scopes::Unavailable, _) | (_, None) => return Ok(()),
  }

  let _installed_helper = env!("CARGO_BIN_EXE_console-background-job-outcome");
  let job = Name("test-native-background-job-outcomes");
  let Ok(success) = Command::external(Program::True, &[]);
  BackgroundJobs.apply(&Action::Start {
    job,
    command: success,
  })?;
  let (succeeded, success_outcome) = finished(job)?;
  assert_eq!(success_outcome, Outcome::Succeeded);

  let Ok(failure) = Command::external(Program::Sleep, &["invalid"]);
  BackgroundJobs.apply(&Action::Start {
    job,
    command: failure,
  })?;
  let (failed, failure_outcome) = finished(job)?;
  assert_ne!(failed, succeeded);
  assert_eq!(failure_outcome, Outcome::Failed);

  let Ok(sleeping) = Command::external(Program::Sleep, &["30"]);
  BackgroundJobs.apply(&Action::Start {
    job,
    command: sleeping,
  })?;
  let started = BackgroundJobs.status(job)?;
  let active = match started {
    Status::Running(Some(active)) => active,
    Status::Running(None) | Status::Idle | Status::Finished { .. } => {
      BackgroundJobs.apply(&Action::Stop(job))?;

      return Err(io::Error::other("running job is missing its invocation ID"));
    }
  };
  BackgroundJobs.apply(&Action::StopRun { job, id: failed })?;
  let after_old_stop = BackgroundJobs.status(job)?;
  assert_eq!(after_old_stop, Status::Running(Some(active)));
  BackgroundJobs.apply(&Action::StopRun { job, id: active })?;
  let stopped = finished(job)?;
  assert_eq!(stopped, (active, Outcome::Cancelled));

  Ok(())
}
