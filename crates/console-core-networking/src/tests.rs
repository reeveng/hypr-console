use std::collections::VecDeque;

use crate::device::{self, Device, DeviceCapabilities, Medium};
use crate::interface::*;
use crate::time::Instant;
use crate::wire::*;

pub(crate) fn setup<'a>(
  medium: Medium,
) -> core::result::Result<(Interface, SocketSet<'a>, TestingDevice), console_core_never::Never> {
  let Ok(mut device) = TestingDevice::new(medium);
  let Ok(interface) = setup_with_device(medium, &mut device);
  let Ok(socket_set) = SocketSet::new(vec![]);

  Ok((interface, socket_set, device))
}

fn setup_with_device(
  medium: Medium,
  device: &mut impl Device,
) -> core::result::Result<Interface, console_core_never::Never> {
  let Ok(capacity) = Configuration::new(match medium {
    Medium::Ethernet => {
      HardwareAddress::Ethernet(EthernetAddress([0x02, 0x02, 0x02, 0x02, 0x02, 0x02]))
    }
    Medium::Internet => HardwareAddress::Internet,
  });

  let Ok(mut interface) =
    Interface::from_capabilities(capacity, device.capabilities(), Instant::ZERO);

  {
    assert_eq!(
      interface.update_internet_addresses(|internet_addresses| {
        let Ok(v4) = InternetAddress::v4([192, 168, 1, 1]);
        let Ok(internet_subnet) = InternetSubnet::new(v4, 24);
        assert!(matches!(
          internet_addresses.try_push(internet_subnet),
          Ok(())
        ));
        let Ok(internet_address_v4) = InternetAddress::v4([127, 0, 0, 1]);
        assert!(matches!(
          internet_addresses.try_push({
            let Ok(explicit_value) = InternetSubnet::new(internet_address_v4, 8);
            explicit_value
          }),
          Ok(())
        ));
      }),
      Ok(())
    );
  }

  {
    assert_eq!(
      interface.update_internet_addresses(|internet_addresses| {
        let Ok(v6) = InternetAddress::v6([0xfe80, 0, 0, 0, 0, 0, 0, 1]);
        let Ok(internet_subnet) = InternetSubnet::new(v6, 64);
        assert!(matches!(
          internet_addresses.try_push(internet_subnet),
          Ok(())
        ));
        let Ok(internet_address_v6) = InternetAddress::v6([0, 0, 0, 0, 0, 0, 0, 1]);
        assert!(matches!(
          internet_addresses.try_push({
            let Ok(explicit_value) = InternetSubnet::new(internet_address_v6, 128);
            explicit_value
          }),
          Ok(())
        ));
        assert!(matches!(
          internet_addresses.try_push({
            let Ok(explicit_value) = InternetSubnet::new(
              {
                let Ok(explicit_value) = InternetAddress::v6([0xfdbe, 0, 0, 0, 0, 0, 0, 1]);
                explicit_value
              },
              64,
            );
            explicit_value
          }),
          Ok(())
        ));
      }),
      Ok(())
    );
  }

  Ok(interface)
}

#[derive(Debug)]
pub struct TestingDevice {
  pub(crate) tx_queue: VecDeque<Vec<u8>>,
  pub(crate) rx_queue: VecDeque<Vec<u8>>,
  max_transmission_unit: u32,
  medium: Medium,
}

impl TestingDevice {
  pub fn new(medium: Medium) -> core::result::Result<Self, console_core_never::Never> {
    Ok(TestingDevice {
      tx_queue: VecDeque::new(),
      rx_queue: VecDeque::new(),
      max_transmission_unit: match medium {
        Medium::Ethernet => 1514,
        Medium::Internet => 1500,
      },
      medium,
    })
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
  fn consume<R, F>(self, len: u32, f: F) -> R
  where
    F: FnOnce(&mut [u8]) -> R,
  {
    let bounded = len.min(65535);
    let Ok(native) = console_core_number_conversion::index(bounded);
    let mut buffer = vec![0; native.min(65535)];
    let result = f(&mut buffer);
    self.queue.push_back(buffer);
    result
  }
}

#[test]
fn receive_waits_for_the_device_driver() {
  use console_core_effect::portable::Effect;
  let Ok((mut interface, mut sockets, mut device)) = setup(Medium::Internet);
  device.rx_queue.push_back(Vec::new());

  {
    let _pending = interface.poll_receive::<TestingDevice>(Instant::ZERO, &mut sockets);
  }

  assert_eq!(device.rx_queue.len(), 1);
  let Ok(received) = interface
    .poll_receive(Instant::ZERO, &mut sockets)
    .run(&mut device);
  assert_eq!(received, ReceivePollOutcome::PacketProcessed);
  assert!(device.rx_queue.is_empty());
}

#[test]
fn initialization_rejects_mismatched_media() {
  use console_core_effect::portable::Effect;
  let Ok(mut device) = TestingDevice::new(Medium::Internet);
  let Ok(config) = Configuration::new(HardwareAddress::Ethernet(EthernetAddress([
    2, 0, 0, 0, 0, 1,
  ])));
  let result = Interface::new(config, Instant::ZERO).run(&mut device);
  assert!(matches!(result, Err(MediumMismatch)));
}

#[test]
fn invalid_subnet_leaves_addresses_unchanged() {
  let Ok((mut interface, _sockets, _device)) = setup(Medium::Internet);
  let Ok(before) = interface.version_4_address();
  let Ok(multicast) = InternetAddress::v4([224, 0, 0, 1]);
  let Ok(subnet) = InternetSubnet::new(multicast, 24);
  let update = interface.update_internet_addresses(move |addresses| {
    addresses.clear();
    assert!(matches!(addresses.try_push(subnet), Ok(())));
  });
  assert_eq!(update, Err(InvalidAddress));
  assert_eq!(interface.version_4_address(), Ok(before));
}

#[test]
fn polling_defers_work_and_leaves_excess_frames_for_the_next_turn() {
  use console_core_effect::portable::Effect;
  let Ok((mut interface, mut sockets, mut device)) = setup(Medium::Internet);
  let Ok(now) = Instant::from_millis(20);
  device.rx_queue.resize_with(257, Vec::new);

  {
    let _pending = interface.poll::<TestingDevice>(now, &mut sockets);
  }

  let Ok(before) = interface.context();
  assert_eq!(before.now(), Ok(Instant::ZERO));
  assert_eq!(device.rx_queue.len(), 257);
  let Ok(first) = interface.poll(now, &mut sockets).run(&mut device);
  assert_eq!(first, SocketPollOutcome::None);
  let Ok(after) = interface.context();
  assert_eq!(after.now(), Ok(now));
  assert_eq!(device.rx_queue.len(), 1);
  let Ok(second) = interface.poll(now, &mut sockets).run(&mut device);
  assert_eq!(second, SocketPollOutcome::None);
  assert!(device.rx_queue.is_empty());
}
