//! Systemd owns named background jobs and removes their activity directories
//! when they finish. Callers can observe or stop a job from another process.

use std::cmp::Ordering;
use std::io;
use std::path::Path;

use console_core_external_programs::Program;
use console_core_never::Never;
use console_core_places::LocalPlaces;
use console_core_places::{APPLICATION, Base, application_runtime};
use console_program_contract::background_job::{Action, Activity, Name};
use console_program_contract::{Command, EventGroup, ExitStatus};
use console_program_runtime::Effect;
use console_program_runtime::background_job::Platform;
use console_program_runtime::commands::{self, Invocation, Streams};

use super::commands::{Linux, Timing};

const DIRECTORY_PREFIX: &str = "background-job-";

#[derive(Clone, Copy)]
pub struct BackgroundJobs;

impl Platform for BackgroundJobs {
  type Error = io::Error;

  fn apply(&self, action: &Action) -> io::Result<()> {
    let Ok(mut platform) = Linux::new(Timing::Background);
    let (job, command, accepted) = match action {
      Action::Start { job, command } => {
        let invocation = commands::resolve(command).run(&mut platform)?;
        let launched = service(&invocation, WaitFor::Start(*job))?;

        (*job, launched, Activity::Running)
      }
      Action::Stop(job) => {
        let stopped = stop(*job)?;

        (*job, stopped, Activity::Idle)
      }
    };
    let answer = commands::run(&command, Streams::COLLECT).run(&mut platform)?;

    match answer.status {
      ExitStatus::Success => Ok(()),
      ExitStatus::Failure(_) | ExitStatus::Interrupt => match self.activity(job) {
        Ok(activity) => match (activity, accepted) {
          (Activity::Running, Activity::Running) | (Activity::Idle, Activity::Idle) => Ok(()),
          (Activity::Running, Activity::Idle) | (Activity::Idle, Activity::Running) => {
            Err(io::Error::other(answer.error_output.trim()))
          }
        },
        Err(fault) => {
          console_core_logging::warn!("checking background job {job:?}: {fault}");

          Err(io::Error::other(answer.error_output.trim()))
        }
      },
    }
  }

  fn activity(&self, job: Name) -> io::Result<Activity> {
    let name = validated(job)?;
    let Ok(runtime) = LocalPlaces::run(application_runtime());
    let root = match runtime {
      Some(root) => root,
      None => return Ok(Activity::Idle),
    };
    #[cfg_attr(
      dylint_lib = "explicit086_no_climbing_join",
      expect(
        explicit086_no_climbing_join,
        reason = "validated job names contain only lowercase letters, digits and hyphens"
      )
    )]
    let at = root.join(format!("{DIRECTORY_PREFIX}{name}"));

    match console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::metadata(at),
    ) {
      Ok(metadata) => {
        let running = metadata.is_dir().then_some(Activity::Running);

        Ok(match running {
          Some(active) => active,
          None => Activity::Idle,
        })
      }
      Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
        Ordering::Equal => Ok(Activity::Idle),
        Ordering::Less | Ordering::Greater => Err(fault),
      },
    }
  }
}

pub fn changes() -> Result<Option<EventGroup>, Never> {
  let Ok(root) = LocalPlaces::run(application_runtime());

  Ok(root.map(EventGroup::Path))
}

pub fn changed(at: &Path) -> Result<Option<()>, Never> {
  Ok(match at.file_name().and_then(|name| name.to_str()) {
    Some(APPLICATION) => Some(()),
    Some(name) => name.starts_with(DIRECTORY_PREFIX).then_some(()),
    None => None,
  })
}

fn validated(Name(name): Name) -> io::Result<&'static str> {
  let valid = !name.is_empty()
    && name
      .bytes()
      .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');

  valid
    .then_some(name)
    .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid background job name"))
}

pub fn command_waiting_for_completion(command: &Command) -> io::Result<Command> {
  let Ok(mut platform) = Linux::new(Timing::Background);
  let invocation = commands::resolve(command).run(&mut platform)?;

  service(&invocation, WaitFor::Exit)
}

enum WaitFor {
  Start(Name),
  Exit,
}

fn service(invocation: &Invocation<std::path::PathBuf>, waiting: WaitFor) -> io::Result<Command> {
  let executable = invocation.program.to_str().ok_or_else(|| {
    io::Error::new(
      io::ErrorKind::InvalidInput,
      format!("invalid executable path {:?}", invocation.program),
    )
  })?;
  let Ok(cache) = Base::Cache.called();
  let Ok(config) = Base::Configuration.called();
  let Ok(state) = Base::State.called();
  let Ok(data) = Base::Share.called();
  let mut words = vec![
    "--user",
    "--quiet",
    "--collect",
    "--same-dir",
    "--service-type=exec",
    "--expand-environment=no",
    "--setenv",
    console_core_places::HOME,
    "--setenv",
    cache,
    "--setenv",
    config,
    "--setenv",
    state,
    "--setenv",
    data,
  ];
  let unit;
  let directory;

  match waiting {
    WaitFor::Exit => words.push("--wait"),
    WaitFor::Start(job) => {
      let name = validated(job)?;
      unit = format!("--unit={name}.service");
      directory = format!("--property=RuntimeDirectory={APPLICATION}/{DIRECTORY_PREFIX}{name}");
      words.extend([
        &unit,
        &directory,
        "--nice=19",
        "--property=CPUQuota=25%",
        "--property=IOSchedulingClass=idle",
        "--property=IOWeight=1",
      ]);
    }
  }

  words.extend(["--", executable]);
  words.extend(invocation.arguments.iter().map(String::as_str));
  let Ok(command) = Command::external(Program::SystemdRun, &words);

  Ok(command)
}

fn stop(job: Name) -> io::Result<Command> {
  let name = validated(job)?;
  let unit = format!("{name}.service");
  let Ok(command) = Command::external(Program::Systemctl, &["--user", "stop", "--", &unit]);

  Ok(command)
}

#[cfg(test)]
mod tests {
  use console_core_effect::{Exit, Runtime};
  use console_program_runtime::background_job::{action, activity};

  use super::*;
  use crate::systemd::{LocalSystemd, Scopes, scopes};

  #[test]
  fn a_named_job_outlives_its_start_effect_and_can_be_stopped() -> io::Result<()> {
    let Ok(runtime_dir) = LocalPlaces::run(application_runtime());
    let Ok(available) = LocalSystemd::run(scopes());

    match (available, runtime_dir) {
      (Scopes::Available, Some(_)) => {}
      (Scopes::Unavailable, _) | (_, None) => return Ok(()),
    }

    let job = Name("test-native-background-job");
    let runtime = Runtime::default();
    let Ok(command) = Command::external(Program::Sleep, &["30"]);
    let start = action(Action::Start { job, command });
    let observe = activity(job);
    let stop = action(Action::Stop(job));
    let started = runtime.run(start, BackgroundJobs);
    let active = runtime.run(observe.clone(), BackgroundJobs);
    let stopped = runtime.run(stop, BackgroundJobs);
    let idle = runtime.run(observe, BackgroundJobs);

    assert!(matches!(started, Exit::Success(())), "{started:?}");
    assert!(
      matches!(active, Exit::Success(Activity::Running)),
      "{active:?}"
    );
    assert!(matches!(stopped, Exit::Success(())), "{stopped:?}");
    assert!(matches!(idle, Exit::Success(Activity::Idle)), "{idle:?}");

    Ok(())
  }
}
