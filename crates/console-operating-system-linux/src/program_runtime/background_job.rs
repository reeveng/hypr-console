//! Systemd owns named background jobs. The runtime keeps the last outcome for
//! each name after systemd removes the active run's directory.

mod records;

use std::cmp::Ordering;
use std::io;
use std::path::Path;

use console_core_external_programs::Program;
use console_core_internal_programs::{InternalProgram, LocalInternalPrograms};
use console_core_never::Never;
use console_core_places::LocalPlaces;
use console_core_places::{APPLICATION, Base, application_runtime};
use console_program_contract::background_job::{Action, Activity, Name, Status};
use console_program_contract::{Command, EventGroup, ExitStatus};
use console_program_runtime::Effect;
use console_program_runtime::background_job::Platform;
use console_program_runtime::commands::{self, Invocation, Streams};

use super::commands::{Linux, Timing};
use records::Records;

pub use records::{ServiceExit, ServiceReport, parse_id, record};

const DIRECTORY_PREFIX: &str = "background-job-";

#[derive(Clone, Copy)]
pub struct BackgroundJobs;

impl Platform for BackgroundJobs {
  type Error = io::Error;

  fn apply(&self, action: &Action) -> io::Result<()> {
    let target = match action {
      Action::Start { job, .. } | Action::Stop(job) | Action::StopRun { job, .. } => *job,
    };
    let name = validated(target.0)?;
    let records = Records::open(name)?;
    let _locked = records.lock()?;
    let Ok(mut platform) = Linux::new(Timing::Background);
    let (command, accepted) = match action {
      Action::Start { job, command } => {
        let invocation = commands::resolve(command).run(&mut platform)?;
        let launched = service(&invocation, WaitFor::Start(*job))?;

        (launched, Activity::Running)
      }
      Action::Stop(job) => {
        let current = records.active_id()?;

        match current {
          Some(active) => records.cancel(active)?,
          None => {}
        }

        let stopped = stop(*job)?;

        (stopped, Activity::Idle)
      }
      Action::StopRun { job, id } => {
        let current = records.active_id()?;
        let active = match current {
          Some(active) => active,
          None => return Ok(()),
        };

        match active.0.cmp(&id.0) {
          Ordering::Equal => records.cancel(active)?,
          Ordering::Less | Ordering::Greater => return Ok(()),
        }

        let stopped = stop(*job)?;

        (stopped, Activity::Idle)
      }
    };
    let answer = commands::run(&command, Streams::COLLECT).run(&mut platform)?;

    match answer.status {
      ExitStatus::Success => Ok(()),
      ExitStatus::Failure(_) | ExitStatus::Interrupt => match self.activity(target) {
        Ok(activity) => match (activity, accepted) {
          (Activity::Running, Activity::Running) | (Activity::Idle, Activity::Idle) => Ok(()),
          (Activity::Running, Activity::Idle) | (Activity::Idle, Activity::Running) => {
            Err(io::Error::other(answer.error_output.trim()))
          }
        },
        Err(fault) => {
          console_core_logging::warn!("checking background job {target:?}: {fault}");

          Err(io::Error::other(answer.error_output.trim()))
        }
      },
    }
  }

  fn activity(&self, job: Name) -> io::Result<Activity> {
    let state = self.status(job)?;

    Ok(match state {
      Status::Running(_) => Activity::Running,
      Status::Idle | Status::Finished { .. } => Activity::Idle,
    })
  }

  fn status(&self, job: Name) -> io::Result<Status> {
    let name = validated(job.0)?;
    let Ok(runtime) = LocalPlaces::run(application_runtime());

    match runtime {
      Some(root) => {
        let Ok(records) = Records::under(root, name);

        records.status()
      }
      None => Ok(Status::Idle),
    }
  }
}

pub fn changes() -> Result<Option<EventGroup>, Never> {
  let Ok(root) = LocalPlaces::run(application_runtime());

  Ok(root.map(EventGroup::Path))
}

pub enum DirectoryChange<'a> {
  Runtime,
  Job(&'a str),
  Unrelated,
}

pub fn changed(at: &Path) -> Result<DirectoryChange<'_>, Never> {
  Ok(match at.file_name().and_then(|name| name.to_str()) {
    Some(APPLICATION) => DirectoryChange::Runtime,
    Some(name) => match name.strip_prefix(DIRECTORY_PREFIX) {
      Some(job) => DirectoryChange::Job(job),
      None => DirectoryChange::Unrelated,
    },
    None => DirectoryChange::Unrelated,
  })
}

fn validated(name: &str) -> io::Result<&str> {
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
  let properties;

  match waiting {
    WaitFor::Exit => words.push("--wait"),
    WaitFor::Start(job) => {
      let name = validated(job.0)?;
      let Ok(helper_path) =
        LocalInternalPrograms::run(InternalProgram::BackgroundJobOutcome.at());
      let helper = helper_path
        .to_str()
        .ok_or_else(|| io::Error::other("the job outcome helper path must be UTF-8"))?;
      let quoted = helper
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('%', "%%");
      properties = [
        format!("--unit={name}.service"),
        format!("--property=RuntimeDirectory={APPLICATION}/{DIRECTORY_PREFIX}{name}"),
        format!("--property=ExecStartPre=\"{quoted}\" start {name}"),
        format!("--property=ExecStopPost=\"{quoted}\" finish {name}"),
      ];
      words.extend(properties.iter().map(String::as_str));
      words.extend([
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
  let name = validated(job.0)?;
  let unit = format!("{name}.service");
  let Ok(command) = Command::external(Program::Systemctl, &["--user", "stop", "--", &unit]);

  Ok(command)
}
