//! The relay's exclusive ownership of its listening socket and filesystem entry.

use console_operating_system::Effect;
use console_operating_system::unix_stream;
use std::cmp::Ordering;
use std::fs::File;
use std::io::{self, ErrorKind};
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};

use console_operating_system_atomic_writes::{filesystem, filesystem::FileSystem};
use console_core_effect_hosted::{Exit, acquire_release};

use crate::Unserved;
use crate::host::Host;

pub(crate) struct Endpoint {
  listener: UnixListener,
  path: PathBuf,
  identity: (u64, u64),
  _lock: File,
}

impl Endpoint {
  #[must_use]
  pub(crate) fn provide<Value, Dependency: Host>(
    path: &Path,
    host: &mut Dependency,
    serve: impl FnOnce(&mut Dependency, &UnixListener) -> Exit<Value, Unserved>,
  ) -> Exit<Value, Unserved> {
    let Ok(resource) = acquire_release(
      |services: &mut Dependency| Self::open(path, services),
      |services: &mut Dependency, endpoint: Self, _exit: &Exit<Value, Unserved>| {
        endpoint.close(services.files())
      },
    );

    resource.scoped_with_context(host, |services, endpoint| {
      serve(services, &endpoint.listener)
    })
  }

  fn open(path: &Path, host: &mut impl Host) -> Result<Self, Unserved> {
    let directory = path.parent().ok_or(Unserved::Rootless)?;
    let _name = path.file_name().ok_or(Unserved::Rootless)?;
    filesystem::create_folders(directory)
      .run(host.files())
      .map_err(|fault| Unserved::Holding(directory.to_path_buf(), fault))?;
    Self::open_continued(path, host)
  }

  fn open_continued(path: &Path, host: &mut impl Host) -> Result<Self, Unserved> {
    let mut lock_name = path.as_os_str().to_os_string();
    lock_name.push(".lock");
    let lock_path = PathBuf::from(lock_name);
    let lock = host
      .open_lock(&lock_path)
      .map_err(|fault| Unserved::Unbound(lock_path, fault))?;
    host
      .claim_lock(&lock)
      .map_err(|fault| Unserved::Unbound(path.to_path_buf(), fault))?;
    let listener =
      bind(path, host).map_err(|fault| Unserved::Unbound(path.to_path_buf(), fault))?;
    let metadata = filesystem::link_metadata(path)
      .run(host.files())
      .map_err(|fault| Unserved::Unbound(path.to_path_buf(), fault))?;
    let endpoint = Self {
      listener,
      path: path.to_path_buf(),
      identity: (metadata.dev(), metadata.ino()),
      _lock: lock,
    };

    Self::open_continued_continued(path, host, endpoint)
  }

  fn open_continued_continued(
    path: &Path,
    host: &mut impl Host,
    endpoint: Self,
  ) -> Result<Self, Unserved> {
    match unix_stream::listener_mode(&endpoint.listener, unix_stream::Mode::Nonblocking)
      .run(host.sockets())
    {
      Ok(()) => Ok(endpoint),
      Err(fault) => {
        let _cleanup = endpoint.close(host.files());

        Err(Unserved::Unbound(path.to_path_buf(), fault))
      }
    }
  }

  fn missing(self, fault: io::Error) -> Result<(), Unserved> {
    match fault.kind().cmp(&ErrorKind::NotFound) {
      Ordering::Equal => Ok(()),
      Ordering::Less | Ordering::Greater => Err(Unserved::Cleanup(self.path, fault)),
    }
  }

  fn close(self, files: &mut impl FileSystem) -> Result<(), Unserved> {
    let metadata = match filesystem::link_metadata(&self.path).run(files) {
      Ok(metadata) => metadata,
      Err(fault) => return self.missing(fault),
    };

    match (metadata.dev(), metadata.ino()).cmp(&self.identity) {
      Ordering::Equal => filesystem::remove_file(&self.path)
        .run(files)
        .map_err(|fault| Unserved::Cleanup(self.path, fault)),
      Ordering::Less | Ordering::Greater => Ok(()),
    }
  }
}

