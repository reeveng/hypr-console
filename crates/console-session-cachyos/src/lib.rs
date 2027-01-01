//! Switch between the Console desktop and CachyOS Handheld's Steam session.

use console_core_time::Duration;
use std::ffi::{OsStr, OsString};
use std::io;
use std::process::{Command, ExitStatus, Output, Stdio};

use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::{Effect, Program, replace_process};
use console_device_internal_programs::InternalCommand as _;
use console_device_internal_programs::{InternalProgram, LocalInternalPrograms};
use console_core_never::Never;
use console_program_lifetime::{capture_output, wait_for_exit};
use console_session::{DESKTOP_ENTRY, Session, SwitchBackend};
use console_operating_system_waiting::clock::{Clock, LiveClock};
use console_operating_system_waiting::{Schedule, until_some_handed_result};

mod handoff;

use handoff::game;

pub type Failure = Box<dyn std::error::Error>;

const GAME_ENTRY: &str = "gamescope-session.desktop";
const GAME_TARGET: &str = "gamescope-session.target";
const SWITCHER: &str = "/usr/local/bin/steamos-session-select";
const DESKTOP_REQUEST: &str = "plasma";
const GAME_REQUEST: &str = "gamescope";

pub struct CachyOs;

impl SwitchBackend for CachyOs {
  fn current(&mut self) -> Result<Session, Never> {
    let Ok(mut systemctl) = Program::Systemctl.command();
    systemctl.args(["--user", "is-active", "--quiet", GAME_TARGET]);

    Ok(match wait_for_exit().run(&mut systemctl) {
      Ok(status) => match status.code() {
        Some(0) => Session::Game,
        Some(_) | None => Session::Desktop,
      },
      Err(fault) => {
        console_core_logging::warn!("could not query the Steam session: {fault}");

        Session::Desktop
      }
    })
  }

  fn switch_command(&self, to: Session) -> Result<Vec<String>, Never> {
    let request = match to {
      Session::Desktop => DESKTOP_REQUEST,
      Session::Game => GAME_REQUEST,
    };

    Ok(vec![SWITCHER.to_string(), request.to_string()])
  }
}

pub trait SwitchServices {
  type Clock: Clock;

  fn wait(&mut self, command: &mut Command) -> io::Result<ExitStatus>;

  fn capture(&mut self, command: &mut Command) -> io::Result<Output>;

  fn replace(&mut self, command: &mut Command) -> Result<Never, io::Error>;

  fn leave_desktop(&mut self) -> io::Result<()>;

  fn steam_state(&mut self, user: SteamUser) -> io::Result<Steam>;

  fn clock(&mut self) -> Result<Self::Clock, Never>;
}

pub struct LocalSwitch;

impl LocalSwitch {
  pub fn run<Value, Error>(effect: impl Effect<Value, Error, Self>) -> Result<Value, Error> {
    effect.provide(Self).run(&mut ())
  }
}

impl SwitchServices for LocalSwitch {
  type Clock = LiveClock;

  fn wait(&mut self, command: &mut Command) -> io::Result<ExitStatus> {
    wait_for_exit().run(command)
  }

  fn capture(&mut self, command: &mut Command) -> io::Result<Output> {
    capture_output().run(command)
  }

  fn replace(&mut self, command: &mut Command) -> Result<Never, io::Error> {
    replace_process().run(command)
  }

  fn leave_desktop(&mut self) -> io::Result<()> {
    let Ok(mut resume) = LocalInternalPrograms::run(InternalProgram::Resume.command());
    resume.args(["finish", "logout"]);
    let status = self.wait(&mut resume)?;

    match status.code() {
      Some(0) => Ok(()),
      Some(_) | None => Err(io::Error::other(format!(
        "saving and leaving the desktop: {status}"
      ))),
    }
  }

  fn steam_state(&mut self, SteamUser(user): SteamUser) -> io::Result<Steam> {
    let Ok(mut pgrep) = Program::Pgrep.command();
    pgrep
      .args(["-u", &user.to_string(), "-x", "steam"])
      .stdout(Stdio::null())
      .stderr(Stdio::null());
    let status = self.wait(&mut pgrep)?;

    Steam::from_exit_code(status.code())
      .map_err(|PgrepFailure| io::Error::other(format!("pgrep exited with {status}")))
  }

  fn clock(&mut self) -> Result<Self::Clock, Never> {
    LiveClock::started()
  }
}

