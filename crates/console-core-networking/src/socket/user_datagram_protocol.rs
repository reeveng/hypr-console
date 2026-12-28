use core::cmp::min;

use crate::device::DevicePacketMetadata;
use crate::interface::Context;
use crate::socket::PollAt;
use crate::storage::Empty;
use crate::wire::{
  InternetAddress, InternetEndpoint, InternetListenEndpoint, InternetProtocol,
  InternetRepresentation, UserDatagramProtocolRepresentation,
};

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct UserDatagramProtocolMetadata {
  pub endpoint: InternetEndpoint,
  pub local_address: Option<InternetAddress>,
  pub meta: DevicePacketMetadata,
}

impl<T: Into<InternetEndpoint>> From<T> for UserDatagramProtocolMetadata {
  fn from(value: T) -> Self {
    Self {
      endpoint: Into::<crate::wire::InternetEndpoint>::into(value),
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

pub type PacketMetadata = crate::storage::PacketMetadata<UserDatagramProtocolMetadata>;

pub type PacketBuffer<'a> = crate::storage::PacketBuffer<'a, UserDatagramProtocolMetadata>;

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

#[derive(Debug)]
pub struct Socket<'a> {
  endpoint: InternetListenEndpoint,
  rx_buffer: PacketBuffer<'a>,
  tx_buffer: PacketBuffer<'a>,
  hop_limit: Option<u8>,
}

impl<'a> Socket<'a> {
  pub fn new(
    rx_buffer: PacketBuffer<'a>,
    tx_buffer: PacketBuffer<'a>,
  ) -> core::result::Result<Socket<'a>, console_core_never::Never> {
    Ok(Socket {
      endpoint: InternetListenEndpoint::default(),
      rx_buffer,
      tx_buffer,
      hop_limit: None,
    })
  }

  #[inline]
  pub fn endpoint(
    &self,
  ) -> core::result::Result<InternetListenEndpoint, console_core_never::Never> {
    Ok(self.endpoint)
  }

  pub fn hop_limit(&self) -> core::result::Result<Option<u8>, console_core_never::Never> {
    Ok(self.hop_limit)
  }

  pub fn set_hop_limit(
    &mut self,
    hop_limit: Option<u8>,
  ) -> Result<(), crate::socket::ZeroHopLimit> {
    match hop_limit {
      Some(0) => Err(crate::socket::ZeroHopLimit),
      None | Some(1..) => {
        self.hop_limit = hop_limit;
        Ok(())
      }
    }
  }

  pub fn bind<T: Into<InternetListenEndpoint>>(&mut self, endpoint: T) -> Result<(), BindError> {
    let endpoint_2 = Into::<crate::wire::InternetListenEndpoint>::into(endpoint);

    match endpoint_2.port {
      0 => {
        return Err(BindError::Unaddressable);
      }
      _ => {}
    }

    {
      let Ok(is_open) = self.is_open();

      match is_open {
        crate::explicit_answers::Openness::Open => {
          return Err(BindError::InvalidState);
        }
        crate::explicit_answers::Openness::Closed => {}
      }
    }

    self.endpoint = endpoint_2;

    Ok(())
  }

  pub fn close(&mut self) -> core::result::Result<(), console_core_never::Never> {
    {
      self.endpoint = InternetListenEndpoint::default();

      let Ok(()) = self.tx_buffer.reset();
      let Ok(()) = self.rx_buffer.reset();
    };

    Ok(())
  }

  #[inline]
  pub fn is_open(
    &self,
  ) -> core::result::Result<crate::explicit_answers::Openness, console_core_never::Never> {
    Ok(crate::explicit_answers::Openness::from(
      self.endpoint.port != 0,
    ))
  }

  #[inline]
  pub fn can_send(
    &self,
  ) -> core::result::Result<crate::explicit_answers::SendReadiness, console_core_never::Never> {
    let Ok(is_full) = self.tx_buffer.is_full();

    Ok(crate::explicit_answers::SendReadiness::from(!matches!(
      is_full,
      crate::explicit_answers::Fullness::Full
    )))
  }

  #[inline]
  pub fn can_receive(
    &self,
  ) -> core::result::Result<crate::explicit_answers::ReceiveReadiness, console_core_never::Never>
  {
    let Ok(is_empty) = self.rx_buffer.is_empty();

    Ok(crate::explicit_answers::ReceiveReadiness::from(!matches!(
      is_empty,
      crate::explicit_answers::Emptiness::Empty
    )))
  }

  #[inline]
  pub fn packet_recv_capacity(&self) -> core::result::Result<u32, console_core_never::Never> {
    self.rx_buffer.packet_capacity()
  }

  #[inline]
  pub fn packet_send_capacity(&self) -> core::result::Result<u32, console_core_never::Never> {
    self.tx_buffer.packet_capacity()
  }

  #[inline]
  pub fn payload_recv_capacity(&self) -> core::result::Result<u32, console_core_never::Never> {
    self.rx_buffer.payload_capacity()
  }

  #[inline]
  pub fn payload_send_capacity(&self) -> core::result::Result<u32, console_core_never::Never> {
    self.tx_buffer.payload_capacity()
  }

  pub fn send(
    &mut self,
    size: u32,
    packet: impl Into<UserDatagramProtocolMetadata>,
  ) -> Result<&mut [u8], SendError> {
    let meta = Into::<UserDatagramProtocolMetadata>::into(packet);

    match self.endpoint.port {
      0 => {
        return Err(SendError::Unaddressable);
      }
      _ => {}
    }

    {
      let Ok(is_unspecified) = meta.endpoint.addr.is_unspecified();

      match is_unspecified {
        crate::explicit_answers::Specification::Unspecified => {
          return Err(SendError::Unaddressable);
        }
        crate::explicit_answers::Specification::Specified => {}
      }
    }

    self.send_meta(size, meta)
  }

  fn send_meta(
    &mut self,
    size: u32,
    meta: UserDatagramProtocolMetadata,
  ) -> Result<&mut [u8], SendError> {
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

  pub fn send_with<F>(
    &mut self,
    max_size: u32,
    packet: impl Into<UserDatagramProtocolMetadata>,
    f: F,
  ) -> Result<u32, SendError>
  where
    F: FnOnce(&mut [u8]) -> u32,
  {
    let meta = Into::<UserDatagramProtocolMetadata>::into(packet);

    match self.endpoint.port {
      0 => {
        return Err(SendError::Unaddressable);
      }
      _ => {}
    }

    Self::send_is_unspecified(meta)?;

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

  fn send_is_unspecified(meta: UserDatagramProtocolMetadata) -> Result<(), SendError> {
    {
      let Ok(is_unspecified) = meta.endpoint.addr.is_unspecified();

      match is_unspecified {
        crate::explicit_answers::Specification::Unspecified => {
          return Err(SendError::Unaddressable);
        }
        crate::explicit_answers::Specification::Specified => {}
      }
    }

    match meta.endpoint.port {
      0 => {
        return Err(SendError::Unaddressable);
      }
      _ => {}
    }

    Ok(())
  }

  pub fn send_slice(
    &mut self,
    data: &[u8],
    meta: impl Into<UserDatagramProtocolMetadata>,
  ) -> Result<(), SendError> {
    let Ok(length) = console_core_number_conversion::fitted::<_, u32>(data.len());
    let buffer = self.send(length, meta)?;
    let Ok(()) = crate::slice_storage::copy(buffer, data);
    Ok(())
  }

  pub fn receive(&mut self) -> Result<(&[u8], UserDatagramProtocolMetadata), ReceiveError> {
    let (remote_endpoint, payload_buf) = self
      .rx_buffer
      .dequeue()
      .map_err(|_| ReceiveError::Exhausted)?;

    net_trace!(
      "user_datagram_protocol:{}:{}: receive {} buffered octets",
      self.endpoint,
      remote_endpoint.endpoint,
      {
        let Ok(length) = console_core_number_conversion::fitted::<_, u32>(payload_buf.len());
        length
      }
    );
    Ok((payload_buf, remote_endpoint))
  }

  pub fn receive_slice(
    &mut self,
    data: &mut [u8],
  ) -> Result<(u32, UserDatagramProtocolMetadata), ReceiveError> {
    let (buffer, endpoint) = self.receive().map_err(|_| ReceiveError::Exhausted)?;

    match ({
      let Ok(length) = console_core_number_conversion::fitted::<_, u32>(data.len());
      length
    })
    .cmp(
      &({
        let Ok(length) = console_core_number_conversion::fitted::<_, u32>(buffer.len());
        length
      }),
    ) {
      core::cmp::Ordering::Less => {
        return Err(ReceiveError::Truncated);
      }
      core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => {}
    }

    let length = min(
      {
        let Ok(length) = console_core_number_conversion::fitted::<_, u32>(data.len());
        length
      },
      {
        let Ok(length) = console_core_number_conversion::fitted::<_, u32>(buffer.len());
        length
      },
    );
    let Ok(()) = crate::slice_storage::copy(
      {
        let Ok(part) = crate::slice_storage::region_mut(data, ..length);
        part
      },
      {
        let Ok(part) = crate::slice_storage::region(buffer, ..length);
        part
      },
    );
    Ok((length, endpoint))
  }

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
          {
            let Ok(length) = console_core_number_conversion::fitted::<_, u32>(payload_buf.len());
            length
          }
        );
        (payload_buf, remote_endpoint)
      })
  }

  pub fn peek_slice(
    &mut self,
    data: &mut [u8],
  ) -> Result<(u32, &UserDatagramProtocolMetadata), ReceiveError> {
    let (buffer, endpoint) = self.peek()?;

    match ({
      let Ok(length) = console_core_number_conversion::fitted::<_, u32>(data.len());
      length
    })
    .cmp(
      &({
        let Ok(length) = console_core_number_conversion::fitted::<_, u32>(buffer.len());
        length
      }),
    ) {
      core::cmp::Ordering::Less => {
        return Err(ReceiveError::Truncated);
      }
      core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => {}
    }

    let length = min(
      {
        let Ok(length) = console_core_number_conversion::fitted::<_, u32>(data.len());
        length
      },
      {
        let Ok(length) = console_core_number_conversion::fitted::<_, u32>(buffer.len());
        length
      },
    );
    let Ok(()) = crate::slice_storage::copy(
      {
        let Ok(part) = crate::slice_storage::region_mut(data, ..length);
        part
      },
      {
        let Ok(part) = crate::slice_storage::region(buffer, ..length);
        part
      },
    );
    Ok((length, endpoint))
  }

  pub fn send_queue(&self) -> core::result::Result<u32, console_core_never::Never> {
    self.tx_buffer.payload_bytes_count()
  }

  pub fn receive_queue(&self) -> core::result::Result<u32, console_core_never::Never> {
    self.rx_buffer.payload_bytes_count()
  }

  pub(crate) fn accepts(
    &self,
    cx: &mut Context,
    ip_repr: &InternetRepresentation,
    repr: &UserDatagramProtocolRepresentation,
  ) -> core::result::Result<crate::explicit_answers::Acceptance, console_core_never::Never> {
    match self.endpoint.port.cmp(&repr.dst_port) {
      core::cmp::Ordering::Less | core::cmp::Ordering::Greater => {
        return Ok(crate::explicit_answers::Acceptance::Rejected);
      }
      core::cmp::Ordering::Equal => {}
    }

    self.accepts_addr(cx, ip_repr)
  }

  fn accepts_addr(
    &self,
    cx: &mut Context,
    ip_repr: &InternetRepresentation,
  ) -> core::result::Result<crate::explicit_answers::Acceptance, console_core_never::Never> {
    use crate::explicit_answers::{Acceptance, Broadcast, Multicast};

    let Ok(destination) = ip_repr.dst_addr();

    match self.endpoint.addr {
      None => return Ok(Acceptance::Accepted),
      Some(bound) => match bound.cmp(&destination) {
        core::cmp::Ordering::Equal => return Ok(Acceptance::Accepted),
        core::cmp::Ordering::Less | core::cmp::Ordering::Greater => {}
      },
    }

    let Ok(broadcast) = cx.is_broadcast(&destination);
    let Ok(multicast) = destination.is_multicast();

    Ok(match (broadcast, multicast) {
      (Broadcast::Other, Multicast::Other) => Acceptance::Rejected,
      _ => Acceptance::Accepted,
    })
  }

  pub(crate) fn process(
    &mut self,
    _cx: &mut Context,
    meta: DevicePacketMetadata,
    ip_repr: &InternetRepresentation,
    repr: &UserDatagramProtocolRepresentation,
    payload: &[u8],
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let size = {
        let Ok(length) = console_core_number_conversion::fitted::<_, u32>(payload.len());
        length
      };

      let Ok(addr) = ip_repr.src_addr();
      let remote_endpoint = InternetEndpoint {
        addr,
        port: repr.src_port,
      };

      net_trace!(
        "user_datagram_protocol:{}:{}: receiving {} octets",
        self.endpoint,
        remote_endpoint,
        size
      );

      let Ok(dst_addr) = ip_repr.dst_addr();
      let metadata = UserDatagramProtocolMetadata {
        endpoint: remote_endpoint,
        local_address: Some(dst_addr),
        meta,
      };

      match self.rx_buffer.enqueue(size, metadata) {
        Ok(buf) => {
          let Ok(()) = crate::slice_storage::copy(buf, payload);
        }
        Err(crate::storage::Full) => net_trace!(
          "user_datagram_protocol:{}:{}: buffer full, dropped incoming packet",
          self.endpoint,
          remote_endpoint
        ),
      }
    };

    Ok(())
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
      Some(option_value) => option_value,
      None => 64,
    };

    let res = self.tx_buffer.dequeue_with(move |packet_meta, payload_buf| {
      let src_addr = match packet_meta.local_address {
        Some(s) => s,
        None => match endpoint.addr {
          Some(addr) => addr,
          None => {
              let Ok(source_address) = cx.get_source_address(&packet_meta.endpoint.addr);

              match source_address {
                Some(addr) => addr,
                None => {
                  net_trace!(
                    "user_datagram_protocol:{}:{}: cannot find suitable source address, dropping.",
                    endpoint,
                    packet_meta.endpoint
                  );
                  return Ok(());
                }
              }
          }
        },
      };

      net_trace!(
        "user_datagram_protocol:{}:{}: sending {} octets",
        endpoint,
        packet_meta.endpoint,
        {let Ok(length) = console_core_number_conversion::fitted::<_, u32>(payload_buf.len());length}
      );

      let repr = UserDatagramProtocolRepresentation {
        src_port: endpoint.port,
        dst_port: packet_meta.endpoint.port,
      };
      let Ok(header_len) = repr.header_len();
      let ip_repr=match InternetRepresentation::new(
        src_addr,
        packet_meta.endpoint.addr,
        InternetProtocol::UserDatagramProtocol,
        header_len.wrapping_add({let Ok(length) = console_core_number_conversion::fitted::<_, u32>(payload_buf.len());length}),
        hop_limit,
      ){Ok(value)=>value,Err(crate::wire::Error)=>{net_debug!("Mismatched IP address families");return Ok(())}};

      emit(cx, packet_meta.meta, (ip_repr, repr, payload_buf))
    });

    match res {
      Err(Empty) => Ok(()),
      Ok(Err(e)) => Err(e),
      Ok(Ok(())) => Ok(()),
    }
  }

  pub(crate) fn poll_at(
    &self,
    _cx: &mut Context,
  ) -> core::result::Result<PollAt, console_core_never::Never> {
    let Ok(is_empty) = self.tx_buffer.is_empty();

    Ok(match is_empty {
      crate::explicit_answers::Emptiness::Empty => PollAt::Ingress,
      crate::explicit_answers::Emptiness::NonEmpty => PollAt::Now,
    })
  }
}

