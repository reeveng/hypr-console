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
  let checked_value = sockopt::socket_peercred(socket)?;
  Ok(checked_value.pid.as_raw_pid())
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

#[cfg_attr(
  dylint_lib = "explicit051_no_machine_width",
  expect(
    explicit051_no_machine_width,
    reason = "The socket API exchanges native byte counts for indexing the caller’s buffer."
  )
)]
pub fn send_packet(socket: impl AsFd, packet: &[u8]) -> io::Result<usize> {
  net::send(socket, packet, SendFlags::NOSIGNAL).map_err(io::Error::from)
}

#[cfg_attr(
  dylint_lib = "explicit051_no_machine_width",
  expect(
    explicit051_no_machine_width,
    reason = "The socket API exchanges native byte counts for indexing the caller’s buffer."
  )
)]
pub fn receive_packet(socket: impl AsFd, packet: &mut [u8]) -> io::Result<(usize, usize)> {
  let checked_value = net::recv(socket, packet, RecvFlags::TRUNC)?;
  Ok(checked_value)
}

#[cfg_attr(
  dylint_lib = "explicit051_no_machine_width",
  expect(
    explicit051_no_machine_width,
    reason = "The socket API exchanges native byte counts for indexing the caller’s buffer."
  )
)]
pub fn receive_available(socket: impl AsFd, buffer: &mut [u8]) -> io::Result<usize> {
  let (received, _) = net::recv(socket, buffer, RecvFlags::DONTWAIT)?;
  Ok(received)
}

#[cfg_attr(
  dylint_lib = "explicit051_no_machine_width",
  expect(
    explicit051_no_machine_width,
    reason = "The socket API exchanges native byte counts for indexing the caller’s buffer."
  )
)]
pub fn send_available(socket: impl AsFd, bytes: &[u8]) -> io::Result<usize> {
  net::send(
    socket,
    bytes,
    SendFlags::DONTWAIT | SendFlags::NOSIGNAL,
  ).map_err(io::Error::from)
}

pub fn disconnect(socket: impl AsFd) -> io::Result<()> {
  let checked_value = net::shutdown(socket, net::Shutdown::Both)?;
  Ok(checked_value)
}

pub fn bounded_sender(socket: impl AsFd, timeout: Duration) -> io::Result<OwnedFd> {
  let output = rustix::io::fcntl_dupfd_cloexec(socket, 3)?;
  sockopt::set_socket_timeout(&output, sockopt::Timeout::Send, Some(timeout))?;
  Ok(output)
}

pub fn send_buffer_size(socket: impl AsFd, bytes: u32) -> io::Result<()> {
  let Ok(size) = console_core_number_conversion::index(bytes);
  sockopt::set_socket_send_buffer_size(socket, size).map_err(io::Error::from)
}

pub enum Endpoint {
  Socket,
  Other,
}

impl From<&std::fs::Metadata> for Endpoint {
  fn from(metadata: &std::fs::Metadata) -> Self {
    use rustix::fs::FileType;
    use std::os::unix::fs::MetadataExt;

    match FileType::from_raw_mode(metadata.mode()) {
      FileType::Socket => Self::Socket,
      FileType::Directory
      | FileType::Symlink
      | FileType::Fifo
      | FileType::RegularFile
      | FileType::CharacterDevice
      | FileType::BlockDevice
      | FileType::Unknown => Self::Other,
    }
  }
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
