//! Keep an SSH inhibitor observable until the connection's input closes.

use console_core_time::Duration;
use console_core_time::DurationArithmetic;
use console_core_time::ElapsedTime;
use console_operating_system_descriptors::{IoCondition, classify_io};
use std::cmp::Ordering;
use std::io;
use std::os::fd::{AsFd, BorrowedFd};
use std::time::Instant;

use console_core_never::Never;
use console_core_time::{Effect, MonotonicClock};
use console_operating_system_descriptors::{Conditions, WatchSource, wait_sources};
use console_waiting::clock::SystemMonotonicClock;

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
  let result = nonblocking_output(
    to,
    Heartbeats {
      from,
      every,
      last,
      clock,
    },
  );
  let restored = input_flags.restore();
  result?;
  restored
}

fn nonblocking_output(to: BorrowedFd<'_>, mut heartbeats: Heartbeats<'_, '_>) -> io::Result<()> {
  let flags = console_operating_system_descriptors::temporarily_nonblocking(to)?;
  let sent = heartbeats.try_for_each(|event| {
    let pulse = event?;

    match pulse {
      Pulse::Due => send_pulse(to),
      Pulse::Waiting => Ok(()),
    }
  });
  let restored = flags.restore();
  sent?;
  restored
}

fn send_pulse(to: BorrowedFd<'_>) -> io::Result<()> {
  for _ in 0..3 {
    match classify_io(console_operating_system_descriptors::write_available(
      to, b"\n",
    )) {
      Ok(1) => return Ok(()),
      Ok(_) => return Err(io::Error::from(io::ErrorKind::WriteZero)),
      Err((IoCondition::Interrupted, _interrupted)) => continue,

      Err((_condition, fault)) => return Err(io::Error::from(fault)),
    }
  }

  Err(io::Error::from(io::ErrorKind::Interrupted))
}

enum Pulse {
  Due,
  Waiting,
}

struct Heartbeats<'fd, 'clock> {
  from: BorrowedFd<'fd>,
  every: Duration,
  last: Instant,
  clock: &'clock dyn MonotonicClock<Instant = Instant>,
}

impl Heartbeats<'_, '_> {
  fn wait(&mut self) -> io::Result<Option<Pulse>> {
    let Ok(now) = self.clock.now();
    let elapsed = now.time_since_or_zero(self.last);
    let remaining = self.every.within_limits_subtract(elapsed);
    let timeout = remaining;
    let mut readiness = [WatchSource::from((&self.from, Conditions::READABLE))];
    let mut received = [0; 4096];

    match classify_io(wait_sources(&mut readiness, Some(&timeout))) {
      Ok(0) => {}
      Ok(_) => match classify_io(console_operating_system_descriptors::read_available(
        self.from,
        received.as_mut_slice(),
      )) {
        Ok(0) => return Ok(None),
        Ok(_) => {}
        Err((IoCondition::WouldBlock, _wouldblock)) => {
          let Ok(pulse) = self.pulse();
          return Ok(Some(pulse));
        }
        Err((IoCondition::Interrupted, _interrupted)) => return Ok(Some(Pulse::Waiting)),
        Err((_condition, fault)) => return Err(io::Error::from(fault)),
      },
      Err((IoCondition::Interrupted, _interrupted)) => return Ok(Some(Pulse::Waiting)),
      Err((_condition, fault)) => return Err(io::Error::from(fault)),
    }

    let Ok(pulse) = self.pulse();
    Ok(Some(pulse))
  }

  fn pulse(&mut self) -> Result<Pulse, Never> {
    let Ok(current) = self.clock.now();
    let elapsed = current.time_since_or_zero(self.last);

    Ok(match elapsed.cmp(&self.every) {
      Ordering::Equal | Ordering::Greater => {
        self.last = current;
        Pulse::Due
      }
      Ordering::Less => Pulse::Waiting,
    })
  }
}

impl Iterator for Heartbeats<'_, '_> {
  type Item = io::Result<Pulse>;

  fn next(&mut self) -> Option<Self::Item> {
    self.wait().transpose()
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
