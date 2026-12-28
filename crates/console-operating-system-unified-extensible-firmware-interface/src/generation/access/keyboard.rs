//! Sample the report before the power button can consume this turn. After
//! a lock, credential change or wake, discard the chord that caused it.
//! A release observed during suspend counts even though no key was routed.

use super::{ESCAPE, RETURN};
use console_core_state_machine::Never;
use console_operating_system_consoleos::{
  events::KeyEdge, input::BootReport, login::seat::State,
};

const LOCK: u16 = 0x42;
const LOGOUT: u16 = 0x45;

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Keyboard {
  #[default]
  Ready,
  Held,
  Releasing,
  Drained,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Key {
  Forward,
  Consume,
  Lock,
  Logout,
  Login(Credential),
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Credential {
  Exit,
  Clear,
  Submit,
  Edit,
}

impl Keyboard {
  pub(super) fn observe(&mut self, report: BootReport) -> Result<(), Never> {
    let Ok(mut held) = report.edges(BootReport::EMPTY);
    *self = match (*self, held.next()) {
      (Self::Ready | Self::Held, None) => Self::Ready,
      (Self::Ready | Self::Held, Some(_)) => Self::Held,
      (Self::Drained | Self::Releasing, None) => Self::Drained,
      (Self::Drained | Self::Releasing, Some(_)) => Self::Releasing,
    };
    Ok(())
  }

  pub(super) fn cover(&mut self) -> Result<(), Never> {
    *self = match self {
      Self::Ready | Self::Drained => Self::Drained,
      Self::Held | Self::Releasing => Self::Releasing,
    };
    Ok(())
  }

  pub(super) fn wake(&mut self) -> Result<(), Never> {
    *self = match self {
      Self::Ready | Self::Drained => Self::Ready,
      Self::Held | Self::Releasing => Self::Releasing,
    };
    Ok(())
  }

  pub(super) fn route(&mut self, seat: State, edge: KeyEdge, code: u16) -> Result<Key, Never> {
    match self {
      Self::Releasing => Ok(Key::Consume),
      Self::Drained => {
        *self = Self::Ready;
        Ok(Key::Consume)
      }
      Self::Ready | Self::Held => decide(seat, edge, code),
    }
  }
}

#[doc = "Uses no services."]
#[doc = "Reject unknown services."]
fn decide(seat: State, edge: KeyEdge, code: u16) -> Result<Key, Never> {
  Ok(match (seat, edge, code) {
    (State::Active(_), KeyEdge::Press, LOCK) => Key::Lock,
    (State::Active(_), KeyEdge::Press, LOGOUT) => Key::Logout,
    (State::Active(_) | State::Public, _, _) => Key::Forward,
    (State::Locked(_) | State::SignedOut, KeyEdge::Release, _) => Key::Consume,
    (State::Locked(_) | State::SignedOut, KeyEdge::Press, _) => return login(seat, code),
  })
}

fn login(seat: State, code: u16) -> Result<Key, Never> {
  Ok(match (seat, code) {
    (State::SignedOut, ESCAPE) => Key::Login(Credential::Exit),
    (State::Locked(_), ESCAPE) => Key::Login(Credential::Clear),
    (_, RETURN) => Key::Login(Credential::Submit),
    _ => Key::Login(Credential::Edit),
  })
}
