//! A cooperative stop through a private Unix socket and a process descriptor.

#![forbid(unsafe_code)]

use std::ffi::OsString;
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

use console_core_iteration::{Step, iterate};
use console_waiting::clock::{Clock, LiveClock};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fs::{AtFlags, Mode, OFlags, Stat, fstat, mkdir, open, statat, unlinkat};
use rustix::io::Errno;
use rustix::net::{
  AddressFamily, SocketAddrUnix, SocketFlags, SocketType, bind, listen, socket_with,
};
use rustix::process::{Pid, PidfdFlags, geteuid, pidfd_open};

use crate::unix_stream::connect;

const STARTUP_RETRY: Duration = Duration::from_millis(10);

#[doc = "A listener in a private directory. A connection makes its descriptor readable."]
pub struct StopSocket {
  socket: OwnedFd,
  directory: OwnedFd,
  name: OsString,
  entry: Stat,
}

impl StopSocket {
  pub fn bind(path: &Path) -> io::Result<Self> {
    let parent = path
      .parent()
      .filter(|directory| directory.is_absolute())
      .ok_or(io::ErrorKind::InvalidInput)?;
    let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    let directory = private_directory(parent)?;
    let address = SocketAddrUnix::new(path)?;
    let socket = socket_with(
      AddressFamily::UNIX,
      SocketType::STREAM,
      SocketFlags::NONBLOCK | SocketFlags::CLOEXEC,
      None,
    )?;
    bind(&socket, &address)?;
    let entry = statat(&directory, name, AtFlags::SYMLINK_NOFOLLOW)?;
    let stopping = Self {
      socket,
      directory,
      name: name.to_os_string(),
      entry,
    };
    listen(&stopping.socket, 1)?;

    Ok(stopping)
  }

  fn remove_entry(&self) -> rustix::io::Result<()> {
    let current = match statat(&self.directory, &self.name, AtFlags::SYMLINK_NOFOLLOW) {
      Ok(entry) => entry,
      Err(Errno::NOENT) => return Ok(()),
      Err(fault) => return Err(fault),
    };

    match (current.st_dev == self.entry.st_dev && current.st_ino == self.entry.st_ino)
      .then_some(())
    {
      Some(()) => unlinkat(&self.directory, &self.name, AtFlags::empty()),
      None => Ok(()),
    }
  }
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
  match mkdir(path, Mode::RWXU) {
    Ok(()) | Err(Errno::EXIST) => open_private_directory(path),
    Err(fault) => Err(io::Error::from(fault)),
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
  let private =
    metadata.st_uid == geteuid().as_raw() && !mode.intersects(Mode::RWXG | Mode::RWXO);

  match private.then_some(()) {
    Some(()) => Ok(directory),
    None => Err(io::Error::new(
      io::ErrorKind::PermissionDenied,
      "stop socket requires an owner-only directory",
    )),
  }
}

enum Request {
  Connecting,
  Waiting(UnixStream),
}

enum Process {
  Running,
  Exited,
}

#[doc = "Request a stop and wait for the identified process to exit within the same budget."]
pub fn stop_and_wait(path: &Path, pid: Pid, patience: Duration) -> io::Result<()> {
  let Ok(clock) = LiveClock::started();
  let process = match pidfd_open(pid, PidfdFlags::empty()) {
    Ok(process) => process,
    Err(Errno::SRCH) => return Ok(()),
    Err(fault) => return Err(io::Error::from(fault)),
  };
  let stopped = iterate(Request::Connecting, |request| {
    let Ok(elapsed) = clock.elapsed();
    let remaining = patience.saturating_sub(elapsed);

    Ok(match advance(path, process.as_fd(), request, remaining) {
      Ok(next) => next,
      Err(fault) => Step::Halt(Err(fault)),
    })
  });

  stopped.map_err(io::Error::other)?
}

fn advance(
  path: &Path,
  process: BorrowedFd<'_>,
  request: Request,
  remaining: Duration,
) -> io::Result<Step<Request, io::Result<()>>> {
  let wait = match &request {
    Request::Connecting => Duration::ZERO,
    Request::Waiting(_) => remaining,
  };
  let current = process_status(process, wait)?;

  match current {
    Process::Exited => return Ok(Step::Halt(Ok(()))),
    Process::Running => {}
  }

  match remaining.is_zero().then_some(()) {
    Some(()) => {
      return Err(io::Error::new(
        io::ErrorKind::TimedOut,
        "process did not exit after a stop request",
      ));
    }
    None => {}
  }

  match request {
    Request::Connecting => request_stop(path, process, remaining),
    Request::Waiting(connection) => Ok(Step::Again(Request::Waiting(connection))),
  }
}

fn request_stop(
  path: &Path,
  process: BorrowedFd<'_>,
  remaining: Duration,
) -> io::Result<Step<Request, io::Result<()>>> {
  let fault = match connect(path) {
    Ok(connection) => return Ok(Step::Again(Request::Waiting(connection))),
    Err(fault) => fault,
  };

  match matches!(
    fault.kind(),
    io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused | io::ErrorKind::WouldBlock
  )
  .then_some(())
  {
    Some(()) => {}
    None => return Err(fault),
  }

  let current = process_status(process, remaining.min(STARTUP_RETRY))?;

  Ok(match current {
    Process::Running => Step::Again(Request::Connecting),
    Process::Exited => Step::Halt(Ok(())),
  })
}

fn process_status(process: BorrowedFd<'_>, wait: Duration) -> io::Result<Process> {
  let timeout = Timespec::try_from(wait).map_err(io::Error::other)?;
  let mut watched = [PollFd::from_borrowed_fd(process, PollFlags::IN)];

  match poll(&mut watched, Some(&timeout)) {
    Ok(_) => {}
    Err(Errno::INTR) => return Ok(Process::Running),
    Err(fault) => return Err(io::Error::from(fault)),
  }

  let [event] = watched;

  Ok(
    match event
      .revents()
      .intersects(PollFlags::IN | PollFlags::HUP)
      .then_some(())
    {
      Some(()) => Process::Exited,
      None => Process::Running,
    },
  )
}
