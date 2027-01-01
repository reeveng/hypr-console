//! The renderer owns the socket lock, stale endpoint recovery and replies.

use std::cmp::Ordering;
use std::fs::File;
use std::io;
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::{SocketAddr, UnixDatagram};
use std::path::{Path, PathBuf};

use console_operating_system_atomic_writes::LocalFiles;
use console_operating_system_atomic_writes::filesystem::{self, FileSystem};
use console_core_never::Never;
use console_operating_system::unix_datagram;
use console_operating_system::{Effect, run_shared};
use console_wallpaper_client::{
  LocalWallpaper, PACKET_BYTES, Request, WallpaperServices, address, complete,
};
use console_program_lifetime::{Cause, Exit, acquire_release};

pub trait Listener: WallpaperServices {
  type Files: FileSystem + console_operating_system_atomic_writes::Writer;

  fn files(&mut self) -> &mut Self::Files;

  fn lock(&mut self, file: &File) -> io::Result<()>;
}

pub struct LocalListener {
  wallpaper: LocalWallpaper,
  files: LocalFiles,
}

impl From<LocalWallpaper> for LocalListener {
  fn from(wallpaper: LocalWallpaper) -> Self {
    Self {
      wallpaper,
      files: LocalFiles,
    }
  }
}

impl WallpaperServices for LocalListener {
  type Places = <LocalWallpaper as WallpaperServices>::Places;
  type Sockets = <LocalWallpaper as WallpaperServices>::Sockets;

  fn places(&mut self) -> &mut Self::Places {
    self.wallpaper.places()
  }

  fn sockets(&mut self) -> &mut Self::Sockets {
    self.wallpaper.sockets()
  }
}

impl Listener for LocalListener {
  type Files = LocalFiles;

  fn files(&mut self) -> &mut LocalFiles {
    &mut self.files
  }

  fn lock(&mut self, file: &File) -> io::Result<()> {
    console_operating_system_atomic_writes::run_shared(filesystem::try_lock(), file).map_err(io::Error::from)
  }
}

pub struct Socket {
  channel: UnixDatagram,
  file: PathBuf,
  identity: (u64, u64),
  _lock: std::fs::File,
}

impl AsFd for Socket {
  fn as_fd(&self) -> BorrowedFd<'_> {
    self.channel.as_fd()
  }
}

fn open_lock(
  path: &Path,
  files: &mut impl console_operating_system_atomic_writes::Writer,
) -> io::Result<File> {
  console_operating_system_atomic_writes::open_lock_file(path).run(files)
}

fn bind_server(path: &Path, services: &mut impl Listener) -> io::Result<UnixDatagram> {
  match unix_datagram::bind(path).run(services.sockets()) {
    Ok(channel) => Ok(channel),
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::AddrInUse) {
      Ordering::Equal => replace_stale(path, fault, services),
      Ordering::Less | Ordering::Greater => Err(fault),
    },
  }
}

fn replace_stale(
  path: &Path,
  occupied: io::Error,
  services: &mut impl Listener,
) -> io::Result<UnixDatagram> {
  let entry = filesystem::link_metadata(path).run(services.files())?;

  use console_operating_system::sockets;

  match sockets::Endpoint::from(&entry) {
    sockets::Endpoint::Socket => rebind_refused(path, occupied, services),
    sockets::Endpoint::Other => Err(occupied),
  }
}

fn rebind_refused(
  path: &Path,
  occupied: io::Error,
  services: &mut impl Listener,
) -> io::Result<UnixDatagram> {
  let probe = unix_datagram::unbound().run(services.sockets())?;

  match run_shared(unix_datagram::connect(path), &probe) {
    Ok(()) => Err(occupied),
    Err(fault) => refused_socket(path, fault, services),
  }
}

fn refused_socket(
  path: &Path,
  fault: io::Error,
  services: &mut impl Listener,
) -> io::Result<UnixDatagram> {
  match fault.kind().cmp(&io::ErrorKind::ConnectionRefused) {
    Ordering::Equal => {
      filesystem::remove_file(path).run(services.files())?;

      unix_datagram::bind(path).run(services.sockets())
    }
    Ordering::Less | Ordering::Greater => Err(fault),
  }
}

