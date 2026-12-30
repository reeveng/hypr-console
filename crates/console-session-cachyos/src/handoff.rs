//! The Game Mode handoff records the next session before leaving the desktop.
//! A refused logout rolls that selection back before reporting the failure.

use std::{fmt, io};

use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

use super::{
  DESKTOP_ENTRY, Failure, GAME_ENTRY, SwitchServices, clear_desktop_environment, select, settle,
  stop_target,
};

struct Handoff;

#[derive(Clone, Copy)]
enum Operation {
  SettleSteam,
  SelectGame,
  SaveAndLeave,
  SelectDesktop,
  ClearEnvironment,
  StopDesktop,
}

impl EffectDependencies for Operation {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::SettleSteam => &[Service::Clock, Service::Process],
      Self::SaveAndLeave => &[Service::Session, Service::Process],
      Self::SelectGame | Self::SelectDesktop | Self::ClearEnvironment | Self::StopDesktop => {
        &[Service::Process]
      }
    })
  }
}

enum State {
  SettlingSteam,
  SelectingGame,
  LeavingDesktop,
  RollingBack(io::Error),
  ClearingEnvironment,
  StoppingDesktop,
  Finished(HandoffError),
}

enum Reply {
  SteamSettled,
  GameSelected(io::Result<()>),
  DesktopLeft(io::Result<()>),
  DesktopSelected(io::Result<()>),
  EnvironmentCleared,
  StopFailed(io::Error),
}

#[derive(Debug)]
enum HandoffError {
  Select(io::Error),
  Logout(io::Error),
  Rollback {
    logout: io::Error,
    selection: io::Error,
  },
  Stop(io::Error),
  Incomplete,
}

impl fmt::Display for HandoffError {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Select(fault) => write!(
        to,
        "could not select Game Mode, staying on the desktop: {fault}"
      ),
      Self::Logout(fault) => write!(
        to,
        "could not leave the desktop, restored the desktop session selection: {fault}"
      ),
      Self::Rollback { logout, selection } => write!(
        to,
        "could not leave the desktop: {logout}. Restoring the desktop session selection also failed: {selection}"
      ),
      Self::Stop(fault) => write!(to, "could not stop the desktop target: {fault}"),
      Self::Incomplete => to.write_str("the Game Mode handoff did not reach its final effect"),
    }
  }
}

impl std::error::Error for HandoffError {}

#[doc = "Reject unknown services."]
#[doc = "Owner = the session handoff owns the selected desktop"]
#[doc = "Lifetime = 1 turn per handoff response"]
#[doc = "Cost = 1 operation per turn"]
#[doc = "Failure = restore desktop selection on failed logout"]
#[doc = "Recovery = report rollback failure with the original error"]
#[doc = "Late events = ignore replies outside the expected phase"]
#[doc = "Authorize Initialize by session manager -> SettleSteam"]
#[doc = "Authorize DesktopLeft by session driver -> SelectDesktop, ClearEnvironment"]
#[doc = "Authorize DesktopSelected by session selector -> none"]
#[doc = "Authorize EnvironmentCleared by environment driver -> StopDesktop"]
#[doc = "Authorize GameSelected by session selector -> SaveAndLeave"]
#[doc = "Authorize SteamSettled by Steam monitor -> SelectGame"]
#[doc = "Authorize StopFailed by desktop supervisor -> none"]
impl SingleEffectMachine for Handoff {
  type Input = ();
  type State = State;
  type Request = Reply;
  type Effect = Operation;

  fn initialize(
    (): &(),
    _previous: Option<State>,
  ) -> Result<SingleTransition<State, Operation>, Never> {
    advance(State::SettlingSteam)
  }

  fn handle(state: State, reply: Reply) -> Result<SingleTransition<State, Operation>, Never> {
    let next = match (state, reply) {
      (State::SettlingSteam, Reply::SteamSettled) => State::SelectingGame,
      (State::SelectingGame, Reply::GameSelected(Ok(()))) => State::LeavingDesktop,
      (State::SelectingGame, Reply::GameSelected(Err(fault))) => {
        State::Finished(HandoffError::Select(fault))
      }
      (State::LeavingDesktop, Reply::DesktopLeft(Ok(()))) => State::ClearingEnvironment,
      (State::LeavingDesktop, Reply::DesktopLeft(Err(fault))) => State::RollingBack(fault),
      (State::RollingBack(logout), Reply::DesktopSelected(Ok(()))) => {
        State::Finished(HandoffError::Logout(logout))
      }
      (State::RollingBack(logout), Reply::DesktopSelected(Err(selection))) => {
        State::Finished(HandoffError::Rollback { logout, selection })
      }
      (State::ClearingEnvironment, Reply::EnvironmentCleared) => State::StoppingDesktop,
      (State::StoppingDesktop, Reply::StopFailed(fault)) => {
        State::Finished(HandoffError::Stop(fault))
      }
      (current, _) => {
        return Ok(SingleTransition {
          state: current,
          effect: None,
        });
      }
    };

    advance(next)
  }
}

fn advance(state: State) -> Result<SingleTransition<State, Operation>, Never> {
  let effect = match &state {
    State::SettlingSteam => Some(Operation::SettleSteam),
    State::SelectingGame => Some(Operation::SelectGame),
    State::LeavingDesktop => Some(Operation::SaveAndLeave),
    State::RollingBack(_) => Some(Operation::SelectDesktop),
    State::ClearingEnvironment => Some(Operation::ClearEnvironment),
    State::StoppingDesktop => Some(Operation::StopDesktop),
    State::Finished(_) => None,
  };

  Ok(SingleTransition { state, effect })
}

fn perform(operation: Operation, services: &mut impl SwitchServices) -> Result<Reply, Never> {
  Ok(match operation {
    Operation::SettleSteam => {
      match settle(services) {
        Ok(()) => {}
        Err(fault) => console_core_logging::warn!("could not check Steam shutdown: {fault}"),
      }

      Reply::SteamSettled
    }
    Operation::SelectGame => Reply::GameSelected(select(GAME_ENTRY, services)),
    Operation::SaveAndLeave => Reply::DesktopLeft(services.leave_desktop()),
    Operation::SelectDesktop => Reply::DesktopSelected(select(DESKTOP_ENTRY, services)),
    Operation::ClearEnvironment => {
      let Ok(()) = clear_desktop_environment(services);

      Reply::EnvironmentCleared
    }
    Operation::StopDesktop => {
      let Err(fault) = stop_target(console_session::TARGET, services);

      Reply::StopFailed(fault)
    }
  })
}

pub(super) fn game(services: &mut impl SwitchServices) -> Result<(), Failure> {
  let Ok(start) = Handoff::initialize(&(), None);
  let completed = Handoff::run_effects(start, 5, services, |host, operation| {
    let Ok(reply) = perform(operation, host);

    reply
  });
  let fault = match completed {
    Ok(State::Finished(fault)) => fault,
    Ok(
      State::SettlingSteam
      | State::SelectingGame
      | State::LeavingDesktop
      | State::RollingBack(_)
      | State::ClearingEnvironment
      | State::StoppingDesktop,
    ) => HandoffError::Incomplete,
    Err(_pending_effect) => HandoffError::Incomplete,
  };

  Err(Failure::from(fault))
}
