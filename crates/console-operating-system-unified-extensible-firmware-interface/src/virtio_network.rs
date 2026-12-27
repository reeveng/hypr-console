//! Single-core QEMU network supervisor. Only a cleanly retired attempt can
//! restart. A failed reset or a combined work/cleanup fault is terminal.

use console_core_arithmetic::WithinLimitsMultiply;
mod clients;
mod device;
mod dhcp;
mod host;
mod ring;
mod supervision;

use crate::serial::Serial;
use core::fmt::Write;

use crate::{amd_vi, timer};
use console_core_effect::portable::Effect;
use console_core_never::Never;
use console_core_time::Duration;
use host::Attempt;
pub(super) use supervision::Error;
use supervision::{Stage, Transport};

const MAC: [u8; 6] = [0x52, 0x54, 0, 0x12, 0x34, 0x56];
pub(super) type Frame = [u8; 1524];

pub(super) struct LocalNetwork;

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

#[must_use]
pub(super) fn check() -> impl Effect<[u8; 4], Error, LocalNetwork> {
  |_: &mut LocalNetwork| {
    let _timer = timer::LocalInterruptTimer::run(timer::SchedulingTimer::start())
      .map_err(|_| Error::Timeout)?;
    let first = amd_vi::reserve(device::PAIR.within_limits_multiply(2)).map_err(|_| Error::Allocation)?;
    supervision::check().run(&mut Ethernet { first })
  }
}
