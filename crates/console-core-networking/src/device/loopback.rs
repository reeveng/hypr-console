use std::collections::VecDeque;
use std::vec::Vec;

use crate::device::{self, ChecksumCapabilities, Device, DeviceCapabilities, Medium};
use crate::time::Instant;

const LOOPBACK_TRANSMISSION_UNIT: u32 = 65535;

#[derive(Debug)]
pub struct Loopback {
  pub(crate) queue: VecDeque<Vec<u8>>,
  medium: Medium,
}

impl Loopback {
  pub fn new(medium: Medium) -> core::result::Result<Loopback, console_core_never::Never> {
    Ok(Loopback {
      queue: VecDeque::new(),
      medium,
    })
  }
}

impl Device for Loopback {
  type ReceiveToken<'a> = ReceiveToken;
  type TransmitToken<'a> = TransmitToken<'a>;

  fn capabilities(&self) -> DeviceCapabilities {
    let Ok(checksum) = ChecksumCapabilities::ignored();

    DeviceCapabilities {
      max_transmission_unit: LOOPBACK_TRANSMISSION_UNIT,
      medium: self.medium,
      checksum,
      ..DeviceCapabilities::default()
    }
  }

  fn receive(
    &mut self,
    _timestamp: Instant,
  ) -> Option<(Self::ReceiveToken<'_>, Self::TransmitToken<'_>)> {
    self.queue.pop_front().map(move |buffer| {
      let rx = ReceiveToken { buffer };
      let tx = TransmitToken {
        queue: &mut self.queue,
      };
      (rx, tx)
    })
  }

  fn transmit(&mut self, _timestamp: Instant) -> Option<Self::TransmitToken<'_>> {
    Some(TransmitToken {
      queue: &mut self.queue,
    })
  }
}

#[doc(hidden)]
pub struct ReceiveToken {
  buffer: Vec<u8>,
}

impl device::ReceiveToken for ReceiveToken {
  fn consume<R, F>(self, f: F) -> R
  where
    F: FnOnce(&[u8]) -> R,
  {
    f(&self.buffer)
  }
}

#[doc(hidden)]
#[derive(Debug)]
pub struct TransmitToken<'a> {
  queue: &'a mut VecDeque<Vec<u8>>,
}

impl<'a> device::TransmitToken for TransmitToken<'a> {
  fn consume<R, F>(self, len: u32, f: F) -> R
  where
    F: FnOnce(&mut [u8]) -> R,
  {
    let bounded = len.min(LOOPBACK_TRANSMISSION_UNIT);
    let Ok(native) = console_core_number_conversion::index(bounded);
    let mut buffer = vec![0; native.min(65535)];
    let result = f(&mut buffer);
    self.queue.push_back(buffer);
    result
  }
}
