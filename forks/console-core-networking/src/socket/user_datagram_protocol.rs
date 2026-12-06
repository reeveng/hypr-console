use core::cmp::min;

use crate::device::DevicePacketMetadata;
use crate::interface::Context;
use crate::socket::PollAt;
use crate::storage::Empty;
use crate::wire::{
  InternetAddress, InternetEndpoint, InternetListenEndpoint, InternetProtocol,
  InternetRepresentation, UserDatagramProtocolRepresentation,
};

/// Metadata for a sent or received UDP packet.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct UserDatagramProtocolMetadata {
  /// The IP endpoint from which an incoming datagram was received, or to which an outgoing
  /// datagram will be sent.
  pub endpoint: InternetEndpoint,
  /// The IP address to which an incoming datagram was sent, or from which an outgoing datagram
  /// will be sent. Incoming datagrams always have this set. On outgoing datagrams, if it is not
  /// set, and the socket is not bound to a single address anyway, a suitable address will be
  /// determined using the algorithms of RFC 6724 (candidate source address selection) or some
  /// heuristic (for IPv4).
  pub local_address: Option<InternetAddress>,
  pub meta: DevicePacketMetadata,
}

impl<T: Into<InternetEndpoint>> From<T> for UserDatagramProtocolMetadata {
  fn from(value: T) -> Self {
    Self {
      endpoint: <_ as ::core::convert::Into<crate::wire::internet_protocol::Endpoint>>::into(
        value,
      ),
      local_address: None,
      meta: DevicePacketMetadata::default(),
    }
  }
}

impl core::fmt::Display for UserDatagramProtocolMetadata {
  fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    write!(f, "{}", self.endpoint)
  }
}

/// A UDP packet metadata.
pub type PacketMetadata = crate::storage::PacketMetadata<UserDatagramProtocolMetadata>;

/// A UDP packet ring buffer.
pub type PacketBuffer<'a> = crate::storage::PacketBuffer<'a, UserDatagramProtocolMetadata>;

/// Error returned by [`Socket::bind`]
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum BindError {
  InvalidState,
  Unaddressable,
}

impl core::fmt::Display for BindError {
  fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    match self {
      BindError::InvalidState => write!(f, "invalid state"),
      BindError::Unaddressable => write!(f, "unaddressable"),
    }
  }
}

impl core::error::Error for BindError {}

/// Error returned by [`Socket::send`]
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum SendError {
  Unaddressable,
  BufferFull,
}

impl core::fmt::Display for SendError {
  fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    match self {
      SendError::Unaddressable => write!(f, "unaddressable"),
      SendError::BufferFull => write!(f, "buffer full"),
    }
  }
}

impl core::error::Error for SendError {}

/// Error returned by [`Socket::receive`]
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum ReceiveError {
  Exhausted,
  Truncated,
}

impl core::fmt::Display for ReceiveError {
  fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    match self {
      ReceiveError::Exhausted => write!(f, "exhausted"),
      ReceiveError::Truncated => write!(f, "truncated"),
    }
  }
}

impl core::error::Error for ReceiveError {}

/// A User Datagram Protocol socket.
///
/// A UDP socket is bound to a specific endpoint, and owns transmit and receive
/// packet buffers.
#[derive(Debug)]
pub struct Socket<'a> {
  endpoint: InternetListenEndpoint,
  rx_buffer: PacketBuffer<'a>,
  tx_buffer: PacketBuffer<'a>,
  /// The time-to-live (IPv4) or hop limit (IPv6) value used in outgoing packets.
  hop_limit: Option<u8>,
}

