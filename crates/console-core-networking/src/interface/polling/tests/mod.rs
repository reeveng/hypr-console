use console_core_arithmetic::WithinLimitsAdd;
mod internet_protocol_version_4;
mod internet_protocol_version_6;

use crate::tests::setup;

use super::*;

use crate::device::ChecksumCapabilities;
#[cfg(test)]
use crate::device::Loopback;
use crate::interface::Interface;
use crate::time::Instant;

fn fill_slice(s: &mut [u8], val: u8) -> core::result::Result<(), console_core_never::Never> {
  {
    for x in s.iter_mut() {
      *x = val
    }
  };

  Ok(())
}

#[derive(Debug, PartialEq)]
struct MockTxToken;

impl TransmitToken for MockTxToken {
  fn consume<R, F>(self, len: u32, f: F) -> R
  where
    F: FnOnce(&mut [u8]) -> R,
  {
    let mut junk = [0; 1536];
    let Ok(native) = console_core_number_conversion::index(len.min(1536));

    match junk.get_mut(..native) {
      Some(slot) => f(slot),
      None => f(&mut junk),
    }
  }
}

#[test]
#[cfg(test)]
fn rejects_mismatched_device_medium() {
  let Ok(mut device) = Loopback::new(Medium::Ethernet);
  let Ok(capacity) = Configuration::new(HardwareAddress::Internet);
  let open = Interface::new(capacity, Instant::ZERO);
  assert!(matches!(open.run(&mut device), Err(MediumMismatch)));
}

#[test]
fn test_handle_udp_broadcast_ip() {
  let result = test_handle_udp_broadcast(Medium::Internet);
  assert_eq!(result, Ok(()));
}

#[test]
fn test_handle_udp_broadcast_ethernet() {
  let result = test_handle_udp_broadcast(Medium::Ethernet);
  assert_eq!(result, Ok(()));
}

fn datagram_socket() -> Result<crate::socket::user_datagram_protocol::Socket<'static>, Never> {
  use crate::socket::user_datagram_protocol;
  let Ok(rx_buffer) = user_datagram_protocol::PacketBuffer::new(
    vec![user_datagram_protocol::PacketMetadata::EMPTY],
    vec![0; 15],
  );
  let Ok(tx_buffer) = user_datagram_protocol::PacketBuffer::new(
    vec![user_datagram_protocol::PacketMetadata::EMPTY],
    vec![0; 15],
  );

  let Ok(udp_socket) = user_datagram_protocol::Socket::new(rx_buffer, tx_buffer);

  Ok(udp_socket)
}

fn test_handle_udp_broadcast(medium: Medium) -> Result<(), crate::interface::SocketError> {
  {
    use crate::socket::user_datagram_protocol;

    static UDP_PAYLOAD: [u8; 5] = [0x48, 0x65, 0x6c, 0x6c, 0x6f];

    let Ok((mut interface, mut sockets, _device)) = setup(medium);

    let Ok(udp_socket) = datagram_socket();
    let mut udp_bytes = [0u8; 13];
    let Ok(mut packet) = UserDatagramProtocolPacket::new_unchecked(udp_bytes.as_mut_slice());

    let socket_handle = sockets.add(udp_socket)?;

    let src_ip = InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 1);

    let udp_repr = UserDatagramProtocolRepresentation {
      src_port: 67,
      dst_port: 68,
    };

    let Ok(header_len) = udp_repr.header_len();
    let ip_repr =
      InternetRepresentation::InternetProtocolVersion6(InternetProtocolVersion6Representation {
        src_addr: src_ip,
        dst_addr: IPV6_LINK_LOCAL_ALL_NODES,
        next_header: InternetProtocol::UserDatagramProtocol,
        payload_len: u32::wrapping_add(header_len, {
          let Ok(length) = console_core_number_conversion::fitted::<_, u32>(UDP_PAYLOAD.len());
          length
        }),
        hop_limit: 0x40,
      });
    let Ok(dst_addr) = ip_repr.dst_addr();

    let socket = sockets.get_mut::<user_datagram_protocol::Socket>(socket_handle)?;
    assert_eq!(socket.bind(68), Ok(()));
    let Ok(can_receive) = socket.can_receive();
    assert!(!matches!(
      can_receive,
      crate::explicit_answers::ReceiveReadiness::Ready
    ));
    let Ok(can_send) = socket.can_send();
    assert!(matches!(
      can_send,
      crate::explicit_answers::SendReadiness::Ready
    ));

    let Ok(()) = emit_broadcast_datagram(&udp_repr, &ip_repr, &mut packet, &UDP_PAYLOAD);
    let Ok(()) = deliver_broadcast(&mut interface, &mut sockets, ip_repr, packet);
    assert_broadcast_received(&mut sockets, socket_handle, dst_addr, src_ip, &UDP_PAYLOAD)?;
  };

  Ok(())
}

