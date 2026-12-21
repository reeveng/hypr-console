/*! Communication between endpoints.

The `socket` module deals with *network endpoints* and *buffering*.
It provides interfaces for accessing buffers of data, and protocol state machines
for filling and emptying these buffers.

The programming interface implemented here differs greatly from the common Berkeley socket
interface. Specifically, in the Berkeley interface the buffering is implicit:
the operating system decides on the good size for a buffer and manages it.
The interface implemented by this module uses explicit buffering: you decide on the good
size for a buffer, allocate it, and let the networking stack use it.
*/

use crate::interface::Context;
use crate::time::Instant;

pub mod transmission_control_protocol;
pub mod user_datagram_protocol;

#[derive(Debug, PartialOrd, Ord, PartialEq, Eq, Clone, Copy)]
pub(crate) enum PollAt {
  Now,
  Time(Instant),
  Ingress,
}

#[derive(Debug)]
#[allow(
  clippy::large_enum_variant,
  reason = "the socket set stores either protocol in caller-supplied storage on targets without an allocator"
)]
pub enum Socket<'a> {
  UserDatagramProtocol(user_datagram_protocol::Socket<'a>),
  TransmissionControlProtocol(transmission_control_protocol::Socket<'a>),
}

impl<'a> Socket<'a> {
  pub(crate) fn poll_at(
    &self,
    cx: &mut Context,
  ) -> core::result::Result<PollAt, console_core_never::Never> {
    Ok(match self {
      Socket::UserDatagramProtocol(s) => {
        let Ok(poll_at) = s.poll_at(cx);

        poll_at
      }
      Socket::TransmissionControlProtocol(s) => {
        let Ok(poll_at) = s.poll_at(cx);

        poll_at
      }
    })
  }
}

pub trait AnySocket<'a> {
  fn upcast(self) -> Socket<'a>;

  fn downcast<'c>(socket: &'c Socket<'a>) -> Option<&'c Self>
  where
    Self: Sized;

  fn downcast_mut<'c>(socket: &'c mut Socket<'a>) -> Option<&'c mut Self>
  where
    Self: Sized;
}

impl<'a> AnySocket<'a> for Socket<'a> {
  #[inline]
  fn upcast(self) -> Socket<'a> {
    self
  }

  #[inline]
  fn downcast<'c>(socket: &'c Socket<'a>) -> Option<&'c Self>
  where
    Self: Sized,
  {
    Some(socket)
  }

  #[inline]
  fn downcast_mut<'c>(socket: &'c mut Socket<'a>) -> Option<&'c mut Self>
  where
    Self: Sized,
  {
    Some(socket)
  }
}

impl<'a> AnySocket<'a> for user_datagram_protocol::Socket<'a> {
  fn upcast(self) -> Socket<'a> {
    Socket::UserDatagramProtocol(self)
  }

  fn downcast<'c>(socket: &'c Socket<'a>) -> Option<&'c Self> {
    match socket {
      Socket::UserDatagramProtocol(socket_2) => Some(socket_2),
      Socket::TransmissionControlProtocol(_) => None,
    }
  }

  fn downcast_mut<'c>(socket: &'c mut Socket<'a>) -> Option<&'c mut Self> {
    match socket {
      Socket::UserDatagramProtocol(socket_2) => Some(socket_2),
      Socket::TransmissionControlProtocol(_) => None,
    }
  }
}

impl<'a> AnySocket<'a> for transmission_control_protocol::Socket<'a> {
  fn upcast(self) -> Socket<'a> {
    Socket::TransmissionControlProtocol(self)
  }

  fn downcast<'c>(socket: &'c Socket<'a>) -> Option<&'c Self> {
    match socket {
      Socket::TransmissionControlProtocol(socket_2) => Some(socket_2),
      Socket::UserDatagramProtocol(_) => None,
    }
  }

  fn downcast_mut<'c>(socket: &'c mut Socket<'a>) -> Option<&'c mut Self> {
    match socket {
      Socket::TransmissionControlProtocol(socket_2) => Some(socket_2),
      Socket::UserDatagramProtocol(_) => None,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ZeroHopLimit;
