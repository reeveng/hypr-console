//! Deadlines for local stream requests and the frames in persistent subscriptions.
//!
//! A full listener backlog is reported immediately so the owner can retry.
//! A subscription may wait between messages. The remaining fragments of a
//! started message share a deadline. An exchange can also cap the first wait.

use std::io::{self, BufReader, Read, Write};
use std::os::fd::BorrowedFd;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::{Duration, Instant};

use console_core_bounded_reads::{Line, LinePart, ReadError};
use console_core_never::Never;
use console_core_number_conversion::{fixed_index, index};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;
use rustix::net::{
  AddressFamily, SendFlags, SocketAddrUnix, SocketFlags, SocketType, send, socket_with,
};

pub fn connect(at: &Path) -> io::Result<UnixStream> {
  let stream = connect_nonblocking(at)?;
  stream.set_nonblocking(false)?;

  Ok(stream)
}

#[doc = "Connect a local Unix socket without waiting for room in the listener backlog."]
pub fn connect_nonblocking(at: &Path) -> io::Result<UnixStream> {
  let address = SocketAddrUnix::new(at)?;
  connect_address(&address)
}

pub fn connect_abstract(name: &[u8]) -> io::Result<UnixStream> {
  let address = SocketAddrUnix::new_abstract_name(name)?;
  let stream = connect_address(&address)?;
  stream.set_nonblocking(false)?;

  Ok(stream)
}

fn connect_address(address: &SocketAddrUnix) -> io::Result<UnixStream> {
  let descriptor = socket_with(
    AddressFamily::UNIX,
    SocketType::STREAM,
    SocketFlags::NONBLOCK | SocketFlags::CLOEXEC,
    None,
  )?;
  rustix::net::connect(&descriptor, address)?;
  Ok(UnixStream::from(descriptor))
}

pub struct Within<'a> {
  stream: &'a UnixStream,
  deadline: Instant,
}

impl<'a> Within<'a> {
  #[cfg_attr(
    all(dylint_lib = "explicit039_no_reading_the_clock", not(test)),
    expect(
      explicit039_no_reading_the_clock,
      reason = "the socket reader sets its request deadline at the I/O boundary"
    )
  )]
  pub fn new(stream: &'a UnixStream, budget: Duration) -> io::Result<Self> {
    let deadline = Instant::now()
      .checked_add(budget)
      .ok_or(io::ErrorKind::InvalidInput)?;

    Ok(Self { stream, deadline })
  }

  pub fn before(stream: &'a UnixStream, deadline: Instant) -> Result<Self, Never> {
    Ok(Self { stream, deadline })
  }
}

impl Read for Within<'_> {
  #[cfg_attr(
    dylint_lib = "explicit051_no_machine_width",
    allow(
      explicit051_no_machine_width,
      reason = "the Read trait uses usize for byte counts"
    )
  )]
  #[cfg_attr(
    dylint_lib = "explicit057_no_unbounded_wait",
    expect(
      explicit057_no_unbounded_wait,
      reason = "the remaining absolute deadline is set as the kernel read timeout before every read"
    )
  )]
  fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
    let remaining = time_left(self.deadline)?;
    self.stream.set_read_timeout(Some(remaining))?;

    timed_io(self.stream.read(bytes))
  }
}

impl Write for Within<'_> {
  #[cfg_attr(
    dylint_lib = "explicit051_no_machine_width",
    allow(
      explicit051_no_machine_width,
      reason = "the Write trait uses usize for byte counts"
    )
  )]
  fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
    let remaining = time_left(self.deadline)?;
    self.stream.set_write_timeout(Some(remaining))?;

    timed_io(self.stream.write(bytes))
  }

  fn flush(&mut self) -> io::Result<()> {
    self.stream.flush()
  }
}

fn timed_io<T>(result: io::Result<T>) -> io::Result<T> {
  result.map_err(
    |fault| match (fault.kind() == io::ErrorKind::WouldBlock).then_some(()) {
      Some(()) => io::Error::from(io::ErrorKind::TimedOut),
      None => fault,
    },
  )
}

