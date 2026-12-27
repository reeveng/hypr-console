//! Deadlines for local stream requests and the frames in persistent subscriptions.
//!
//! A full listener backlog is reported immediately so the owner can retry.
//! A subscription may wait between messages. The remaining fragments of a
//! started message share a deadline. An exchange can also cap the first wait.

use console_core_time::ElapsedTime;
use console_core_time::Duration;
use std::io::{self, BufReader, IoSlice, Read, Write};
use std::net::Shutdown;
use std::os::fd::BorrowedFd;
use std::os::unix::net::{SocketAddr, UnixListener, UnixStream};
use std::path::Path;
use std::time::Instant;

use console_core_bounded_reads::{Line, LinePart, ReadError};
use console_core_never::Never;
use console_core_number_conversion::{fixed_index, index};
pub use console_core_time::MonotonicClock;
use console_core_time::monotonic_time;
pub use console_waiting::clock::SystemMonotonicClock;
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;
use rustix::net::{
  AddressFamily, RecvFlags, SendFlags, SocketAddrUnix, SocketFlags, SocketType, recv, send,
  socket_with,
};

use crate::Effect;

pub enum Address<'a> {
  Path(&'a Path),
  Abstract(&'a [u8]),
}

pub enum Mode {
  Blocking,
  Nonblocking,
}

pub trait Connector {
  fn connect(&mut self, address: Address<'_>, mode: Mode) -> io::Result<UnixStream>;
}

pub trait Listeners {
  fn bind(&mut self, at: &Path) -> io::Result<UnixListener>;

  fn bind_address(&mut self, at: &SocketAddr) -> io::Result<UnixListener>;

  fn listener_mode(&mut self, listener: &UnixListener, mode: Mode) -> io::Result<()>;

  fn accept(&mut self, listener: &UnixListener) -> io::Result<(UnixStream, SocketAddr)>;
}

pub struct LocalSocket;

impl LocalSocket {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide_service(Self).run(&mut ())
  }
}

impl Listeners for LocalSocket {
  fn bind(&mut self, at: &Path) -> io::Result<UnixListener> {
    UnixListener::bind(at)
  }

  fn bind_address(&mut self, at: &SocketAddr) -> io::Result<UnixListener> {
    UnixListener::bind_addr(at)
  }

  fn listener_mode(&mut self, listener: &UnixListener, mode: Mode) -> io::Result<()> {
    listener.set_nonblocking(matches!(mode, Mode::Nonblocking))
  }

  fn accept(&mut self, listener: &UnixListener) -> io::Result<(UnixStream, SocketAddr)> {
    listener.accept()
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn bind<Dependency: Listeners>(
  at: impl AsRef<Path>,
) -> impl Effect<UnixListener, io::Error, Dependency> {
  move |listeners: &mut Dependency| listeners.bind(at.as_ref())
}

#[must_use = "this effect does nothing until it is run"]
pub fn bind_address<Dependency: Listeners>(
  at: &SocketAddr,
) -> impl Effect<UnixListener, io::Error, Dependency> {
  move |listeners: &mut Dependency| listeners.bind_address(at)
}

#[must_use = "this effect does nothing until it is run"]
pub fn listener_mode<Dependency: Listeners>(
  listener: &UnixListener,
  mode: Mode,
) -> impl Effect<(), io::Error, Dependency> {
  move |listeners: &mut Dependency| listeners.listener_mode(listener, mode)
}

#[must_use = "this effect does nothing until it is run"]
pub fn accept<Dependency: Listeners>(
  listener: &UnixListener,
) -> impl Effect<(UnixStream, SocketAddr), io::Error, Dependency> {
  move |listeners: &mut Dependency| listeners.accept(listener)
}

#[must_use = "this effect does nothing until it is run"]
pub fn stream_mode<'socket>(mode: Mode) -> impl Effect<(), io::Error, &'socket UnixStream> {
  move |socket: &mut &'socket UnixStream| {
    socket.set_nonblocking(matches!(mode, Mode::Nonblocking))
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn duplicate<'socket>() -> impl Effect<UnixStream, io::Error, &'socket UnixStream> {
  |socket: &mut &'socket UnixStream| socket.try_clone()
}

#[doc = "Read once without waiting. An empty result for a nonempty buffer means the peer closed its write end."]
#[must_use = "this effect does nothing until it is run"]
pub fn read_available<'buffer, 'socket>(
  buffer: &'buffer mut [u8],
) -> impl Effect<&'buffer [u8], io::Error, &'socket UnixStream> {
  move |socket: &mut &'socket UnixStream| {
    let target = buffer;
    #[cfg_attr(
      dylint_lib = "explicit051_no_machine_width",
      expect(
        explicit051_no_machine_width,
        reason = "the count returned by recv is used only as a slice index"
      )
    )]
    let (received, _) = recv(&**socket, &mut *target, RecvFlags::DONTWAIT)?;

    target
      .get(..received)
      .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidData))
  }
}

