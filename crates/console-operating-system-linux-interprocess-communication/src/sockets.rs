//! Operations shared by stream and packet transports.

use console_core_time::Duration;
use rustix::io::Errno;
use rustix::net::{
  self, AddressFamily, RecvFlags, SendFlags, SocketAddrUnix, SocketFlags, SocketType, sockopt,
};
use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::path::Path;

pub fn peer_process(socket: impl AsFd) -> io::Result<i32> {
  Ok(sockopt::socket_peercred(socket)?.pid.as_raw_pid())
}

pub fn packet_channel() -> io::Result<(OwnedFd, OwnedFd)> {
  let (channel, peer) = net::socketpair(
    AddressFamily::UNIX,
    SocketType::SEQPACKET,
    SocketFlags::CLOEXEC,
    None,
  )?;
  console_operating_system_descriptors::nonblocking(&channel)?;
  Ok((channel, peer))
}

pub fn send_packet(socket: impl AsFd, packet: &[u8]) -> io::Result<usize> {
  Ok(net::send(socket, packet, SendFlags::NOSIGNAL)?)
}

pub fn receive_packet(socket: impl AsFd, packet: &mut [u8]) -> io::Result<(usize, usize)> {
  Ok(net::recv(socket, packet, RecvFlags::TRUNC)?)
}

pub fn receive_available(socket: impl AsFd, buffer: &mut [u8]) -> io::Result<usize> {
  let (received, _) = net::recv(socket, buffer, RecvFlags::DONTWAIT)?;
  Ok(received)
}

pub fn send_available(socket: impl AsFd, bytes: &[u8]) -> io::Result<usize> {
  Ok(net::send(
    socket,
    bytes,
    SendFlags::DONTWAIT | SendFlags::NOSIGNAL,
  )?)
}

pub fn disconnect(socket: impl AsFd) -> io::Result<()> {
  Ok(net::shutdown(socket, net::Shutdown::Both)?)
}

pub fn bounded_sender(socket: impl AsFd, timeout: Duration) -> io::Result<OwnedFd> {
  let output = rustix::io::fcntl_dupfd_cloexec(socket, 3)?;
  sockopt::set_socket_timeout(&output, sockopt::Timeout::Send, Some(timeout))?;
  Ok(output)
}

pub fn send_buffer_size(socket: impl AsFd, bytes: usize) -> io::Result<()> {
  Ok(sockopt::set_socket_send_buffer_size(socket, bytes)?)
}

pub enum Availability {
  Connected,
  Starting,
}

pub fn availability(path: &Path) -> io::Result<Availability> {
  let address = SocketAddrUnix::new(path)?;
  let socket = net::socket_with(
    AddressFamily::UNIX,
    SocketType::STREAM,
    SocketFlags::CLOEXEC | SocketFlags::NONBLOCK,
    None,
  )?;
  match net::connect(&socket, &address) {
    Ok(()) => Ok(Availability::Connected),
    Err(Errno::NOENT | Errno::CONNREFUSED | Errno::AGAIN | Errno::INPROGRESS) => {
      Ok(Availability::Starting)
    }
    Err(fault) => Err(io::Error::from(fault)),
  }
}