#[cfg(test)]
mod test {
  use super::*;
  use crate::wire::{InternetRepresentation, UserDatagramProtocolRepresentation};
  use console_core_arithmetic::WithinLimitsMultiply;

  use crate::device::Medium;
  use crate::tests::setup;

  fn buffer(
    packets: u32,
  ) -> core::result::Result<PacketBuffer<'static>, console_core_never::Never> {
    let Ok(packet_buffer) = PacketBuffer::new(
      (0..packets)
        .map(|_| PacketMetadata::EMPTY)
        .collect::<Vec<_>>(),
      vec![
        0;
        {
          let Ok(native) =
            console_core_number_conversion::index(16_u32.within_limits_multiply(packets));
          native
        }
        .min(65535)
      ],
    );

    Ok(packet_buffer)
  }

  fn socket(
    rx_buffer: PacketBuffer<'static>,
    tx_buffer: PacketBuffer<'static>,
  ) -> core::result::Result<Socket<'static>, console_core_never::Never> {
    Socket::new(rx_buffer, tx_buffer)
  }

  const LOCAL_PORT: u16 = 53;
  const REMOTE_PORT: u16 = 49500;

  const LOCAL_ADDR: crate::wire::InternetProtocolVersion4Address =
    crate::wire::InternetProtocolVersion4Address::new(192, 168, 1, 1);
  const REMOTE_ADDR: crate::wire::InternetProtocolVersion4Address =
    crate::wire::InternetProtocolVersion4Address::new(192, 168, 1, 2);
  const OTHER_ADDR: crate::wire::InternetProtocolVersion4Address =
    crate::wire::InternetProtocolVersion4Address::new(192, 168, 1, 3);

  const LOCAL_END: InternetEndpoint = InternetEndpoint {
    addr: InternetAddress::InternetProtocolVersion4(LOCAL_ADDR),
    port: LOCAL_PORT,
  };
  const REMOTE_END: InternetEndpoint = InternetEndpoint {
    addr: InternetAddress::InternetProtocolVersion4(REMOTE_ADDR),
    port: REMOTE_PORT,
  };

  fn remote_metadata_with_local()
  -> core::result::Result<UserDatagramProtocolMetadata, console_core_never::Never> {
    Ok(UserDatagramProtocolMetadata {
        local_address: Some(Into::<crate::wire::InternetAddress>::into(LOCAL_ADDR)),
        ..<crate::socket::user_datagram_protocol::UserDatagramProtocolMetadata as ::core::convert::From<crate::wire::InternetEndpoint>>::from(REMOTE_END)
      })
  }

  pub const LOCAL_IP_REPR: InternetRepresentation =
    InternetRepresentation::InternetProtocolVersion4(
      crate::wire::InternetProtocolVersion4Representation {
        src_addr: LOCAL_ADDR,
        dst_addr: REMOTE_ADDR,
        next_header: InternetProtocol::UserDatagramProtocol,
        payload_len: 8 + 6,
        hop_limit: 64,
      },
    );

  pub const REMOTE_IP_REPR: InternetRepresentation =
    InternetRepresentation::InternetProtocolVersion4(
      crate::wire::InternetProtocolVersion4Representation {
        src_addr: REMOTE_ADDR,
        dst_addr: LOCAL_ADDR,
        next_header: InternetProtocol::UserDatagramProtocol,
        payload_len: 8 + 6,
        hop_limit: 64,
      },
    );

  pub const BAD_IP_REPR: InternetRepresentation =
    InternetRepresentation::InternetProtocolVersion4(
      crate::wire::InternetProtocolVersion4Representation {
        src_addr: REMOTE_ADDR,
        dst_addr: OTHER_ADDR,
        next_header: InternetProtocol::UserDatagramProtocol,
        payload_len: 8 + 6,
        hop_limit: 64,
      },
    );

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
    let Ok(mut socket) = socket(
      {
        let Ok(explicit_value) = buffer(0);
        explicit_value
      },
      {
        let Ok(explicit_value) = buffer(0);
        explicit_value
      },
    );
    assert_eq!(socket.bind(0), Err(BindError::Unaddressable));
  }

  #[test]
  fn test_bind_twice() {
    let Ok(mut socket) = socket(
      {
        let Ok(explicit_value) = buffer(0);
        explicit_value
      },
      {
        let Ok(explicit_value) = buffer(0);
        explicit_value
      },
    );
    assert_eq!(socket.bind(1), Ok(()));
    assert_eq!(socket.bind(2), Err(BindError::InvalidState));
  }

  #[test]
  fn test_set_hop_limit_zero() {
    let Ok(mut s) = socket(
      {
        let Ok(explicit_value) = buffer(0);
        explicit_value
      },
      {
        let Ok(explicit_value) = buffer(1);
        explicit_value
      },
    );
    assert_eq!(s.set_hop_limit(Some(0)), Err(crate::socket::ZeroHopLimit));
    assert_eq!(s.hop_limit(), Ok(None));
  }

  #[test]
  fn test_send_unaddressable() {
    let Ok(mut socket) = socket(
      {
        let Ok(explicit_value) = buffer(0);
        explicit_value
      },
      {
        let Ok(explicit_value) = buffer(1);
        explicit_value
      },
    );

    assert_eq!(
      socket.send_slice(b"abcdef", REMOTE_END),
      Err(SendError::Unaddressable)
    );
    assert_eq!(socket.bind(LOCAL_PORT), Ok(()));
    assert_eq!(
      socket.send_slice(
        b"abcdef",
        InternetEndpoint {
          addr: Into::<crate::wire::InternetAddress>::into(
            crate::wire::InternetProtocolVersion4Address::UNSPECIFIED
          ),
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
    let Ok(mut socket) = socket(
      {
        let Ok(explicit_value) = buffer(0);
        explicit_value
      },
      {
        let Ok(explicit_value) = buffer(1);
        explicit_value
      },
    );

    assert_eq!(socket.bind(LOCAL_PORT), Ok(()));
    assert_eq!(
      socket.send_slice(b"abcdef", {
        let Ok(explicit_value) = remote_metadata_with_local();
        explicit_value
      }),
      Ok(())
    );
  }

  #[test]
  fn test_send_dispatch_ip() {
    let Ok(()) = test_send_dispatch(Medium::Internet);
  }

  #[test]
  fn test_send_dispatch_ethernet() {
    let Ok(()) = test_send_dispatch(Medium::Ethernet);
  }

  fn test_send_dispatch(medium: Medium) -> core::result::Result<(), console_core_never::Never> {
    {
      let Ok((mut interface, _, _)) = setup(medium);
      let Ok(cx) = interface.context();
      let Ok(mut socket) = socket(
        {
          let Ok(explicit_value) = buffer(0);
          explicit_value
        },
        {
          let Ok(explicit_value) = buffer(1);
          explicit_value
        },
      );

      assert_eq!(socket.bind(LOCAL_END), Ok(()));

      let Ok(can_send) = socket.can_send();
      assert!(matches!(
        can_send,
        crate::explicit_answers::SendReadiness::Ready
      ));
      assert_eq!(socket.dispatch(cx, |_, _, _| Err(())), Ok::<_, ()>(()));

      assert_eq!(socket.send_slice(b"abcdef", REMOTE_END), Ok(()));
      assert_eq!(
        socket.send_slice(b"123456", REMOTE_END),
        Err(SendError::BufferFull)
      );
      let Ok(socket_can_send) = socket.can_send();
      assert!(!matches!(
        socket_can_send,
        crate::explicit_answers::SendReadiness::Ready
      ));

      assert_eq!(
        socket.dispatch(cx, |_, _, (ip_repr, udp_repr, payload)| {
          assert_eq!(ip_repr, LOCAL_IP_REPR);
          assert_eq!(udp_repr, LOCAL_UDP_REPR);
          assert_eq!(payload, PAYLOAD);
          Err(())
        }),
        Err(())
      );
      assert!(!matches!(
        {
          let Ok(explicit_value) = socket.can_send();
          explicit_value
        },
        crate::explicit_answers::SendReadiness::Ready
      ));

      assert_eq!(
        socket.dispatch(cx, |_, _, (ip_repr, udp_repr, payload)| {
          assert_eq!(ip_repr, LOCAL_IP_REPR);
          assert_eq!(udp_repr, LOCAL_UDP_REPR);
          assert_eq!(payload, PAYLOAD);
          Ok::<_, ()>(())
        }),
        Ok(())
      );
      assert!(matches!(
        {
          let Ok(explicit_value) = socket.can_send();
          explicit_value
        },
        crate::explicit_answers::SendReadiness::Ready
      ));
    };

    Ok(())
  }

  #[test]
  fn test_recv_process_ip() {
    let Ok(()) = test_recv_process(Medium::Internet);
  }

  #[test]
  fn test_recv_process_ethernet() {
    let Ok(()) = test_recv_process(Medium::Ethernet);
  }

  fn test_recv_process(medium: Medium) -> core::result::Result<(), console_core_never::Never> {
    {
      let Ok((mut interface, _, _)) = setup(medium);
      let Ok(cx) = interface.context();

      let Ok(mut socket) = socket(
        {
          let Ok(explicit_value) = buffer(1);
          explicit_value
        },
        {
          let Ok(explicit_value) = buffer(0);
          explicit_value
        },
      );

      assert_eq!(socket.bind(LOCAL_PORT), Ok(()));

      let Ok(can_receive) = socket.can_receive();
      assert!(!matches!(
        can_receive,
        crate::explicit_answers::ReceiveReadiness::Ready
      ));
      assert_eq!(socket.receive(), Err(ReceiveError::Exhausted));

      let Ok(accepts) = socket.accepts(cx, &REMOTE_IP_REPR, &REMOTE_UDP_REPR);
      assert!(matches!(
        accepts,
        crate::explicit_answers::Acceptance::Accepted
      ));
      let Ok(()) = socket.process(
        cx,
        DevicePacketMetadata::default(),
        &REMOTE_IP_REPR,
        &REMOTE_UDP_REPR,
        PAYLOAD,
      );
      let Ok(socket_can_receive) = socket.can_receive();
      assert!(matches!(
        socket_can_receive,
        crate::explicit_answers::ReceiveReadiness::Ready
      ));

      let Ok(socket_accepts) = socket.accepts(cx, &REMOTE_IP_REPR, &REMOTE_UDP_REPR);
      assert!(matches!(
        socket_accepts,
        crate::explicit_answers::Acceptance::Accepted
      ));
      let Ok(()) = socket.process(
        cx,
        DevicePacketMetadata::default(),
        &REMOTE_IP_REPR,
        &REMOTE_UDP_REPR,
        PAYLOAD,
      );

      assert_eq!(
        socket.receive(),
        Ok((b"abcdef".as_slice(), {
          let Ok(explicit_value) = remote_metadata_with_local();
          explicit_value
        }))
      );
      assert!(!matches!(
        {
          let Ok(explicit_value) = socket.can_receive();
          explicit_value
        },
        crate::explicit_answers::ReceiveReadiness::Ready
      ));
    };

    Ok(())
  }

  #[test]
  fn test_peek_process_ip() {
    let Ok(()) = test_peek_process(Medium::Internet);
  }

  #[test]
  fn test_peek_process_ethernet() {
    let Ok(()) = test_peek_process(Medium::Ethernet);
  }

  fn test_peek_process(medium: Medium) -> core::result::Result<(), console_core_never::Never> {
    {
      let Ok((mut interface, _, _)) = setup(medium);
      let Ok(cx) = interface.context();

      let Ok(mut socket) = socket(
        {
          let Ok(explicit_value) = buffer(1);
          explicit_value
        },
        {
          let Ok(explicit_value) = buffer(0);
          explicit_value
        },
      );

      assert_eq!(socket.bind(LOCAL_PORT), Ok(()));

      assert_eq!(socket.peek(), Err(ReceiveError::Exhausted));

      let Ok(()) = socket.process(
        cx,
        DevicePacketMetadata::default(),
        &REMOTE_IP_REPR,
        &REMOTE_UDP_REPR,
        PAYLOAD,
      );
      assert_eq!(
        socket.peek(),
        Ok((b"abcdef".as_slice(), &{
          let Ok(explicit_value) = remote_metadata_with_local();
          explicit_value
        },))
      );
      assert_eq!(
        socket.receive(),
        Ok((b"abcdef".as_slice(), {
          let Ok(explicit_value) = remote_metadata_with_local();
          explicit_value
        },))
      );
      assert_eq!(socket.peek(), Err(ReceiveError::Exhausted));
    };

    Ok(())
  }

  #[test]
  fn test_recv_truncated_slice_ip() {
    let Ok(()) = test_recv_truncated_slice(Medium::Internet);
  }

  #[test]
  fn test_recv_truncated_slice_ethernet() {
    let Ok(()) = test_recv_truncated_slice(Medium::Ethernet);
  }

  fn test_recv_truncated_slice(
    medium: Medium,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let Ok((mut interface, _, _)) = setup(medium);
      let Ok(cx) = interface.context();

      let Ok(mut socket) = socket(
        {
          let Ok(explicit_value) = buffer(1);
          explicit_value
        },
        {
          let Ok(explicit_value) = buffer(0);
          explicit_value
        },
      );

      assert_eq!(socket.bind(LOCAL_PORT), Ok(()));

      let Ok(accepts) = socket.accepts(cx, &REMOTE_IP_REPR, &REMOTE_UDP_REPR);
      assert!(matches!(
        accepts,
        crate::explicit_answers::Acceptance::Accepted
      ));
      let Ok(()) = socket.process(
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
    };

    Ok(())
  }

  #[test]
  fn test_peek_truncated_slice_ip() {
    let Ok(()) = test_peek_truncated_slice(Medium::Internet);
  }

  #[test]
  fn test_peek_truncated_slice_ethernet() {
    let Ok(()) = test_peek_truncated_slice(Medium::Ethernet);
  }

  fn test_peek_truncated_slice(
    medium: Medium,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let Ok((mut interface, _, _)) = setup(medium);
      let Ok(cx) = interface.context();

      let Ok(mut socket) = socket(
        {
          let Ok(explicit_value) = buffer(1);
          explicit_value
        },
        {
          let Ok(explicit_value) = buffer(0);
          explicit_value
        },
      );

      assert_eq!(socket.bind(LOCAL_PORT), Ok(()));

      let Ok(()) = socket.process(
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
    };

    Ok(())
  }

  #[test]
  fn test_set_hop_limit_ip() {
    let Ok(()) = test_set_hop_limit(Medium::Internet);
  }

  #[test]
  fn test_set_hop_limit_ethernet() {
    let Ok(()) = test_set_hop_limit(Medium::Ethernet);
  }

  fn test_set_hop_limit(medium: Medium) -> core::result::Result<(), console_core_never::Never> {
    {
      let Ok((mut interface, _, _)) = setup(medium);
      let Ok(cx) = interface.context();

      let Ok(mut s) = socket(
        {
          let Ok(explicit_value) = buffer(0);
          explicit_value
        },
        {
          let Ok(explicit_value) = buffer(1);
          explicit_value
        },
      );

      assert_eq!(s.bind(LOCAL_END), Ok(()));

      assert_eq!(s.set_hop_limit(Some(0x2a)), Ok(()));
      assert_eq!(s.send_slice(b"abcdef", REMOTE_END), Ok(()));
      assert_eq!(
        s.dispatch(cx, |_, _, (ip_repr, _, _)| {
          assert_eq!(
            ip_repr,
            InternetRepresentation::InternetProtocolVersion4(
              crate::wire::InternetProtocolVersion4Representation {
                src_addr: LOCAL_ADDR,
                dst_addr: REMOTE_ADDR,
                next_header: InternetProtocol::UserDatagramProtocol,
                payload_len: u32::wrapping_add(8, 6),
                hop_limit: 0x2a,
              }
            )
          );
          Ok::<_, ()>(())
        }),
        Ok(())
      );
    };

    Ok(())
  }

  #[test]
  fn test_doesnt_accept_wrong_port_ip() {
    let Ok(()) = test_doesnt_accept_wrong_port(Medium::Internet);
  }

  #[test]
  fn test_doesnt_accept_wrong_port_ethernet() {
    let Ok(()) = test_doesnt_accept_wrong_port(Medium::Ethernet);
  }

  fn test_doesnt_accept_wrong_port(
    medium: Medium,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let Ok((mut interface, _, _)) = setup(medium);
      let Ok(cx) = interface.context();

      let Ok(mut socket) = socket(
        {
          let Ok(explicit_value) = buffer(1);
          explicit_value
        },
        {
          let Ok(explicit_value) = buffer(0);
          explicit_value
        },
      );

      assert_eq!(socket.bind(LOCAL_PORT), Ok(()));

      let mut udp_repr = REMOTE_UDP_REPR;
      let Ok(accepts) = socket.accepts(cx, &REMOTE_IP_REPR, &udp_repr);
      assert!(matches!(
        accepts,
        crate::explicit_answers::Acceptance::Accepted
      ));

      {
        let (explicit_arithmetic_amount, explicit_arithmetic_place) = (1, &mut udp_repr.dst_port);
        *explicit_arithmetic_place =
          u16::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount)
      };

      let Ok(socket_accepts) = socket.accepts(cx, &REMOTE_IP_REPR, &udp_repr);
      assert!(!matches!(
        socket_accepts,
        crate::explicit_answers::Acceptance::Accepted
      ));
    };

    Ok(())
  }

  #[test]
  fn test_doesnt_accept_wrong_ip_ip() {
    let Ok(()) = test_doesnt_accept_wrong_ip(Medium::Internet);
  }

  #[test]
  fn test_doesnt_accept_wrong_ip_ethernet() {
    let Ok(()) = test_doesnt_accept_wrong_ip(Medium::Ethernet);
  }

  fn test_doesnt_accept_wrong_ip(
    medium: Medium,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let Ok((mut interface, _, _)) = setup(medium);
      let Ok(cx) = interface.context();

      let Ok(mut port_bound_socket) = socket(
        {
          let Ok(explicit_value) = buffer(1);
          explicit_value
        },
        {
          let Ok(explicit_value) = buffer(0);
          explicit_value
        },
      );
      assert_eq!(port_bound_socket.bind(LOCAL_PORT), Ok(()));
      let Ok(accepts) = port_bound_socket.accepts(cx, &BAD_IP_REPR, &REMOTE_UDP_REPR);
      assert!(matches!(
        accepts,
        crate::explicit_answers::Acceptance::Accepted
      ));

      let Ok(mut ip_bound_socket) = socket(
        {
          let Ok(explicit_value) = buffer(1);
          explicit_value
        },
        {
          let Ok(explicit_value) = buffer(0);
          explicit_value
        },
      );
      assert_eq!(ip_bound_socket.bind(LOCAL_END), Ok(()));
      let Ok(ip_bound_socket_accepts) =
        ip_bound_socket.accepts(cx, &BAD_IP_REPR, &REMOTE_UDP_REPR);
      assert!(!matches!(
        ip_bound_socket_accepts,
        crate::explicit_answers::Acceptance::Accepted
      ));
    };

    Ok(())
  }

  #[test]
  fn test_send_large_packet() {
    let Ok(mut socket) = socket(
      {
        let Ok(explicit_value) = buffer(0);
        explicit_value
      },
      {
        let Ok(explicit_value) = buffer(4);
        explicit_value
      },
    );
    assert_eq!(socket.bind(LOCAL_END), Ok(()));

    let too_large = b"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdefx";
    assert_eq!(
      socket.send_slice(too_large, REMOTE_END),
      Err(SendError::BufferFull)
    );
    assert_eq!(
      socket.send_slice(
        {
          let Ok(part) = crate::slice_storage::region(too_large, ..u32::wrapping_mul(16, 4));
          part
        },
        REMOTE_END
      ),
      Ok(())
    );
  }

  #[test]
  fn test_process_empty_payload_ip() {
    let Ok(()) = test_process_empty_payload(Medium::Internet);
  }

  #[test]
  fn test_process_empty_payload_ethernet() {
    let Ok(()) = test_process_empty_payload(Medium::Ethernet);
  }

  fn test_process_empty_payload(
    medium: Medium,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let Ok(recv_buffer) = PacketBuffer::new(vec![PacketMetadata::EMPTY], vec![]);
      let Ok(mut socket) = socket(recv_buffer, {
        let Ok(explicit_value) = buffer(0);
        explicit_value
      });

      let Ok((mut interface, _, _)) = setup(medium);
      let Ok(cx) = interface.context();

      assert_eq!(socket.bind(LOCAL_PORT), Ok(()));

      let repr = UserDatagramProtocolRepresentation {
        src_port: REMOTE_PORT,
        dst_port: LOCAL_PORT,
      };
      let Ok(()) = socket.process(
        cx,
        DevicePacketMetadata::default(),
        &REMOTE_IP_REPR,
        &repr,
        &[],
      );
      assert_eq!(
        socket.receive(),
        Ok(([].as_slice(), {
          let Ok(explicit_value) = remote_metadata_with_local();
          explicit_value
        }))
      );
    };

    Ok(())
  }

  #[test]
  fn test_closing() {
    let Ok(recv_buffer) = PacketBuffer::new(vec![PacketMetadata::EMPTY], vec![]);
    let Ok(mut socket) = socket(recv_buffer, {
      let Ok(explicit_value) = buffer(0);
      explicit_value
    });
    assert_eq!(socket.bind(LOCAL_PORT), Ok(()));

    let Ok(is_open) = socket.is_open();
    assert!(matches!(is_open, crate::explicit_answers::Openness::Open));
    let Ok(()) = socket.close();
    let Ok(socket_is_open) = socket.is_open();
    assert!(!matches!(
      socket_is_open,
      crate::explicit_answers::Openness::Open
    ));
  }
}
