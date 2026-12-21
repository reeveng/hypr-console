//! The wallpaper protocol over a Unix datagram socket for one Wayland display.

use console_core_time::Duration;
use std::cmp::Ordering;
use std::ffi::OsStr;
use std::fs::File;
use std::io;
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::{SocketAddr, UnixDatagram};
use std::path::{Path, PathBuf};

use console_core_atomic_writes::filesystem::FileSystem;
use console_core_atomic_writes::{LocalFiles, filesystem};
use console_core_never::Never;
use console_core_places::{LocalPlaces, Locations};
use console_operating_system_linux::unix_datagram::{self, Datagrams, LocalDatagrams, Timeouts};
use console_operating_system_linux::{Effect, run_shared};
use console_program_lifetime::{Cause, Exit, acquire_release};
use rustix::fs::FileType;

use crate::{Motion, Request, invalid};

#[cfg_attr(
  dylint_lib = "explicit051_no_machine_width",
  expect(
    explicit051_no_machine_width,
    reason = "this fixed byte capacity is the length of a Rust array"
  )
)]
const PACKET_BYTES: usize = 48 * 1024;
const REPLY_TIMEOUT: Duration = Duration::from_secs(4);
const LOAD_REPLY_TIMEOUT: Duration = Duration::from_secs(30);

impl Request {
  fn packet(&self) -> Result<Vec<u8>, Never> {
    Ok(match self {
      Self::Show(path, motion) => {
        let command = match motion {
          Motion::Play => b'I',
          Motion::Freeze => b'F',
        };
        let mut bytes = vec![command];
        bytes.extend_from_slice(path.as_os_str().as_bytes());
        bytes
      }
      Self::Clear([red, green, blue]) => vec![b'C', *red, *green, *blue],
      Self::Query => vec![b'Q'],
      Self::Quit => vec![b'X'],
    })
  }

  fn read(bytes: &[u8]) -> io::Result<Self> {
    match bytes {
      [b'Q'] => Ok(Self::Query),
      [b'X'] => Ok(Self::Quit),
      [b'C', red, green, blue] => Ok(Self::Clear([*red, *green, *blue])),
      [b'I' | b'F'] => invalid("unknown wallpaper request"),
      [command @ (b'I' | b'F'), path @ ..] => {
        let place = PathBuf::from(std::ffi::OsString::from_vec(path.to_vec()));

        match (place.is_absolute(), path.contains(&0)) {
          (true, false) => {
            let motion = match command {
              b'I' => Motion::Play,
              _ => Motion::Freeze,
            };
            Ok(Self::Show(place, motion))
          }
          _ => invalid("the wallpaper path must be absolute"),
        }
      }
      _ => invalid("unknown wallpaper request"),
    }
  }
}

pub trait WallpaperServices {
  type Files: FileSystem + console_core_atomic_writes::Writer;
  type Places: Locations;
  type Sockets: Datagrams;

  fn files(&mut self) -> &mut Self::Files;

  fn places(&mut self) -> &mut Self::Places;

  fn sockets(&mut self) -> &mut Self::Sockets;

  fn lock(&mut self, file: &File) -> io::Result<()>;
}

pub struct LocalWallpaper {
  files: LocalFiles,
  places: LocalPlaces,
  sockets: LocalDatagrams,
}

impl LocalWallpaper {
  pub fn new() -> Result<Self, Never> {
    Ok(Self {
      files: LocalFiles,
      places: LocalPlaces,
      sockets: LocalDatagrams,
    })
  }

  pub fn run<Value, Error>(effect: impl Effect<Value, Error, Self>) -> Result<Value, Error> {
    let Ok(mut wallpaper) = Self::new();
    effect.run(&mut wallpaper)
  }
}

impl WallpaperServices for LocalWallpaper {
  type Files = LocalFiles;
  type Places = LocalPlaces;
  type Sockets = LocalDatagrams;

  fn files(&mut self) -> &mut Self::Files {
    &mut self.files
  }

  fn places(&mut self) -> &mut Self::Places {
    &mut self.places
  }

  fn sockets(&mut self) -> &mut Self::Sockets {
    &mut self.sockets
  }

  fn lock(&mut self, file: &File) -> io::Result<()> {
    rustix::fs::flock(file, rustix::fs::FlockOperation::NonBlockingLockExclusive)
      .map_err(io::Error::from)
  }
}

