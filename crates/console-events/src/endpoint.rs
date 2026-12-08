//! The relay's exclusive ownership of its listening socket and filesystem entry.

use console_operating_system_linux::Effect;
use console_operating_system_linux::unix_stream::{self, Connector, Listeners};
use std::cmp::Ordering;
use std::fs;
use std::io::{self, ErrorKind};
use std::os::fd::OwnedFd;
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};

use console_core_effect::{Exit, Layer};
use rustix::fs::{FileType, FlockOperation, Mode, OFlags, flock, open};

use crate::Unserved;

pub(crate) struct Endpoint {
  listener: UnixListener,
  path: PathBuf,
  identity: (u64, u64),
  _lock: OwnedFd,
}

impl Endpoint {
  #[must_use]
  #[cfg_attr(
    dylint_lib = "explicit002_infallible_result",
    expect(
      explicit002_infallible_result,
      reason = "the scope retains both startup and endpoint cleanup failures"
    )
  )]
  pub(crate) fn provide<Sockets: Connector + Listeners>(
    path: &Path,
    sockets: &mut Sockets,
    serve: impl FnOnce(&UnixListener) -> Exit<(), Unserved>,
  ) -> Exit<(), Unserved> {
    let Ok(layer) = Layer::scoped(
      |sockets_2: &mut Sockets| Self::open(path, sockets_2),
      |endpoint: Self, _exit: &Exit<(), Unserved>| endpoint.close(),
    );

    layer.provide(sockets, |_, context| {
      let Ok(endpoint) = context.service();

      serve(&endpoint.listener)
    })
  }

  fn open(path: &Path, sockets: &mut (impl Connector + Listeners)) -> Result<Self, Unserved> {
    let directory = path.parent().ok_or(Unserved::Rootless)?;
    let _name = path.file_name().ok_or(Unserved::Rootless)?;
    fs::create_dir_all(directory)
      .map_err(|fault| Unserved::Holding(directory.to_path_buf(), fault))?;
    let mut lock_name = path.as_os_str().to_os_string();
    lock_name.push(".lock");
    let lock_path = PathBuf::from(lock_name);
    let lock = open(
      &lock_path,
      OFlags::WRONLY | OFlags::CREATE | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK,
      Mode::RUSR | Mode::WUSR,
    )
    .map_err(|fault| Unserved::Unbound(lock_path, io::Error::from(fault)))?;
    flock(&lock, FlockOperation::NonBlockingLockExclusive).map_err(|fault| {
      let error = match fault {
        rustix::io::Errno::AGAIN => io::Error::from(ErrorKind::AddrInUse),
        other => io::Error::from(other),
      };

      Unserved::Unbound(path.to_path_buf(), error)
    })?;
    let listener =
      bind(path, sockets).map_err(|fault| Unserved::Unbound(path.to_path_buf(), fault))?;
    let metadata =
      fs::symlink_metadata(path).map_err(|fault| Unserved::Unbound(path.to_path_buf(), fault))?;
    let endpoint = Self {
      listener,
      path: path.to_path_buf(),
      identity: (metadata.dev(), metadata.ino()),
      _lock: lock,
    };

    match unix_stream::listener_mode(&endpoint.listener, unix_stream::Mode::Nonblocking)
      .run(sockets)
    {
      Ok(()) => Ok(endpoint),
      Err(fault) => {
        let _cleanup = endpoint.close();

        Err(Unserved::Unbound(path.to_path_buf(), fault))
      }
    }
  }

  fn close(self) -> Result<(), Unserved> {
    let metadata = match fs::symlink_metadata(&self.path) {
      Ok(metadata) => metadata,
      Err(fault) => match fault.kind().cmp(&ErrorKind::NotFound) {
        Ordering::Equal => return Ok(()),
        Ordering::Less | Ordering::Greater => return Err(Unserved::Cleanup(self.path, fault)),
      },
    };

    match (metadata.dev(), metadata.ino()).cmp(&self.identity) {
      Ordering::Equal => {
        fs::remove_file(&self.path).map_err(|fault| Unserved::Cleanup(self.path, fault))
      }
      Ordering::Less | Ordering::Greater => Ok(()),
    }
  }
}

#[cfg(test)]
mod tests {
  use console_core_effect::Cause;
  use console_operating_system_linux::unix_stream::LocalSocket;

  use super::*;

  #[test]
  fn a_failure_after_binding_releases_the_endpoint_for_the_next_run()
  -> Result<(), Box<dyn std::error::Error>> {
    let directory = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::private("event-endpoint-startup"),
    )?;
    let socket = directory.join("events.sock");
    let ended = Endpoint::provide(&socket, &mut LocalSocket, |_| {
      assert!(matches!(
        Endpoint::open(&socket, &mut LocalSocket),
        Err(Unserved::Unbound(_, fault)) if fault.kind() == ErrorKind::AddrInUse
      ));

      Exit::Failure(Cause::Fail(Unserved::Waking(io::Error::other(
        "startup stopped",
      ))))
    });

    assert!(matches!(
      ended,
      Exit::Failure(Cause::Fail(Unserved::Waking(fault))) if fault.to_string() == "startup stopped"
    ));
    assert!(matches!(
      fs::symlink_metadata(&socket),
      Err(fault) if fault.kind() == ErrorKind::NotFound
    ));
    assert!(matches!(
      Endpoint::provide(&socket, &mut LocalSocket, |_| Exit::Success(())),
      Exit::Success(())
    ));

    Ok(())
  }
}

fn bind(path: &Path, sockets: &mut (impl Connector + Listeners)) -> io::Result<UnixListener> {
  let occupied = match unix_stream::bind(path).run(sockets) {
    Ok(listener) => return Ok(listener),
    Err(fault) => match fault.kind().cmp(&ErrorKind::AddrInUse) {
      Ordering::Equal => fault,
      Ordering::Less | Ordering::Greater => return Err(fault),
    },
  };
  let metadata = fs::symlink_metadata(path)?;

  match FileType::from_raw_mode(metadata.mode()) {
    FileType::Socket => {}
    FileType::RegularFile
    | FileType::Directory
    | FileType::Symlink
    | FileType::Fifo
    | FileType::CharacterDevice
    | FileType::BlockDevice
    | FileType::Unknown => return Err(occupied),
  }

  match unix_stream::connect(path).run(sockets) {
    Ok(_listener) => Err(occupied),
    Err(fault) => match fault.kind().cmp(&ErrorKind::ConnectionRefused) {
      Ordering::Equal => {
        fs::remove_file(path)?;

        unix_stream::bind(path).run(sockets)
      }
      Ordering::Less | Ordering::Greater => Err(fault),
    },
  }
}
