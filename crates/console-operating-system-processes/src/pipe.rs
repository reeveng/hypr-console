//! Child pipes that give control back when the other end stops responding.

use console_core_application_programming_interface_compatibility::NativeSize;
use console_core_arithmetic::WithinLimitsAdd;
use console_core_time::ElapsedTime;
use console_core_time::{Duration, DurationArithmetic};
use std::io::{self, Read};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use console_waiting::clock::Instant;

use console_core_number_conversion::index;
use console_core_time::MonotonicClock;
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
use rustix::io::{Errno, read, write};

use crate::Effect;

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
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide_service(Self).run(&mut ())
  }
}

impl PipeService for LocalPipes {
  fn configure_nonblocking(&mut self, endpoint: BorrowedFd<'_>) -> io::Result<()> {
    let flags = fcntl_getfl(endpoint)?;
    fcntl_setfl(endpoint, flags | OFlags::NONBLOCK)?;
    Ok(())
  }

  fn write(&mut self, endpoint: BorrowedFd<'_>, bytes: &[u8]) -> io::Result<u32> {
    let written = write(endpoint, bytes).map(u32::try_from)?;

    written.map_err(|_too_large| io::Error::from(Errno::OVERFLOW))
  }

  fn read(&mut self, endpoint: BorrowedFd<'_>, bytes: &mut [u8]) -> io::Result<u32> {
    let received = read(endpoint, bytes).map(u32::try_from)?;

    received.map_err(|_too_large| io::Error::from(Errno::OVERFLOW))
  }

  fn wait_readable(&mut self, input: BorrowedFd<'_>, duration: Duration) -> io::Result<()> {
    wait_ready(
      &mut [PollFd::from_borrowed_fd(input, PollFlags::IN)],
      duration,
    )
  }

  fn wait_writable(&mut self, output: BorrowedFd<'_>, duration: Duration) -> io::Result<()> {
    wait_ready(
      &mut [PollFd::from_borrowed_fd(output, PollFlags::OUT)],
      duration,
    )
  }

  fn ready_pair(
    &mut self,
    inputs: [BorrowedFd<'_>; 2],
    duration: Duration,
  ) -> io::Result<[PipeReady; 2]> {
    let mut descriptors = inputs.map(|input| PollFd::from_borrowed_fd(input, PollFlags::IN));
    wait_ready(&mut descriptors, duration)?;
    Ok(
      descriptors.map(|descriptor| match descriptor.revents().bits() {
        0 => PipeReady::Pending,
        _events => PipeReady::Readable,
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
        Err(fault) => match console_core_computer_concepts::Equality::from(
          fault.kind() == io::ErrorKind::WouldBlock,
        ) {
          console_core_computer_concepts::Equality::Equal => {
            pipes.wait_writable(endpoint, duration)?;
            pipes.write(endpoint, bytes)
          }
          console_core_computer_concepts::Equality::Unequal => Err(fault),
        },
      }
    }
  }
}

fn wait_ready(watched: &mut [PollFd<'_>], wait: Duration) -> io::Result<()> {
  let timeout = Timespec::try_from(wait).map_err(io::Error::other)?;

  match poll(watched, Some(&timeout)) {
    Ok(0) => Err(io::Error::from(io::ErrorKind::TimedOut)),
    Ok(_) => Ok(()),
    Err(fault) => Err(io::Error::from(fault)),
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
    let pipe = LocalPipes::run(TimedReadPipe::new(descriptor))?;
    let Ok(opened) = crate::commands::monotonic_now();
    Ok(Self {
      pipe,
      opened,
      patience,
    })
  }
}

impl Read for TimedReader {
  fn read(&mut self, bytes: &mut [u8]) -> io::Result<NativeSize> {
    let Ok(now) = crate::commands::monotonic_now();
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
        Err(fault) => match console_core_computer_concepts::Equality::from(
          fault.kind() == io::ErrorKind::WouldBlock,
        ) {
          console_core_computer_concepts::Equality::Equal => {
            pipes.wait_readable(endpoint, duration)?;
            pipes.read(endpoint, bytes)
          }
          console_core_computer_concepts::Equality::Unequal => Err(fault),
        },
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

#[cfg(all(test, target_os = "linux"))]
mod tests {
  use super::*;
  use rustix::pipe::{PipeFlags, pipe_with};

  const WAIT: Duration = Duration::from_millis(20);

  fn read_pair() -> io::Result<(TimedReadPipe, OwnedFd)> {
    let (reader, writer) = pipe_with(PipeFlags::CLOEXEC)?;
    let input = LocalPipes::run(TimedReadPipe::new(reader))?;
    Ok((input, writer))
  }

  #[test]
  fn the_reader_distinguishes_timeout_data_and_eof() -> io::Result<()> {
    let (output, _still_writing) = read_pair()?;
    let (errors, error_writer) = read_pair()?;
    let mut buffer = [0; 2];

    assert!(
      matches!(LocalPipes::run(output.read_some(&mut buffer, WAIT)), Err(fault) if fault.kind() == io::ErrorKind::TimedOut)
    );
    assert_eq!(write(&error_writer, b"hi"), Ok(2));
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

  fn full_pipe() -> io::Result<(OwnedFd, TimedPipe, Vec<u8>)> {
    let (reader, output) = pipe_with(PipeFlags::CLOEXEC)?;
    let size = rustix::pipe::fcntl_getpipe_size(&output).map(u32::try_from)?;
    let capacity = size.map_err(io::Error::other)?;
    let writer = LocalPipes::run(TimedPipe::new(output))?;
    let bytes = (0..capacity).map(|_| b'a').collect::<Vec<_>>();
    let written = LocalPipes::run(writer.write_some(&bytes, WAIT))?;
    (written == capacity)
      .then_some((reader, writer, bytes))
      .ok_or_else(|| io::Error::from(io::ErrorKind::WriteZero))
  }

  #[test]
  fn a_full_child_pipe_returns_control_and_resumes_in_order() -> io::Result<()> {
    let (reader, writer, bytes) = full_pipe()?;
    assert_eq!(write(&writer.0, b"b"), Err(Errno::AGAIN));
    assert!(matches!(
      LocalPipes::run(writer.write_some(b"b", WAIT)),
      Err(fault) if fault.kind() == io::ErrorKind::TimedOut
    ));

    let mut drained = vec![0; bytes.len()];
    assert_eq!(
      rustix::io::read(&reader, drained.as_mut_slice()),
      Ok(bytes.len())
    );
    assert_eq!(drained, bytes);

    let resumed = LocalPipes::run(writer.write_some(b"bc", WAIT))?;

    assert_eq!(resumed, 2);

    let mut last = [0; 2];
    let _bytes_read = rustix::io::read(&reader, &mut last)?;

    assert_eq!(&last, b"bc");

    drop(reader);
    let mut broken = [PollFd::new(&writer.0, PollFlags::empty())];
    wait_ready(&mut broken, Duration::from_secs(2))?;

    assert!(matches!(
      LocalPipes::run(writer.write_some(b"z", WAIT)),
      Err(fault) if fault.kind() == io::ErrorKind::BrokenPipe
    ));

    Ok(())
  }
}
