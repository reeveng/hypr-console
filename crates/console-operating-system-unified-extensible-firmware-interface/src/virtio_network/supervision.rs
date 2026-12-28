//! The exercise expects one stall, then a confirmed reply. An attempt can
//! report Stalled only after its scope has successfully retired the device.
//! Failed cleanup is terminal even when the interrupted work is retryable.

use super::clients::Clients;
use console_core_effect::{
  Audience, Cause, Classification, Classified, Exit, Recovery, Schedule, Supervisor, Wait,
  Worker, portable::Effect,
};
use console_core_never::Never;
use console_core_time::Duration;
use console_operating_system_consoleos::interprocess_communication::supervised::{
  Failure, Ticket,
};

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Error {
  Allocation,
  Discovery,
  Queue,
  Reset,
  Completion,
  Socket,
  Frame,
  Stalled,
  Timeout,
  Scope,
  Route(Failure),
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Stage {
  First,
  Replacement,
}

pub(super) trait Transport {
  fn exchange(&mut self, stage: Stage) -> Result<[u8; 4], Error>;

  fn elapsed() -> Result<Duration, Never>;
}

impl From<Failure> for Error {
  fn from(error: Failure) -> Self {
    Self::Route(error)
  }
}

impl Classified for Error {
  fn classification(&self) -> Result<Classification, Never> {
    let recovery = match self {
      Self::Stalled => Recovery::Retryable,
      Self::Allocation
      | Self::Discovery
      | Self::Queue
      | Self::Reset
      | Self::Completion
      | Self::Socket
      | Self::Frame
      | Self::Timeout
      | Self::Scope
      | Self::Route(_) => Recovery::Fatal,
    };
    Ok(Classification {
      recovery,
      audience: Audience::Internal,
    })
  }
}

enum Phase {
  First(Clients),
  Retired(Clients, Ticket),
  Finished([u8; 4]),
  Failed,
}

struct Driver<'a, T> {
  phase: Phase,
  transport: &'a mut T,
}

impl<T: Transport> Driver<'_, T> {
  fn run(&mut self) -> Result<(), Error> {
    match core::mem::replace(&mut self.phase, Phase::Failed) {
      Phase::First(clients) => self.dispatch_attempt(clients),
      Phase::Retired(clients, late) => {
        self.complete_retry(clients, late)?;
        Ok(())
      }
      Phase::Failed | Phase::Finished(_) => Err(Error::Scope),
    }
  }

  fn complete_retry(&mut self, mut clients: Clients, late: Ticket) -> Result<(), Error> {
    let retry = clients.retry(late)?;
    let address = self.transport.exchange(Stage::Replacement)?;
    clients.finish(retry, u64::from(u32::from_be_bytes(address)))?;
    self.phase = Phase::Finished(address);
    Ok(())
  }

  fn dispatch_attempt(&mut self, mut clients: Clients) -> Result<(), Error> {
    let pending = clients.request()?;

    match self.transport.exchange(Stage::First) {
      Err(Error::Stalled) => {
        let late = clients.retire(pending)?;
        self.phase = Phase::Retired(clients, late);
        Err(Error::Stalled)
      }
      Ok(_) => Err(Error::Scope),
      Err(fault) => Err(fault),
    }
  }
}

impl<T: Transport> Worker<Error> for Driver<'_, T> {
  fn attempt(&mut self, ready: &dyn Fn() -> Result<(), Never>) -> Exit<(), Error> {
    match self.run() {
      Ok(()) => {
        let Ok(()) = ready();
        Exit::Success(())
      }
      Err(error) => Exit::Failure(Cause::Fail(error)),
    }
  }

  fn wait(&mut self, delay: Duration) -> Result<Wait, Error> {
    delay.is_zero().then_some(Wait::Elapsed).ok_or(Error::Scope)
  }
}

#[must_use = "the restart check runs only when supplied with a transport"]
pub(super) fn check<T: Transport>() -> impl Effect<[u8; 4], Error, T> {
  |transport: &mut T| {
    let clients = Clients::start()?;
    let mut driver = Driver {
      phase: Phase::First(clients),
      transport,
    };
    let Ok(schedule) = Schedule::spaced(Duration::ZERO);
    let supervisor = Supervisor {
      schedule,
      max_restarts: 1,
      steady_after: Duration::from_secs(60),
    };
    let exit = supervisor.run(&mut driver, T::elapsed, |_| Ok(()));

    match (exit, driver.phase) {
      (Exit::Success(()), Phase::Finished(address)) => Ok(address),
      (Exit::Failure(Cause::Fail(error)), _) => Err(error),
      _ => Err(Error::Scope),
    }
  }
}
