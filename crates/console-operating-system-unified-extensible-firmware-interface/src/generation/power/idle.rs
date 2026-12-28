//! Idle sleep requires a successful seat lock. Only the power button can
//! wake a locked seat. Consume all other input while suspended so it cannot
//! reach the login screen, and exit if the seat has lost its lock.

use console_core_state_machine::{Never, portable::Effect};
use console_operating_system_consoleos::login::seat::State;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Power {
  Unavailable,
  Awake,
  Suspended,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Event {
  Sleep,
  Button,
  Idle,
  Input,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Route {
  Forward,
  Consumed,
  Exit,
}

enum Decision {
  Return(Route),
  Deny,
  Lock,
  Wait,
  Wake,
}

pub(super) trait Host {
  type Failure;

  fn lock_seat(&mut self) -> Result<(), Self::Failure>;

  fn cover(&mut self) -> Result<(), Never>;

  fn denied(&mut self) -> Result<(), Never>;

  fn wait(&mut self) -> Result<(), Never>;

  fn wake(&mut self) -> Result<(), Never>;
}

impl Power {
  #[doc = "Uses no services."]
  #[doc = "Reject unknown services."]
  fn decide(self, seat: State, event: Event) -> Result<Decision, Never> {
    use Event::{Button, Idle, Input, Sleep};

    Ok(match (self, seat, event) {
      (Self::Suspended, State::Locked(_), _) => return event.suspended(),
      (Self::Suspended, State::Active(_) | State::Public | State::SignedOut, _) => {
        Decision::Return(Route::Exit)
      }
      (Self::Awake, State::Active(_), Button | Sleep) => Decision::Lock,
      (Self::Awake | Self::Unavailable, _, Sleep) => Decision::Deny,
      (Self::Awake | Self::Unavailable, _, Button | Idle | Input) => {
        Decision::Return(Route::Forward)
      }
    })
  }

  #[must_use = "run on the session that owns this seat and its timer"]
  pub(super) fn dispatch<Provider: Host>(
    self,
    seat: State,
    event: Event,
  ) -> impl Effect<(Self, Route), Never, Provider> {
    move |host: &mut Provider| {
      let Ok(decision) = self.decide(seat, event);

      match decision {
        Decision::Return(route) => Ok((self, route)),
        Decision::Lock => self.suspend(host),
        Decision::Deny => {
          let Ok(()) = host.denied();
          Ok((self, Route::Consumed))
        }
        Decision::Wait => {
          let Ok(()) = host.wait();
          Ok((self, Route::Consumed))
        }
        Decision::Wake => {
          let Ok(()) = host.wake();
          Ok((Self::Awake, Route::Consumed))
        }
      }
    }
  }

  fn suspend(self, host: &mut impl Host) -> Result<(Self, Route), Never> {
    match host.lock_seat() {
      Err(_refused) => Ok((self, Route::Exit)),
      Ok(()) => {
        let Ok(()) = host.cover();
        Ok((Self::Suspended, Route::Consumed))
      }
    }
  }
}

impl Event {
  fn suspended(self) -> Result<Decision, Never> {
    Ok(match self {
      Self::Button => Decision::Wake,
      Self::Idle => Decision::Wait,
      Self::Input | Self::Sleep => Decision::Return(Route::Consumed),
    })
  }
}
