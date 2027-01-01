//! Select host implementations for process output, deadlines, and exit.
//!
//! An interrupted probe gives no exit status. The enclosing wait still owns
//! its original deadline and decides whether there is time for another probe.

#![forbid(unsafe_code)]

use std::io;
use std::process::{Child, Command, ExitStatus, Output};

pub use console_core_state_machine::portable::Effect;

use console_core_never::Never;
use std::path::PathBuf;

cfg_select! {
  unix => {
    mod provider {
      cfg_select! {
        target_os = "linux" => {
          pub use console_operating_system_linux_process_execution::{
            ExitWatch, executable, pipe, replace, search_path, timed_input, watch_exit,
          };
        }
        _ => {
          pub use console_operating_system_unix_processes::{
            ExitWatch, executable, pipe, replace, search_path, timed_input, watch_exit,
          };
        }
      }
    }

    pub mod commands;
    pub use provider::pipe;
    #[path = "bounded.rs"]
    mod host;
  }
  _ => {
    #[path = "standard.rs"]
    mod host;
  }
}

mod private_line;
pub use private_line::PrivateLine;

trait Processes {
  const RESOLUTION: LaunchResolution;

  fn wait(command: &mut Command) -> io::Result<ExitStatus>;

  fn capture(command: &mut Command) -> io::Result<Output>;

  fn wait_child(child: &mut Child) -> io::Result<ExitStatus>;

  fn collect_child(child: Child) -> io::Result<Output>;

  fn search_path() -> Result<Vec<PathBuf>, Never>;

  fn executable(metadata: &std::fs::Metadata) -> io::Result<()>;

  fn replace(command: &mut Command) -> io::Result<Never>;

  fn private_line(input: io::StdinLock<'_>) -> io::Result<PrivateLine>;
}

use host::Local;

#[must_use = "this effect does nothing until it is run"]
pub fn wait_for_exit() -> impl Effect<ExitStatus, io::Error, Command> {
  Local::wait
}

#[must_use = "this effect does nothing until it is run"]
pub fn capture_output() -> impl Effect<Output, io::Error, Command> {
  Local::capture
}

pub fn exit_observation(
  observation: io::Result<Option<ExitStatus>>,
) -> io::Result<Option<ExitStatus>> {
  match observation {
    Err(fault) => match console_core_computer_concepts::Equality::from(
      fault.kind() == io::ErrorKind::Interrupted,
    ) {
      console_core_computer_concepts::Equality::Equal => Ok(None),
      console_core_computer_concepts::Equality::Unequal => Err(fault),
    },
    Ok(observed) => Ok(observed),
  }
}

pub fn wait_child(child: &mut Child) -> io::Result<ExitStatus> {
  Local::wait_child(child)
}

pub fn collect_child(child: Child) -> io::Result<Output> {
  Local::collect_child(child)
}

pub enum LaunchResolution {
  Search,
  System,
}

pub fn launch_resolution() -> Result<LaunchResolution, Never> {
  Ok(Local::RESOLUTION)
}

pub fn default_search_path() -> Result<Vec<PathBuf>, Never> {
  Local::search_path()
}

pub fn require_executable(metadata: &std::fs::Metadata) -> io::Result<()> {
  let () = metadata
    .is_file()
    .then_some(())
    .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "expected a regular file"))?;

  Local::executable(metadata)
}

#[must_use = "this effect does nothing until it is run"]
pub fn replace_process() -> impl Effect<Never, io::Error, Command> {
  Local::replace
}
