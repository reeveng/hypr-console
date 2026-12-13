//! One subscription per source, and everyone else is told.
//!
//! Every panel and every bar module opens its own `pactl subscribe`, its own
//! `nmcli monitor`, its own socket to the compositor. Twenty-five orphaned
//! subscriptions were once found alive on this device, the oldest four hours
//! old. That was fixed by making each program tidy up after itself, which is a
//! fix that depends on every program remembering; this is the fix that does
//! not. There is one of each, here, and a program that goes away is dropped by
//! the thing it was subscribed to rather than by its own last wishes.
//!
//! Three copies of *where the compositor's socket is* are in this tree as this
//! is written -- `console_onscreen`, `console_wallpaper::covered` and
//! `console_panel_user_interface::door` each work it out. That is the same fault as the
//! subscriptions, one layer down, and it is why this crate asks
//! `console_onscreen` rather than working it out a fourth time.
//!
//! Two things it does that no program can do for itself:
//!
//! - It **replays the last word on an event group** to whoever has just
//!   subscribed, so a panel opening knows the volume before anything changes
//!   it. That is most of what `console_panel_user_interface::before` is working around today.
//! - It **drops a subscriber that has gone**, because a write to a socket
//!   no one is holding fails, and that is the moment the subscription ends.
//!   Nothing has to remember anything.
//!
//! **A program with no pool is merely slower.** It asks the machine when it
//! gets in again, because getting in is itself said as a reason to ask, and
//! the bar keeps a clock only for what no source says at all. This is a daemon
//! that can be down, and nothing here may be written as though it cannot be.
//!
//! **What is not in it.** It does not parse what a source says. A pool that
//! understood every source it relays is a pool that has to be changed whenever
//! a source says something new, and the program that asked to hear an event
//! group is the one that knows what its words mean. So a line arrives as a
//! line, and `pool` is arithmetic over who wants what. Bluetooth changes and
//! Wi-Fi scan completion arrive as D-Bus messages. Their sources inspect
//! property dictionaries and hand a change marker to the pool.

pub mod again;
pub mod bluetooth;
pub mod bus;
mod compositor;
mod endpoint;
mod host;
pub mod ipc;
pub mod path_changes;
pub mod pool;
pub mod serving;
mod socket_effect;
pub mod sources;
mod wifi;
mod workspace;

pub mod wire {
  pub use console_events_wire::*;
}

pub use console_operating_system_linux::events::subscription;
pub mod place;

pub use pool::{Pool, Who};

use console_core_effect::{Audience, Cause, Classification, Classified, Recovery};
use console_core_never::Never;

#[derive(Debug)]
pub enum Unserved {
  Sessionless,
  Rootless,
  Holding(std::path::PathBuf, std::io::Error),
  Unbound(std::path::PathBuf, std::io::Error),
  Cleanup(std::path::PathBuf, std::io::Error),
  Control(std::io::Error),
  Scope(Box<Cause<Unserved>>),
  Source(sources::Origin, Box<Cause<std::io::Error>>),
  Waking(std::io::Error),
  Waiting(std::io::Error),
}

impl std::fmt::Display for Unserved {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Unserved::Sessionless => write!(
        to,
        "XDG_RUNTIME_DIR: nothing says where this session keeps its sockets"
      ),
      Unserved::Rootless => write!(to, "the socket has no directory"),
      Unserved::Holding(at, fault) => write!(to, "{}: {fault}", at.display()),
      Unserved::Unbound(at, fault) => write!(to, "{}: {fault}", at.display()),
      Unserved::Cleanup(at, fault) => write!(to, "removing {}: {fault}", at.display()),
      Unserved::Control(fault) => write!(to, "stop socket: {fault}"),
      Unserved::Scope(cause) => cause.fmt(to),
      Unserved::Source(source, cause) => write!(to, "{source} source: {cause}"),
      Unserved::Waking(fault) => write!(to, "the pipe a source wakes the pool through: {fault}"),
      Unserved::Waiting(fault) => write!(to, "waiting for anything to happen: {fault}"),
    }
  }
}

impl std::error::Error for Unserved {}

impl Classified for Unserved {
  fn classification(&self) -> Result<Classification, Never> {
    let Ok(recovery) = recovery_of(self);

    Ok(Classification {
      recovery,
      audience: Audience::Internal,
    })
  }
}

enum Failure<'a> {
  Error(&'a Unserved),
  Cause(&'a Cause<Unserved>),
  Source(&'a Cause<std::io::Error>),
}

fn recovery_of(error: &Unserved) -> Result<Recovery, Never> {
  let mut pending = vec![Failure::Error(error)];

  #[cfg_attr(
    dylint_lib = "explicit054_no_loop",
    expect(
      explicit054_no_loop,
      reason = "each step consumes one node of the finite failure tree"
    )
  )]
  loop {
    let next = match pending.pop() {
      Some(next) => next,
      None => return Ok(Recovery::Retryable),
    };

    match next {
      Failure::Error(Unserved::Sessionless | Unserved::Rootless)
      | Failure::Cause(Cause::Die(_))
      | Failure::Source(Cause::Die(_)) => return Ok(Recovery::Fatal),
      Failure::Error(
        Unserved::Holding(_, fault)
        | Unserved::Unbound(_, fault)
        | Unserved::Cleanup(_, fault)
        | Unserved::Control(fault),
      )
      | Failure::Source(Cause::Fail(fault)) => {
        let Ok(recovery) = io_recovery(fault);

        match recovery {
          Recovery::Fatal => return Ok(Recovery::Fatal),
          Recovery::Retryable => {}
        }
      }
      Failure::Error(Unserved::Waking(_) | Unserved::Waiting(_))
      | Failure::Cause(Cause::Interrupt)
      | Failure::Source(Cause::Interrupt) => {}
      Failure::Error(Unserved::Source(_, cause)) => pending.push(Failure::Source(cause)),
      Failure::Error(Unserved::Scope(cause)) => pending.push(Failure::Cause(cause)),
      Failure::Cause(Cause::Fail(fault)) => pending.push(Failure::Error(fault)),
      Failure::Cause(Cause::Sequential(first, last)) => {
        pending.push(Failure::Cause(last));
        pending.push(Failure::Cause(first));
      }
      Failure::Source(Cause::Sequential(first, last)) => {
        pending.push(Failure::Source(last));
        pending.push(Failure::Source(first));
      }
    }
  }
}

fn io_recovery(fault: &std::io::Error) -> Result<Recovery, Never> {
  use std::io::ErrorKind;

  let fatal = [
    ErrorKind::PermissionDenied,
    ErrorKind::InvalidInput,
    ErrorKind::NotADirectory,
    ErrorKind::AddrInUse,
  ];
  let kind = fault.kind();

  Ok(
    fatal
      .into_iter()
      .find(|fatal_kind| *fatal_kind == kind)
      .map_or(Recovery::Retryable, |_| Recovery::Fatal),
  )
}
