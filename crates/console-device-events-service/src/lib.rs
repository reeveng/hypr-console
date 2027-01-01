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
//! is written -- `console_device_visibility`, `console_wallpaper::covered` and
//! `console_panel_user_interface::door` each work it out. That is the same fault as the
//! subscriptions, one layer down, and it is why this crate asks
//! `console_device_visibility` rather than working it out a fourth time.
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

pub mod bluetooth;
mod compositor;
mod defaults;
mod endpoint;
mod host;
mod observations;
pub mod path_changes;
pub mod pool;
pub mod serving;
pub mod sources;
mod wifi;
mod workspace;

pub mod wire {
  pub use console_device_events_wire::*;
}

pub mod place;

pub use pool::{Pool, Who};

use console_core_effect_hosted::{Audience, Cause, Classification, Classified, Recovery};
use console_core_iteration::{Endless, Step, iterate};
use console_core_never::Never;
use console_device_events_client::{again, ipc};

console_core_failures::failure! {
  #[derive(Debug)]
  pub enum Unserved {
    Sessionless => "XDG_RUNTIME_DIR: nothing says where this session keeps its sockets",
    Rootless => "the socket has no directory",
    Holding(at: std::path::PathBuf, fault: std::io::Error) => ("{}: {fault}", at.display()),
    Unbound(at: std::path::PathBuf, fault: std::io::Error) => ("{}: {fault}", at.display()),
    Cleanup(at: std::path::PathBuf, fault: std::io::Error) =>
      ("removing {}: {fault}", at.display()),
    Control(fault: std::io::Error) => "stop socket: {fault}",
    Scope(cause: Box<Cause<Unserved>>) => "{cause}",
    Source(source: sources::Origin, cause: Box<Cause<std::io::Error>>) =>
      "{source} source: {cause}",
    Waking(reason: std::io::Error) => "the pipe a source wakes the pool through: {reason}",
    Waiting(reason: std::io::Error) => "waiting for anything to happen: {reason}",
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
  let inspected = iterate(vec![Failure::Error(error)], Failure::next);

  Ok(match inspected {
    Ok(recovery) => recovery,
    Err(Endless) => Recovery::Fatal,
  })
}

impl<'a> Failure<'a> {
  fn next(mut pending: Vec<Self>) -> Result<Step<Vec<Self>, Recovery>, Never> {
    let next = match pending.pop() {
      Some(next) => next,
      None => return Ok(Step::Halt(Recovery::Retryable)),
    };
    let Ok(recovery) = next.inspect(&mut pending);

    Ok(match recovery {
      Recovery::Fatal => Step::Halt(Recovery::Fatal),
      Recovery::Retryable => Step::Again(pending),
    })
  }

  fn inspect(self, pending: &mut Vec<Self>) -> Result<Recovery, Never> {
    match self {
      Self::Error(error) => Self::error(error, pending),
      Self::Cause(cause) => Self::cause(cause, pending),
      Self::Source(cause) => Self::source(cause, pending),
    }
  }

  fn error(error: &'a Unserved, pending: &mut Vec<Self>) -> Result<Recovery, Never> {
    match error {
      Unserved::Sessionless | Unserved::Rootless => return Ok(Recovery::Fatal),
      Unserved::Holding(_, fault)
      | Unserved::Unbound(_, fault)
      | Unserved::Cleanup(_, fault)
      | Unserved::Control(fault) => return io_recovery(fault),
      Unserved::Waking(_) | Unserved::Waiting(_) => {}
      Unserved::Source(_, cause) => pending.push(Self::Source(cause)),
      Unserved::Scope(cause) => pending.push(Self::Cause(cause)),
    }

    Ok(Recovery::Retryable)
  }

  fn cause(cause: &'a Cause<Unserved>, pending: &mut Vec<Self>) -> Result<Recovery, Never> {
    match cause {
      Cause::Die(_) => return Ok(Recovery::Fatal),
      Cause::Interrupt => {}
      Cause::Fail(fault) => pending.push(Self::Error(fault)),
      Cause::Sequential(first, last) => {
        pending.push(Self::Cause(last));
        pending.push(Self::Cause(first));
      }
    }

    Ok(Recovery::Retryable)
  }

  fn source(
    cause: &'a Cause<std::io::Error>,
    pending: &mut Vec<Self>,
  ) -> Result<Recovery, Never> {
    match cause {
      Cause::Die(_) => return Ok(Recovery::Fatal),
      Cause::Interrupt => {}
      Cause::Fail(fault) => return io_recovery(fault),
      Cause::Sequential(first, last) => {
        pending.push(Self::Source(last));
        pending.push(Self::Source(first));
      }
    }

    Ok(Recovery::Retryable)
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
