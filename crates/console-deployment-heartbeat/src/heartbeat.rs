//! Keep an SSH inhibitor observable until the connection's input closes.

use console_core_iteration::{Endless, Step, iterate};
use console_core_state_machine::SingleEffectMachine;
use console_core_time::Duration;
use console_operating_system_descriptors::{IoCondition, classify_io};
use std::io;
use std::os::fd::{AsFd, BorrowedFd};
use console_operating_system_waiting::clock::Instant;

use console_core_never::Never;
use console_core_time::{Effect, MonotonicClock};
use console_operating_system_descriptors::{Conditions, WatchSource, wait_sources};
use console_operating_system_waiting::clock::SystemMonotonicClock;

mod connection;

use connection::{Cadence, Connection, Reply, Work};

pub const EVERY: Duration = Duration::from_secs(10);
pub const COMMAND: &str = "device-inhibit-heartbeat";

pub trait HeartbeatService {
  fn forward(
    &mut self,
    input: BorrowedFd<'_>,
    output: BorrowedFd<'_>,
    every: Duration,
  ) -> io::Result<()>;
}

pub struct LocalHeartbeat<'clock>(pub &'clock dyn MonotonicClock<Instant = Instant>);

impl LocalHeartbeat<'static> {
  pub fn run<Value, Error>(effect: impl Effect<Value, Error, Self>) -> Result<Value, Error> {
    effect.provide_with(Self::acquire()).run(&mut ())
  }

  #[must_use = "acquire the local provider when the program runs"]
  pub fn acquire<Error>() -> impl Effect<Self, Error, ()> {
    |_: &mut ()| Ok(Self(&SystemMonotonicClock))
  }
}

