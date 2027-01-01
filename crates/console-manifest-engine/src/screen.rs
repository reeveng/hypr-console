//! The monitor block this machine's own panel wants.
//!
//! Everything else an apply writes comes out of the tree. This comes out of the
//! machine, for the reason the controller's router profile does: what it holds
//! is read off the hardware in front of it, so a copy in the tree would be one
//! machine's answer carried to all of them -- which is what the block in
//! `hyprland.lua` was, and it is left there as the seed this is read after.
//!
//! An apply is where it belongs because an apply is the one thing that happens
//! on a machine before anyone logs into it. A session could write it, and the
//! first login would already have been on someone else's panel by then.
//!
//! The file is in a person's home and this runs as root, so it is handed over
//! afterwards. A config file in someone's home owned by root is a file they
//! cannot edit and a directory the next thing cannot write into, which is the
//! same fault `install` already answers for everything the manifest names.

use console_operating_system_atomic_writes::LocalFiles;
use std::path::Path;

use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::Program;
use console_core_never::Never;
use console_device_screen::{DRAWN_AT, kernel};

use crate::machine;

pub const BACKLIGHT_RULE: &str = "/etc/udev/rules.d/90-console-backlight.rules";

pub fn refresh_backlight() -> Result<(), Never> {
  let Ok(reloaded) = udevadm(&["control", "--reload-rules"]);

  match reloaded.ran {
    machine::Ran::Fine => {}
    machine::Ran::Badly => {
      console_core_logging::warn!(
        "could not reload udev rules for the backlight: {}",
        reloaded.said
      );

      return Ok(());
    }
  }

  let Ok(triggered) = udevadm(&[
    "trigger",
    "--action=add",
    "--subsystem-match=backlight",
    "--settle",
  ]);

  match triggered.ran {
    machine::Ran::Fine => {}
    machine::Ran::Badly => {
      console_core_logging::warn!(
        "could not refresh backlight permissions: {}",
        triggered.said
      );
    }
  }

  Ok(())
}

fn udevadm(arguments: &[&str]) -> Result<machine::CommandOutput, Never> {
  let Ok(mut command) = Program::Udevadm.command_from(Path::new("/usr/bin"));

  machine::LocalCommands::run(machine::capture(command.env_clear().args(arguments)))
}

pub fn wrote(home: &Path) -> Result<Option<String>, Never> {
  let Ok(found) = kernel::LocalFiles::run(kernel::here());

  let panel = match found {
    Some(panel) => panel,
    None => {
      eprintln!(
        "the kernel says nothing about a screen under {}, so the block in the \
                 compositor's own file is what stands",
        kernel::DRM
      );

      return Ok(None);
    }
  };

  let Ok(at) = kernel::at(home);
  let Ok(block) = panel.block(DRAWN_AT);

  let holding = match at.parent() {
    Some(holding) => holding,
    None => return Ok(None),
  };

  wrote_with_holding(&at, &block, holding)
}

fn wrote_with_holding(
  at: &std::path::PathBuf,
  block: &str,
  holding: &Path,
) -> Result<Option<String>, Never> {
  match LocalFiles::run(console_operating_system_atomic_writes::filesystem::create_folders(
    holding,
  )) {
    Ok(()) => {}
    Err(fault) => {
      eprintln!("{}: {fault}", holding.display());

      return Ok(None);
    }
  }

  let Ok(()) = handed_over(holding);

  match LocalFiles::run(console_operating_system_atomic_writes::write_and_sync(
    at,
    block.as_bytes(),
  )) {
    Ok(()) => {}
    Err(fault) => {
      eprintln!("{fault}");

      return Ok(None);
    }
  }

  let Ok(()) = handed_over(at);

  Ok(Some(at.display().to_string()))
}

fn handed_over(at: &Path) -> Result<(), Never> {
  match machine::handed_over(at) {
    Ok(()) => {}
    Err(fault) => eprintln!("{fault}"),
  }

  Ok(())
}
