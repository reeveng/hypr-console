//! The wallpaper protocol over a Unix datagram socket for one Wayland display.

use console_core_time::Duration;
use std::cmp::Ordering;
use std::ffi::{OsStr, OsString};
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::net::UnixDatagram;
use std::path::{Path, PathBuf};

use console_core_never::Never;
use console_core_places::{LocalPlaces, Locations};
use console_operating_system::unix_datagram::{self, Datagrams, LocalDatagrams, Timeouts};
use console_operating_system::{Effect, run_shared};

use crate::{Motion, Request, invalid};

#[cfg_attr(
  dylint_lib = "explicit051_no_machine_width",
  expect(
    explicit051_no_machine_width,
    reason = "this fixed byte capacity is the length of a Rust array"
  )
)]
pub const PACKET_BYTES: usize = 48 * 1024;
const REPLY_TIMEOUT: Duration = Duration::from_secs(4);
const LOAD_REPLY_TIMEOUT: Duration = Duration::from_secs(30);

impl Request {
  fn packet(&self) -> Result<Vec<u8>, Never> {
    Ok(match self {
      Self::Show(path, motion) => return show_packet(path, *motion),
      Self::Clear([red, green, blue]) => vec![b'C', *red, *green, *blue],
      Self::Query => vec![b'Q'],
      Self::Quit => vec![b'X'],
    })
  }

  pub fn read(bytes: &[u8]) -> io::Result<Self> {
    match bytes {
      [b'Q'] => Ok(Self::Query),
      [b'X'] => Ok(Self::Quit),
      [b'C', red, green, blue] => Ok(Self::Clear([*red, *green, *blue])),
      [command, path @ ..] => show_request(*command, path),
      _ => invalid("unknown wallpaper request"),
    }
  }
}

fn show_packet(path: &Path, motion: Motion) -> Result<Vec<u8>, Never> {
  let command = match motion {
    Motion::Play => b'I',
    Motion::Freeze => b'F',
  };
  let mut bytes = vec![command];

  bytes.extend_from_slice(path.as_os_str().as_bytes());
  Ok(bytes)
}

fn show_request(command: u8, path: &[u8]) -> io::Result<Request> {
  let motion = match (command, path) {
    (b'I', [_, ..]) => Motion::Play,
    (b'F', [_, ..]) => Motion::Freeze,
    _ => return invalid("unknown wallpaper request"),
  };
  let place = PathBuf::from(OsString::from_vec(path.to_vec()));

  match (place.is_absolute(), path.contains(&0)) {
    (true, false) => Ok(Request::Show(place, motion)),
    (false, _) | (true, true) => invalid("the wallpaper path must be absolute"),
  }
}

pub trait WallpaperServices {
  type Places: Locations;
  type Sockets: Datagrams;

  fn places(&mut self) -> &mut Self::Places;

  fn sockets(&mut self) -> &mut Self::Sockets;
}

pub struct LocalWallpaper {
  places: LocalPlaces,
  sockets: LocalDatagrams,
}

impl LocalWallpaper {
  pub fn new() -> Result<Self, Never> {
    Ok(Self {
      places: LocalPlaces,
      sockets: LocalDatagrams,
    })
  }

  pub fn run<Value, Error>(effect: impl Effect<Value, Error, Self>) -> Result<Value, Error> {
    effect.provide_with(Self::acquire()).run(&mut ())
  }

  #[must_use = "acquire the local provider when the program runs"]
  pub fn acquire<Error>() -> impl Effect<Self, Error, ()> {
    |_: &mut ()| {
      let Ok(wallpaper) = Self::new();

      Ok(wallpaper)
    }
  }
}

impl WallpaperServices for LocalWallpaper {
  type Places = LocalPlaces;
  type Sockets = LocalDatagrams;

  fn places(&mut self) -> &mut Self::Places {
    &mut self.places
  }

  fn sockets(&mut self) -> &mut Self::Sockets {
    &mut self.sockets
  }
}

pub fn address(places: &mut impl Locations) -> io::Result<PathBuf> {
  let Ok(runtime) = console_core_places::runtime().run(places);
  let root = runtime
    .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "XDG_RUNTIME_DIR is missing"))?;
  let Ok(display) = console_core_places::wayland_display().run(places);
  let name = match display.as_deref() {
    Some(present) => present,
    None => OsStr::new("wayland-0"),
  };
  let path = Path::new(name);
  let component = socket_component(path)?;
  let mut file = component.to_os_string();

  file.push("-console-paper.sock");
  socket_path(path, &root, file)
}