impl HeartbeatService for LocalHeartbeat<'_> {
  fn forward(
    &mut self,
    input: BorrowedFd<'_>,
    output: BorrowedFd<'_>,
    every: Duration,
  ) -> io::Result<()> {
    forward(input, output, every, self.0)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn run<Dependency: HeartbeatService>(
  input: impl AsFd,
  output: impl AsFd,
  every: Duration,
) -> impl Effect<(), io::Error, Dependency> {
  move |heartbeats: &mut Dependency| heartbeats.forward(input.as_fd(), output.as_fd(), every)
}

fn forward(
  from: BorrowedFd<'_>,
  to: BorrowedFd<'_>,
  every: Duration,
  clock: &dyn MonotonicClock<Instant = Instant>,
) -> io::Result<()> {
  let input_flags = console_operating_system_descriptors::temporarily_nonblocking(from)?;
  let Ok(last) = clock.now();
  let driver = Driver { from, to, clock };
  let result = driver.nonblocking_output(Cadence { last, every });
  let restored = input_flags.restore();
  result?;
  restored
}

struct Driver<'fd, 'clock> {
  from: BorrowedFd<'fd>,
  to: BorrowedFd<'fd>,
  clock: &'clock dyn MonotonicClock<Instant = Instant>,
}

impl Driver<'_, '_> {
  fn nonblocking_output(mut self, cadence: Cadence) -> io::Result<()> {
    let flags = console_operating_system_descriptors::temporarily_nonblocking(self.to)?;
    let sent = self.drive(cadence);
    let restored = flags.restore();
    sent?;
    restored
  }

  fn drive(&mut self, cadence: Cadence) -> io::Result<()> {
    let Ok(initial) = Connection::initialize(&cadence, None);
    let settled = iterate((self, initial), |(driver, turn)| {
      Ok(
        match Connection::resume(turn, 1, Self::interpret).run(driver) {
          Ok(state) => Step::Halt(state),
          Err(next) => Step::Again((driver, next)),
        },
      )
    });

    match settled {
      Ok(Connection::Finished(result)) => result,
      Ok(Connection::Waiting(_) | Connection::Reading(_) | Connection::Writing(..))
      | Err(Endless) => Err(io::Error::other(
        "heartbeat stopped before the connection closed",
      )),
    }
  }

  #[must_use]
  fn interpret(work: Work) -> impl Effect<io::Result<Reply>, Never, Self> {
    move |driver: &mut Self| {
      Ok(match work {
        Work::Wait(cadence) => driver.wait(cadence),
        Work::Read => driver.read(),
        Work::Write => driver.write(),
      })
    }
  }

  fn check(&self) -> io::Result<Reply> {
    let Ok(now) = self.clock.now();
    Ok(Reply::Check(now))
  }

  fn wait(&self, cadence: Cadence) -> io::Result<Reply> {
    let Ok(now) = self.clock.now();
    let Ok(timeout) = cadence.remaining(now);
    let mut readiness = [WatchSource::from((&self.from, Conditions::READABLE))];

    match classify_io(wait_sources(&mut readiness, Some(&timeout))) {
      Ok(0) => self.check(),
      Ok(_) => Ok(Reply::Readable),
      Err((IoCondition::Interrupted, _)) => Ok(Reply::Interrupted),
      Err((IoCondition::Other | IoCondition::WouldBlock, fault)) => Err(fault),
    }
  }

  fn read(&self) -> io::Result<Reply> {
    let mut received = [0; 4096];

    match classify_io(console_operating_system_descriptors::read_available(
      self.from,
      &mut received,
    )) {
      Ok(0) => Ok(Reply::Closed),
      Ok(_) | Err((IoCondition::WouldBlock, _)) => self.check(),
      Err((IoCondition::Interrupted, _)) => Ok(Reply::Interrupted),
      Err((IoCondition::Other, fault)) => Err(fault),
    }
  }

  fn write(&self) -> io::Result<Reply> {
    match classify_io(console_operating_system_descriptors::write_available(
      self.to, b"\n",
    )) {
      Ok(1) => Ok(Reply::Written),
      Ok(_) => Err(io::Error::from(io::ErrorKind::WriteZero)),
      Err((IoCondition::Interrupted, _)) => Ok(Reply::Interrupted),
      Err((IoCondition::Other | IoCondition::WouldBlock, fault)) => Err(fault),
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::os::unix::net::UnixStream;
  use std::sync::mpsc::sync_channel;

  fn received_pulses(receiving: &UnixStream) -> io::Result<[u8; 2]> {
    let timeout = Duration::from_secs(3);
    let mut pulses = [0; 2];

    for pulse in &mut pulses {
      let mut expected = [WatchSource::from((receiving, Conditions::READABLE))];

      match wait_sources(&mut expected, Some(&timeout)) {
        Ok(0) => return Err(io::Error::from(io::ErrorKind::TimedOut)),
        Ok(_) => {}
        Err(fault) => return Err(io::Error::from(fault)),
      }

      received_pulse(receiving, pulse)?;
    }

    Ok(pulses)
  }

  fn received_pulse(receiving: &UnixStream, pulse: &mut u8) -> io::Result<()> {
    match console_operating_system_descriptors::read_available(
      receiving,
      std::slice::from_mut(pulse),
    ) {
      Ok(1) => {}
      Ok(_) => return Err(io::Error::from(io::ErrorKind::UnexpectedEof)),
      Err(fault) => return Err(io::Error::from(fault)),
    }

    Ok(())
  }

  #[test]
  fn periodic_output_stops_when_the_client_closes_input() -> io::Result<()> {
    let (input, client) = UnixStream::pair()?;
    let (output, receiving) = prepare_receiving()?;
    std::thread::scope(|scope| {
      let (finished, outcome) = sync_channel(1);
      let _worker = scope.spawn(move || {
        let result = LocalHeartbeat::run(run(input, output, Duration::from_millis(20)));
        let _fixture_finished = finished.send(result);
      });
      let pulses = received_pulses(&receiving);
      drop(client);
      let completed = outcome
        .recv_timeout(Duration::from_secs(3))
        .map_err(io::Error::other)?;
      completed?;
      let two = pulses?;
      assert_eq!(two, *b"\n\n");
      Ok(())
    })
  }

  #[cfg(test)]
  fn prepare_receiving() -> io::Result<(UnixStream, UnixStream)> {
    let (output, receiving) = UnixStream::pair()?;
    receiving.set_nonblocking(true)?;
    Ok((output, receiving))
  }

  #[test]
  fn loss_of_the_output_channel_releases_a_held_connection() -> io::Result<()> {
    let (input, _client) = UnixStream::pair()?;
    let (output, receiving) = UnixStream::pair()?;
    drop(receiving);

    let fault = LocalHeartbeat::run(run(input, output, Duration::from_millis(20))).unwrap_err();
    assert_eq!(fault.kind(), io::ErrorKind::BrokenPipe);

    Ok(())
  }
}
