//! Packet input and output supplied by a network device.

use crate::time::Instant;

#[cfg(test)]
mod loopback;

#[cfg(test)]
pub use self::loopback::Loopback;

#[derive(Debug, PartialEq, Eq, Hash, Clone, Copy, Default)]
#[non_exhaustive]
pub struct DevicePacketMetadata {}

#[derive(Debug, Clone, Copy, Default)]
pub enum Checksum {
  #[default]
  Both,
  Rx,
  Tx,
  None,
}

impl Checksum {
  pub fn rx(
    &self,
  ) -> core::result::Result<crate::explicit_answers::ChecksumComputation, console_core_never::Never>
  {
    Ok(match *self {
      Checksum::Both | Checksum::Rx => crate::explicit_answers::ChecksumComputation::Computed,
      Checksum::Tx | Checksum::None => crate::explicit_answers::ChecksumComputation::Skipped,
    })
  }

  pub fn tx(
    &self,
  ) -> core::result::Result<crate::explicit_answers::ChecksumComputation, console_core_never::Never>
  {
    Ok(match *self {
      Checksum::Both | Checksum::Tx => crate::explicit_answers::ChecksumComputation::Computed,
      Checksum::Rx | Checksum::None => crate::explicit_answers::ChecksumComputation::Skipped,
    })
  }
}

#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct ChecksumCapabilities {
  pub internet_protocol_version_4: Checksum,
  pub user_datagram_protocol: Checksum,
  pub transmission_control_protocol: Checksum,
  pub internet_control_message_protocol_version_4: Checksum,
  pub internet_control_message_protocol_version_6: Checksum,
}

impl ChecksumCapabilities {
  pub fn ignored() -> core::result::Result<Self, console_core_never::Never> {
    Ok(ChecksumCapabilities {
      internet_protocol_version_4: Checksum::None,
      user_datagram_protocol: Checksum::None,
      transmission_control_protocol: Checksum::None,
      internet_control_message_protocol_version_4: Checksum::None,
      internet_control_message_protocol_version_6: Checksum::None,
    })
  }
}

#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct DeviceCapabilities {
  pub medium: Medium,

  pub max_transmission_unit: u32,

  pub max_burst_size: Option<u32>,

  pub checksum: ChecksumCapabilities,
}

impl DeviceCapabilities {
  pub fn internet_packet_size_limit(
    &self,
  ) -> core::result::Result<u32, console_core_never::Never> {
    Ok(match self.medium {
      Medium::Ethernet => {
        let Ok(header_len) = crate::wire::EthernetFrame::<&[u8]>::header_len();

        self.max_transmission_unit.wrapping_sub(header_len)
      }
      Medium::Internet => self.max_transmission_unit,
    })
  }
}

#[derive(Debug, Default, Eq, PartialEq, Copy, Clone)]
pub enum Medium {
  #[default]
  Ethernet,

  Internet,
}

pub trait Device {
  type ReceiveToken<'a>: ReceiveToken
  where
    Self: 'a;
  type TransmitToken<'a>: TransmitToken
  where
    Self: 'a;

  fn receive(
    &mut self,
    timestamp: Instant,
  ) -> Option<(Self::ReceiveToken<'_>, Self::TransmitToken<'_>)>;

  fn transmit(&mut self, timestamp: Instant) -> Option<Self::TransmitToken<'_>>;

  fn capabilities(&self) -> DeviceCapabilities;
}

pub trait ReceiveToken {
  fn consume<R, F>(self, f: F) -> R
  where
    F: FnOnce(&[u8]) -> R;

  fn meta(&self) -> core::result::Result<DevicePacketMetadata, console_core_never::Never> {
    Ok(DevicePacketMetadata::default())
  }
}

pub trait TransmitToken {
  fn consume<R, F>(self, len: u32, f: F) -> R
  where
    F: FnOnce(&mut [u8]) -> R;

  fn set_meta(
    &mut self,
    _meta: DevicePacketMetadata,
  ) -> core::result::Result<(), console_core_never::Never> {
    Ok(())
  }
}
