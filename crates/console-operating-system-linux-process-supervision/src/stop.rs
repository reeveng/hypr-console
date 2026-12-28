//! A cooperative stop through a private Unix socket and a process descriptor.

#![forbid(unsafe_code)]

use super::unix::Exit;
use crate::Effect;
use crate::unix_stream::LocalSocket;
use console_core_atomic_writes::{LocalFiles, filesystem};
use console_core_iteration::reject::*;
use console_core_time::{Duration, DurationArithmetic};
use console_operating_system_files_local::transactions::remove_if_same_entry;
use std::cmp::Ordering;
use std::ffi::OsString;
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::path::Path;

use crate::{LocalSignals, ProcessSignals};
use console_core_iteration::{Step, iterate};
use console_operating_system_linux_processes::when_present;
use console_waiting::clock::{Clock, LiveClock};
use rustix::fs::{AtFlags, Mode, OFlags, Stat, fstat, open, statat};
use rustix::net::{
  AddressFamily, SocketAddrUnix, SocketFlags, SocketType, bind, listen, socket_with,
};
use rustix::process::geteuid;
use std::num::NonZeroI32;

use crate::unix_stream::connect;

const STARTUP_RETRY: Duration = Duration::from_millis(10);

pub trait StopControls {
  fn bind(&mut self, path: &Path) -> io::Result<StopSocket>;

  fn identify(&mut self, process: NonZeroI32) -> io::Result<OwnedFd>;

  fn elapsed(&self) -> Result<Duration, console_core_never::Never>;

  fn connect(&mut self, path: &Path) -> io::Result<UnixStream>;

  fn exited(&mut self, process: BorrowedFd<'_>, wait: Duration) -> io::Result<Exit>;
}

pub struct LocalStopControls {
  clock: LiveClock,
}

impl LocalStopControls {
  pub fn with_clock(clock: LiveClock) -> Result<Self, console_core_never::Never> {
    Ok(Self { clock })
  }

  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide_with(Self::acquire()).run(&mut ())
  }

  #[must_use = "acquire the local provider when the program runs"]
  pub fn acquire<Failure>() -> impl Effect<Self, Failure, ()> {
    |_: &mut ()| {
      let Ok(clock) = LiveClock::started();

      Ok(Self { clock })
    }
  }
}

impl StopControls for LocalStopControls {
  fn bind(&mut self, path: &Path) -> io::Result<StopSocket> {
    StopSocket::bind_local(path)
  }

  fn identify(&mut self, process: NonZeroI32) -> io::Result<OwnedFd> {
    LocalSignals.descriptor(process)
  }

  fn elapsed(&self) -> Result<Duration, console_core_never::Never> {
    self.clock.elapsed()
  }

  fn connect(&mut self, path: &Path) -> io::Result<UnixStream> {
    LocalSocket::run(connect(path))
  }

  fn exited(&mut self, process: BorrowedFd<'_>, wait: Duration) -> io::Result<Exit> {
    LocalSignals.wait_for_exit(process, wait)
  }
}

#[doc = "A listener in a private directory. A connection makes its descriptor readable."]
pub struct StopSocket {
  socket: OwnedFd,
  directory: OwnedFd,
  name: OsString,
  entry: Stat,
}

impl StopSocket {
  #[must_use = "this effect does nothing until it is run"]
  pub fn bind<Dependency: StopControls>(path: &Path) -> impl Effect<Self, io::Error, Dependency> {
    move |controls: &mut Dependency| controls.bind(path)
  }

  fn bind_local(path: &Path) -> io::Result<Self> {
    let parent = path
      .parent()
      .reject(|directory| !directory.is_absolute())
      .ok_or(io::ErrorKind::InvalidInput)?;
    let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    let directory = private_directory(parent)?;
    let socket = bind_socket(path)?;
    let entry = statat(&directory, name, AtFlags::SYMLINK_NOFOLLOW)?;
    Self::listen(socket, directory, name.to_os_string(), entry)
  }

  fn listen(
    socket: OwnedFd,
    directory: OwnedFd,
    name: OsString,
    entry: Stat,
  ) -> io::Result<Self> {
    let stopping = Self {
      socket,
      directory,
      name,
      entry,
    };
    listen(&stopping.socket, 1)?;
    Ok(stopping)
  }

  fn remove_entry(&self) -> rustix::io::Result<()> {
    remove_if_same_entry(self.directory.as_fd(), &self.name, &self.entry)
  }
}

fn bind_socket(path: &Path) -> io::Result<OwnedFd> {
  let address = SocketAddrUnix::new(path)?;
  let socket = socket_with(
    AddressFamily::UNIX,
    SocketType::STREAM,
    SocketFlags::NONBLOCK | SocketFlags::CLOEXEC,
    None,
  )?;
  bind(&socket, &address)?;
  Ok(socket)
}

impl AsFd for StopSocket {
  fn as_fd(&self) -> BorrowedFd<'_> {
    self.socket.as_fd()
  }
}

