//! Systemd owns named background jobs. The runtime keeps the last outcome for
//! each name after systemd removes the active run's directory.

#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]

pub mod queue;
mod records;

use std::cmp::Ordering;
use std::io;
use std::path::Path;

use console_core_never::Never;
use console_device_external_programs::Program;
use console_device_internal_programs::InternalCommand as _;
use console_device_internal_programs::{InternalProgram, LocalInternalPrograms};
use console_device_locations::LocalPlaces;
use console_device_locations::{APPLICATION, Base, application_runtime};
use console_program_contract::background_job::{Action, Activity, Id, Key, Name, Status};
use console_program_contract::{Answer, Command, EventGroup, ExitStatus};
use console_program_runtime::Effect;
use console_program_runtime::background_job::Platform;
use console_program_runtime::commands::{self, Invocation, Streams};

use console_operating_system_linux_program_runtime::commands::{Linux, Timing};
use records::{JobName, Records};

pub use records::{ServiceExit, ServiceReport, parse_id, parse_key};

pub use queue::record;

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

    Ok(Activity::from(state))
  }

  fn status(&self, job: Name) -> io::Result<Status> {
    let name = JobName::try_from(job.0)?;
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

#[derive(Clone, Copy)]
enum Operation<'a> {
  Start(&'a Command, Option<Key>),
  Stop(Option<Id>),
  StopKey(Key),
}

#[derive(Debug, PartialEq, Eq)]
enum StopPlan {
  IgnoreStale,
  StopUnit,
  Cancel(Id),
}

impl StopPlan {
  fn requested(expected: Option<Id>, active: Option<Id>) -> Result<Self, Never> {
    Ok(match (expected, active, expected == active) {
      (Some(_), None, _) | (Some(_), Some(_), false) => Self::IgnoreStale,
      (None, Some(id), _) | (Some(_), Some(id), true) => Self::Cancel(id),
      (None, None, _) => Self::StopUnit,
    })
  }

  fn command(self, records: &Records, name: JobName<'_>) -> io::Result<Option<Command>> {
    match self {
      Self::IgnoreStale => return Ok(None),
      Self::StopUnit => {}
      Self::Cancel(id) => records.cancel(id)?,
    }

    stop(name).map(Some)
  }
}

impl Operation<'_> {
  fn command(
    self,
    name: JobName<'_>,
    records: &Records,
    platform: &mut Linux,
  ) -> io::Result<Option<Command>> {
    match self {
      Self::Start(command, key) => {
        let invocation = commands::resolve(command).run(platform)?;
        service(&invocation, WaitFor::Start(name, key)).map(Some)
      }
      Self::StopKey(key) => {
        let _writing = queue::lock_records()?;
        let current = records.active_run()?;
        match current.and_then(|run| (run.key == Some(key)).then_some(run.id)) {
          Some(id) => StopPlan::Cancel(id).command(records, name),
          None => Ok(None),
        }
      }
      Self::Stop(expected) => {
        let _writing = queue::lock_records()?;
        let current = records.active_id()?;
        let Ok(plan) = StopPlan::requested(expected, current);
        plan.command(records, name)
      }
    }
  }

  fn reconcile(self, records: &Records, answer: Answer) -> io::Result<()> {
    match answer.status {
      ExitStatus::Success => Ok(()),
      ExitStatus::Failure(_) | ExitStatus::Interrupt => {
        let observed = records.status()?;
        let expected = match self {
          Self::Start(..) => Activity::Running,
          Self::Stop(_) | Self::StopKey(_) => Activity::Idle,
        };

        (Activity::from(observed) == expected)
          .then_some(())
          .ok_or_else(|| io::Error::other(answer.error_output.trim()))
      }
    }
  }
}

fn operate(target: &str, operation: Operation<'_>) -> io::Result<()> {
  let name = JobName::try_from(target)?;
  let records = Records::open(name)?;
  let _locked = records.lock()?;
  let Ok(mut platform) = Linux::new(Timing::Background);
  execute(operation, name, &records, &mut platform)
}

fn execute(
  operation: Operation<'_>,
  name: JobName<'_>,
  records: &Records,
  platform: &mut Linux,
) -> io::Result<()> {
  let selected = operation.command(name, records, platform)?;

  match selected {
    Some(command) => {
      let answer = commands::run(&command, Streams::COLLECT).run(platform)?;
      operation.reconcile(records, answer)
    }
    None => Ok(()),
  }
}