pub enum Transfer<T> {
  Complete(T),
  Interrupted,
}

#[cfg_attr(
  dylint_lib = "explicit054_no_loop",
  expect(
    explicit054_no_loop,
    reason = "each poll spends the remaining absolute budget or waits for the explicit stop descriptor"
  )
)]
fn wait_for_io(
  stream: &UnixStream,
  interest: PollFlags,
  stopped: BorrowedFd<'_>,
  deadline: Option<Instant>,
) -> io::Result<Transfer<()>> {
  let mut watched = [
    PollFd::from_borrowed_fd(stopped, PollFlags::IN),
    PollFd::new(stream, interest),
  ];

  loop {
    let remaining = deadline.map(time_left).transpose()?;
    let timeout = remaining
      .map(Timespec::try_from)
      .transpose()
      .map_err(io::Error::other)?;

    match poll(&mut watched, timeout.as_ref()) {
      Ok(0) => return Err(io::Error::from(io::ErrorKind::TimedOut)),
      Ok(_) => {
        let [stop, _socket] = &watched;

        return Ok(match stop.revents().is_empty().then_some(()) {
          Some(()) => Transfer::Complete(()),
          None => Transfer::Interrupted,
        });
      }
      Err(Errno::INTR) => continue,
      Err(fault) => return Err(io::Error::from(fault)),
    }
  }
}

#[cfg_attr(
  dylint_lib = "explicit054_no_loop",
  expect(
    explicit054_no_loop,
    reason = "a write spends bytes or returns to a poll bounded by the original deadline and stop descriptor"
  )
)]
pub fn write_until(
  stream: &UnixStream,
  mut bytes: &[u8],
  deadline: Instant,
  stopped: BorrowedFd<'_>,
) -> io::Result<Transfer<()>> {
  loop {
    match bytes.is_empty().then_some(()) {
      Some(()) => return Ok(Transfer::Complete(())),
      None => {}
    }

    let can_write = wait_for_io(stream, PollFlags::OUT, stopped, Some(deadline))?;

    match can_write {
      Transfer::Complete(()) => {}
      Transfer::Interrupted => return Ok(Transfer::Interrupted),
    }

    let sent =
      match send(stream, bytes, SendFlags::DONTWAIT | SendFlags::NOSIGNAL).map(fixed_index) {
        Ok(Ok(0)) => return Err(io::Error::from(io::ErrorKind::WriteZero)),
        Ok(Ok(count)) => count,
        Err(Errno::INTR | Errno::AGAIN) => continue,
        Err(fault) => return Err(io::Error::from(fault)),
      };
    let Ok(offset) = index(sent);
    let pending = bytes
      .get(offset..)
      .ok_or_else(|| io::Error::from(Errno::IO))?;
    bytes = pending;
  }
}

pub fn receive_line(
  input: &mut BufReader<UnixStream>,
  frame: &mut Line,
  deadline: Option<Instant>,
  frame_time: Duration,
) -> Result<LinePart, ReadError> {
  let received = receive_line_until(input, frame, deadline, frame_time, None)?;

  match received {
    Transfer::Complete(part) => Ok(part),
    Transfer::Interrupted => Err(ReadError::Io(io::Error::from(io::ErrorKind::Interrupted))),
  }
}

#[cfg_attr(
  all(dylint_lib = "explicit039_no_reading_the_clock", not(test)),
  expect(
    explicit039_no_reading_the_clock,
    reason = "the socket boundary measures the remaining time before sending the next bounded read to the kernel"
  )
)]
fn time_left(deadline: Instant) -> io::Result<Duration> {
  let remaining = deadline.saturating_duration_since(Instant::now());

  match remaining.is_zero().then_some(()) {
    Some(()) => Err(io::Error::from(io::ErrorKind::TimedOut)),
    None => Ok(remaining),
  }
}