fn address(places: &mut impl Locations) -> io::Result<PathBuf> {
  let Ok(runtime) = console_core_places::runtime().run(places);
  let root = runtime
    .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "XDG_RUNTIME_DIR is missing"))?;
  let Ok(display) = console_core_places::wayland_display().run(places);
  let name = match display.as_deref() {
    Some(present) => present,
    None => OsStr::new("wayland-0"),
  };
  let path = Path::new(name);
  let component = match path.file_name() {
    Some(base) => base,
    None => return invalid("the Wayland display is not a socket name"),
  };
  let mut file = component.to_os_string();
  file.push("-console-paper.sock");

  match (path.parent(), bool::then_some(path.is_absolute(), ())) {
    (Some(_), Some(())) => Ok(path.with_file_name(file)),
    (Some(parent), None) => match parent.as_os_str().as_bytes() {
      [] => Ok(root.join("wayland").with_file_name(file)),
      [_, ..] => invalid("the Wayland display is not a socket name"),
    },
    (None, _) => invalid("the Wayland display has no parent"),
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn ask<Dependency: WallpaperServices>(
  request: &Request,
) -> impl Effect<String, io::Error, Dependency> {
  move |services: &mut Dependency| ask_daemon(request, services)
}

fn ask_daemon(request: &Request, services: &mut impl WallpaperServices) -> io::Result<String> {
  let file = address(services.places())?;
  let socket = unix_datagram::unnamed().run(services.sockets())?;
  let timeout = match request {
    Request::Show(..) => LOAD_REPLY_TIMEOUT,
    Request::Clear(_) | Request::Query | Request::Quit => REPLY_TIMEOUT,
  };
  let timeouts = Timeouts {
    receive: timeout,
    send: REPLY_TIMEOUT,
  };
  run_shared(unix_datagram::timeouts(timeouts), &socket)?;
  run_shared(unix_datagram::connect(&file), &socket)?;
  let Ok(bytes) = request.packet();

  match bytes.len().cmp(&PACKET_BYTES) {
    Ordering::Less => {
      run_shared(unix_datagram::send(&bytes), &socket)?;
    }
    Ordering::Equal | Ordering::Greater => return invalid("the wallpaper command is too long"),
  }

  let mut buffer = [0; PACKET_BYTES];
  let received = run_shared(unix_datagram::receive(&mut buffer), &socket)
    .and_then(|length| complete(&buffer, length))?;

  match received {
    [b'+', text @ ..] => String::from_utf8(text.to_vec()).map_err(io::Error::other),
    [b'-', text @ ..] => {
      let error = String::from_utf8(text.to_vec()).map_err(io::Error::other)?;
      Err(io::Error::other(error))
    }
    _ => invalid("invalid reply from the wallpaper daemon"),
  }
}

#[cfg_attr(
  dylint_lib = "explicit051_no_machine_width",
  expect(
    explicit051_no_machine_width,
    reason = "the Unix datagram interface supplies the number of bytes as a Rust slice length"
  )
)]
fn complete(buffer: &[u8], length: usize) -> io::Result<&[u8]> {
  match length.cmp(&buffer.len()) {
    Ordering::Less => buffer
      .get(..length)
      .ok_or(io::Error::from(io::ErrorKind::InvalidData)),
    Ordering::Equal | Ordering::Greater => invalid("the wallpaper packet is too long"),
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
  files: &mut impl console_core_atomic_writes::Writer,
) -> io::Result<File> {
  console_core_atomic_writes::open_lock_file(path).run(files)
}

fn bind_server(path: &Path, services: &mut impl WallpaperServices) -> io::Result<UnixDatagram> {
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
  services: &mut impl WallpaperServices,
) -> io::Result<UnixDatagram> {
  let entry = filesystem::link_metadata(path).run(services.files())?;

  match FileType::from_raw_mode(entry.mode()) {
    FileType::Socket => {}
    FileType::RegularFile
    | FileType::Directory
    | FileType::Symlink
    | FileType::Fifo
    | FileType::CharacterDevice
    | FileType::BlockDevice
    | FileType::Unknown => return Err(occupied),
  }

  let probe = unix_datagram::unbound().run(services.sockets())?;

  match run_shared(unix_datagram::connect(path), &probe) {
    Ok(()) => Err(occupied),
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::ConnectionRefused) {
      Ordering::Equal => {
        filesystem::remove_file(path).run(services.files())?;
        unix_datagram::bind(path).run(services.sockets())
      }
      Ordering::Less | Ordering::Greater => Err(fault),
    },
  }
}

impl Socket {
  #[doc = "Hold the server socket and its lock until the supplied server finishes."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn scoped<Transport: WallpaperServices, Context>(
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

  fn listen(services: &mut impl WallpaperServices) -> io::Result<Self> {
    let file = address(services.places())?;

    let lock = open_lock(&file.with_extension("lock"), services.files())?;
    services.lock(&lock)?;
    let channel = bind_server(&file, services)?;
    let metadata = filesystem::link_metadata(&file).run(services.files())?;
    let socket = Self {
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

  #[must_use = "this effect does nothing until it is run"]
  pub fn receive<'socket>() -> impl Effect<Option<(SocketAddr, Request)>, io::Error, &'socket Self>
  {
    |socket: &mut &'socket Self| socket.read_request()
  }

  fn read_request(&self) -> io::Result<Option<(SocketAddr, Request)>> {
    let mut bytes = [0; PACKET_BYTES];

    match run_shared(unix_datagram::receive_from(&mut bytes), &self.channel) {
      Ok((length, peer)) => match complete(&bytes, length).and_then(Request::read) {
        Ok(command) => Ok(Some((peer, command))),
        Err(fault) => {
          let Ok(()) = run_shared(Self::reply(&peer, Err(&fault.to_string())), self);
          Ok(None)
        }
      },
      Err(fault) => match fault.kind().cmp(&io::ErrorKind::WouldBlock) {
        Ordering::Equal => Ok(None),
        Ordering::Less | Ordering::Greater => Err(fault),
      },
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

    match run_shared(unix_datagram::send_to_address(sent, peer), &self.channel) {
      Ok(()) => {}
      Err(fault) => console_core_logging::warn!("could not reply to wallpaper request: {fault}"),
    }

    Ok(())
  }

  fn release(self, files: &mut impl FileSystem) -> Result<(), Never> {
    let result = match filesystem::link_metadata(&self.file).run(files) {
      Ok(metadata) => match (metadata.dev(), metadata.ino()).cmp(&self.identity) {
        Ordering::Equal => filesystem::remove_file(&self.file).run(files),
        Ordering::Less | Ordering::Greater => Ok(()),
      },
      Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
        Ordering::Equal => Ok(()),
        Ordering::Less | Ordering::Greater => Err(fault),
      },
    };

    match result {
      Ok(()) => {}
      Err(fault) => {
        console_core_logging::debug!("could not remove the wallpaper socket: {fault}")
      }
    }

    Ok(())
  }
}
