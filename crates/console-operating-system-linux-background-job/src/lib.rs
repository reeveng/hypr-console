//! Systemd owns named background jobs. The runtime keeps the last outcome for
//! each name after systemd removes the active run's directory.

#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]

pub mod queue;
mod records;

use std::cmp::Ordering;
use std::io;
use std::path::Path;

use console_core_external_programs::Program;
use console_core_internal_programs::{InternalProgram, LocalInternalPrograms};
use console_core_never::Never;
use console_core_places::LocalPlaces;
use console_core_places::{APPLICATION, Base, application_runtime};
use console_program_contract::background_job::{Action, Activity, Id, Key, Name, Status};
use console_program_contract::{Command, EventGroup, ExitStatus};
use console_program_runtime::Effect;
use console_program_runtime::background_job::Platform;
use console_program_runtime::commands::{self, Invocation, Streams};

use console_operating_system_linux_program_runtime::commands::{Linux, Timing};
use records::Records;

pub use records::{ServiceExit, ServiceReport, parse_id, record};

const DIRECTORY_PREFIX: &str = "background-job-";

#[derive(Clone, Copy)]
pub struct BackgroundJobs;

impl Platform for BackgroundJobs {
  type Error = io::Error;

  fn apply(&self, action: &Action) -> io::Result<()> {
    match action {
      Action::Batch(items) => queue::batch(items),
      Action::Pausable(effect) => effect.run(&mut BackgroundJobs),
      Action::Start { job, command } => operate(job.0, Operation::Start(command, None)),
      Action::Stop(job) => operate(job.0, Operation::Stop(None)),
      Action::StopRun { job, id } => operate(job.0, Operation::Stop(Some(*id))),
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

enum Operation<'a> {
  Start(&'a Command, Option<Key>),
  Stop(Option<Id>),
}

fn operate(target: &str, operation: Operation<'_>) -> io::Result<()> {
  let name = validated(target)?;
  let records = Records::open(name)?;
  let _locked = records.lock()?;
  let Ok(mut platform) = Linux::new(Timing::Background);
  let command = match operation {
    Operation::Start(command, key) => {
      let invocation = commands::resolve(command).run(&mut platform)?;

      service(&invocation, WaitFor::Start(name, key))?
    }
    Operation::Stop(expected) => {
      let current = records.active_id()?;

      match (expected, current) {
        (Some(id), Some(active)) => match active.0.cmp(&id.0) {
          Ordering::Equal => records.cancel(active)?,
          Ordering::Less | Ordering::Greater => return Ok(()),
        },
        (Some(_), None) => return Ok(()),
        (None, Some(active)) => records.cancel(active)?,
        (None, None) => {}
      }

      stop(name)?
    }
  };
  let answer = commands::run(&command, Streams::COLLECT).run(&mut platform)?;

  match answer.status {
    ExitStatus::Success => Ok(()),
    ExitStatus::Failure(_) | ExitStatus::Interrupt => {
      let status = records.status()?;

      match (operation, status) {
        (Operation::Start(..), Status::Running(_))
        | (Operation::Stop(_), Status::Idle | Status::Finished { .. }) => Ok(()),
        (Operation::Start(..), Status::Idle | Status::Finished { .. })
        | (Operation::Stop(_), Status::Running(_)) => {
          Err(io::Error::other(answer.error_output.trim()))
        }
      }
    }
  }
}

pub fn changes() -> Result<Option<EventGroup>, Never> {
  let Ok(root) = LocalPlaces::run(application_runtime());

  Ok(root.map(EventGroup::Path))
}

pub enum DirectoryChange<'a> {
  Runtime,
  Task(&'a str),
  Unrelated,
}

pub fn changed(at: &Path) -> Result<DirectoryChange<'_>, Never> {
  Ok(match at.file_name().and_then(|name| name.to_str()) {
    Some(APPLICATION) => DirectoryChange::Runtime,
    Some(name) => match name.strip_prefix(DIRECTORY_PREFIX) {
      Some(job) => DirectoryChange::Task(job),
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

enum WaitFor<'a> {
  Start(&'a str, Option<Key>),
  Exit,
}

fn service(
  invocation: &Invocation<std::path::PathBuf>,
  waiting: WaitFor<'_>,
) -> io::Result<Command> {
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
    WaitFor::Start(target, scheduled) => {
      let name = validated(target)?;
      let suffix = match scheduled {
        Some(Key(key)) => format!(" {key:032x}"),
        None => String::new(),
      };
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
        format!("--property=ExecStopPost=\"{quoted}\" finish {name}{suffix}"),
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

fn stop(name: &str) -> io::Result<Command> {
  let unit = format!("{name}.service");
  let Ok(command) = Command::external(Program::Systemctl, &["--user", "stop", "--", &unit]);

  Ok(command)
}

#[doc = "Include running jobs from older clients and jobs without a restart policy."]
pub fn active_names() -> io::Result<Vec<String>> {
  use console_core_atomic_writes::{LocalFiles, filesystem};

  let Ok(root) = LocalPlaces::run(application_runtime());
  let folder = match root {
    Some(folder) => folder,
    None => return Ok(Vec::new()),
  };
  let files = match LocalFiles::run(filesystem::read_directory(folder)) {
    Ok(files) => files,
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
      Ordering::Equal => return Ok(Vec::new()),
      Ordering::Less | Ordering::Greater => return Err(fault),
    },
  };
  let mut names = Vec::new();

  for file in files {
    let entry = file?;
    let path = entry.path();
    let Ok(change) = changed(&path);

    match change {
      DirectoryChange::Task(name) => {
        let metadata = match LocalFiles::run(filesystem::link_metadata(&path)) {
          Ok(metadata) => metadata,
          Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
            Ordering::Equal => continue,
            Ordering::Less | Ordering::Greater => return Err(fault),
          },
        };
        names.extend(metadata.is_dir().then(|| name.to_owned()));
      }
      DirectoryChange::Runtime | DirectoryChange::Unrelated => {}
    }
  }

  names.sort();
  Ok(names)
}
