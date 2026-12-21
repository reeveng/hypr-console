//! Keep an SSH inhibitor observable until the connection's input closes.

use console_core_time::Duration;
use std::cmp::Ordering;
use std::io;
use std::os::fd::{AsFd, BorrowedFd};
use std::time::Instant;

use console_core_never::Never;
use console_core_time::{Effect, MonotonicClock};
use console_waiting::clock::SystemMonotonicClock;
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
use rustix::io::{Errno, read, write};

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
    effect.run(&mut Self(&SystemMonotonicClock))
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
  let input_flags = fcntl_getfl(from)?;
  fcntl_setfl(from, input_flags | OFlags::NONBLOCK)?;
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
  let restored = fcntl_setfl(from, input_flags);
  result?;
  restored.map_err(io::Error::from)
}

fn nonblocking_output(to: BorrowedFd<'_>, mut heartbeats: Heartbeats<'_, '_>) -> io::Result<()> {
  let flags = fcntl_getfl(to)?;
  fcntl_setfl(to, flags | OFlags::NONBLOCK)?;
  let sent = heartbeats.try_for_each(|event| {
    let pulse = event?;

    match pulse {
      Pulse::Due => send_pulse(to),
      Pulse::Waiting => Ok(()),
    }
  });
  let restored = fcntl_setfl(to, flags);
  sent?;
  restored.map_err(io::Error::from)
}

fn send_pulse(to: BorrowedFd<'_>) -> io::Result<()> {
  for _ in 0..3 {
    match write(to, b"\n") {
      Ok(1) => return Ok(()),
      Ok(_) => return Err(io::Error::from(io::ErrorKind::WriteZero)),
      Err(Errno::INTR) => continue,
      Err(fault) => return Err(io::Error::from(fault)),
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
    let elapsed = now.saturating_duration_since(self.last);
    let remaining = self.every.saturating_sub(elapsed);
    let timeout = Timespec::try_from(remaining).map_err(io::Error::other)?;
    let mut readiness = [PollFd::new(&self.from, PollFlags::IN)];
    let mut received = [0; 4096];

    match poll(&mut readiness, Some(&timeout)) {
      Ok(0) => {}
      Ok(_) => match read(self.from, received.as_mut_slice()) {
        Ok(0) => return Ok(None),
        Ok(_) => {}
        Err(Errno::AGAIN) => {
          let Ok(pulse) = self.pulse();
          return Ok(Some(pulse));
        }
        Err(Errno::INTR) => return Ok(Some(Pulse::Waiting)),
        Err(fault) => return Err(io::Error::from(fault)),
      },
      Err(Errno::INTR) => return Ok(Some(Pulse::Waiting)),
      Err(fault) => return Err(io::Error::from(fault)),
    }

    let Ok(pulse) = self.pulse();
    Ok(Some(pulse))
  }

  fn pulse(&mut self) -> Result<Pulse, Never> {
    let Ok(current) = self.clock.now();
    let elapsed = current.saturating_duration_since(self.last);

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
    let timeout = Timespec::try_from(Duration::from_secs(3)).map_err(io::Error::other)?;
    let mut pulses = [0; 2];

    for pulse in &mut pulses {
      let mut expected = [PollFd::new(receiving, PollFlags::IN)];

      match poll(&mut expected, Some(&timeout)) {
        Ok(0) => return Err(io::Error::from(io::ErrorKind::TimedOut)),
        Ok(_) => {}
        Err(fault) => return Err(io::Error::from(fault)),
      }

      match read(receiving, std::slice::from_mut(pulse)) {
        Ok(1) => {}
        Ok(_) => return Err(io::Error::from(io::ErrorKind::UnexpectedEof)),
        Err(fault) => return Err(io::Error::from(fault)),
      }
    }

    Ok(pulses)
  }

  #[test]
  fn periodic_output_stops_when_the_client_closes_input() -> io::Result<()> {
    let (input, client) = UnixStream::pair()?;
    let (output, receiving) = UnixStream::pair()?;
    receiving.set_nonblocking(true)?;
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
