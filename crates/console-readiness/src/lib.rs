//! Telling systemd that a unit started as `Type=notify` has done what starting
//! meant.
//!
//! A unit whose start is a program coming up and staying up cannot be judged
//! ready by its process existing. The recovery menu is ready when it is drawn
//! on the console, and a lock screen is ready when the compositor says the
//! session is locked -- which is the moment a suspend waiting on it may go
//! ahead, and not the moment before. `systemctl start` returns when this is
//! said, so a caller that started the unit can believe what it sees next.
//!
//! It is one datagram to the socket systemd names, and libsystemd is not
//! linked to send it.

use std::convert::Infallible;
use std::env;
use std::ffi::OsString;
use std::io;
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::SocketAddr;

use console_operating_system_unix::unix_datagram;

pub use console_core_state_machine::portable::Effect;

const READY: &[u8] = b"READY=1";

pub trait ServiceManager {
  fn notification_target(&mut self) -> Result<Option<OsString>, Infallible>;

  fn send_ready(&mut self, to: &SocketAddr) -> io::Result<()>;
}

pub struct LocalServiceManager;

impl LocalServiceManager {
  pub fn run<Value, Error>(effect: impl Effect<Value, Error, Self>) -> Result<Value, Error> {
    effect.provide_service(Self).run(&mut ())
  }
}

impl ServiceManager for LocalServiceManager {
  #[cfg_attr(
    dylint_lib = "explicit026_env_read_once",
    allow(
      explicit026_env_read_once,
      reason = "the service manager supplies NOTIFY_SOCKET to this unit and this provider owns the notification protocol"
    )
  )]
  fn notification_target(&mut self) -> Result<Option<OsString>, Infallible> {
    Ok(env::var_os("NOTIFY_SOCKET"))
  }

  fn send_ready(&mut self, to: &SocketAddr) -> io::Result<()> {
    let sender = unix_datagram::unbound()?;
    let _sent = sender.send_to_addr(READY, to)?;
    Ok(())
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn ready<Dependency: ServiceManager>() -> impl Effect<(), io::Error, Dependency> {
  |manager: &mut Dependency| notify(manager)
}

fn notify(manager: &mut impl ServiceManager) -> io::Result<()> {
  let Ok(target) = manager.notification_target();
  let socket = match target {
    Some(socket) => socket,
    None => return Ok(()),
  };
  let named = match socket.as_encoded_bytes().split_first() {
    Some((b'@', name)) => SocketAddr::from_abstract_name(name),
    Some(_) => SocketAddr::from_pathname(&socket),
    None => return Ok(()),
  };
  let address = named?;
  manager.send_ready(&address)
}
