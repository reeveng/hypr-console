//! A viewer holds a separate observation capability. Implementations check
//! its scope before collection and again before returning each live page.
//! No operation here opens a connection, changes a link or sets policy.

use alloc::{string::String, vec::Vec};
use console_core_effect::portable::Effect;
use console_core_never::Never;
use console_core_schema::{Equivalence, Identity, Schema};
use console_core_time::Duration;
use core::{
  fmt,
  net::SocketAddr,
  ops::{Deref, DerefMut},
};

pub use super::links::Interface;
pub use console_core_computer_concepts::ByteCount;

#[doc = "Each page is a new observation. Offsets refer to records in that sample,"]
#[doc = "never to a cursor over historical data."]
pub const PAGE_SIZE: u32 = 48;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DisplayName(String);

impl From<&str> for DisplayName {
  fn from(name: &str) -> Self {
    Self(name.replace(char::is_control, " "))
  }
}

impl fmt::Display for DisplayName {
  fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    out.write_str(&self.0)
  }
}

impl AsRef<str> for DisplayName {
  fn as_ref(&self) -> &str {
    &self.0
  }
}

#[derive(Debug, Eq, PartialEq)]
pub struct Batch<T, const LIMIT: u32>(Vec<T>);

#[derive(Debug, Eq, PartialEq)]
pub struct Full;

impl<T, const LIMIT: u32> Default for Batch<T, LIMIT> {
  fn default() -> Self {
    Self(Vec::new())
  }
}

impl<T, const LIMIT: u32> Batch<T, LIMIT> {
  #[doc = "Return the position of the accepted record. A full batch remains unchanged."]
  pub fn push(&mut self, value: T) -> Result<u32, Full> {
    let position = u32::try_from(self.0.len()).map_err(|_| Full)?;

    match LIMIT.checked_sub(position) {
      Some(1..) => self.0.push(value),
      Some(0) | None => return Err(Full),
    }

    Ok(position)
  }
}

impl<T, const LIMIT: u32> Deref for Batch<T, LIMIT> {
  type Target = [T];

  fn deref(&self) -> &[T] {
    &self.0
  }
}

impl<T, const LIMIT: u32> DerefMut for Batch<T, LIMIT> {
  fn deref_mut(&mut self) -> &mut [T] {
    &mut self.0
  }
}

pub type Records = Batch<Record, PAGE_SIZE>;
pub type Holders = Batch<Holder, 16>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Failure {
  Denied,
  TimedOut,
  Unavailable,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Coverage {
  Observed,
  Partial,
  Unavailable,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Scope {
  UserInCurrentNamespace,
  ServiceLink,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
  Loopback,
  Physical,
  Tunnel,
  Virtual,
  Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Bytes {
  pub received: ByteCount,
  pub sent: ByteCount,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Change {
  pub elapsed: Duration,
  pub bytes: Bytes,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Counters {
  pub generation: u64,
  pub sampled_at: Duration,
  pub bytes: Bytes,
}

impl Counters {
  #[doc = "Only compare the same interface in consecutive, uninterrupted samples."]
  pub fn change_since(self, previous: Self) -> Result<Option<Change>, Never> {
    let Ok(identity) = Identity::SCHEMA.equivalent(&self.generation, &previous.generation);

    match identity {
      Equivalence::Different => return Ok(None),
      Equivalence::Equal => {}
    }

    let elapsed = match self.sampled_at.checked_sub(previous.sampled_at) {
      None | Some(Duration::ZERO) => return Ok(None),
      Some(duration) => duration,
    };
    let received = self.bytes.received.0.checked_sub(previous.bytes.received.0);
    let sent = self.bytes.sent.0.checked_sub(previous.bytes.sent.0);

    Ok(match (received, sent) {
      (Some(down), Some(up)) => Some(Change {
        elapsed,
        bytes: Bytes {
          received: ByteCount(down),
          sent: ByteCount(up),
        },
      }),
      (None, Some(_) | None) | (Some(_), None) => None,
    })
  }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Measurement {
  Interface {
    receive_drops: u64,
    send_drops: u64,
  },
  #[doc = "Received means delivered Ethernet bytes, sent means submitted to the adapter."]
  Ethernet {
    completed: ByteCount,
  },
}

#[derive(Debug, Eq, PartialEq)]
pub struct Link {
  pub interface: Interface,
  pub name: DisplayName,
  pub kind: Kind,
  pub counters: Counters,
  pub measurement: Measurement,
  pub change: Option<Change>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SocketUse {
  TcpListener,
  UdpBind,
  TcpPeer(SocketAddr),
  UdpPeer(SocketAddr),
}

#[derive(Debug, Eq, PartialEq)]
pub struct Holder {
  pub name: DisplayName,
  pub pid: u32,
  pub started: u64,
}

#[derive(Debug, Eq, PartialEq)]
pub struct Socket {
  #[doc = "Opaque identity within the sampled source generation."]
  pub id: u64,
  pub local: SocketAddr,
  pub usage: SocketUse,
  #[doc = "Visible holders only. An empty list means unknown ownership."]
  pub holders: Holders,
  #[doc = "TCP data octets only, never queue lengths or estimated app totals."]
  pub tcp: Option<Bytes>,
}

#[derive(Debug, Eq, PartialEq)]
pub enum Record {
  Link(Link),
  Socket(Socket),
}

#[derive(Debug, Eq, PartialEq)]
pub struct Sample {
  pub scope: Scope,
  #[doc = "Monotonic time in the provider's generation."]
  pub sampled_at: Duration,
  pub generation: u64,
  pub interfaces: Coverage,
  pub sockets: Coverage,
  pub owners: Coverage,
  pub firewall: Coverage,
  pub records: Records,
  pub next: Option<u32>,
}

pub trait NetworkActivity {
  fn read(&mut self, offset: u32) -> Result<Sample, Failure>;
}

#[must_use = "run with the viewer's observation grant"]
pub fn page<P: NetworkActivity>(offset: u32) -> impl Effect<Sample, Failure, P> {
  move |provider: &mut P| provider.read(offset)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_full_batch_refuses_the_next_record_without_replacing_any() {
    let mut batch = Batch::<_, 2>::default();
    assert_eq!(batch.push(10), Ok(0));
    assert_eq!(batch.push(11), Ok(1));
    assert_eq!(batch.push(12), Err(Full));
    assert_eq!(&*batch, &[10, 11]);
    assert_eq!(DisplayName::from("a\nb").as_ref(), "a b");
  }

  #[test]
  fn rates_need_two_ordered_samples_without_a_reset() {
    let first = Counters {
      generation: 1,
      sampled_at: Duration::ZERO,
      bytes: Bytes {
        received: ByteCount(2),
        sent: ByteCount(5),
      },
    };
    let second = Counters {
      sampled_at: Duration::from_secs(2),
      bytes: Bytes {
        received: ByteCount(4),
        sent: ByteCount(10),
      },
      ..first
    };
    assert_eq!(
      second.change_since(first),
      Ok(Some(Change {
        elapsed: Duration::from_secs(2),
        bytes: first.bytes
      }))
    );
    assert_eq!(first.change_since(first), Ok(None));
    assert_eq!(first.change_since(second), Ok(None));
    assert_eq!(
      Counters {
        generation: 2,
        ..second
      }
      .change_since(first),
      Ok(None)
    );
    let reset = Bytes {
      sent: ByteCount(0),
      ..second.bytes
    };
    assert_eq!(
      Counters {
        bytes: reset,
        ..second
      }
      .change_since(first),
      Ok(None)
    );
  }
}