impl Socket {
  #[doc = "Hold the server socket and its lock until the supplied server finishes."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn scoped<Transport: Listener, Context>(
    run: impl FnOnce(&mut Transport, &mut Context, &Self) -> io::Result<()>,
  ) -> impl Effect<(), io::Error, (Transport, Context)> {
    move |host: &mut (Transport, Context)| {
      let Ok(endpoint) = acquire_release(
        |(transport, _): &mut (Transport, Context)| Self::listen(transport),
        |(transport, _): &mut (Transport, Context), socket: Self, _: &Exit<(), io::Error>| {
          let Ok(()) = socket.release(transport.files());

          Ok(())
        },
      );
      let ended = endpoint.scoped_with_context(host, |(transport, context), socket| {
        match run(transport, context, socket) {
          Ok(()) => Exit::Success(()),
          Err(fault) => Exit::Failure(Cause::Fail(fault)),
        }
      });

      match ended {
        Exit::Success(()) => Ok(()),
        Exit::Failure(Cause::Fail(fault)) => Err(fault),
        Exit::Failure(cause) => Err(io::Error::other(cause.to_string())),
      }
    }
  }

  fn listen(services: &mut impl Listener) -> io::Result<Self> {
    let file = address(services.places())?;
    let lock = open_lock(&file.with_extension("lock"), services.files())?;

    services.lock(&lock)?;

    let channel = bind_server(&file, services)?;

    finish_listen(services, file, lock, channel)
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn receive<'socket>() -> impl Effect<Option<(SocketAddr, Request)>, io::Error, &'socket Self>
  {
    |socket: &mut &'socket Self| socket.read_request()
  }

  fn read_request(&self) -> io::Result<Option<(SocketAddr, Request)>> {
    let mut bytes = [0; PACKET_BYTES];

    match run_shared(unix_datagram::receive_from(&mut bytes), &self.channel) {
      Ok((length, peer)) => accepted(self, complete(&bytes, length), peer),
      Err(fault) => blocked(fault),
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn reply<'socket, 'message>(
    peer: &'message SocketAddr,
    result: Result<&'message str, &'message str>,
  ) -> impl Effect<(), Never, &'socket Self> + 'message {
    move |socket: &mut &'socket Self| socket.send_reply(peer, result)
  }

  fn send_reply(&self, peer: &SocketAddr, result: Result<&str, &str>) -> Result<(), Never> {
    let (status, text) = match result {
      Ok(text) => ('+', text),
      Err(fault) => ('-', fault),
    };
    let packet = format!("{status}{text}");

    let sent = match packet.len().cmp(&PACKET_BYTES) {
      Ordering::Less => packet.as_bytes(),
      Ordering::Equal | Ordering::Greater => b"-wallpaper reply exceeds the packet limit",
    };

    deliver(self, peer, sent)
  }

  fn release(self, files: &mut impl FileSystem) -> Result<(), Never> {
    let result = current_socket(&self, files);

    match result {
      Ok(()) => {}
      Err(fault) => {
        console_core_logging::debug!("could not remove the wallpaper socket: {fault}")
      }
    }

    Ok(())
  }
}

fn finish_listen(
  services: &mut impl Listener,
  file: PathBuf,
  lock: File,
  channel: UnixDatagram,
) -> io::Result<Socket> {
  let metadata = filesystem::link_metadata(&file).run(services.files())?;
  let socket = Socket {
    channel,
    file,
    identity: (metadata.dev(), metadata.ino()),
    _lock: lock,
  };

  match run_shared(unix_datagram::nonblocking(), &socket.channel) {
    Ok(()) => Ok(socket),
    Err(fault) => {
      let Ok(()) = socket.release(services.files());

      Err(fault)
    }
  }
}

fn accepted(
  socket: &Socket,
  packet: io::Result<&[u8]>,
  peer: SocketAddr,
) -> io::Result<Option<(SocketAddr, Request)>> {
  match packet.and_then(Request::read) {
    Ok(command) => Ok(Some((peer, command))),
    Err(fault) => {
      let Ok(()) = run_shared(Socket::reply(&peer, Err(&fault.to_string())), socket);

      Ok(None)
    }
  }
}

fn blocked(fault: io::Error) -> io::Result<Option<(SocketAddr, Request)>> {
  match fault.kind().cmp(&io::ErrorKind::WouldBlock) {
    Ordering::Equal => Ok(None),
    Ordering::Less | Ordering::Greater => Err(fault),
  }
}

fn deliver(socket: &Socket, peer: &SocketAddr, sent: &[u8]) -> Result<(), Never> {
  match run_shared(unix_datagram::send_to_address(sent, peer), &socket.channel) {
    Ok(()) => {}
    Err(fault) => console_core_logging::warn!("could not reply to wallpaper request: {fault}"),
  }

  Ok(())
}

fn current_socket(socket: &Socket, files: &mut impl FileSystem) -> io::Result<()> {
  match filesystem::link_metadata(&socket.file).run(files) {
    Ok(metadata) => same_socket(socket, files, (metadata.dev(), metadata.ino())),
    Err(fault) => missing_socket(fault),
  }
}

fn same_socket(
  socket: &Socket,
  files: &mut impl FileSystem,
  identity: (u64, u64),
) -> io::Result<()> {
  match identity.cmp(&socket.identity) {
    Ordering::Equal => filesystem::remove_file(&socket.file).run(files),
    Ordering::Less | Ordering::Greater => Ok(()),
  }
}

fn missing_socket(fault: io::Error) -> io::Result<()> {
  match fault.kind().cmp(&io::ErrorKind::NotFound) {
    Ordering::Equal => Ok(()),
    Ordering::Less | Ordering::Greater => Err(fault),
  }
}