fn bind(path: &Path, host: &mut impl Host) -> io::Result<UnixListener> {
  let occupied = match unix_stream::bind(path).run(host.sockets()) {
    Ok(listener) => return Ok(listener),
    Err(fault) => match fault.kind().cmp(&ErrorKind::AddrInUse) {
      Ordering::Equal => fault,
      Ordering::Less | Ordering::Greater => return Err(fault),
    },
  };
  reclaim(path, occupied, host)
}

fn reclaim(path: &Path, occupied: io::Error, host: &mut impl Host) -> io::Result<UnixListener> {
  let metadata = filesystem::link_metadata(path).run(host.files())?;

  use console_operating_system::sockets;

  match sockets::Endpoint::from(&metadata) {
    sockets::Endpoint::Socket => {}
    sockets::Endpoint::Other => return Err(occupied),
  }

  replace_stale(path, occupied, host)
}

fn replace_stale(
  path: &Path,
  occupied: io::Error,
  host: &mut impl Host,
) -> io::Result<UnixListener> {
  match unix_stream::connect(path).run(host.sockets()) {
    Ok(_listener) => Err(occupied),
    Err(fault) => match fault.kind().cmp(&ErrorKind::ConnectionRefused) {
      Ordering::Equal => {
        filesystem::remove_file(path).run(host.files())?;

        unix_stream::bind(path).run(host.sockets())
      }
      Ordering::Less | Ordering::Greater => Err(fault),
    },
  }
}

#[cfg(test)]
mod tests {
  use crate::host::LocalRelay;
  use console_operating_system_atomic_writes::LocalFiles;
  use console_core_effect_hosted::Cause;
  use std::os::unix::fs::FileTypeExt;

  use super::*;

  #[test]
  fn a_failure_after_binding_releases_the_endpoint_for_the_next_run()
  -> Result<(), Box<dyn std::error::Error>> {
    let directory = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::private("event-endpoint-startup"),
    )?;
    let socket = directory.join("events.sock");
    let ended = Endpoint::provide(&socket, &mut LocalRelay::default(), |_, _listener| {
      assert!(matches!(
        Endpoint::open(&socket, &mut LocalRelay::default()),
        Err(Unserved::Unbound(_, fault)) if fault.kind() == ErrorKind::AddrInUse
      ));

      Exit::<(), _>::Failure(Cause::Fail(Unserved::Waking(io::Error::other(
        "startup stopped",
      ))))
    });

    assert!(matches!(
      ended,
      Exit::Failure(Cause::Fail(Unserved::Waking(fault))) if fault.to_string() == "startup stopped"
    ));
    assert!(matches!(
      LocalFiles::run(filesystem::link_metadata(&socket)),
      Err(fault) if fault.kind() == ErrorKind::NotFound
    ));
    assert!(matches!(
      Endpoint::provide(&socket, &mut LocalRelay::default(), |_, _listener| {
        Exit::Success(())
      }),
      Exit::Success(())
    ));

    Ok(())
  }

  fn replace_socket(socket: &Path, host: &mut impl Host) -> io::Result<UnixListener> {
    filesystem::remove_file(socket).run(host.files())?;
    unix_stream::bind(socket).run(host.sockets())
  }

  fn replace(socket: &Path, host: &mut impl Host) -> Exit<UnixListener, Unserved> {
    let replacement = replace_socket(socket, host);

    match replacement {
      Ok(listener) => Exit::Success(listener),
      Err(fault) => Exit::Failure(Cause::Fail(Unserved::Unbound(socket.to_path_buf(), fault))),
    }
  }

  #[test]
  fn closing_an_endpoint_preserves_a_replacement_socket() -> Result<(), Box<dyn std::error::Error>>
  {
    let directory = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::private("event-endpoint-replacement"),
    )?;
    let socket = directory.join("events.sock");
    let ended = Endpoint::provide(&socket, &mut LocalRelay::default(), |host, _listener| {
      replace(&socket, host)
    });
    let replacement = match ended {
      Exit::Success(listener) => listener,
      Exit::Failure(cause) => return Err(Box::new(io::Error::other(format!("{cause:?}")))),
    };
    let entry = LocalFiles::run(filesystem::link_metadata(&socket))?;
    assert!(entry.file_type().is_socket());

    drop(replacement);
    LocalFiles::run(filesystem::remove_folder_tree(&directory))?;

    Ok(())
  }
}
