//! Single-core QEMU network supervisor. Only a cleanly retired attempt can
//! restart. A failed reset or a combined work/cleanup fault is terminal.

use console_core_arithmetic::WithinLimitsMultiply;
mod clients;
mod device;
mod host;
use console_network_service::local_network;
mod supervision;

use crate::serial::Serial;
use core::fmt::Write;

use crate::{amd_vi, timer};
use console_core_effect::portable::Effect;
use console_core_never::Never;
use console_core_time::Duration;
use local_network::Attempt;
#[cfg(feature = "installed-generation")]
pub(crate) use local_network::Resource;
pub(super) use supervision::Error;
use supervision::{Stage, Transport};

pub(super) type Frame = [u8; 1524];

pub(super) struct LocalNetwork;

#[cfg(all(feature = "native-session", feature = "native-network"))]
pub(crate) use host::Session;

struct Ethernet {
  first: u64,
}

impl Transport for Ethernet {
  fn exchange(&mut self, stage: Stage) -> Result<[u8; 4], Error> {
    match stage {
      Stage::First => {
        let _written = writeln!(
          Serial,
          "console-kernel: two network clients waiting on request 1\r"
        );

        self.stall_first_exchange()
      }
      Stage::Replacement => {
        let _written = writeln!(
          Serial,
          "console-kernel: transmit stalled, queues reset, both credits refunded\r"
        );
        let _written = writeln!(
          Serial,
          "console-kernel: one client rebound, revoked client and stale reply denied\r"
        );
        let base = self
          .first
          .checked_add(device::PAIR)
          .ok_or(Error::Allocation)?;
        let address = host::exchange(base, Attempt::Replace)?;
        device::verify_retired(self.first)?;
        Ok(address)
      }
    }
  }

  fn elapsed() -> Result<Duration, Never> {
    let Ok(ticks) = timer::LocalInterruptTimer::run(timer::ticks());
    Ok(Duration::from_millis(ticks))
  }
}

impl Ethernet {
  fn stall_first_exchange(&mut self) -> Result<[u8; 4], Error> {
    match host::exchange(self.first, Attempt::Stall) {
      Err(Error::Stalled) => {
        device::mark_retired(self.first)?;
        Err(Error::Stalled)
      }
      Ok(address) => Ok(address),
      Err(fault) => Err(fault),
    }
  }
}

#[must_use = "provide the local network interface to run the check"]
pub(super) fn check() -> impl Effect<[u8; 4], Error, LocalNetwork> {
  |_: &mut LocalNetwork| {
    let _timer = timer::LocalInterruptTimer::run(timer::SchedulingTimer::start())
      .map_err(|_| Error::Timeout)?;
    let first =
      amd_vi::reserve(device::PAIR.within_limits_multiply(2)).map_err(|_| Error::Allocation)?;
    supervision::check().run(&mut Ethernet { first })
  }
}

#[cfg(feature = "installed-generation")]
pub(crate) enum Link {
  New,
  Ready { base: u64, port: u16 },
  Retired,
}

#[cfg(feature = "installed-generation")]
impl Link {
  pub(crate) fn fetch(&mut self) -> Result<[u8; 4], Error> {
    let response = self.request(Resource::Token)?;

    match response {
      local_network::Response::Value(token) => Ok(token),
      local_network::Response::Part(_) => Err(Error::Frame),
    }
  }

  pub(crate) fn part(&mut self, resource: Resource) -> Result<[u8; 40], Error> {
    let response = self.request(resource)?;

    match response {
      local_network::Response::Part(bytes) => Ok(bytes),
      local_network::Response::Value(_) => Err(Error::Frame),
    }
  }

  fn request(&mut self, resource: Resource) -> Result<local_network::Response, Error> {
    let _timer = timer::LocalInterruptTimer::run(timer::SchedulingTimer::start())
      .map_err(|_| Error::Timeout)?;
    let (base, port) = self.begin()?;
    let result = host::download(base, Attempt::Fetch(port, resource));

    let Ok(next) = supervision::next_port(port, &result);
    *self = match next {
      Some(next_port) => Self::Ready {
        base,
        port: next_port,
      },
      None => Self::Retired,
    };

    result
  }

  #[doc = "Retire the link before lending out its pages. Only a completed attempt may restore it."]
  fn begin(&mut self) -> Result<(u64, u16), Error> {
    match core::mem::replace(self, Self::Retired) {
      Self::New => {
        let pages = amd_vi::reserve(device::PAIR).map_err(|_allocation| Error::Allocation)?;
        Ok((pages, 49152))
      }
      Self::Ready { base, port } => Ok((base, port)),
      Self::Retired => Err(Error::Reset),
    }
  }
}
