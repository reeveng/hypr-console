//! Select host implementations for process output, deadlines, and exit.
//!
//! An interrupted probe gives no exit status. The enclosing wait still owns
//! its original deadline and decides whether there is time for another probe.

use std::io;
use std::process::{Child, Command, ExitStatus, Output};

pub use console_core_state_machine::portable::Effect;

#[cfg(unix)]
pub mod commands;
#[cfg(unix)]
pub mod pipe;

mod private_line;
pub use private_line::PrivateLine;

#[must_use = "this effect does nothing until it is run"]
pub fn wait_for_exit() -> impl Effect<ExitStatus, io::Error, Command> {
  cfg_select! {
    unix => commands::command_status(commands::COMMAND_TIMEOUT),
    _ => Command::status,
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn capture_output() -> impl Effect<Output, io::Error, Command> {
  cfg_select! {
    unix => |command: &mut Command| {
      command.stdin(std::process::Stdio::null());
      commands::capture_command(commands::COMMAND_BUDGET).run(command)
    },
    _ => Command::output,
  }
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
  cfg_select! {
    unix => {
      drop(child.stdin.take());
      commands::wait_child(child, commands::COMMAND_TIMEOUT)
    }
    _ => child.wait(),
  }
}

pub fn collect_child(child: Child) -> io::Result<Output> {
  cfg_select! {
    unix => commands::collect_child(child, commands::COMMAND_BUDGET, &mut commands::IgnoreOutput),
    _ => child.wait_with_output(),
  }
}

pub enum LaunchResolution {
  Search,
  System,
}

pub fn launch_resolution() -> Result<LaunchResolution, console_core_never::Never> {
  cfg_select! {
    unix => Ok(LaunchResolution::Search),
    _ => Ok(LaunchResolution::System),
  }
}

pub fn default_search_path() -> Result<Vec<std::path::PathBuf>, console_core_never::Never> {
  cfg_select! {
    unix => Ok(vec![std::path::PathBuf::from("/bin"), std::path::PathBuf::from("/usr/bin")]),
    _ => Ok(Vec::new()),
  }
}

pub fn require_executable(metadata: &std::fs::Metadata) -> io::Result<()> {
  let () = metadata
    .is_file()
    .then_some(())
    .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "expected a regular file"))?;

  cfg_select! {
    unix => {
      use std::os::unix::fs::PermissionsExt;

      match metadata.permissions().mode() & 0o111 {
        0 => Err(io::Error::new(io::ErrorKind::PermissionDenied, "file is not executable")),
        _ => Ok(()),
      }
    }
    _ => Ok(()),
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn replace_process() -> impl Effect<console_core_never::Never, io::Error, Command> {
  |command: &mut Command| {
    cfg_select! {
      unix => {
        use std::os::unix::process::CommandExt;

        Err(command.exec())
      }
      _ => {
        let _ = command;
        Err(io::ErrorKind::Unsupported.into())
      }
    }
  }
}
