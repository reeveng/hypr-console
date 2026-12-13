//! Send a datagram to a local Unix socket.

use std::io;
use std::os::unix::net::UnixDatagram;
use std::path::Path;

use console_core_interprocess_communication::datagram::Delivery;

pub fn unbound() -> io::Result<UnixDatagram> {
  UnixDatagram::unbound()
}

pub fn send_to(at: &Path, message: &[u8], delivery: Delivery) -> io::Result<()> {
  let sender = unbound()?;

  match delivery {
    Delivery::Nonblocking => sender.set_nonblocking(true)?,
    Delivery::Blocking => {}
  }

  sender.send_to(message, at).map(drop)
}
