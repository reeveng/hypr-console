//! Unix datagram endpoints and pairs used by local services.

use console_core_time::Duration;
use std::io;
use std::os::unix::net::{SocketAddr, UnixDatagram};
use std::path::Path;

use crate::Effect;

pub enum PairMode {
  NonblockingReceiver,
  Nonblocking,
}

pub struct DatagramPair {
  pub receiver: UnixDatagram,
  pub sender: UnixDatagram,
}

pub trait Datagrams {
  fn pair(&mut self, mode: PairMode) -> io::Result<DatagramPair>;

  fn bind(&mut self, at: &Path) -> io::Result<UnixDatagram>;

  fn unbound(&mut self) -> io::Result<UnixDatagram>;

  fn unnamed(&mut self) -> io::Result<UnixDatagram>;
}

pub struct LocalDatagrams;

impl LocalDatagrams {
  pub fn run<Value, Error>(effect: impl Effect<Value, Error, Self>) -> Result<Value, Error> {
    effect.provide(Self).run(&mut ())
  }
}

impl Datagrams for LocalDatagrams {
  fn pair(&mut self, mode: PairMode) -> io::Result<DatagramPair> {
    let (receiver, sender) = UnixDatagram::pair()?;
    receiver.set_nonblocking(true)?;

    match mode {
      PairMode::NonblockingReceiver => {}
      PairMode::Nonblocking => sender.set_nonblocking(true)?,
    }

    Ok(DatagramPair { receiver, sender })
  }

  fn bind(&mut self, at: &Path) -> io::Result<UnixDatagram> {
    UnixDatagram::bind(at)
  }

  fn unbound(&mut self) -> io::Result<UnixDatagram> {
    console_operating_system_unix::unix_datagram::unbound()
  }

  fn unnamed(&mut self) -> io::Result<UnixDatagram> {
    use rustix::net::{
      AddressFamily, SocketAddrUnix, SocketFlags, SocketType, bind, socket_with,
    };

    let descriptor = socket_with(
      AddressFamily::UNIX,
      SocketType::DGRAM,
      SocketFlags::CLOEXEC,
      None,
    )?;
    bind(&descriptor, &SocketAddrUnix::new_unnamed())?;
    Ok(UnixDatagram::from(descriptor))
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn pair<Dependency: Datagrams>(
  mode: PairMode,
) -> impl Effect<DatagramPair, io::Error, Dependency> {
  move |sockets: &mut Dependency| sockets.pair(mode)
}

#[must_use = "this effect does nothing until it is run"]
pub fn bind<Dependency: Datagrams>(
  at: &Path,
) -> impl Effect<UnixDatagram, io::Error, Dependency> {
  move |sockets: &mut Dependency| sockets.bind(at)
}

#[must_use = "this effect does nothing until it is run"]
pub fn unbound<Dependency: Datagrams>() -> impl Effect<UnixDatagram, io::Error, Dependency> {
  Dependency::unbound
}

#[must_use = "this effect does nothing until it is run"]
pub fn unnamed<Dependency: Datagrams>() -> impl Effect<UnixDatagram, io::Error, Dependency> {
  Dependency::unnamed
}

pub struct Timeouts {
  pub receive: Duration,
  pub send: Duration,
}

#[must_use = "this effect does nothing until it is run"]
pub fn timeouts<'socket>(
  timeouts: Timeouts,
) -> impl Effect<(), io::Error, &'socket UnixDatagram> {
  move |socket: &mut &'socket UnixDatagram| {
    socket.set_read_timeout(Some(timeouts.receive))?;
    socket.set_write_timeout(Some(timeouts.send))
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn duplicate<'socket>() -> impl Effect<UnixDatagram, io::Error, &'socket UnixDatagram> {
  |socket: &mut &'socket UnixDatagram| socket.try_clone()
}

#[doc = "Shut down this endpoint including outstanding descriptor copies."]
#[must_use = "this effect does nothing until it is run"]
pub fn shutdown<'socket>() -> impl Effect<(), io::Error, &'socket UnixDatagram> {
  |socket: &mut &'socket UnixDatagram| socket.shutdown(std::net::Shutdown::Both)
}

#[must_use = "this effect does nothing until it is run"]
pub fn nonblocking<'socket>() -> impl Effect<(), io::Error, &'socket UnixDatagram> {
  |socket: &mut &'socket UnixDatagram| socket.set_nonblocking(true)
}

#[must_use = "this effect does nothing until it is run"]
pub fn connect<'socket>(at: &Path) -> impl Effect<(), io::Error, &'socket UnixDatagram> {
  move |socket: &mut &'socket UnixDatagram| socket.connect(at)
}

#[must_use = "this effect does nothing until it is run"]
pub fn send_to<'socket>(
  message: &[u8],
  at: impl AsRef<Path>,
) -> impl Effect<(), io::Error, &'socket UnixDatagram> {
  move |socket: &mut &'socket UnixDatagram| socket.send_to(message, at.as_ref()).map(drop)
}

#[must_use = "this effect does nothing until it is run"]
pub fn send<'socket>(message: &[u8]) -> impl Effect<(), io::Error, &'socket UnixDatagram> {
  move |socket: &mut &'socket UnixDatagram| socket.send(message).map(drop)
}

#[must_use = "this effect does nothing until it is run"]
pub fn receive<'socket>(buffer: &mut [u8]) -> impl Effect<u64, io::Error, &'socket UnixDatagram> {
  move |socket: &mut &'socket UnixDatagram| {
    let Ok(count) = console_core_number_conversion::fixed_index(socket.recv(buffer)?);
    Ok(count)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn receive_from<'socket>(
  buffer: &mut [u8],
) -> impl Effect<(u64, SocketAddr), io::Error, &'socket UnixDatagram> {
  move |socket: &mut &'socket UnixDatagram| {
    let (received, address) = socket.recv_from(buffer)?;
    let Ok(count) = console_core_number_conversion::fixed_index(received);
    Ok((count, address))
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn send_to_address<'socket, 'message>(
  message: &'message [u8],
  to: &'message SocketAddr,
) -> impl Effect<(), io::Error, &'socket UnixDatagram> + 'message {
  move |socket: &mut &'socket UnixDatagram| socket.send_to_addr(message, to).map(drop)
}