impl<'a> Socket<'a> {
  /// Create an UDP socket with the given buffers.
  #[must_use]
  pub fn new(rx_buffer: PacketBuffer<'a>, tx_buffer: PacketBuffer<'a>) -> Socket<'a> {
    Socket {
      endpoint: InternetListenEndpoint::default(),
      rx_buffer,
      tx_buffer,
      hop_limit: None,
    }
  }

  /// Return the bound endpoint.
  #[inline]
  #[must_use]
  pub fn endpoint(&self) -> InternetListenEndpoint {
    self.endpoint
  }

  /// Return the time-to-live (IPv4) or hop limit (IPv6) value used in outgoing packets.
  ///
  /// See also the [set_hop_limit](#method.set_hop_limit) method
  #[must_use]
  pub fn hop_limit(&self) -> Option<u8> {
    self.hop_limit
  }

  /// Set the time-to-live (IPv4) or hop limit (IPv6) value used in outgoing packets.
  ///
  /// A socket without an explicitly set hop limit value uses the default [IANA recommended]
  /// value (64).
  ///
  /// # Panics
  ///
  /// This function panics if a hop limit value of 0 is given. See [RFC 1122 § 3.2.1.7].
  ///
  /// [IANA recommended]: https://www.iana.org/assignments/internet_protocol-parameters/internet_protocol-parameters.xhtml
  /// [RFC 1122 § 3.2.1.7]: https://tools.ietf.org/html/rfc1122#section-3.2.1.7
  pub fn set_hop_limit(&mut self, hop_limit: Option<u8>) {
    if let Some(0) = hop_limit {
      panic!("the time-to-live value of a packet must not be zero")
    }

    self.hop_limit = hop_limit
  }

  /// Bind the socket to the given endpoint.
  ///
  /// This function returns `Err(Error::Illegal)` if the socket was open
  /// (see [is_open](#method.is_open)), and `Err(Error::Unaddressable)`
  /// if the port in the given endpoint is zero.
  pub fn bind<T: Into<InternetListenEndpoint>>(&mut self, endpoint: T) -> Result<(), BindError> {
    let endpoint_2 = <_ as ::core::convert::Into<
      crate::wire::internet_protocol::ListenEndpoint,
    >>::into(endpoint);

    match endpoint_2.port {
      0 => {
        return Err(BindError::Unaddressable);
      }
      _ => {}
    }

    match { ::core::primitive::bool::then_some(self.is_open(), ()) } {
      ::core::option::Option::Some(()) => {
        return Err(BindError::InvalidState);
      }
      ::core::option::Option::None => {}
    }

    self.endpoint = endpoint_2;

    Ok(())
  }

  /// Close the socket.
  pub fn close(&mut self) {
    self.endpoint = InternetListenEndpoint::default();

    self.tx_buffer.reset();
    self.rx_buffer.reset();
  }

  /// Check whether the socket is open.
  #[inline]
  #[must_use]
  pub fn is_open(&self) -> bool {
    self.endpoint.port != 0
  }

  /// Check whether the transmit buffer is full.
  #[inline]
  #[must_use]
  pub fn can_send(&self) -> bool {
    !self.tx_buffer.is_full()
  }

  /// Check whether the receive buffer is not empty.
  #[inline]
  #[must_use]
  pub fn can_receive(&self) -> bool {
    !self.rx_buffer.is_empty()
  }

  /// Return the maximum number packets the socket can receive.
  #[inline]
  #[must_use]
  pub fn packet_recv_capacity(&self) -> usize {
    self.rx_buffer.packet_capacity()
  }

  /// Return the maximum number packets the socket can transmit.
  #[inline]
  #[must_use]
  pub fn packet_send_capacity(&self) -> usize {
    self.tx_buffer.packet_capacity()
  }

  /// Return the maximum number of bytes inside the receive buffer.
  #[inline]
  #[must_use]
  pub fn payload_recv_capacity(&self) -> usize {
    self.rx_buffer.payload_capacity()
  }

  /// Return the maximum number of bytes inside the transmit buffer.
  #[inline]
  #[must_use]
  pub fn payload_send_capacity(&self) -> usize {
    self.tx_buffer.payload_capacity()
  }

  /// Enqueue a packet to be sent to a given remote endpoint, and return a pointer
  /// to its payload.
  ///
  /// This function returns `Err(Error::Exhausted)` if the transmit buffer is full,
  /// `Err(Error::Unaddressable)` if local or remote port, or remote address are unspecified,
  /// and `Err(Error::Truncated)` if there is not enough transmit buffer capacity
  /// to ever send this packet.
  pub fn send(
    &mut self,
    size: usize,
    meta: impl Into<UserDatagramProtocolMetadata>,
  ) -> Result<&mut [u8], SendError> {
    let meta = <_ as ::core::convert::Into<
      crate::socket::user_datagram_protocol::UserDatagramProtocolMetadata,
    >>::into(meta);

    match self.endpoint.port {
      0 => {
        return Err(SendError::Unaddressable);
      }
      _ => {}
    }

    match { ::core::primitive::bool::then_some(meta.endpoint.addr.is_unspecified(), ()) } {
      ::core::option::Option::Some(()) => {
        return Err(SendError::Unaddressable);
      }
      ::core::option::Option::None => {}
    }

    match meta.endpoint.port {
      0 => {
        return Err(SendError::Unaddressable);
      }
      _ => {}
    }

    let payload_buf = self
      .tx_buffer
      .enqueue(size, meta)
      .map_err(|_| SendError::BufferFull)?;

    net_trace!(
      "user_datagram_protocol:{}:{}: buffer to send {} octets",
      self.endpoint,
      meta.endpoint,
      size
    );
    Ok(payload_buf)
  }

  /// Enqueue a packet to be send to a given remote endpoint and pass the buffer
  /// to the provided closure. The closure then returns the size of the data written
  /// into the buffer.
  ///
  /// Also see [send](#method.send).
  pub fn send_with<F>(
    &mut self,
    max_size: usize,
    meta: impl Into<UserDatagramProtocolMetadata>,
    f: F,
  ) -> Result<usize, SendError>
  where
    F: FnOnce(&mut [u8]) -> usize,
  {
    let meta = <_ as ::core::convert::Into<
      crate::socket::user_datagram_protocol::UserDatagramProtocolMetadata,
    >>::into(meta);

    match self.endpoint.port {
      0 => {
        return Err(SendError::Unaddressable);
      }
      _ => {}
    }

    match { ::core::primitive::bool::then_some(meta.endpoint.addr.is_unspecified(), ()) } {
      ::core::option::Option::Some(()) => {
        return Err(SendError::Unaddressable);
      }
      ::core::option::Option::None => {}
    }

    match meta.endpoint.port {
      0 => {
        return Err(SendError::Unaddressable);
      }
      _ => {}
    }

    let size = self
      .tx_buffer
      .enqueue_with_infallible(max_size, meta, f)
      .map_err(|_| SendError::BufferFull)?;

    net_trace!(
      "user_datagram_protocol:{}:{}: buffer to send {} octets",
      self.endpoint,
      meta.endpoint,
      size
    );
    Ok(size)
  }

  /// Enqueue a packet to be sent to a given remote endpoint, and fill it from a slice.
  ///
  /// See also [send](#method.send).
  pub fn send_slice(
    &mut self,
    data: &[u8],
    meta: impl Into<UserDatagramProtocolMetadata>,
  ) -> Result<(), SendError> {
    self.send(data.len(), meta)?.copy_from_slice(data);
    Ok(())
  }

  /// Dequeue a packet received from a remote endpoint, and return the endpoint as well
  /// as a pointer to the payload.
  ///
  /// This function returns `Err(Error::Exhausted)` if the receive buffer is empty.
  pub fn receive(&mut self) -> Result<(&[u8], UserDatagramProtocolMetadata), ReceiveError> {
    let (remote_endpoint, payload_buf) = self
      .rx_buffer
      .dequeue()
      .map_err(|_| ReceiveError::Exhausted)?;

    net_trace!(
      "user_datagram_protocol:{}:{}: receive {} buffered octets",
      self.endpoint,
      remote_endpoint.endpoint,
      payload_buf.len()
    );
    Ok((payload_buf, remote_endpoint))
  }

  /// Dequeue a packet received from a remote endpoint, copy the payload into the given slice,
  /// and return the amount of octets copied as well as the endpoint.
  ///
  /// **Note**: when the size of the provided buffer is smaller than the size of the payload,
  /// the packet is dropped and a `ReceiveError::Truncated` error is returned.
  ///
  /// See also [receive](#method.receive).
  pub fn receive_slice(
    &mut self,
    data: &mut [u8],
  ) -> Result<(usize, UserDatagramProtocolMetadata), ReceiveError> {
    let (buffer, endpoint) = self.receive().map_err(|_| ReceiveError::Exhausted)?;

    match { ::core::primitive::bool::then_some(data.len() < buffer.len(), ()) } {
      ::core::option::Option::Some(()) => {
        return Err(ReceiveError::Truncated);
      }
      ::core::option::Option::None => {}
    }

    let length = min(data.len(), buffer.len());
    data[..length].copy_from_slice(&buffer[..length]);
    Ok((length, endpoint))
  }

  /// Peek at a packet received from a remote endpoint, and return the endpoint as well
  /// as a pointer to the payload without removing the packet from the receive buffer.
  /// This function otherwise behaves identically to [receive](#method.receive).
  ///
  /// It returns `Err(Error::Exhausted)` if the receive buffer is empty.
  pub fn peek(&mut self) -> Result<(&[u8], &UserDatagramProtocolMetadata), ReceiveError> {
    let endpoint = self.endpoint;
    self
      .rx_buffer
      .peek()
      .map_err(|_| ReceiveError::Exhausted)
      .map(|(remote_endpoint, payload_buf)| {
        net_trace!(
          "user_datagram_protocol:{}:{}: peek {} buffered octets",
          endpoint,
          remote_endpoint.endpoint,
          payload_buf.len()
        );
        (payload_buf, remote_endpoint)
      })
  }

  /// Peek at a packet received from a remote endpoint, copy the payload into the given slice,
  /// and return the amount of octets copied as well as the endpoint without removing the
  /// packet from the receive buffer.
  /// This function otherwise behaves identically to [receive_slice](#method.receive_slice).
  ///
  /// **Note**: when the size of the provided buffer is smaller than the size of the payload,
  /// no data is copied into the provided buffer and a `ReceiveError::Truncated` error is returned.
  ///
  /// See also [peek](#method.peek).
  pub fn peek_slice(
    &mut self,
    data: &mut [u8],
  ) -> Result<(usize, &UserDatagramProtocolMetadata), ReceiveError> {
    let (buffer, endpoint) = self.peek()?;

    match { ::core::primitive::bool::then_some(data.len() < buffer.len(), ()) } {
      ::core::option::Option::Some(()) => {
        return Err(ReceiveError::Truncated);
      }
      ::core::option::Option::None => {}
    }

    let length = min(data.len(), buffer.len());
    data[..length].copy_from_slice(&buffer[..length]);
    Ok((length, endpoint))
  }

  /// Return the amount of octets queued in the transmit buffer.
  ///
  /// Note that the Berkeley sockets interface does not have an equivalent of this API.
  #[must_use]
  pub fn send_queue(&self) -> usize {
    self.tx_buffer.payload_bytes_count()
  }

  /// Return the amount of octets queued in the receive buffer. This value can be larger than
  /// the slice read by the next `receive` or `peek` call because it includes all queued octets,
  /// and not only the octets that may be returned as a contiguous slice.
  ///
  /// Note that the Berkeley sockets interface does not have an equivalent of this API.
  #[must_use]
  pub fn receive_queue(&self) -> usize {
    self.rx_buffer.payload_bytes_count()
  }

  pub(crate) fn accepts(
    &self,
    cx: &mut Context,
    ip_repr: &InternetRepresentation,
    repr: &UserDatagramProtocolRepresentation,
  ) -> bool {
    match { ::core::primitive::bool::then_some(self.endpoint.port != repr.dst_port, ()) } {
      ::core::option::Option::Some(()) => {
        return false;
      }
      ::core::option::Option::None => {}
    }

    match {
      ::core::primitive::bool::then_some(
        self.endpoint.addr.is_some()
          && self.endpoint.addr != Some(ip_repr.dst_addr())
          && !cx.is_broadcast(&ip_repr.dst_addr())
          && !ip_repr.dst_addr().is_multicast(),
        (),
      )
    } {
      ::core::option::Option::Some(()) => {
        return false;
      }
      ::core::option::Option::None => {}
    }

    true
  }

  pub(crate) fn process(
    &mut self,
    cx: &mut Context,
    meta: DevicePacketMetadata,
    ip_repr: &InternetRepresentation,
    repr: &UserDatagramProtocolRepresentation,
    payload: &[u8],
  ) {
    debug_assert!(self.accepts(cx, ip_repr, repr));

    let size = payload.len();

    let remote_endpoint = InternetEndpoint {
      addr: ip_repr.src_addr(),
      port: repr.src_port,
    };

    net_trace!(
      "user_datagram_protocol:{}:{}: receiving {} octets",
      self.endpoint,
      remote_endpoint,
      size
    );

    let metadata = UserDatagramProtocolMetadata {
      endpoint: remote_endpoint,
      local_address: Some(ip_repr.dst_addr()),
      meta,
    };

    match self.rx_buffer.enqueue(size, metadata) {
      Ok(buf) => buf.copy_from_slice(payload),
      Err(_) => net_trace!(
        "user_datagram_protocol:{}:{}: buffer full, dropped incoming packet",
        self.endpoint,
        remote_endpoint
      ),
    }
  }

  pub(crate) fn dispatch<F, E>(&mut self, cx: &mut Context, emit: F) -> Result<(), E>
  where
    F: FnOnce(
      &mut Context,
      DevicePacketMetadata,
      (
        InternetRepresentation,
        UserDatagramProtocolRepresentation,
        &[u8],
      ),
    ) -> Result<(), E>,
  {
    let endpoint = self.endpoint;
    let hop_limit = match self.hop_limit {
      ::core::option::Option::Some(option_value) => option_value,
      ::core::option::Option::None => 64,
    };

    let res = self.tx_buffer.dequeue_with(|packet_meta, payload_buf| {
      let src_addr = match packet_meta.local_address {
        Some(s) => s,
        ::core::option::Option::None => match endpoint.addr {
          Some(addr) => addr,
          None => match cx.get_source_address(&packet_meta.endpoint.addr) {
            Some(addr) => addr,
            None => {
              net_trace!(
                "user_datagram_protocol:{}:{}: cannot find suitable source address, dropping.",
                endpoint,
                packet_meta.endpoint
              );
              return Ok(());
            }
          },
        },
      };

      net_trace!(
        "user_datagram_protocol:{}:{}: sending {} octets",
        endpoint,
        packet_meta.endpoint,
        payload_buf.len()
      );

      let repr = UserDatagramProtocolRepresentation {
        src_port: endpoint.port,
        dst_port: packet_meta.endpoint.port,
      };
      let ip_repr = InternetRepresentation::new(
        src_addr,
        packet_meta.endpoint.addr,
        InternetProtocol::UserDatagramProtocol,
        repr.header_len() + payload_buf.len(),
        hop_limit,
      );

      emit(cx, packet_meta.meta, (ip_repr, repr, payload_buf))
    });

    match res {
      Err(Empty) => Ok(()),
      Ok(Err(e)) => Err(e),
      Ok(Ok(())) => Ok(()),
    }
  }

  pub(crate) fn poll_at(&self, _cx: &mut Context) -> PollAt {
    match { ::core::primitive::bool::then_some(self.tx_buffer.is_empty(), ()) } {
      ::core::option::Option::Some(()) => PollAt::Ingress,
      ::core::option::Option::None => PollAt::Now,
    }
  }
}