impl Drop for StopSocket {
  fn drop(&mut self) {
    match self.remove_entry() {
      Ok(()) => {}
      Err(fault) => console_core_logging::warn!("removing stop socket {:?}: {fault}", self.name),
    }
  }
}

fn private_directory(path: &Path) -> io::Result<OwnedFd> {
  match LocalFiles::run(filesystem::create_private_directory(path)) {
    Ok(()) => open_private_directory(path),
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::AlreadyExists) {
      Ordering::Equal => open_private_directory(path),
      Ordering::Less | Ordering::Greater => Err(fault),
    },
  }
}

fn open_private_directory(path: &Path) -> io::Result<OwnedFd> {
  let directory = open(
    path,
    OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
    Mode::empty(),
  )?;
  let metadata = fstat(&directory)?;
  let mode = Mode::from_raw_mode(metadata.st_mode);
  #[cfg_attr(
    dylint_lib = "explicit101_no_open_mode",
    expect(
      explicit101_no_open_mode,
      reason = "inspect the directory permissions and reject group or other access"
    )
  )]
  let sharing = (mode & (Mode::RWXG | Mode::RWXO)).bits();

  match (metadata.st_uid.cmp(&geteuid().as_raw()), sharing) {
    (Ordering::Equal, 0) => Ok(directory),
    _ => Err(io::Error::new(
      io::ErrorKind::PermissionDenied,
      "stop socket requires an owner-only directory",
    )),
  }
}

enum Request {
  Connecting,
  Waiting(UnixStream),
}

#[doc = "Request a stop and wait for the identified process to exit within the same budget."]
#[must_use = "this effect does nothing until it is run"]
pub fn stop_and_wait<Dependency: StopControls>(
  path: &Path,
  process: NonZeroI32,
  patience: Duration,
) -> impl Effect<(), io::Error, Dependency> {
  move |controls: &mut Dependency| stop_with(path, process, patience, controls)
}

fn stop_with(
  path: &Path,
  process: NonZeroI32,
  patience: Duration,
  controls: &mut impl StopControls,
) -> io::Result<()> {
  let identified = when_present(controls.identify(process))?;

  match identified {
    Some(descriptor) => stop_identified(path, descriptor.as_fd(), patience, controls),
    None => Ok(()),
  }
}

fn stop_identified(
  path: &Path,
  process: BorrowedFd<'_>,
  patience: Duration,
  controls: &mut impl StopControls,
) -> io::Result<()> {
  let stopped = iterate((Request::Connecting, controls), |(request, controls_2)| {
    let Ok(elapsed) = controls_2.elapsed();
    let remaining = patience.within_limits_subtract(elapsed);

    Ok(
      match advance(path, process, request, remaining, controls_2) {
        Ok(Step::Again(next)) => Step::Again((next, controls_2)),
        Ok(Step::Halt(outcome)) => Step::Halt(outcome),
        Err(fault) => Step::Halt(Err(fault)),
      },
    )
  });

  stopped.map_err(io::Error::other)?
}

fn advance(
  path: &Path,
  process: BorrowedFd<'_>,
  request: Request,
  remaining: Duration,
  controls: &mut impl StopControls,
) -> io::Result<Step<Request, io::Result<()>>> {
  let wait = match &request {
    Request::Connecting => Duration::ZERO,
    Request::Waiting(_) => remaining,
  };

  let exited = controls.exited(process, wait)?;

  match exited {
    Exit::Exited => Ok(Step::Halt(Ok(()))),
    Exit::Pending => pending(path, process, request, remaining, controls),
  }
}

fn pending(
  path: &Path,
  process: BorrowedFd<'_>,
  request: Request,
  remaining: Duration,
  controls: &mut impl StopControls,
) -> io::Result<Step<Request, io::Result<()>>> {
  match remaining {
    Duration::ZERO => {
      return Err(io::Error::new(
        io::ErrorKind::TimedOut,
        "process did not exit after a stop request",
      ));
    }
    _ => {}
  }

  match request {
    Request::Connecting => request_stop(path, process, remaining, controls),
    Request::Waiting(connection) => Ok(Step::Again(Request::Waiting(connection))),
  }
}

fn request_stop(
  path: &Path,
  process: BorrowedFd<'_>,
  remaining: Duration,
  controls: &mut impl StopControls,
) -> io::Result<Step<Request, io::Result<()>>> {
  match controls.connect(path) {
    Ok(connection) => Ok(Step::Again(Request::Waiting(connection))),
    Err(fault) => retry_connection(fault, process, remaining, controls),
  }
}

fn retry_connection(
  fault: io::Error,
  process: BorrowedFd<'_>,
  remaining: Duration,
  controls: &mut impl StopControls,
) -> io::Result<Step<Request, io::Result<()>>> {
  let wait = matches!(
    fault.kind(),
    io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused | io::ErrorKind::WouldBlock
  )
  .then_some(remaining.min(STARTUP_RETRY))
  .ok_or(fault)?;

  let exited = controls.exited(process, wait)?;

  Ok(match exited {
    Exit::Pending => Step::Again(Request::Connecting),
    Exit::Exited => Step::Halt(Ok(())),
  })
}
