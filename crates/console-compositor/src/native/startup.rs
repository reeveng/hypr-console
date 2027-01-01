//! Wait for the native compositor to respond while watching for child exit and cancellation.

use crate::{Effect, native};
use console_core_state_machine::{Never, SingleEffectMachine};
use console_core_time::Duration;
use console_operating_system::latch::{self, LocalWakeups, Ready};
use console_operating_system_waiting::clock::{Clock, LiveClock};
use std::io;
use std::os::fd::BorrowedFd;
use std::path::Path;

#[doc = "Uses no services."]
mod readiness;
use readiness::{Observation, Readiness, Work};
pub use readiness::{Outcome, StartupFault};

pub trait StartupHost {
  fn elapsed(&self) -> Result<Duration, Never>;

  fn wait(&mut self, timeout: Duration) -> io::Result<Ready>;

  fn probe(&mut self) -> Result<(), native::Error>;
}

pub struct StartupServices<'login> {
  pub clock: LiveClock,
  pub control: &'login Path,
  pub stopped: BorrowedFd<'login>,
  pub exit: BorrowedFd<'login>,
}

impl StartupHost for StartupServices<'_> {
  fn elapsed(&self) -> Result<Duration, Never> {
    self.clock.elapsed()
  }

  fn wait(&mut self, timeout: Duration) -> io::Result<Ready> {
    LocalWakeups::run(latch::wait(self.stopped, Some(self.exit), Some(timeout)))
  }

  fn probe(&mut self) -> Result<(), native::Error> {
    native::LocalDatagrams::run(native::workspace_state(self.control)).map(drop)
  }
}

#[must_use]
pub fn ready<Host: StartupHost>() -> impl Effect<Outcome, Never, Host> {
  move |host: &mut Host| {
    let run = Readiness::program((), None, readiness::EFFECT_LIMIT, perform).run(host);

    Ok(match run {
      Ok(Readiness::Finished(outcome)) => outcome,
      Ok(Readiness::Waiting(_) | Readiness::Probing) => Outcome::Failed(StartupFault::TimedOut),
      Err(_budget_exhausted) => Outcome::Failed(StartupFault::TimedOut),
    })
  }
}

#[must_use]
fn perform<Host: StartupHost>(work: Work) -> impl Effect<Observation, Never, Host> {
  move |host: &mut Host| {
    let timeout = match work {
      Work::Check => Duration::ZERO,
      Work::Pause(gap, fault) => {
        console_core_logging::trace!("waiting for the compositor control socket: {fault}");
        gap
      }
      Work::Probe => {
        let response = host.probe();
        let Ok(elapsed) = host.elapsed();
        return Ok(Observation::Probed(response, elapsed));
      }
    };
    let answer = host.wait(timeout);
    let Ok(elapsed) = host.elapsed();
    Ok(Observation::Waited(answer, elapsed))
  }
}

#[cfg(test)]
mod startup_tests {
  use super::*;
  use std::collections::VecDeque;

  #[derive(Default)]
  struct Host {
    waits: Vec<Duration>,
    wakeups: VecDeque<Ready>,
    probes: VecDeque<Result<(), native::Error>>,
  }

  impl StartupHost for Host {
    fn elapsed(&self) -> Result<Duration, Never> {
      Ok(Duration::ZERO)
    }

    fn wait(&mut self, timeout: Duration) -> io::Result<Ready> {
      self.waits.push(timeout);
      Ok(match self.wakeups.pop_front() {
        Some(wake) => wake,
        None => Ready::Elapsed,
      })
    }

    fn probe(&mut self) -> Result<(), native::Error> {
      match self.probes.pop_front() {
        Some(answer) => answer,
        None => Err(native::Error::Io(io::Error::from(io::ErrorKind::NotFound))),
      }
    }
  }

  #[test]
  fn a_successful_retry_checks_for_stop_and_child_exit_before_publication() {
    for final_wake in [Ready::Stopped, Ready::Readable, Ready::Elapsed] {
      let mut host = Host {
        wakeups: VecDeque::from([Ready::Elapsed, Ready::Elapsed, Ready::Elapsed, final_wake]),
        probes: VecDeque::from([
          Err(native::Error::Io(io::Error::from(
            io::ErrorKind::ConnectionRefused,
          ))),
          Ok(()),
        ]),
        waits: Vec::new(),
      };
      let request = ready();
      assert!(host.waits.is_empty());
      let Ok(outcome) = request.run(&mut host);
      assert!(matches!(
        (final_wake, outcome),
        (Ready::Stopped, Outcome::Interrupted)
          | (Ready::Readable, Outcome::ChildExited)
          | (Ready::Elapsed, Outcome::Ready)
      ));
      assert!(host.probes.is_empty());
      assert_eq!(
        host.waits,
        [
          Duration::ZERO,
          Duration::from_millis(100),
          Duration::ZERO,
          Duration::ZERO
        ]
      );
    }
  }

  #[test]
  fn a_stalled_clock_still_limits_the_login_to_one_hundred_attempts() {
    let mut host = Host::default();
    let Ok(outcome) = ready().run(&mut host);
    assert!(matches!(outcome, Outcome::Failed(StartupFault::TimedOut)));
    assert_eq!(host.waits.len(), 200);
  }
}