fn emit_broadcast_datagram(
  udp_repr: &UserDatagramProtocolRepresentation,
  ip_repr: &InternetRepresentation,
  packet: &mut UserDatagramProtocolPacket<&mut [u8]>,
  payload: &[u8],
) -> Result<(), Never> {
  let Ok(src_addr) = ip_repr.src_addr();
  let Ok(ip_repr_dst_addr) = ip_repr.dst_addr();
  udp_repr.emit(
    packet,
    &src_addr,
    &ip_repr_dst_addr,
    {
      let Ok(length) = console_core_number_conversion::fitted::<_, u32>(payload.len());
      length
    },
    |buf| {
      let Ok(()) = crate::slice_storage::copy(buf, payload);
    },
    &ChecksumCapabilities::default(),
  )
}

fn deliver_broadcast(
  interface: &mut Interface,
  sockets: &mut crate::interface::SocketSet,
  ip_repr: InternetRepresentation,
  packet: UserDatagramProtocolPacket<&mut [u8]>,
) -> Result<(), Never> {
  let Ok(process_udp) = interface.inner.process_udp(
    sockets,
    DevicePacketMetadata::default(),
    crate::explicit_answers::RawSocket::Unhandled,
    ip_repr,
    {
      let Ok(explicit_value) = packet.into_inner();
      explicit_value
    },
  );
  assert_eq!(process_udp, None);

  Ok(())
}

fn assert_broadcast_received(
  sockets: &mut crate::interface::SocketSet,
  socket_handle: crate::interface::SocketHandle,
  dst_addr: crate::wire::InternetAddress,
  src_ip: InternetProtocolVersion6Address,
  payload: &[u8],
) -> Result<(), crate::interface::SocketError> {
  use crate::socket::user_datagram_protocol;
  use crate::wire::InternetEndpoint;

  let bound_socket = sockets.get_mut::<user_datagram_protocol::Socket>(socket_handle)?;
  let Ok(socket_can_receive) = bound_socket.can_receive();
  assert!(matches!(
    socket_can_receive,
    crate::explicit_answers::ReceiveReadiness::Ready
  ));
  assert_eq!(
    bound_socket.receive(),
    Ok((
      payload,
      user_datagram_protocol::UserDatagramProtocolMetadata {
        local_address: Some(dst_addr),
        ..<crate::socket::user_datagram_protocol::UserDatagramProtocolMetadata as ::core::convert::From<crate::wire::InternetEndpoint>>::from({ let Ok(explicit_value) = InternetEndpoint::new(Into::<crate::wire::InternetAddress>::into(src_ip), 67); explicit_value })
      }
    ))
  );

  Ok(())
}

