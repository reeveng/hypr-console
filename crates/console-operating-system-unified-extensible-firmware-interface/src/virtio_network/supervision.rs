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
    let address = match self.transport.exchange(Stage::Replacement) {
      Ok(address) => address,
      Err(error) => {
        clients.abort_retry(retry)?;
        return Err(error);
      }
    };
    clients.finish(retry, u64::from(u32::from_be_bytes(address)))?;
    self.phase = Phase::Finished(address);
    Ok(())
  }

  fn dispatch_attempt(&mut self, mut clients: Clients) -> Result<(), Error> {
    let pending = clients.request()?;

    let result = self.transport.exchange(Stage::First);
    let late = clients.retire(pending)?;

    match result {
      Err(Error::Stalled) => {
        self.phase = Phase::Retired(clients, late);
        Err(Error::Stalled)
      }
      Ok(_) => {
        clients.close()?;
        Err(Error::Scope)
      }
      Err(fault) => {
        clients.close()?;
        Err(fault)
      }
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
    match delay {
      Duration::ZERO => Ok(Wait::Elapsed),
      _ => Err(Error::Scope),
    }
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

    match exit {
      Exit::Success(()) => match driver.phase {
        Phase::Finished(address) => Ok(address),
        Phase::First(_) | Phase::Retired(..) | Phase::Failed => Err(Error::Scope),
      },
      Exit::Failure(Cause::Fail(error)) => Err(error),
      Exit::Failure(Cause::Interrupt | Cause::Die(_) | Cause::Sequential(..)) => {
        Err(Error::Scope)
      }
    }
  }
}

#[doc = "Only a completed scope can return its pages. Never wrap the transaction"]
#[doc = "port and let a delayed response become valid again on this link."]
#[cfg(any(feature = "installed-generation", test))]
pub(super) fn next_port<T>(port: u16, result: &Result<T, Error>) -> Result<Option<u16>, Never> {
  Ok(match result {
    Ok(_) | Err(Error::Timeout | Error::Stalled | Error::Frame | Error::Socket) => {
      port.checked_add(1)
    }
    Err(
      Error::Allocation
      | Error::Discovery
      | Error::Queue
      | Error::Reset
      | Error::Completion
      | Error::Scope
      | Error::Route(_),
    ) => None,
  })
}

#[doc = "Every sample spends one unit. No timer regression or spurious wakeup can extend a wait."]
pub(super) struct PollBudget {
  started: u64,
  remaining: u32,
}

impl PollBudget {
  pub(super) fn new(started: u64) -> Result<Self, Never> {
    Ok(Self {
      started,
      remaining: 2_000_000,
    })
  }

  pub(super) fn sample(&mut self, now: u64) -> Result<u32, Error> {
    let next = self.remaining.checked_sub(1).ok_or(Error::Timeout)?;
    self.remaining = next;
    let elapsed = now.checked_sub(self.started).ok_or(Error::Timeout)?;
    let delta = u32::try_from(elapsed).map_err(|_| Error::Timeout)?;

    match delta {
      0..1024 => Ok(delta),
      1024.. => Err(Error::Timeout),
    }
  }
}
