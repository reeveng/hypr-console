//! Packet input and output supplied by a network device.

use crate::time::Instant;

#[cfg(test)]
mod loopback;

#[cfg(test)]
pub use self::loopback::Loopback;

/// Metadata associated to a packet.
///
/// The packet metadata is a set of attributes associated to network packets
/// as they travel up or down the stack. The metadata is get/set by the
/// [`Device`] implementations or by the user when sending/receiving packets from a
/// socket.
///
/// Metadata fields are enabled via Cargo features. If no field is enabled, this
/// struct becomes zero-sized, which allows the compiler to optimize it out as if
/// the packet metadata mechanism didn't exist at all.
///
/// Currently only TCP and UDP sockets allow setting/retrieving packet metadata. The metadata
/// for packets emitted with other sockets will be all default values.
///
/// This struct is marked as `#[non_exhaustive]`. This means it is not possible to
/// create it directly by specifying all fields. You have to instead create it with
/// default values and then set the fields you want. This makes adding metadata
/// fields a non-breaking change.
///
/// ```rust
/// let mut meta = console_core_networking::device::DevicePacketMetadata::default();
/// #[cfg(feature = "packetmeta-id")]
/// {
///     meta.id = 15;
/// }
/// ```
#[derive(Debug, PartialEq, Eq, Hash, Clone, Copy, Default)]
#[non_exhaustive]
pub struct DevicePacketMetadata {}

/// A description of checksum behavior for a particular protocol.
#[derive(Debug, Clone, Copy, Default)]
pub enum Checksum {
  /// Verify checksum when receiving and compute checksum when sending.
  #[default]
  Both,
  /// Verify checksum when receiving.
  Rx,
  /// Compute checksum before sending.
  Tx,
  /// Ignore checksum completely.
  None,
}

impl Checksum {
  /// Returns whether checksum should be verified when receiving.
  #[must_use]
  pub fn rx(&self) -> bool {
    match *self {
      Checksum::Both | Checksum::Rx => true,
      _ => false,
    }
  }

  /// Returns whether checksum should be verified when sending.
  #[must_use]
  pub fn tx(&self) -> bool {
    match *self {
      Checksum::Both | Checksum::Tx => true,
      _ => false,
    }
  }
}

/// A description of checksum behavior for every supported protocol.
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
  /// Checksum behavior that results in not computing or verifying checksums
  /// for any of the supported protocols.
  #[must_use]
  pub fn ignored() -> Self {
    ChecksumCapabilities {
      internet_protocol_version_4: Checksum::None,
      user_datagram_protocol: Checksum::None,
      transmission_control_protocol: Checksum::None,
      internet_control_message_protocol_version_4: Checksum::None,
      internet_control_message_protocol_version_6: Checksum::None,
    }
  }
}

/// A description of device capabilities.
///
/// Higher-level protocols may achieve higher throughput or lower latency if they consider
/// the bandwidth or packet size limitations.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct DeviceCapabilities {
  /// Medium of the device.
  ///
  /// This indicates what kind of packet the sent/received bytes are, and determines
  /// some behaviors of Interface. For example, ARP/NDISC address resolution is only done
  /// for Ethernet mediums.
  pub medium: Medium,

  /// Maximum transmission unit.
  ///
  /// The network device is unable to send or receive frames larger than the value returned
  /// by this function.
  ///
  /// For Ethernet devices, this is the maximum Ethernet frame size, including the Ethernet header (14 octets), but
  /// *not* including the Ethernet FCS (4 octets). Therefore, Ethernet MTU = IP MTU + 14.
  ///
  /// Note that in Linux and other OSes, "MTU" is the IP MTU, not the Ethernet MTU, even for Ethernet
  /// devices. This is a common source of confusion.
  ///
  /// Most common IP MTU is 1500. Minimum is 576 (for IPv4) or 1280 (for IPv6). Maximum is 9216 octets.
  pub max_transmission_unit: usize,

  /// Maximum burst size, in terms of MTU.
  ///
  /// The network device is unable to send or receive bursts large than the value returned
  /// by this function.
  ///
  /// If `None`, there is no fixed limit on burst size, e.g. if network buffers are
  /// dynamically allocated.
  pub max_burst_size: Option<usize>,

  /// Checksum behavior.
  ///
  /// If the network device is capable of verifying or computing checksums for some protocols,
  /// it can request that the stack not do so in software to improve performance.
  pub checksum: ChecksumCapabilities,
}