fn select(session: &str, services: &mut impl SwitchServices) -> io::Result<()> {
  let Ok(helper) = Program::SteamSetSession.name();
  let Ok(mut command) = Program::Pkexec.command();
  command.args([helper, session]);
  let status = services.wait(&mut command)?;

  match status.code() {
    Some(0) => Ok(()),
    Some(_) | None => Err(io::Error::other(format!(
      "the session selector exited with {status}"
    ))),
  }
}

fn stop_steam(services: &mut impl SwitchServices) -> Result<(), Never> {
  let Ok(mut steam) = Program::Steam.command();

  steam.arg("-shutdown");

  match services.wait(&mut steam) {
    Ok(status) => match status.code() {
      Some(0) => {}
      Some(_) | None => {
        console_core_logging::warn!("Steam shutdown request exited with {status}")
      }
    },
    Err(fault) => console_core_logging::warn!("could not request Steam shutdown: {fault}"),
  }

  Ok(())
}

#[derive(Debug, PartialEq, Eq)]
pub enum Steam {
  Running,
  Gone,
}

#[derive(Debug, PartialEq, Eq)]
struct PgrepFailure;

impl Steam {
  fn from_exit_code(code: Option<i32>) -> Result<Self, PgrepFailure> {
    match code {
      Some(0) => Ok(Self::Running),
      Some(1) => Ok(Self::Gone),
      Some(_) | None => Err(PgrepFailure),
    }
  }
}

#[derive(Clone, Copy)]
pub struct SteamUser(u32);

fn steam_user(services: &mut impl SwitchServices) -> io::Result<SteamUser> {
  let Ok(mut id) = Program::Id.command();
  id.arg("-u");
  let output = services.capture(&mut id)?;

  match output.status.code() {
    Some(0) => {}
    Some(_) | None => {
      return Err(io::Error::other(format!(
        "id exited with {}",
        output.status
      )));
    }
  }

  let user = std::str::from_utf8(&output.stdout)
    .map_err(|fault| io::Error::new(io::ErrorKind::InvalidData, fault))?;
  user
    .trim()
    .parse()
    .map(SteamUser)
    .map_err(|fault| io::Error::new(io::ErrorKind::InvalidData, fault))
}

fn settle(services: &mut impl SwitchServices) -> io::Result<()> {
  let user = steam_user(services)?;
  let before = services.steam_state(user)?;

  match before {
    Steam::Gone => return Ok(()),
    Steam::Running => {}
  }

  let Ok(()) = stop_steam(services);

  let Ok(schedule) = Schedule::asking_every(Duration::from_secs(10), Duration::from_secs(1));
  let Ok(mut clock) = services.clock();
  let exited = console_operating_system_waiting::Effect::run(
    until_some_handed_result(schedule, services, |services_2| {
      let current = services_2.steam_state(user)?;

      Ok::<_, io::Error>(match current {
        Steam::Gone => Some(Steam::Gone),
        Steam::Running => None,
      })
    }),
    &mut clock,
  )?;

  settle_with_exited(exited)
}

fn settle_with_exited(exited: Option<Steam>) -> io::Result<()> {
  match exited {
    Some(Steam::Gone | Steam::Running) => {}
    None => {
      console_core_logging::debug!("Steam was still running when its shutdown deadline passed")
    }
  }

  Ok(())
}

fn clear_desktop_environment(services: &mut impl SwitchServices) -> Result<(), Never> {
  let Ok(mut unset) = Program::Systemctl.command();
  unset.args([
    "--user",
    "unset-environment",
    "DISPLAY",
    console_compositor::session::SIGNATURE,
    console_compositor::session::DISPLAY,
    "XDG_CURRENT_DESKTOP",
  ]);

  match services.wait(&mut unset) {
    Ok(status) => match status.code() {
      Some(0) => {}
      Some(_) | None => console_core_logging::warn!("clearing the desktop environment: {status}"),
    },
    Err(fault) => console_core_logging::warn!("clearing the desktop environment: {fault}"),
  }

  Ok(())
}

fn desktop(services: &mut impl SwitchServices) -> Result<(), Failure> {
  select(DESKTOP_ENTRY, services)
    .map_err(|fault| format!("the session was not recorded; staying in game mode: {fault}"))?;

  let ::core::result::Result::Ok(()) = stop_steam(services);
  let Err(fault) = stop_target(GAME_TARGET, services);

  Err(Failure::from(fault))
}

