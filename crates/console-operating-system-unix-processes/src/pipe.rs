//! Child pipes that give control back when the other end stops responding.

use console_core_arithmetic::WithinLimitsAdd;
use console_core_time::ElapsedTime;
use console_core_time::{Duration, DurationArithmetic};
use std::io::{self, Read};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};

use console_core_number_conversion::index;
use console_core_time::MonotonicClock;
use console_operating_system_descriptors::{Conditions, Readiness, WatchSource, wait_sources};
use console_operating_system_descriptors::{nonblocking, read_available, write_available};

use console_core_state_machine::portable::Effect;
use console_operating_system_waiting::clock::{Instant, SystemMonotonicClock};

pub trait PipeService {
  fn configure_nonblocking(&mut self, endpoint: BorrowedFd<'_>) -> io::Result<()>;

  fn write(&mut self, endpoint: BorrowedFd<'_>, bytes: &[u8]) -> io::Result<u32>;

  fn read(&mut self, endpoint: BorrowedFd<'_>, bytes: &mut [u8]) -> io::Result<u32>;

  fn wait_readable(&mut self, input: BorrowedFd<'_>, duration: Duration) -> io::Result<()>;

  fn wait_writable(&mut self, output: BorrowedFd<'_>, duration: Duration) -> io::Result<()>;

  fn ready_pair(
    &mut self,
    inputs: [BorrowedFd<'_>; 2],
    duration: Duration,
  ) -> io::Result<[PipeReady; 2]>;
}

pub struct LocalPipes;

impl LocalPipes {
  pub fn reader<Stream>(stream: Stream) -> io::Result<TimedReadPipe>
  where
    OwnedFd: From<Stream>,
  {
    Self::run(TimedReadPipe::new(OwnedFd::from(stream)))
  }

  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide(Self).run(&mut ())
  }
}

impl PipeService for LocalPipes {
  fn configure_nonblocking(&mut self, endpoint: BorrowedFd<'_>) -> io::Result<()> {
    nonblocking(endpoint)
  }

  fn write(&mut self, endpoint: BorrowedFd<'_>, bytes: &[u8]) -> io::Result<u32> {
    let written = write_available(endpoint, bytes).map(u32::try_from)?;

    written.map_err(|_too_large| io::Error::from(io::ErrorKind::FileTooLarge))
  }

  fn read(&mut self, endpoint: BorrowedFd<'_>, bytes: &mut [u8]) -> io::Result<u32> {
    let received = read_available(endpoint, bytes).map(u32::try_from)?;

    received.map_err(|_too_large| io::Error::from(io::ErrorKind::FileTooLarge))
  }

  fn wait_readable(&mut self, input: BorrowedFd<'_>, duration: Duration) -> io::Result<()> {
    wait_ready(
      &mut [WatchSource::from((input, Conditions::READABLE))],
      duration,
    )
  }

  fn wait_writable(&mut self, output: BorrowedFd<'_>, duration: Duration) -> io::Result<()> {
    wait_ready(
      &mut [WatchSource::from((output, Conditions::WRITABLE))],
      duration,
    )
  }

  fn ready_pair(
    &mut self,
    inputs: [BorrowedFd<'_>; 2],
    duration: Duration,
  ) -> io::Result<[PipeReady; 2]> {
    let mut descriptors = inputs.map(|input| WatchSource::from((input, Conditions::READABLE)));
    wait_ready(&mut descriptors, duration)?;
    Ok(
      descriptors.map(|descriptor| match Readiness::from(descriptor.observed) {
        Readiness::Idle => PipeReady::Pending,
        Readiness::Ready(_) => PipeReady::Readable,
      }),
    )
  }
}

pub struct TimedPipe(OwnedFd);

impl TimedPipe {
  #[must_use = "this effect does nothing until it is run"]
  pub fn new<Dependency: PipeService>(
    writer: OwnedFd,
  ) -> impl Effect<Self, io::Error, Dependency> {
    move |pipes: &mut Dependency| {
      pipes.configure_nonblocking(writer.as_fd())?;

      Ok(Self(writer))
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn write_some<Dependency: PipeService>(
    &self,
    bytes: &[u8],
    duration: Duration,
  ) -> impl Effect<u32, io::Error, Dependency> {
    move |pipes: &mut Dependency| {
      let endpoint = self.0.as_fd();

      match pipes.write(endpoint, bytes) {
        Ok(written) => Ok(written),
        Err(fault) => {
          require_would_block(fault)?;
          pipes.wait_writable(endpoint, duration)?;
          pipes.write(endpoint, bytes)
        }
      }
    }
  }
}

fn require_would_block(fault: io::Error) -> io::Result<()> {
  match fault.kind() {
    io::ErrorKind::WouldBlock => Ok(()),
    _ => Err(fault),
  }
}

fn wait_ready(watched: &mut [WatchSource<'_>], wait: Duration) -> io::Result<()> {
  match wait_sources(watched, Some(&wait)) {
    Ok(0) => Err(io::Error::from(io::ErrorKind::TimedOut)),
    Ok(_) => Ok(()),
    Err(fault) => Err(fault),
  }
}

pub struct TimedReadPipe(OwnedFd);

pub struct TimedReader {
  pipe: TimedReadPipe,
  opened: Instant,
  patience: Duration,
}

impl TimedReader {
  pub fn new(descriptor: OwnedFd, patience: Duration) -> io::Result<Self> {
    let pipe = LocalPipes::reader(descriptor)?;
    let Ok(opened) = SystemMonotonicClock::observe();
    Ok(Self {
      pipe,
      opened,
      patience,
    })
  }
}

impl Read for TimedReader {
  fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
    let Ok(now) = SystemMonotonicClock::observe();
    let remaining = self
      .patience
      .within_limits_subtract(now.time_since_or_zero(self.opened));

    match remaining {
      Duration::ZERO => Err(io::Error::from(io::ErrorKind::TimedOut)),
      _remaining => {
        let count = LocalPipes::run(self.pipe.read_some(bytes, remaining))?;
        let Ok(length) = index(count);
        Ok(length)
      }
    }
  }
}

impl AsFd for TimedReadPipe {
  fn as_fd(&self) -> BorrowedFd<'_> {
    self.0.as_fd()
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PipeReady {
  Readable,
  Pending,
}

impl TimedReadPipe {
  #[must_use = "this effect does nothing until it is run"]
  pub fn new<Dependency: PipeService>(
    reader: OwnedFd,
  ) -> impl Effect<Self, io::Error, Dependency> {
    move |pipes: &mut Dependency| {
      pipes.configure_nonblocking(reader.as_fd())?;

      Ok(Self(reader))
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn read_some<Dependency: PipeService>(
    &self,
    bytes: &mut [u8],
    duration: Duration,
  ) -> impl Effect<u32, io::Error, Dependency> {
    move |pipes: &mut Dependency| {
      let endpoint = self.0.as_fd();

      match pipes.read(endpoint, bytes) {
        Ok(received) => Ok(received),
        Err(fault) => {
          require_would_block(fault)?;
          pipes.wait_readable(endpoint, duration)?;
          pipes.read(endpoint, bytes)
        }
      }
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn read_until<'buffer, Dependency: PipeService>(
    &self,
    bytes: &'buffer mut [u8],
    deadline: Instant,
    clock: &impl MonotonicClock<Instant = Instant>,
  ) -> impl Effect<&'buffer mut [u8], io::Error, Dependency> {
    let request = (self, bytes, deadline, clock);
    move |pipes: &mut Dependency| {
      let (pipe, buffer, cutoff, time) = request;
      pipe.read_until_with(buffer, cutoff, time, pipes)
    }
  }

  fn read_until_with<'buffer>(
    &self,
    bytes: &'buffer mut [u8],
    deadline: Instant,
    clock: &impl MonotonicClock<Instant = Instant>,
    pipes: &mut impl PipeService,
  ) -> io::Result<&'buffer mut [u8]> {
    let capacity = u32::try_from(bytes.len()).map_err(io::Error::other)?;
    let mut received = 0_u32;

    for _ in 0..capacity {
      let Ok(start) = index(received);
      let read = self.read_before(bytes.get_mut(start..), deadline, clock, pipes)?;

      match read {
        0 => break,
        _ => received = received.within_limits_add(read),
      }
    }

    let Ok(end) = index(received);
    bytes
      .get_mut(..end)
      .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidData))
  }

  fn read_before(
    &self,
    remaining: Option<&mut [u8]>,
    deadline: Instant,
    clock: &impl MonotonicClock<Instant = Instant>,
    pipes: &mut impl PipeService,
  ) -> io::Result<u32> {
    let buffer = remaining.ok_or(io::ErrorKind::InvalidData)?;

    match buffer {
      [] => Ok(0),
      [_, ..] => {
        let Ok(now) = clock.now();
        let wait = deadline
          .checked_duration_since(now)
          .ok_or(io::ErrorKind::TimedOut)?;
        self.read_some(buffer, wait).run(pipes)
      }
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn wait_readable<Dependency: PipeService>(
    &self,
    duration: Duration,
  ) -> impl Effect<(), io::Error, Dependency> {
    move |pipes: &mut Dependency| pipes.wait_readable(self.0.as_fd(), duration)
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn ready_with<Dependency: PipeService>(
    &self,
    second: &Self,
    duration: Duration,
  ) -> impl Effect<[PipeReady; 2], io::Error, Dependency> {
    move |pipes: &mut Dependency| pipes.ready_pair([self.0.as_fd(), second.0.as_fd()], duration)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  const WAIT: Duration = Duration::from_millis(20);

  fn read_pair() -> io::Result<(TimedReadPipe, OwnedFd)> {
    let (reader, writer) = io::pipe()?;
    let input = LocalPipes::reader(reader)?;
    Ok((input, OwnedFd::from(writer)))
  }

  #[test]
  fn the_reader_distinguishes_timeout_data_and_eof() -> io::Result<()> {
    let (output, _still_writing) = read_pair()?;
    let (errors, error_writer) = read_pair()?;
    let mut buffer = [0; 2];

    assert_eq!(
      LocalPipes::run(output.read_some(&mut buffer, WAIT)).map_err(|fault| fault.kind()),
      Err(io::ErrorKind::TimedOut)
    );
    assert_eq!(write_available(&error_writer, b"hi")?, 2);
    let ready = LocalPipes::run(output.ready_with(&errors, WAIT))?;
    assert_eq!(ready, [PipeReady::Pending, PipeReady::Readable]);
    let heard = LocalPipes::run(errors.read_some(&mut buffer, WAIT))?;
    assert_eq!(heard, 2);
    assert_eq!(&buffer, b"hi");

    drop(error_writer);
    let ended = LocalPipes::run(errors.read_some(&mut buffer, WAIT))?;
    assert_eq!(ended, 0);

    Ok(())
  }
}