#[test]
pub fn tcp_not_accepted() {
  let Ok((mut interface, mut sockets, _)) = setup(Medium::Internet);
  let Ok(transmission_control_protocol) = incoming_syn();
  let Ok(size) = transmission_control_protocol.buffer_len();
  let Ok(native) = console_core_number_conversion::index(size);
  let mut tcp_bytes = vec![0u8; native.min(65535)];

  let Ok(mut transmission_control_protocol_packet) =
    TransmissionControlProtocolPacket::new_unchecked(&mut tcp_bytes);
  let Ok(()) = transmission_control_protocol.emit(
    &mut transmission_control_protocol_packet,
    &Into::<crate::wire::InternetAddress>::into(InternetProtocolVersion6Address::new(
      0xfe80, 0, 0, 0, 0, 0, 0, 2,
    )),
    &Into::<crate::wire::InternetAddress>::into(InternetProtocolVersion6Address::new(
      0xfe80, 0, 0, 0, 0, 0, 0, 1,
    )),
    &ChecksumCapabilities::default(),
  );

  let Ok(process_tcp) = interface.inner.process_tcp(
    &mut sockets,
    crate::explicit_answers::RawSocket::Unhandled,
    InternetRepresentation::InternetProtocolVersion6(InternetProtocolVersion6Representation {
      src_addr: InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 2),
      dst_addr: InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 1),
      next_header: InternetProtocol::TransmissionControlProtocol,

      payload_len: {
        let Ok(explicit_value) = transmission_control_protocol.buffer_len();
        explicit_value
      },

      hop_limit: 64,
    }),
    &tcp_bytes,
  );
  assert_eq!(
    process_tcp,
    Some({
      let Ok(explicit_value) = Packet::new_ipv6(
        InternetProtocolVersion6Representation {
          src_addr: InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 1),
          dst_addr: InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 2),
          next_header: InternetProtocol::TransmissionControlProtocol,
          payload_len: {
            let Ok(explicit_value) = transmission_control_protocol.buffer_len();
            explicit_value
          },
          hop_limit: 64,
        },
        InternetPayload::TransmissionControlProtocol(TransmissionControlProtocolRepresentation {
          src_port: 4243,
          dst_port: 4242,
          control: TransmissionControlProtocolControl::Rst,
          seq_number: TransmissionControlProtocolSeqNumber(0),
          ack_number: Some(TransmissionControlProtocolSeqNumber(-10000)),
          window_len: 0,
          window_scale: None,
          max_seg_size: None,
          sack_permitted: false,
          sack_ranges: [None, None, None],
          timestamp: None,
          payload: &[],
        }),
      );
      explicit_value
    })
  );
}

fn incoming_syn() -> Result<TransmissionControlProtocolRepresentation<'static>, Never> {
  let transmission_control_protocol = TransmissionControlProtocolRepresentation {
    src_port: 4242,
    dst_port: 4243,
    control: TransmissionControlProtocolControl::Syn,
    seq_number: TransmissionControlProtocolSeqNumber(-10001),
    ack_number: None,
    window_len: 256,
    window_scale: None,
    max_seg_size: None,
    sack_permitted: false,
    sack_ranges: [None, None, None],
    timestamp: None,
    payload: &[],
  };

  Ok(transmission_control_protocol)
}

#[test]
fn tcp_ignores_unspecified_destination() {
  let Ok((mut interface, mut sockets, _)) = setup(Medium::Internet);
  let Ok(transmission_control_protocol) = incoming_syn();
  let mut tcp_bytes = vec![
    0u8;
    {
      let Ok(native) = console_core_number_conversion::index({
        let Ok(explicit_value) = transmission_control_protocol.buffer_len();
        explicit_value
      });
      native
    }
    .min(65535)
  ];

  let Ok(()) = transmission_control_protocol.emit(
    &mut {
      let Ok(explicit_value) = TransmissionControlProtocolPacket::new_unchecked(&mut tcp_bytes);
      explicit_value
    },
    &Into::<crate::wire::InternetAddress>::into(InternetProtocolVersion6Address::new(
      0xfe80, 0, 0, 0, 0, 0, 0, 2,
    )),
    &Into::<crate::wire::InternetAddress>::into(InternetProtocolVersion6Address::UNSPECIFIED),
    &ChecksumCapabilities::default(),
  );

  let Ok(interface_process_tcp) = interface.inner.process_tcp(
    &mut sockets,
    crate::explicit_answers::RawSocket::Unhandled,
    InternetRepresentation::InternetProtocolVersion6(InternetProtocolVersion6Representation {
      src_addr: InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 2),
      dst_addr: InternetProtocolVersion6Address::UNSPECIFIED,
      next_header: InternetProtocol::TransmissionControlProtocol,

      payload_len: {
        let Ok(explicit_value) = transmission_control_protocol.buffer_len();
        explicit_value
      },

      hop_limit: 64,
    }),
    &tcp_bytes,
  );
  assert_eq!(interface_process_tcp, None,);
}