impl DeviceCapabilities {
  #[must_use]
  pub fn internet_packet_size_limit(&self) -> usize {
    match self.medium {
      Medium::Ethernet => {
        self.max_transmission_unit - crate::wire::EthernetFrame::<&[u8]>::header_len()
      }
      Medium::Internet => self.max_transmission_unit,
    }
  }
}

/// Type of medium of a device.
#[derive(Debug, Eq, PartialEq, Copy, Clone)]
pub enum Medium {
  /// Ethernet medium. Devices of this type send and receive Ethernet frames,
  /// and interfaces using it must do neighbor discovery via ARP or NDISC.
  ///
  /// Examples of devices of this type are Ethernet, WiFi (802.11), Linux `tap`, and VPNs in tap (layer 2) mode.
  Ethernet,

  /// IP medium. Devices of this type send and receive IP frames, without an
  /// Ethernet header. MAC addresses are not used, and no neighbor discovery (ARP, NDISC) is done.
  ///
  /// Examples of devices of this type are the Linux `tun`, PPP interfaces, VPNs in tun (layer 3) mode.
  Internet,
}

impl Default for Medium {
  fn default() -> Medium {
    return Medium::Ethernet;
  }
}

/// An interface for sending and receiving raw network frames.
///
/// The interface is based on _tokens_, which are types that allow to receive/transmit a
/// single packet. The `receive` and `transmit` functions only construct such tokens, the
/// real sending/receiving operation are performed when the tokens are consumed.
pub trait Device {
  type ReceiveToken<'a>: ReceiveToken
  where
    Self: 'a;
  type TransmitToken<'a>: TransmitToken
  where
    Self: 'a;

  /// Construct a token pair consisting of one receive token and one transmit token.
  ///
  /// The additional transmit token makes it possible to generate a reply packet based
  /// on the contents of the received packet. For example, this makes it possible to
  /// handle arbitrarily large ICMP echo ("ping") requests, where the all received bytes
  /// need to be sent back, without heap allocation.
  ///
  /// The timestamp must be a number of milliseconds, monotonically increasing since an
  /// arbitrary moment in time, such as system startup.
  fn receive(
    &mut self,
    timestamp: Instant,
  ) -> Option<(Self::ReceiveToken<'_>, Self::TransmitToken<'_>)>;

  /// Construct a transmit token.
  ///
  /// The timestamp must be a number of milliseconds, monotonically increasing since an
  /// arbitrary moment in time, such as system startup.
  fn transmit(&mut self, timestamp: Instant) -> Option<Self::TransmitToken<'_>>;

  /// Get a description of device capabilities.
  fn capabilities(&self) -> DeviceCapabilities;
}

/// A token to receive a single network packet.
pub trait ReceiveToken {
  /// Consumes the token to receive a single network packet.
  ///
  /// This method receives a packet and then calls the given closure `f` with the raw
  /// packet bytes as argument.
  fn consume<R, F>(self, f: F) -> R
  where
    F: FnOnce(&[u8]) -> R;

  /// The Packet ID associated with the frame received by this [`ReceiveToken`]
  #[must_use]
  fn meta(&self) -> DevicePacketMetadata {
    DevicePacketMetadata::default()
  }
}

/// A token to transmit a single network packet.
pub trait TransmitToken {
  /// Consumes the token to send a single network packet.
  ///
  /// This method constructs a transmit buffer of size `len` and calls the passed
  /// closure `f` with a mutable reference to that buffer. The closure should construct
  /// a valid network packet (e.g. an ethernet packet) in the buffer. When the closure
  /// returns, the transmit buffer is sent out.
  fn consume<R, F>(self, len: usize, f: F) -> R
  where
    F: FnOnce(&mut [u8]) -> R;

  /// The Packet ID to be associated with the frame to be transmitted by this [`TransmitToken`].
  #[allow(unused_variables)]
  fn set_meta(&mut self, meta: DevicePacketMetadata) {}
}
