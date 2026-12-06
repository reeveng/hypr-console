use std::collections::VecDeque;

use crate::device::{self, Device, DeviceCapabilities, Medium};
use crate::interface::*;
use crate::time::Instant;
use crate::wire::*;

#[must_use]
pub(crate) fn setup<'a>(medium: Medium) -> (Interface, SocketSet<'a>, TestingDevice) {
  let mut device = TestingDevice::new(medium);
  let interface = setup_with_device(medium, &mut device);
  (interface, SocketSet::new(vec![]), device)
}

fn setup_with_device(medium: Medium, device: &mut impl Device) -> Interface {
  let capacity = Configuration::new(match medium {
    Medium::Ethernet => {
      HardwareAddress::Ethernet(EthernetAddress([0x02, 0x02, 0x02, 0x02, 0x02, 0x02]))
    }
    Medium::Internet => HardwareAddress::Internet,
  });

  let mut interface = Interface::new(capacity, device, Instant::ZERO);

  {
    interface.update_internet_addresses(|internet_addresses| {
      internet_addresses
        .try_push(InternetSubnet::new(InternetAddress::v4(192, 168, 1, 1), 24))
        .unwrap();
      internet_addresses
        .try_push(InternetSubnet::new(InternetAddress::v4(127, 0, 0, 1), 8))
        .unwrap();
    });
  }

  {
    interface.update_internet_addresses(|internet_addresses| {
      internet_addresses
        .try_push(InternetSubnet::new(
          InternetAddress::v6(0xfe80, 0, 0, 0, 0, 0, 0, 1),
          64,
        ))
        .unwrap();
      internet_addresses
        .try_push(InternetSubnet::new(
          InternetAddress::v6(0, 0, 0, 0, 0, 0, 0, 1),
          128,
        ))
        .unwrap();
      internet_addresses
        .try_push(InternetSubnet::new(
          InternetAddress::v6(0xfdbe, 0, 0, 0, 0, 0, 0, 1),
          64,
        ))
        .unwrap();
    });
  }

  interface
}

/// A testing device.
#[derive(Debug)]
pub struct TestingDevice {
  pub(crate) tx_queue: VecDeque<Vec<u8>>,
  pub(crate) rx_queue: VecDeque<Vec<u8>>,
  max_transmission_unit: usize,
  medium: Medium,
}

#[allow(clippy::new_without_default)]
impl TestingDevice {
  /// Creates a testing device.
  ///
  /// Every packet transmitted through this device will be received through it
  /// in FIFO order.
  #[must_use]
  pub fn new(medium: Medium) -> Self {
    TestingDevice {
      tx_queue: VecDeque::new(),
      rx_queue: VecDeque::new(),
      max_transmission_unit: match medium {
        Medium::Ethernet => 1514,
        Medium::Internet => 1500,
      },
      medium,
    }
  }
}

impl Device for TestingDevice {
  type ReceiveToken<'a> = ReceiveToken;
  type TransmitToken<'a> = TransmitToken<'a>;

  fn capabilities(&self) -> DeviceCapabilities {
    DeviceCapabilities {
      medium: self.medium,
      max_transmission_unit: self.max_transmission_unit,
      ..DeviceCapabilities::default()
    }
  }

  fn receive(
    &mut self,
    _timestamp: Instant,
  ) -> Option<(Self::ReceiveToken<'_>, Self::TransmitToken<'_>)> {
    self.rx_queue.pop_front().map(move |buffer| {
      let rx = ReceiveToken { buffer };
      let tx = TransmitToken {
        queue: &mut self.tx_queue,
      };
      (rx, tx)
    })
  }

  fn transmit(&mut self, _timestamp: Instant) -> Option<Self::TransmitToken<'_>> {
    Some(TransmitToken {
      queue: &mut self.tx_queue,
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
  fn consume<R, F>(self, len: usize, f: F) -> R
  where
    F: FnOnce(&mut [u8]) -> R,
  {
    let mut buffer = vec![0; len];
    let result = f(&mut buffer);
    self.queue.push_back(buffer);
    result
  }
}