#[test]
pub fn tcp_listen_drops_unspecified_src() -> Result<(), crate::interface::SocketError> {
  use crate::socket::transmission_control_protocol;

  let Ok((mut interface, mut sockets, _)) = setup(Medium::Internet);

  let Ok(socket_buffer) = transmission_control_protocol::SocketBuffer::new(vec![0; 64]);
  let Ok(tcp_socket) = transmission_control_protocol::Socket::new(socket_buffer, {
    let Ok(explicit_value) = transmission_control_protocol::SocketBuffer::new(vec![0; 64]);
    explicit_value
  });
  let handle = sockets.add(tcp_socket)?;
  let socket = sockets.get_mut::<transmission_control_protocol::Socket>(handle)?;
  assert_eq!(socket.listen(1234), Ok(()));

  let transmission_control_protocol = TransmissionControlProtocolRepresentation {
    src_port: 65000,
    dst_port: 1234,
    control: TransmissionControlProtocolControl::Syn,
    seq_number: TransmissionControlProtocolSeqNumber(0),
    ack_number: None,
    window_len: 1024,
    window_scale: None,
    max_seg_size: Some(1460),
    sack_permitted: false,
    sack_ranges: [None, None, None],
    timestamp: None,
    payload: &[],
  };

  let mut tcp_bytes = vec![
    0u8;
    {
      let Ok(native) = console_core_number_conversion::index({
        let Ok(explicit_value) = transmission_control_protocol.buffer_len();
        explicit_value
      });
      native
    }
    .min(65535)
  ];

  let Ok(mut transmission_control_protocol_packet) =
    TransmissionControlProtocolPacket::new_unchecked(&mut tcp_bytes);
  let Ok(()) = transmission_control_protocol.emit(
    &mut transmission_control_protocol_packet,
    &Into::<crate::wire::InternetAddress>::into(InternetProtocolVersion4Address::UNSPECIFIED),
    &Into::<crate::wire::InternetAddress>::into(InternetProtocolVersion4Address::new(
      127, 0, 0, 1,
    )),
    &ChecksumCapabilities::default(),
  );

  let Ok(reply) = interface.inner.process_tcp(
    &mut sockets,
    crate::explicit_answers::RawSocket::Unhandled,
    InternetRepresentation::InternetProtocolVersion4(InternetProtocolVersion4Representation {
      src_addr: InternetProtocolVersion4Address::UNSPECIFIED,
      dst_addr: InternetProtocolVersion4Address::new(127, 0, 0, 1),
      next_header: InternetProtocol::TransmissionControlProtocol,

      payload_len: {
        let Ok(explicit_value) = transmission_control_protocol.buffer_len();
        explicit_value
      },

      hop_limit: 64,
    }),
    &tcp_bytes,
  );

  assert_eq!(reply, None);
  let listener = sockets.get_mut::<transmission_control_protocol::Socket>(handle)?;
  let Ok(is_listening) = listener.is_listening();
  assert!(matches!(
    is_listening,
    crate::explicit_answers::ListenerState::Accepting
  ));
  Ok(())
}

fn datagram_for_error(
  endpoints: (InternetAddress, InternetAddress),
  length: u32,
) -> Result<Vec<u8>, Never> {
  let udp = UserDatagramProtocolRepresentation {
    src_port: 67,
    dst_port: 68,
  };
  let Ok(header) = udp.header_len();
  let Ok(total) = console_core_number_conversion::index(header.within_limits_add(length));
  let mut bytes = vec![0xff; total.min(65535)];
  let Ok(mut packet) = UserDatagramProtocolPacket::new_unchecked(bytes.as_mut_slice());
  let (source, destination) = endpoints;
  let Ok(()) = udp.emit(
    &mut packet,
    &source,
    &destination,
    length,
    |buf| {
      let Ok(()) = fill_slice(buf, 0x2a);
    },
    &ChecksumCapabilities::default(),
  );
  Ok(bytes)
}
