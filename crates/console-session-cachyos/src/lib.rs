//! Switch between the Console desktop and CachyOS Handheld's Steam session.

use std::ffi::{OsStr, OsString};
use std::io;
use std::process::{Command, ExitStatus, Output, Stdio};
use std::time::Duration;

use console_core_external_programs::{Effect, Program, replace_process};
use console_core_never::Never;
use console_program_lifetime::{capture_output, wait_for_exit};
use console_session::{DESKTOP_ENTRY, Session, SwitchBackend};
use console_waiting::clock::{Clock, LiveClock};
use console_waiting::{Schedule, until_some_handed_result};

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
      Ok(status) => match status.success().then_some(()) {
        Some(()) => Session::Game,
        None => Session::Desktop,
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

  fn leave_desktop(&mut self) -> Result<console_compositor::DispatchResult, Never>;

  fn clock(&mut self) -> Result<Self::Clock, Never>;
}

pub struct LocalSwitch;

impl LocalSwitch {
  pub fn run<Value, Error>(effect: impl Effect<Value, Error, Self>) -> Result<Value, Error> {
    effect.run(&mut Self)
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

  fn leave_desktop(&mut self) -> Result<console_compositor::DispatchResult, Never> {
    console_compositor::LocalCompositor::run(console_compositor::exit())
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

  match { ::core::primitive::bool::then_some(status.success(), ()) } {
    ::core::option::Option::Some(()) => Ok(()),
    ::core::option::Option::None => Err(io::Error::other(format!(
      "the session selector exited with {status}"
    ))),
  }
}

fn stop_steam(services: &mut impl SwitchServices) -> Result<(), Never> {
  let Ok(mut steam) = Program::Steam.command();

  steam.arg("-shutdown");

  match services.wait(&mut steam) {
    Ok(status) => match bool::then_some(status.success(), ()) {
      Some(()) => {}
      None => console_core_logging::warn!("Steam shutdown request exited with {status}"),
    },
    Err(fault) => console_core_logging::warn!("could not request Steam shutdown: {fault}"),
  }

  Ok(())
}

#[derive(Debug, PartialEq, Eq)]
enum Steam {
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

fn steam_state(user: &str, services: &mut impl SwitchServices) -> io::Result<Steam> {
  let Ok(mut pgrep) = Program::Pgrep.command();
  pgrep
    .args(["-u", user, "-x", "steam"])
    .stdout(Stdio::null())
    .stderr(Stdio::null());
  let status = services.wait(&mut pgrep)?;
  Steam::from_exit_code(status.code())
    .map_err(|PgrepFailure| io::Error::other(format!("pgrep exited with {status}")))
}

fn steam_user(services: &mut impl SwitchServices) -> io::Result<u32> {
  let Ok(mut id) = Program::Id.command();
  id.arg("-u");
  let output = services.capture(&mut id)?;

  match bool::then_some(output.status.success(), ()) {
    Some(()) => {}
    None => {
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
    .map_err(|fault| io::Error::new(io::ErrorKind::InvalidData, fault))
}

fn settle(services: &mut impl SwitchServices) -> io::Result<()> {
  let id = steam_user(services)?;
  let user = id.to_string();
  let before = steam_state(&user, services)?;

  match before {
    Steam::Gone => return Ok(()),
    Steam::Running => {}
  }

  let Ok(()) = stop_steam(services);

  let Ok(schedule) = Schedule::asking_every(Duration::from_secs(10), Duration::from_secs(1));
  let Ok(mut clock) = services.clock();
  let exited = console_waiting::Effect::run(
    until_some_handed_result(schedule, services, |services_2| {
      let current = steam_state(&user, services_2)?;

      Ok::<_, io::Error>(match current {
        Steam::Gone => Some(()),
        Steam::Running => None,
      })
    }),
    &mut clock,
  )?;

  match exited {
    Some(()) => {}
    None => {
      console_core_logging::debug!("Steam was still running when its shutdown deadline passed")
    }
  }

  Ok(())
}

fn game(services: &mut impl SwitchServices) -> Result<(), Failure> {
  match settle(services) {
    Ok(()) => {}
    Err(fault) => console_core_logging::warn!("could not check Steam shutdown: {fault}"),
  }

  select(GAME_ENTRY, services)
    .map_err(|fault| format!("the session was not recorded; staying on the desktop: {fault}"))?;

  let Ok(leaving) = services.leave_desktop();

  match leaving {
    console_compositor::DispatchResult::Failure(reason) => {
      select(DESKTOP_ENTRY, services)?;
      return Err(Failure::from(format!(
        "the compositor did not exit and the desktop session was restored: {reason}"
      )));
    }
    console_compositor::DispatchResult::Success => {}
  }

  let Ok(mut unset) = Program::Systemctl.command();
  unset.args([
    "--user",
    "unset-environment",
    "DISPLAY",
    console_compositor::session::SIGNATURE,
    console_compositor::session::DISPLAY,
    "XDG_CURRENT_DESKTOP",
  ]);
  let _cleared = services.wait(&mut unset);
  stop_target(console_session::TARGET, services)
}

fn desktop(services: &mut impl SwitchServices) -> Result<(), Failure> {
  select(DESKTOP_ENTRY, services)
    .map_err(|fault| format!("the session was not recorded; staying in game mode: {fault}"))?;

  let ::core::result::Result::Ok(()) = stop_steam(services);
  stop_target(GAME_TARGET, services)
}

fn stop_target(target: &str, services: &mut impl SwitchServices) -> Result<(), Failure> {
  let Ok(mut systemctl) = Program::Systemctl.command();
  systemctl.args(["--user", "stop", target]);
  let Err(fault) = services.replace(&mut systemctl);
  Err(Failure::from(fault))
}

#[must_use]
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