pub fn changes() -> Result<Option<EventGroup>, Never> {
  let Ok(root) = LocalPlaces::run(application_runtime());

  Ok(root.map(|folder| {
    let Ok(path) = console_operating_system_unix::file_paths::encode(&folder);
    EventGroup::Path(path)
  }))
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

pub fn command_waiting_for_completion(command: &Command) -> io::Result<Command> {
  let Ok(mut platform) = Linux::new(Timing::Background);
  let invocation = commands::resolve(command).run(&mut platform)?;

  service(&invocation, WaitFor::Exit)
}

enum WaitFor<'a> {
  Start(JobName<'a>, Option<Key>),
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
    console_device_locations::HOME,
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
      let args = service_properties(target, scheduled)?;
      properties = args;
      words.extend(properties.iter().map(String::as_str));
      words.extend([
        "--slice=background.slice",
        "--nice=19",
        "--property=CPUWeight=10",
        "--property=CPUQuota=25%",
        "--property=CPUQuotaPeriodSec=4ms",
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

fn service_properties(target: JobName<'_>, scheduled: Option<Key>) -> io::Result<[String; 4]> {
  let Ok(name) = target.text();
  let suffix = match scheduled {
    Some(key) => format!(" {key:032x}"),
    None => String::new(),
  };
  let Ok(helper_path) = LocalInternalPrograms::run(InternalProgram::BackgroundJobOutcome.at());
  let helper = helper_path
    .to_str()
    .ok_or_else(|| io::Error::other("the job outcome helper path must be UTF-8"))?;
  let quoted = helper
    .replace('\\', "\\\\")
    .replace('"', "\\\"")
    .replace('%', "%%");
  Ok([
    format!("--unit={name}.service"),
    format!("--property=RuntimeDirectory={APPLICATION}/{DIRECTORY_PREFIX}{name}"),
    format!("--property=ExecStartPre=\"{quoted}\" start {name}{suffix}"),
    format!("--property=ExecStopPost=\"{quoted}\" finish {name}{suffix}"),
  ])
}

fn stop(target: JobName<'_>) -> io::Result<Command> {
  let Ok(name) = target.text();
  let unit = format!("{name}.service");
  let Ok(command) = Command::external(Program::Systemctl, &["--user", "stop", "--", &unit]);

  Ok(command)
}

fn optional<T>(result: io::Result<T>) -> io::Result<Option<T>> {
  match result {
    Ok(value) => Ok(Some(value)),
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
      Ordering::Equal => Ok(None),
      Ordering::Less | Ordering::Greater => Err(fault),
    },
  }
}

fn running_name(path: &Path) -> io::Result<Option<String>> {
  use console_operating_system_atomic_writes::{LocalFiles, filesystem};
  let Ok(change) = changed(path);

  match change {
    DirectoryChange::Task(name) => {
      let metadata = optional(LocalFiles::run(filesystem::link_metadata(path)))?;
      Ok(
        metadata
          .is_some_and(|entry| entry.is_dir())
          .then(|| name.to_owned()),
      )
    }
    DirectoryChange::Runtime | DirectoryChange::Unrelated => Ok(None),
  }
}

fn running_jobs()
-> io::Result<Option<console_operating_system_atomic_writes::filesystem::ReadDir>> {
  use console_operating_system_atomic_writes::{LocalFiles, filesystem};
  let Ok(root) = LocalPlaces::run(application_runtime());

  match root {
    Some(folder) => optional(LocalFiles::run(filesystem::read_directory(folder))),
    None => Ok(None),
  }
}

#[doc = "Include running jobs from older clients and jobs without a restart policy."]
pub fn active_names() -> io::Result<Vec<String>> {
  let files = running_jobs()?;
  let mut names = Vec::new();

  for file in files.into_iter().flatten() {
    let entry = file?;
    let name = running_name(&entry.path())?;
    names.extend(name);
  }

  names.sort();
  Ok(names)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn only_detached_jobs_take_the_background_limits() -> io::Result<()> {
    let invocation = Invocation {
      program: std::path::PathBuf::from("/example/program"),
      arguments: Vec::new(),
    };
    let name = JobName::try_from("test-job")?;
    let detached = service(&invocation, WaitFor::Start(name, None))?;
    let foreground = service(&invocation, WaitFor::Exit)?;

    let arguments = |command: Command| {
      command
        .arguments
        .into_iter()
        .collect::<std::collections::BTreeSet<_>>()
    };
    let limited = arguments(detached);
    let waited = arguments(foreground);

    for setting in [
      "--slice=background.slice",
      "--property=CPUWeight=10",
      "--property=CPUQuota=25%",
      "--property=CPUQuotaPeriodSec=4ms",
      "--nice=19",
    ] {
      assert_eq!(limited.get(setting).map(String::as_str), Some(setting));
      assert_eq!(waited.get(setting), None);
    }

    Ok(())
  }

  #[test]
  fn a_targeted_stop_only_cancels_the_matching_run() {
    let Ok(a) = Id::from_bits(1);
    let Ok(b) = Id::from_bits(2);

    for (expected, row) in [
      (
        None,
        [StopPlan::StopUnit, StopPlan::Cancel(a), StopPlan::Cancel(b)],
      ),
      (
        Some(a),
        [
          StopPlan::IgnoreStale,
          StopPlan::Cancel(a),
          StopPlan::IgnoreStale,
        ],
      ),
      (
        Some(b),
        [
          StopPlan::IgnoreStale,
          StopPlan::IgnoreStale,
          StopPlan::Cancel(b),
        ],
      ),
    ] {
      for (active, decision) in [None, Some(a), Some(b)].into_iter().zip(row) {
        let Ok(plan) = StopPlan::requested(expected, active);
        assert_eq!(plan, decision);
      }
    }
  }
}