#[cfg(test)]
mod test {
  use super::*;
  use crate::wire::{InternetRepresentation, UserDatagramProtocolRepresentation};

  use crate::device::Medium;
  use crate::tests::setup;

  #[must_use]
  fn buffer(packets: usize) -> PacketBuffer<'static> {
    PacketBuffer::new(
      (0..packets)
        .map(|_| PacketMetadata::EMPTY)
        .collect::<Vec<_>>(),
      vec![0; 16 * packets],
    )
  }

  #[must_use]
  fn socket(
    rx_buffer: PacketBuffer<'static>,
    tx_buffer: PacketBuffer<'static>,
  ) -> Socket<'static> {
    Socket::new(rx_buffer, tx_buffer)
  }

  const LOCAL_PORT: u16 = 53;
  const REMOTE_PORT: u16 = 49500;

  use crate::wire::InternetProtocolVersion4Address as SelectedAddress;
  use crate::wire::InternetProtocolVersion4Representation as IpvXRepresentation;
  use InternetRepresentation::InternetProtocolVersion4 as InternetRepresentationIpvX;

  const LOCAL_ADDR: SelectedAddress = SelectedAddress::new(192, 168, 1, 1);
  const REMOTE_ADDR: SelectedAddress = SelectedAddress::new(192, 168, 1, 2);
  const OTHER_ADDR: SelectedAddress = SelectedAddress::new(192, 168, 1, 3);

  const LOCAL_END: InternetEndpoint = InternetEndpoint {
    addr: InternetAddress::InternetProtocolVersion4(LOCAL_ADDR),
    port: LOCAL_PORT,
  };
  const REMOTE_END: InternetEndpoint = InternetEndpoint {
    addr: InternetAddress::InternetProtocolVersion4(REMOTE_ADDR),
    port: REMOTE_PORT,
  };

  #[must_use]
  fn remote_metadata_with_local() -> UserDatagramProtocolMetadata {
    UserDatagramProtocolMetadata {
      local_address: Some(LOCAL_ADDR.into()),
      ..<crate::socket::user_datagram_protocol::UserDatagramProtocolMetadata as ::core::convert::From<crate::wire::internet_protocol::Endpoint>>::from(REMOTE_END)
    }
  }

  pub const LOCAL_IP_REPR: InternetRepresentation =
    InternetRepresentationIpvX(IpvXRepresentation {
      src_addr: LOCAL_ADDR,
      dst_addr: REMOTE_ADDR,
      next_header: InternetProtocol::UserDatagramProtocol,
      payload_len: 8 + 6,
      hop_limit: 64,
    });

  pub const REMOTE_IP_REPR: InternetRepresentation =
    InternetRepresentationIpvX(IpvXRepresentation {
      src_addr: REMOTE_ADDR,
      dst_addr: LOCAL_ADDR,
      next_header: InternetProtocol::UserDatagramProtocol,
      payload_len: 8 + 6,
      hop_limit: 64,
    });

  pub const BAD_IP_REPR: InternetRepresentation =
    InternetRepresentationIpvX(IpvXRepresentation {
      src_addr: REMOTE_ADDR,
      dst_addr: OTHER_ADDR,
      next_header: InternetProtocol::UserDatagramProtocol,
      payload_len: 8 + 6,
      hop_limit: 64,
    });

  const LOCAL_UDP_REPR: UserDatagramProtocolRepresentation = UserDatagramProtocolRepresentation {
    src_port: LOCAL_PORT,
    dst_port: REMOTE_PORT,
  };

  const REMOTE_UDP_REPR: UserDatagramProtocolRepresentation =
    UserDatagramProtocolRepresentation {
      src_port: REMOTE_PORT,
      dst_port: LOCAL_PORT,
    };

  const PAYLOAD: &[u8] = b"abcdef";

  #[test]
  fn test_bind_unaddressable() {
    let mut socket = socket(buffer(0), buffer(0));
    assert_eq!(socket.bind(0), Err(BindError::Unaddressable));
  }

  #[test]
  fn test_bind_twice() {
    let mut socket = socket(buffer(0), buffer(0));
    assert_eq!(socket.bind(1), Ok(()));
    assert_eq!(socket.bind(2), Err(BindError::InvalidState));
  }

  #[test]
  #[should_panic(expected = "the time-to-live value of a packet must not be zero")]
  fn test_set_hop_limit_zero() {
    let mut s = socket(buffer(0), buffer(1));
    s.set_hop_limit(Some(0));
  }

  #[test]
  fn test_send_unaddressable() {
    let mut socket = socket(buffer(0), buffer(1));

    assert_eq!(
      socket.send_slice(b"abcdef", REMOTE_END),
      Err(SendError::Unaddressable)
    );
    assert_eq!(socket.bind(LOCAL_PORT), Ok(()));
    assert_eq!(
      socket.send_slice(
        b"abcdef",
        InternetEndpoint {
          addr: SelectedAddress::UNSPECIFIED.into(),
          ..REMOTE_END
        }
      ),
      Err(SendError::Unaddressable)
    );
    assert_eq!(
      socket.send_slice(
        b"abcdef",
        InternetEndpoint {
          port: 0,
          ..REMOTE_END
        }
      ),
      Err(SendError::Unaddressable)
    );
    assert_eq!(socket.send_slice(b"abcdef", REMOTE_END), Ok(()));
  }

  #[test]
  fn test_send_with_source() {
    let mut socket = socket(buffer(0), buffer(1));

    assert_eq!(socket.bind(LOCAL_PORT), Ok(()));
    assert_eq!(
      socket.send_slice(b"abcdef", remote_metadata_with_local()),
      Ok(())
    );
  }

  #[test]
  fn test_send_dispatch_ip() {
    test_send_dispatch(Medium::Internet);
  }

  #[test]
  fn test_send_dispatch_ethernet() {
    test_send_dispatch(Medium::Ethernet);
  }

  fn test_send_dispatch(medium: Medium) {
    let (mut interface, _, _) = setup(medium);
    let cx = interface.context();
    let mut socket = socket(buffer(0), buffer(1));

    assert_eq!(socket.bind(LOCAL_END), Ok(()));

    assert!(socket.can_send());
    assert_eq!(
      socket.dispatch(cx, |_, _, _| unreachable!()),
      Ok::<_, ()>(())
    );

    assert_eq!(socket.send_slice(b"abcdef", REMOTE_END), Ok(()));
    assert_eq!(
      socket.send_slice(b"123456", REMOTE_END),
      Err(SendError::BufferFull)
    );
    assert!(!socket.can_send());

    assert_eq!(
      socket.dispatch(cx, |_, _, (ip_repr, udp_repr, payload)| {
        assert_eq!(ip_repr, LOCAL_IP_REPR);
        assert_eq!(udp_repr, LOCAL_UDP_REPR);
        assert_eq!(payload, PAYLOAD);
        Err(())
      }),
      Err(())
    );
    assert!(!socket.can_send());

    assert_eq!(
      socket.dispatch(cx, |_, _, (ip_repr, udp_repr, payload)| {
        assert_eq!(ip_repr, LOCAL_IP_REPR);
        assert_eq!(udp_repr, LOCAL_UDP_REPR);
        assert_eq!(payload, PAYLOAD);
        Ok::<_, ()>(())
      }),
      Ok(())
    );
    assert!(socket.can_send());
  }

  #[test]
  fn test_recv_process_ip() {
    test_recv_process(Medium::Internet);
  }

  #[test]
  fn test_recv_process_ethernet() {
    test_recv_process(Medium::Ethernet);
  }

  fn test_recv_process(medium: Medium) {
    let (mut interface, _, _) = setup(medium);
    let cx = interface.context();

    let mut socket = socket(buffer(1), buffer(0));

    assert_eq!(socket.bind(LOCAL_PORT), Ok(()));

    assert!(!socket.can_receive());
    assert_eq!(socket.receive(), Err(ReceiveError::Exhausted));

    assert!(socket.accepts(cx, &REMOTE_IP_REPR, &REMOTE_UDP_REPR));
    socket.process(
      cx,
      DevicePacketMetadata::default(),
      &REMOTE_IP_REPR,
      &REMOTE_UDP_REPR,
      PAYLOAD,
    );
    assert!(socket.can_receive());

    assert!(socket.accepts(cx, &REMOTE_IP_REPR, &REMOTE_UDP_REPR));
    socket.process(
      cx,
      DevicePacketMetadata::default(),
      &REMOTE_IP_REPR,
      &REMOTE_UDP_REPR,
      PAYLOAD,
    );

    assert_eq!(
      socket.receive(),
      Ok((
        ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
        remote_metadata_with_local()
      ))
    );
    assert!(!socket.can_receive());
  }

  #[test]
  fn test_peek_process_ip() {
    test_peek_process(Medium::Internet);
  }

  #[test]
  fn test_peek_process_ethernet() {
    test_peek_process(Medium::Ethernet);
  }

  fn test_peek_process(medium: Medium) {
    let (mut interface, _, _) = setup(medium);
    let cx = interface.context();

    let mut socket = socket(buffer(1), buffer(0));

    assert_eq!(socket.bind(LOCAL_PORT), Ok(()));

    assert_eq!(socket.peek(), Err(ReceiveError::Exhausted));

    socket.process(
      cx,
      DevicePacketMetadata::default(),
      &REMOTE_IP_REPR,
      &REMOTE_UDP_REPR,
      PAYLOAD,
    );
    assert_eq!(
      socket.peek(),
      Ok((
        ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
        &remote_metadata_with_local(),
      ))
    );
    assert_eq!(
      socket.receive(),
      Ok((
        ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
        remote_metadata_with_local(),
      ))
    );
    assert_eq!(socket.peek(), Err(ReceiveError::Exhausted));
  }

  #[test]
  fn test_recv_truncated_slice_ip() {
    test_recv_truncated_slice(Medium::Internet);
  }

  #[test]
  fn test_recv_truncated_slice_ethernet() {
    test_recv_truncated_slice(Medium::Ethernet);
  }

  fn test_recv_truncated_slice(medium: Medium) {
    let (mut interface, _, _) = setup(medium);
    let cx = interface.context();

    let mut socket = socket(buffer(1), buffer(0));

    assert_eq!(socket.bind(LOCAL_PORT), Ok(()));

    assert!(socket.accepts(cx, &REMOTE_IP_REPR, &REMOTE_UDP_REPR));
    socket.process(
      cx,
      DevicePacketMetadata::default(),
      &REMOTE_IP_REPR,
      &REMOTE_UDP_REPR,
      PAYLOAD,
    );

    let mut slice = [0; 4];
    assert_eq!(
      socket.receive_slice({
        let _explicit_part = &mut slice;
        let _explicit_slice: &mut [_] = _explicit_part;
        _explicit_slice
      }),
      Err(ReceiveError::Truncated)
    );
  }

  #[test]
  fn test_peek_truncated_slice_ip() {
    test_peek_truncated_slice(Medium::Internet);
  }

  #[test]
  fn test_peek_truncated_slice_ethernet() {
    test_peek_truncated_slice(Medium::Ethernet);
  }

  fn test_peek_truncated_slice(medium: Medium) {
    let (mut interface, _, _) = setup(medium);
    let cx = interface.context();

    let mut socket = socket(buffer(1), buffer(0));

    assert_eq!(socket.bind(LOCAL_PORT), Ok(()));

    socket.process(
      cx,
      DevicePacketMetadata::default(),
      &REMOTE_IP_REPR,
      &REMOTE_UDP_REPR,
      PAYLOAD,
    );

    let mut slice = [0; 4];
    assert_eq!(
      socket.peek_slice({
        let _explicit_part = &mut slice;
        let _explicit_slice: &mut [_] = _explicit_part;
        _explicit_slice
      }),
      Err(ReceiveError::Truncated)
    );
    assert_eq!(
      socket.receive_slice({
        let _explicit_part = &mut slice;
        let _explicit_slice: &mut [_] = _explicit_part;
        _explicit_slice
      }),
      Err(ReceiveError::Truncated)
    );
    assert_eq!(
      socket.peek_slice({
        let _explicit_part = &mut slice;
        let _explicit_slice: &mut [_] = _explicit_part;
        _explicit_slice
      }),
      Err(ReceiveError::Exhausted)
    );
  }

  #[test]
  fn test_set_hop_limit_ip() {
    test_set_hop_limit(Medium::Internet);
  }

  #[test]
  fn test_set_hop_limit_ethernet() {
    test_set_hop_limit(Medium::Ethernet);
  }

  fn test_set_hop_limit(medium: Medium) {
    let (mut interface, _, _) = setup(medium);
    let cx = interface.context();

    let mut s = socket(buffer(0), buffer(1));

    assert_eq!(s.bind(LOCAL_END), Ok(()));

    s.set_hop_limit(Some(0x2a));
    assert_eq!(s.send_slice(b"abcdef", REMOTE_END), Ok(()));
    assert_eq!(
      s.dispatch(cx, |_, _, (ip_repr, _, _)| {
        assert_eq!(
          ip_repr,
          InternetRepresentationIpvX(IpvXRepresentation {
            src_addr: LOCAL_ADDR,
            dst_addr: REMOTE_ADDR,
            next_header: InternetProtocol::UserDatagramProtocol,
            payload_len: ::core::primitive::usize::wrapping_add(8, 6),
            hop_limit: 0x2a,
          })
        );
        Ok::<_, ()>(())
      }),
      Ok(())
    );
  }

  #[test]
  fn test_doesnt_accept_wrong_port_ip() {
    test_doesnt_accept_wrong_port(Medium::Internet);
  }

  #[test]
  fn test_doesnt_accept_wrong_port_ethernet() {
    test_doesnt_accept_wrong_port(Medium::Ethernet);
  }

  fn test_doesnt_accept_wrong_port(medium: Medium) {
    let (mut interface, _, _) = setup(medium);
    let cx = interface.context();

    let mut socket = socket(buffer(1), buffer(0));

    assert_eq!(socket.bind(LOCAL_PORT), Ok(()));

    let mut udp_repr = REMOTE_UDP_REPR;
    assert!(socket.accepts(cx, &REMOTE_IP_REPR, &udp_repr));
    udp_repr.dst_port += 1;
    assert!(!socket.accepts(cx, &REMOTE_IP_REPR, &udp_repr));
  }

  #[test]
  fn test_doesnt_accept_wrong_ip_ip() {
    test_doesnt_accept_wrong_ip(Medium::Internet);
  }

  #[test]
  fn test_doesnt_accept_wrong_ip_ethernet() {
    test_doesnt_accept_wrong_ip(Medium::Ethernet);
  }

  fn test_doesnt_accept_wrong_ip(medium: Medium) {
    let (mut interface, _, _) = setup(medium);
    let cx = interface.context();

    let mut port_bound_socket = socket(buffer(1), buffer(0));
    assert_eq!(port_bound_socket.bind(LOCAL_PORT), Ok(()));
    assert!(port_bound_socket.accepts(cx, &BAD_IP_REPR, &REMOTE_UDP_REPR));

    let mut ip_bound_socket = socket(buffer(1), buffer(0));
    assert_eq!(ip_bound_socket.bind(LOCAL_END), Ok(()));
    assert!(!ip_bound_socket.accepts(cx, &BAD_IP_REPR, &REMOTE_UDP_REPR));
  }

  #[test]
  fn test_send_large_packet() {
    let mut socket = socket(buffer(0), buffer(4));
    assert_eq!(socket.bind(LOCAL_END), Ok(()));

    let too_large = b"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdefx";
    assert_eq!(
      socket.send_slice(too_large, REMOTE_END),
      Err(SendError::BufferFull)
    );
    assert_eq!(
      socket.send_slice(
        &too_large[..::core::primitive::usize::wrapping_mul(16, 4)],
        REMOTE_END
      ),
      Ok(())
    );
  }

  #[test]
  fn test_process_empty_payload_ip() {
    test_process_empty_payload(Medium::Internet);
  }

  #[test]
  fn test_process_empty_payload_ethernet() {
    test_process_empty_payload(Medium::Ethernet);
  }

  fn test_process_empty_payload(medium: Medium) {
    let meta = Box::leak(Box::new([PacketMetadata::EMPTY]));
    let recv_buffer = PacketBuffer::new(
      {
        let _explicit_part = &mut *meta;
        let _explicit_slice: &mut [_] = _explicit_part;
        _explicit_slice
      },
      vec![],
    );
    let mut socket = socket(recv_buffer, buffer(0));

    let (mut interface, _, _) = setup(medium);
    let cx = interface.context();

    assert_eq!(socket.bind(LOCAL_PORT), Ok(()));

    let repr = UserDatagramProtocolRepresentation {
      src_port: REMOTE_PORT,
      dst_port: LOCAL_PORT,
    };
    socket.process(
      cx,
      DevicePacketMetadata::default(),
      &REMOTE_IP_REPR,
      &repr,
      &[],
    );
    assert_eq!(
      socket.receive(),
      Ok((&[][..], remote_metadata_with_local()))
    );
  }

  #[test]
  fn test_closing() {
    let meta = Box::leak(Box::new([PacketMetadata::EMPTY]));
    let recv_buffer = PacketBuffer::new(
      {
        let _explicit_part = &mut *meta;
        let _explicit_slice: &mut [_] = _explicit_part;
        _explicit_slice
      },
      vec![],
    );
    let mut socket = socket(recv_buffer, buffer(0));
    assert_eq!(socket.bind(LOCAL_PORT), Ok(()));

    assert!(socket.is_open());
    socket.close();
    assert!(!socket.is_open());
  }
}
