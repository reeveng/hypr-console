//! Contract between the manifest's service lifecycle and the host.
//! The host selects the user session. Each request addresses at most one
//! unit in that session. Verification follows all start attempts, and
//! recovery rechecks whether restarting each attempted unit is still safe.
//!
//! Older controllers launched shortcut windows in their service cgroup.
//! Leave the controller running unless it is the only process. The updated
//! executable will take effect at the next login. A single PID and newline
//! fit in 16 bytes, so larger groups never need to be enumerated.

use console_core_never::Never;
use console_operating_system_atomic_writes::{Effect, LocalFiles, Reader, read_bounded_text};
use console_operating_system_relative_paths::RelativePath;
use std::num::NonZeroU32;
use std::path::Path;

use crate::machine::{Ran, user_systemctl};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change<'a> {
  Reload,
  Enable(&'a str),
  Start(&'a str),
  Restart(&'a str),
  DisableNow(&'a str),
  Mask(&'a str),
  Unmask(&'a str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Enablement {
  Enabled,
  Masked,
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Activity {
  Active,
  Failed,
  Other,
}

const CONTROLLER: &str = "console-input-controller.service";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestartTiming {
  Now,
  NextLogin,
}

pub trait UnitManager {
  fn controller_restart(&self) -> Result<RestartTiming, Never>;

  fn restart_timing(&self, unit: &str) -> Result<RestartTiming, Never> {
    match unit {
      CONTROLLER => self.controller_restart(),
      _ => Ok(RestartTiming::Now),
    }
  }

  fn change(&mut self, action: Change<'_>) -> Result<Ran, Never>;

  fn enablement(&self, unit: &str) -> Result<Enablement, Never>;

  fn activity(&self, unit: &str) -> Result<Activity, Never>;
}

pub struct LocalUnits;

impl UnitManager for LocalUnits {
  fn controller_restart(&self) -> Result<RestartTiming, Never> {
    let Ok(reply) = user_systemctl(&["show", "-p", "MainPID", "-p", "ControlGroup", CONTROLLER]);

    match reply.ran {
      Ran::Fine => controller_restart(&reply.out, &mut LocalFiles),
      Ran::Badly => Ok(RestartTiming::NextLogin),
    }
  }

  fn change(&mut self, action: Change<'_>) -> Result<Ran, Never> {
    let Ok(result) = match action {
      Change::Reload => user_systemctl(&["daemon-reload"]),
      Change::Enable(unit) => user_systemctl(&["enable", unit]),
      Change::Start(unit) => user_systemctl(&["start", unit]),
      Change::Restart(unit) => user_systemctl(&["restart", unit]),
      Change::DisableNow(unit) => user_systemctl(&["disable", "--now", unit]),
      Change::Mask(unit) => user_systemctl(&["mask", unit]),
      Change::Unmask(unit) => user_systemctl(&["unmask", unit]),
    };

    Ok(result.ran)
  }

  fn enablement(&self, unit: &str) -> Result<Enablement, Never> {
    let Ok(reply) = user_systemctl(&["is-enabled", unit]);

    Ok(match reply.out.as_str() {
      "enabled" => Enablement::Enabled,
      "masked" => Enablement::Masked,
      _other => Enablement::Other,
    })
  }

  fn activity(&self, unit: &str) -> Result<Activity, Never> {
    let Ok(reply) = user_systemctl(&["is-active", unit]);

    Ok(match reply.out.as_str() {
      "active" => Activity::Active,
      "failed" => Activity::Failed,
      _other => Activity::Other,
    })
  }
}

fn controller_restart(properties: &str, files: &mut impl Reader) -> Result<RestartTiming, Never> {
  let main = properties
    .lines()
    .find_map(|line| line.strip_prefix("MainPID="));
  let pid = match main {
    Some(pid) => pid,
    None => return Ok(RestartTiming::NextLogin),
  };

  match pid.parse::<NonZeroU32>() {
    Ok(_valid) => {}
    Err(_invalid_pid) => return Ok(RestartTiming::NextLogin),
  }

  let members = controller_members(properties, files);

  Ok(match members {
    Ok(list) => match list.strip_prefix(pid) {
      Some("\n") => RestartTiming::Now,
      Some(_) | None => RestartTiming::NextLogin,
    },
    Err(_unreadable_or_too_large) => RestartTiming::NextLogin,
  })
}

fn controller_members(properties: &str, files: &mut impl Reader) -> std::io::Result<String> {
  use std::io::ErrorKind;

  let group = properties
    .lines()
    .find_map(|line| line.strip_prefix("ControlGroup=/"))
    .ok_or(ErrorKind::InvalidData)?;
  let path = Path::new(group);
  let relative = RelativePath::new(path).map_err(|_invalid_path| ErrorKind::InvalidData)?;

  match path.file_name().and_then(std::ffi::OsStr::to_str) {
    Some(CONTROLLER) => {}
    Some(_) | None => return Err(std::io::Error::from(ErrorKind::InvalidData)),
  }

  let members = Path::new("/sys/fs/cgroup")
    .join(relative)
    .join("cgroup.procs");

  read_bounded_text(&members, 16).run(files)
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::{Cores, fallen, restart_after_undo};

  #[derive(Debug, PartialEq, Eq)]
  enum Recorded {
    Reload,
    Restart(String),
    Unexpected,
  }

  #[derive(Default)]
  struct Session(Vec<Recorded>);

  impl UnitManager for Session {
    fn controller_restart(&self) -> Result<RestartTiming, Never> {
      Ok(RestartTiming::NextLogin)
    }

    fn change(&mut self, action: Change<'_>) -> Result<Ran, Never> {
      self.0.push(match action {
        Change::Reload => Recorded::Reload,
        Change::Restart(unit) => Recorded::Restart(unit.to_owned()),
        Change::Enable(_)
        | Change::Start(_)
        | Change::Mask(_)
        | Change::Unmask(_)
        | Change::DisableNow(_) => Recorded::Unexpected,
      });
      Ok(Ran::Badly)
    }

    fn enablement(&self, _unit: &str) -> Result<Enablement, Never> {
      Ok(Enablement::Enabled)
    }

    fn activity(&self, unit: &str) -> Result<Activity, Never> {
      Ok(match unit {
        "failed.service" => Activity::Failed,
        "running.service" | CONTROLLER => Activity::Active,
        _inactive => Activity::Other,
      })
    }
  }

  struct Members(&'static str);

  impl Reader for Members {
    fn bytes_up_to(&mut self, at: &Path, limit: u64) -> std::io::Result<Vec<u8>> {
      assert_eq!(
        at,
        Path::new("/sys/fs/cgroup/session.slice/console-input-controller.service/cgroup.procs")
      );
      assert_eq!(limit, 17);

      Ok(self.0.as_bytes().to_vec())
    }
  }

  #[test]
  fn only_the_main_controller_process_can_be_restarted_in_place() {
    let properties = format!("ControlGroup=/session.slice/{CONTROLLER}\nMainPID=43");
    assert_eq!(
      controller_restart(&properties, &mut Members("43\n")),
      Ok(RestartTiming::Now)
    );

    for members in ["43\n44\n", "44\n43\n", "44\n", "", "43\n1234567\n7654321\n"] {
      assert_eq!(
        controller_restart(&properties, &mut Members(members)),
        Ok(RestartTiming::NextLogin)
      );
    }

    for invalid in [
      "",
      "MainPID=43",
      "MainPID=43\nControlGroup=/../console-input-controller.service",
    ] {
      assert_eq!(
        controller_restart(invalid, &mut Members("43\n")),
        Ok(RestartTiming::NextLogin)
      );
    }
  }

  #[test]
  fn apply_and_rollback_leave_attached_windows_running() {
    let mut manager = Session::default();
    let Ok(mut going) = crate::going::Going::quiet();
    let services = [CONTROLLER.to_owned(), "running.service".to_owned()];
    let written = services
      .each_ref()
      .map(|name| format!("/etc/systemd/user/{name}"));
    let started = crate::Started {
      source: Path::new("."),
      written: &written,
    };
    let Ok(attempted) = crate::services_running(&mut manager, &mut going, &services, &started);
    let [controller, other] = &services;
    assert_eq!(attempted, [other]);
    let Ok(()) = restart_after_undo(&mut manager, &written, &[controller, other]);
    assert_eq!(
      manager.0,
      [
        Recorded::Restart(other.clone()),
        Recorded::Reload,
        Recorded::Restart(other.clone()),
      ]
    );
  }

  #[test]
  fn verification_and_recovery_only_touch_attempted_units() {
    let mut manager = Session::default();
    let Ok(one) = Cores::one();
    let failed = String::from("failed.service");
    let running = String::from("running.service");
    let attempts = [&failed, &running];
    let Ok(failures) = fallen(&manager, one, &attempts);
    assert_eq!(failures, ["failed.service"]);
    let written = [String::from("/etc/systemd/user/failed.service")];
    let Ok(()) = restart_after_undo(&mut manager, &written, &attempts);
    let Ok(()) = restart_after_undo(&mut manager, &[String::from("/etc/other")], &[]);
    assert_eq!(
      manager.0,
      [
        Recorded::Reload,
        Recorded::Restart(failed),
        Recorded::Restart(running)
      ]
    );
  }
}