#[cfg_attr(
  all(dylint_lib = "explicit039_no_reading_the_clock", not(test)),
  expect(
    explicit039_no_reading_the_clock,
    reason = "a partial frame starts the deadline at the socket I/O boundary"
  )
)]
pub fn receive_line_until(
  input: &mut BufReader<UnixStream>,
  frame: &mut Line,
  mut deadline: Option<Instant>,
  frame_time: Duration,
  stopped: Option<BorrowedFd<'_>>,
) -> Result<Transfer<LinePart>, ReadError> {
  let Ok(()) = frame.clear();

  #[cfg_attr(
    dylint_lib = "explicit054_no_loop",
    expect(
      explicit054_no_loop,
      reason = "each partial chunk spends the bounded frame byte count and the first starts a finite deadline"
    )
  )]
  loop {
    let _budget = deadline.map(time_left).transpose().map_err(ReadError::Io)?;

    match (input.buffer().is_empty(), stopped) {
      (true, Some(stop)) => {
        let ready =
          wait_for_io(input.get_ref(), PollFlags::IN, stop, deadline).map_err(ReadError::Io)?;

        match ready {
          Transfer::Complete(()) => {}
          Transfer::Interrupted => return Ok(Transfer::Interrupted),
        }
      }
      (false, Some(stop)) => {
        let mut watched = [PollFd::from_borrowed_fd(stop, PollFlags::IN)];
        let stopped_now = poll(&mut watched, Some(&Timespec::default()))
          .map(|count| count > 0)
          .map_err(|fault| ReadError::Io(io::Error::from(fault)))?;

        match stopped_now.then_some(()) {
          Some(()) => return Ok(Transfer::Interrupted),
          None => {}
        }
      }
      (_, None) => {}
    }

    match input.buffer().is_empty().then_some(()) {
      Some(()) => {
        let remaining_after_poll = deadline.map(time_left).transpose().map_err(ReadError::Io)?;
        input
          .get_ref()
          .set_read_timeout(remaining_after_poll)
          .map_err(ReadError::Io)?;
      }
      None => {}
    }

    let part = frame.read_part(input)?;

    match part {
      LinePart::Partial => {
        deadline = deadline.or_else(|| Instant::now().checked_add(frame_time));
      }
      LinePart::Complete | LinePart::End => return Ok(Transfer::Complete(part)),
    }
  }
}

#[cfg(test)]
mod tests {
  use std::os::fd::AsFd;
  use std::sync::mpsc::sync_channel;

  use console_core_bounded_reads::LineEnding;
  use console_program_lifetime::threads::{Cause, Exit, Fiber};

  use super::*;
  use crate::latch;

  #[test]
  fn stopping_wakes_an_idle_socket_reader_and_closes_the_connection()
  -> Result<(), Box<dyn std::error::Error>> {
    let (stream, peer) = UnixStream::pair()?;
    let stop = latch::pipe()?;
    let (entered, ready) = sync_channel(1);
    let (finished, joined) = sync_channel(1);
    let mut worker = Fiber::start(stop.saying, move || {
      let mut input = BufReader::new(stream);
      let Ok(mut line) = Line::new(1024, LineEnding::Required);
      let _notified = entered.try_send(());
      let read = receive_line_until(
        &mut input,
        &mut line,
        None,
        Duration::from_secs(1),
        Some(stop.waiting.as_fd()),
      );
      drop(input);
      let _notified = finished.try_send(());

      match read {
        Ok(Transfer::Interrupted) => Exit::Failure(Cause::Interrupt),
        Ok(Transfer::Complete(part)) => Exit::Success(part),
        Err(fault) => Exit::Failure(Cause::Fail(fault)),
      }
    })?;
    let budget = Duration::from_secs(2);
    ready.recv_timeout(budget)?;
    let Ok(()) = worker.request_interrupt();
    let stopped = joined.recv_timeout(budget);

    match stopped {
      Ok(()) => {
        assert!(matches!(worker.join(), Exit::Failure(Cause::Interrupt)));
        let end = rustix::io::read(&peer, &mut [0]).map(|count| count == 0)?;
        assert!(end);
      }
      Err(fault) => {
        drop(peer);

        return Err(Box::from(fault));
      }
    }

    Ok(())
  }
}