#[doc = "Write to a stream configured as nonblocking. Backpressure returns `WouldBlock`."]
#[must_use = "this effect does nothing until it is run"]
pub fn write_available<'socket>(bytes: &[u8]) -> impl Effect<(), io::Error, &'socket UnixStream> {
  move |socket: &mut &'socket UnixStream| socket.write_all(bytes)
}

#[doc = "Write one batch to a nonblocking stream and return the bytes accepted."]
#[must_use = "this effect does nothing until it is run"]
#[cfg_attr(
  dylint_lib = "explicit051_no_machine_width",
  expect(
    explicit051_no_machine_width,
    reason = "the accepted byte count is a native index into the caller's buffers"
  )
)]
pub fn write_vectored_available<'socket>(
  bytes: &[IoSlice<'_>],
) -> impl Effect<usize, io::Error, &'socket UnixStream> {
  move |socket: &mut &'socket UnixStream| socket.write_vectored(bytes)
}

#[must_use = "this effect does nothing until it is run"]
pub fn close_direction<'socket>(
  how: Shutdown,
) -> impl Effect<(), io::Error, &'socket UnixStream> {
  move |socket: &mut &'socket UnixStream| socket.shutdown(how)
}

impl Connector for LocalSocket {
  fn connect(&mut self, address: Address<'_>, mode: Mode) -> io::Result<UnixStream> {
    let socket_address = match address {
      Address::Path(path) => SocketAddrUnix::new(path),
      Address::Abstract(name) => SocketAddrUnix::new_abstract_name(name),
    }?;
    let stream = connect_address(&socket_address)?;

    match mode {
      Mode::Blocking => stream.set_nonblocking(false)?,
      Mode::Nonblocking => {}
    }

    Ok(stream)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn connect<ConnectorService: Connector>(
  at: &Path,
) -> impl Effect<UnixStream, io::Error, ConnectorService> {
  move |connector: &mut ConnectorService| connector.connect(Address::Path(at), Mode::Blocking)
}

#[doc = "Connect a local Unix socket without waiting for room in the listener backlog."]
#[must_use = "this effect does nothing until it is run"]
pub fn connect_nonblocking<ConnectorService: Connector>(
  at: &Path,
) -> impl Effect<UnixStream, io::Error, ConnectorService> {
  move |connector: &mut ConnectorService| connector.connect(Address::Path(at), Mode::Nonblocking)
}

#[must_use = "this effect does nothing until it is run"]
pub fn connect_abstract<ConnectorService: Connector>(
  name: &[u8],
) -> impl Effect<UnixStream, io::Error, ConnectorService> {
  move |connector: &mut ConnectorService| {
    connector.connect(Address::Abstract(name), Mode::Blocking)
  }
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
  #[must_use = "this effect does nothing until it is run"]
  pub fn new<'clock, TimeSource>(
    stream: &'a UnixStream,
    budget: Duration,
  ) -> impl Effect<Self, io::Error, &'clock TimeSource>
  where
    TimeSource: MonotonicClock<Instant = Instant> + ?Sized + 'clock,
  {
    move |clock: &mut &'clock TimeSource| {
      let Ok(now) = monotonic_time().run(clock);
      let deadline = now.checked_add(budget).ok_or(io::ErrorKind::InvalidInput)?;

      Ok(Self { stream, deadline })
    }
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
  result.map_err(|fault| match fault.kind().cmp(&io::ErrorKind::WouldBlock) {
    std::cmp::Ordering::Equal => io::Error::from(io::ErrorKind::TimedOut),
    std::cmp::Ordering::Less | std::cmp::Ordering::Greater => fault,
  })
}

pub enum Transfer<T> {
  Complete(T),
  Interrupted,
}

#[must_use = "this effect does nothing until it is run"]
pub fn write_until<'dependency>(
  bytes: &[u8],
  deadline: Instant,
  stopped: BorrowedFd<'_>,
) -> impl Effect<Transfer<()>, io::Error, &'dependency UnixStream> {
  move |stream: &mut &'dependency UnixStream| write_frame(stream, bytes, deadline, stopped)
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

        return Ok(match stop.revents().bits() {
          0 => Transfer::Complete(()),
          _ => Transfer::Interrupted,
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
fn write_frame(
  stream: &UnixStream,
  mut bytes: &[u8],
  deadline: Instant,
  stopped: BorrowedFd<'_>,
) -> io::Result<Transfer<()>> {
  loop {
    match bytes {
      [] => return Ok(Transfer::Complete(())),
      [_, ..] => {}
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
  frame: &mut Line,
  deadline: Option<Instant>,
  frame_time: Duration,
) -> impl Effect<LinePart, ReadError, BufReader<UnixStream>> {
  move |input: &mut BufReader<UnixStream>| {
    let received = receive_line_until(frame, deadline, frame_time, None).run(input)?;

    match received {
      Transfer::Complete(part) => Ok(part),
      Transfer::Interrupted => Err(ReadError::Io(io::Error::from(io::ErrorKind::Interrupted))),
    }
  }
}

fn time_left(deadline: Instant) -> io::Result<Duration> {
  let Ok(now) = console_core_time::Effect::run(monotonic_time(), &mut &SystemMonotonicClock);
  let span = deadline.time_since_or_zero(now);

  match span {
    Duration::ZERO => Err(io::Error::from(io::ErrorKind::TimedOut)),
    remaining => Ok(remaining),
  }
}

pub fn receive_line_until(
  frame: &mut Line,
  deadline: Option<Instant>,
  frame_time: Duration,
  stopped: Option<BorrowedFd<'_>>,
) -> impl Effect<Transfer<LinePart>, ReadError, BufReader<UnixStream>> {
  move |input: &mut BufReader<UnixStream>| read_frame(input, frame, deadline, frame_time, stopped)
}

fn read_frame(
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

    match (input.buffer(), stopped) {
      ([], Some(stop)) => {
        let ready =
          wait_for_io(input.get_ref(), PollFlags::IN, stop, deadline).map_err(ReadError::Io)?;

        match ready {
          Transfer::Complete(()) => {}
          Transfer::Interrupted => return Ok(Transfer::Interrupted),
        }
      }
      ([_, ..], Some(stop)) => {
        let mut watched = [PollFd::from_borrowed_fd(stop, PollFlags::IN)];
        let stopped_now = poll(&mut watched, Some(&Timespec::default()))
          .map(|count| match count {
            0 => Transfer::Complete(()),
            1.. => Transfer::Interrupted,
          })
          .map_err(|fault| ReadError::Io(io::Error::from(fault)))?;

        match stopped_now {
          Transfer::Interrupted => return Ok(Transfer::Interrupted),
          Transfer::Complete(()) => {}
        }
      }
      (_, None) => {}
    }

    match input.buffer() {
      [] => {
        let remaining_after_poll = deadline.map(time_left).transpose().map_err(ReadError::Io)?;
        input
          .get_ref()
          .set_read_timeout(remaining_after_poll)
          .map_err(ReadError::Io)?;
      }
      [_, ..] => {}
    }

    let part = console_core_bounded_reads::Effect::run(frame.read_part(), input)?;

    match part {
      LinePart::Partial => {
        deadline = deadline.or_else(|| {
          let Ok(now) =
            console_core_time::Effect::run(monotonic_time(), &mut &SystemMonotonicClock);
          now.checked_add(frame_time)
        });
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
    let stop = latch::LocalWakeups::run(latch::pipe())?;
    let (entered, ready) = sync_channel(1);
    let (finished, joined) = sync_channel(1);
    let mut worker = console_program_lifetime::threads::LocalThreads::run(Fiber::start(
      stop.saying,
      move || {
        let mut input = BufReader::new(stream);
        let Ok(mut line) = Line::new(1024, LineEnding::Required);
        let _notified = entered.try_send(());
        let read = receive_line_until(
          &mut line,
          None,
          Duration::from_secs(1),
          Some(stop.waiting.as_fd()),
        )
        .run(&mut input);
        drop(input);
        let _notified = finished.try_send(());

        match read {
          Ok(Transfer::Interrupted) => Exit::Failure(Cause::Interrupt),
          Ok(Transfer::Complete(part)) => Exit::Success(part),
          Err(fault) => Exit::Failure(Cause::Fail(fault)),
        }
      },
    ))?;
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