fn socket_component(path: &Path) -> io::Result<&OsStr> {
  match path.file_name() {
    Some(base) => Ok(base),
    None => invalid("the Wayland display is not a socket name"),
  }
}

fn socket_path(path: &Path, root: &Path, file: OsString) -> io::Result<PathBuf> {
  match (path.parent(), bool::then_some(path.is_absolute(), ())) {
    (Some(_), Some(())) => Ok(path.with_file_name(file)),
    (Some(parent), None) => relative_socket(parent, root, file),
    (None, _) => invalid("the Wayland display has no parent"),
  }
}

fn relative_socket(parent: &Path, root: &Path, file: OsString) -> io::Result<PathBuf> {
  match parent.as_os_str().as_bytes() {
    [] => Ok(root.join("wayland").with_file_name(file)),
    [_, ..] => invalid("the Wayland display is not a socket name"),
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
  let Ok(timeouts) = reply_timeouts(request);

  run_shared(unix_datagram::timeouts(timeouts), &socket)?;
  run_shared(unix_datagram::connect(&file), &socket)?;
  send_request(request, &socket)?;
  read_reply(&socket)
}

fn reply_timeouts(request: &Request) -> Result<Timeouts, Never> {
  let receive = match request {
    Request::Show(..) => LOAD_REPLY_TIMEOUT,
    Request::Clear(_) | Request::Query | Request::Quit => REPLY_TIMEOUT,
  };

  Ok(Timeouts {
    receive,
    send: REPLY_TIMEOUT,
  })
}

fn send_request(request: &Request, socket: &UnixDatagram) -> io::Result<()> {
  let Ok(bytes) = request.packet();

  match bytes.len().cmp(&PACKET_BYTES) {
    Ordering::Less => run_shared(unix_datagram::send(&bytes), socket),
    Ordering::Equal | Ordering::Greater => invalid("the wallpaper command is too long"),
  }
}

fn read_reply(socket: &UnixDatagram) -> io::Result<String> {
  let mut buffer = [0; PACKET_BYTES];
  let received = run_shared(unix_datagram::receive(&mut buffer), socket)
    .and_then(|length| complete(&buffer, length))?;

  reply_text(received)
}

fn reply_text(received: &[u8]) -> io::Result<String> {
  match received {
    [b'+', text @ ..] => String::from_utf8(text.to_vec()).map_err(io::Error::other),
    [b'-', text @ ..] => refused_reply(text),
    _ => invalid("invalid reply from the wallpaper daemon"),
  }
}

fn refused_reply(text: &[u8]) -> io::Result<String> {
  let error = String::from_utf8(text.to_vec()).map_err(io::Error::other)?;

  Err(io::Error::other(error))
}

#[cfg_attr(
  dylint_lib = "explicit051_no_machine_width",
  expect(
    explicit051_no_machine_width,
    reason = "the Unix datagram interface supplies the number of bytes as a Rust slice length"
  )
)]
pub fn complete(buffer: &[u8], length: usize) -> io::Result<&[u8]> {
  match length.cmp(&buffer.len()) {
    Ordering::Less => buffer
      .get(..length)
      .ok_or(io::Error::from(io::ErrorKind::InvalidData)),
    Ordering::Equal | Ordering::Greater => invalid("the wallpaper packet is too long"),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn wallpaper_packets_preserve_motion_and_path_bytes() -> io::Result<()> {
    let path = PathBuf::from(OsString::from_vec(b"/wall-\xff.webp".to_vec()));

    for request in [
      Request::Show(path.clone(), Motion::Play),
      Request::Show(path, Motion::Freeze),
      Request::Clear([0, 17, 255]),
      Request::Query,
      Request::Quit,
    ] {
      let Ok(packet) = request.packet();
      let decoded = Request::read(&packet)?;

      assert_eq!(decoded, request);
    }

    Ok(())
  }

  #[test]
  fn malformed_packets_cannot_select_a_wallpaper() {
    for packet in [
      b"".as_slice(),
      b"I",
      b"F",
      b"Irelative",
      b"F/a\0b",
      b"Xx",
      b"C12",
      b"?/path",
    ] {
      assert!(
        matches!(Request::read(packet), Err(fault) if fault.kind() == io::ErrorKind::InvalidInput),
        "{packet:?}"
      );
    }
  }
}