fn stop_target(target: &str, services: &mut impl SwitchServices) -> io::Result<Never> {
  let Ok(mut systemctl) = Program::Systemctl.command();
  systemctl.args(["--user", "stop", target]);
  services.replace(&mut systemctl)
}

#[must_use = "this effect does nothing until it is run"]
pub fn switch<Dependency: SwitchServices>(
  arguments: Vec<OsString>,
) -> impl Effect<(), Failure, Dependency> {
  move |services: &mut Dependency| match arguments.first().and_then(|value| OsStr::to_str(value))
  {
    Some(GAME_REQUEST | "gamescope-session") => game(services),
    Some(DESKTOP_REQUEST | "plasma-session") => desktop(services),
    Some("persistent") => Ok(()),
    Some("oneshot") => Err(Failure::from(
      "this machine does not boot into Game Mode; see the masked unit",
    )),
    Some(_) | None => {
      let Ok(mut stock) = Program::StockSessionSelect.command();
      stock.args(arguments);
      let Err(fault) = services.replace(&mut stock);
      Err(Failure::from(fault))
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[derive(Debug, PartialEq, Eq)]
  enum Handoff {
    CheckSteam,
    StopSteam,
    SaveAndExit,
    ClearEnvironment,
    StopDesktop,
  }

  struct SwitchTrace {
    operations: Vec<Handoff>,
    steam: Steam,
  }

  impl SwitchServices for SwitchTrace {
    type Clock = LiveClock;

    fn wait(&mut self, command: &mut Command) -> io::Result<ExitStatus> {
      match command.get_args().next().and_then(OsStr::to_str) {
        Some("--user") => {
          self.operations.push(Handoff::ClearEnvironment);

          Ok(ExitStatus::default())
        }
        Some("-shutdown") => {
          self.operations.push(Handoff::StopSteam);

          Ok(ExitStatus::default())
        }
        Some(_) | None => Ok(ExitStatus::default()),
      }
    }

    fn capture(&mut self, _command: &mut Command) -> io::Result<Output> {
      Ok(Output {
        status: ExitStatus::default(),
        stdout: b"1000\n".to_vec(),
        stderr: Vec::new(),
      })
    }

    fn replace(&mut self, _command: &mut Command) -> Result<Never, io::Error> {
      self.operations.push(Handoff::StopDesktop);

      Err(io::Error::other("fixture reached the final exec"))
    }

    fn leave_desktop(&mut self) -> io::Result<()> {
      self.operations.push(Handoff::SaveAndExit);

      Ok(())
    }

    fn steam_state(&mut self, _user: SteamUser) -> io::Result<Steam> {
      self.operations.push(Handoff::CheckSteam);

      Ok(std::mem::replace(&mut self.steam, Steam::Gone))
    }

    fn clock(&mut self) -> Result<Self::Clock, Never> {
      LiveClock::started()
    }
  }

  #[test]
  fn game_mode_stops_steam_then_saves_and_leaves_the_desktop() {
    let mut trace = SwitchTrace {
      operations: Vec::new(),
      steam: Steam::Running,
    };
    let result = game(&mut trace);

    assert!(
      matches!(result, Err(fault) if fault.to_string().ends_with("fixture reached the final exec"))
    );
    assert_eq!(
      trace.operations,
      [
        Handoff::CheckSteam,
        Handoff::StopSteam,
        Handoff::CheckSteam,
        Handoff::SaveAndExit,
        Handoff::ClearEnvironment,
        Handoff::StopDesktop,
      ],
    );
  }

  #[test]
  fn only_pgrep_no_match_means_steam_exited() {
    assert_eq!(Steam::from_exit_code(Some(0)), Ok(Steam::Running));
    assert_eq!(Steam::from_exit_code(Some(1)), Ok(Steam::Gone));
    assert_eq!(Steam::from_exit_code(Some(2)), Err(PgrepFailure));
    assert_eq!(Steam::from_exit_code(None), Err(PgrepFailure));
  }

  #[test]
  fn both_directions_use_the_installed_compatibility_switcher() {
    assert_eq!(
      CachyOs.switch_command(Session::Game),
      Ok(vec![
        "/usr/local/bin/steamos-session-select".to_string(),
        "gamescope".to_string()
      ])
    );
    assert_eq!(
      CachyOs.switch_command(Session::Desktop),
      Ok(vec![
        "/usr/local/bin/steamos-session-select".to_string(),
        "plasma".to_string()
      ])
    );
  }
}
