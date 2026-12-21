//! One approval can start one repository upgrade. The service owns the
//! transaction even if the desktop goes away while pacman is running.

use std::path::Path;
use std::process::{Command, Stdio};

use console_core_external_programs::Program;
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use console_operating_system_wall_clock_local::SystemWallClock;

use super::{
  LocalUpdates, PENDING, Presence, Progress, ProgressNotice, UpdateError, approval, checked,
  optional,
};

enum State {
  Checking,
  Verifying,
  Upgrading,
  Finished(Result<(), UpdateError>),
}

#[derive(Debug, PartialEq, Eq)]
enum Effect {
  CheckRelease,
  VerifyPattern,
  Upgrade,
}

impl EffectDependencies for Effect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::CheckRelease => &[Service::FileSystem],
      Self::VerifyPattern => &[Service::FileSystem, Service::Clock, Service::Process],
      Self::Upgrade => &[
        Service::Process,
        Service::Network,
        Service::Notifications,
        Service::FileSystem,
        Service::Power,
      ],
    })
  }
}

enum Report {
  Checked(Result<(), UpdateError>),
  Verified(Result<(), UpdateError>),
  Completed(Result<(), UpdateError>),
}

struct Upgrade;

impl SingleEffectMachine for Upgrade {
  type Input = ();
  type State = State;
  type Request = Report;
  type Effect = Effect;

  fn initialize(
    _input: &(),
    _previous: Option<State>,
  ) -> Result<SingleTransition<State, Effect>, Never> {
    Ok(SingleTransition {
      state: State::Checking,
      effect: Some(Effect::CheckRelease),
    })
  }

  fn handle(state: State, report: Report) -> Result<SingleTransition<State, Effect>, Never> {
    let (next, effect) = match (state, report) {
      (State::Checking, Report::Checked(Ok(()))) => {
        (State::Verifying, Some(Effect::VerifyPattern))
      }
      (State::Verifying, Report::Verified(Ok(()))) => (State::Upgrading, Some(Effect::Upgrade)),
      (State::Checking, Report::Checked(Err(fault)))
      | (State::Verifying, Report::Verified(Err(fault))) => (State::Finished(Err(fault)), None),
      (State::Upgrading, Report::Completed(result)) => (State::Finished(result), None),
      (unchanged, _) => (unchanged, None),
    };
    Ok(SingleTransition {
      state: next,
      effect,
    })
  }
}

pub(super) fn run(releases: &Path, order: approval::Order) -> Result<(), UpdateError> {
  let Ok(first) = Upgrade::initialize(&(), None);
  let result = Upgrade::run_effects(first, 3, &mut Some(order), |proof, effect| match effect {
    Effect::CheckRelease => Report::Checked(check_release(releases)),
    Effect::VerifyPattern => Report::Verified(match proof.take() {
      Some(request) => console_core_time::Effect::run(
        approval::verify(releases, &request),
        &mut &SystemWallClock,
      ),
      None => Err(UpdateError::from("Missing system upgrade approval")),
    }),
    Effect::Upgrade => Report::Completed(upgrade_system()),
  });

  match result {
    Ok(State::Finished(outcome)) => outcome,
    Ok(State::Checking | State::Verifying | State::Upgrading) | Err(_) => {
      Err(UpdateError::from("System upgrade did not finish"))
    }
  }
}

#[must_use]
fn system_upgrade_command() -> Result<Command, Never> {
  let directory = Path::new("/usr/bin");
  let Ok(mut service) = Program::SystemdRun.command_from(directory);
  let Ok(inhibit) = Program::SystemdInhibit.command_from(directory);
  let Ok(pacman) = console_package_manager::system::system_upgrade_command();
  service
    .stdin(Stdio::null())
    .args([
      "--unit=console-system-upgrade",
      "--wait",
      "--collect",
      "--quiet",
      "--property=Type=exec",
      "--",
    ])
    .arg(inhibit.get_program())
    .args(["--what=sleep:shutdown", "--why=Upgrading system packages"])
    .arg(pacman.get_program())
    .args(pacman.get_args());
  Ok(service)
}

fn check_release(releases: &Path) -> Result<(), UpdateError> {
  let pending = optional(&releases.join(PENDING))?;

  match Presence::from(pending.is_some()) {
    Presence::Present => Err(UpdateError::from(
      "Finish the pending Console update first.",
    )),
    Presence::Absent => Ok(()),
  }
}

fn upgrade_system() -> Result<(), UpdateError> {
  let Ok(()) = ProgressNotice::default().show(Progress {
    title: "Upgrading system packages",
    release: "Keep the device plugged in until the upgrade finishes.",
    expire_ms: None,
  });
  let Ok(mut service) = system_upgrade_command();
  LocalUpdates::run(checked(&mut service)).map_err(|fault| {
    console_core_logging::warn!("System upgrade: {fault}");
    UpdateError::from("System upgrade failed. Check the console-system-upgrade service log.")
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_pending_release_or_rejected_pattern_cannot_start_an_upgrade() {
    let Ok(start) = Upgrade::initialize(&(), None);
    assert_eq!(start.effect, Some(Effect::CheckRelease));
    let Ok(early) = Upgrade::handle(start.state, Report::Verified(Ok(())));
    assert!(early.effect.is_none());
    let Ok(blocked) = Upgrade::handle(
      early.state,
      Report::Checked(Err(UpdateError::from("pending"))),
    );
    assert!(
      matches!(blocked.state, State::Finished(Err(fault)) if fault.to_string() == "pending")
    );
    assert!(blocked.effect.is_none());
    let Ok(rejected) = Upgrade::handle(
      State::Verifying,
      Report::Verified(Err(UpdateError::from("denied"))),
    );
    assert!(
      matches!(rejected.state, State::Finished(Err(fault)) if fault.to_string() == "denied")
    );
    assert!(rejected.effect.is_none());
  }

  #[test]
  fn a_verified_pattern_runs_one_fixed_transaction() {
    let Ok(check) = Upgrade::handle(State::Checking, Report::Checked(Ok(())));
    assert_eq!(check.effect, Some(Effect::VerifyPattern));
    let Ok(approved) = Upgrade::handle(check.state, Report::Verified(Ok(())));
    assert_eq!(approved.effect, Some(Effect::Upgrade));
    let Ok(duplicate) = Upgrade::handle(approved.state, Report::Verified(Ok(())));
    assert!(duplicate.effect.is_none());
    let Ok(done) = Upgrade::handle(
      duplicate.state,
      Report::Completed(Err(UpdateError::from("failed"))),
    );
    assert!(matches!(done.state, State::Finished(Err(fault)) if fault.to_string() == "failed"));
    assert!(done.effect.is_none());
    let Ok(command) = system_upgrade_command();
    assert_eq!(command.get_program(), "/usr/bin/systemd-run");
    let arguments: Vec<_> = command.get_args().collect();
    assert!(arguments.ends_with(&[
      "/usr/bin/pacman".as_ref(),
      "-Syu".as_ref(),
      "--noconfirm".as_ref()
    ]));
  }
}
