mod internet_protocol_version_4;
mod internet_protocol_version_6;

#[allow(unused)]
use std::vec::Vec;

use crate::tests::setup;

use super::*;

use crate::device::ChecksumCapabilities;
#[cfg(test)]
use crate::device::Loopback;
use crate::interface::Interface;
use crate::time::Instant;

#[allow(unused)]
fn fill_slice(s: &mut [u8], val: u8) {
  for x in s.iter_mut() {
    *x = val
  }
}

#[allow(unused)]
fn recv_all(device: &mut crate::tests::TestingDevice, timestamp: Instant) -> Vec<Vec<u8>> {
  let mut pkts = Vec::new();

  for pkt in ::core::iter::from_fn(|| device.tx_queue.pop_front()) {
    pkts.push(pkt)
  }

  pkts
}

#[derive(Debug, PartialEq)]
struct MockTxToken;

impl TransmitToken for MockTxToken {
  fn consume<R, F>(self, len: usize, f: F) -> R
  where
    F: FnOnce(&mut [u8]) -> R,
  {
    let mut junk = [0; 1536];
    f(&mut junk[..len])
  }
}

#[test]
#[should_panic(expected = "The hardware address does not match the medium of the interface.")]
#[cfg(test)]
fn test_new_panic() {
  let mut device = Loopback::new(Medium::Ethernet);
  let capacity = Configuration::new(HardwareAddress::Internet);
  Interface::new(capacity, &mut device, Instant::ZERO);
}

#[test]
fn test_handle_udp_broadcast_ip() {
  test_handle_udp_broadcast(Medium::Internet);
}

#[test]
fn test_handle_udp_broadcast_ethernet() {
  test_handle_udp_broadcast(Medium::Ethernet);
}

fn test_handle_udp_broadcast(medium: Medium) {
  use crate::socket::user_datagram_protocol;
  use crate::wire::InternetEndpoint;

  static UDP_PAYLOAD: [u8; 5] = [0x48, 0x65, 0x6c, 0x6c, 0x6f];

  let (mut interface, mut sockets, _device) = setup(medium);

  let rx_buffer = user_datagram_protocol::PacketBuffer::new(
    vec![user_datagram_protocol::PacketMetadata::EMPTY],
    vec![0; 15],
  );
  let tx_buffer = user_datagram_protocol::PacketBuffer::new(
    vec![user_datagram_protocol::PacketMetadata::EMPTY],
    vec![0; 15],
  );

  let udp_socket = user_datagram_protocol::Socket::new(rx_buffer, tx_buffer);

  let mut udp_bytes = vec![0u8; 13];
  let mut packet = UserDatagramProtocolPacket::new_unchecked(&mut udp_bytes);

  let socket_handle = sockets.add(udp_socket);

  let src_ip = InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 1);

  let udp_repr = UserDatagramProtocolRepresentation {
    src_port: 67,
    dst_port: 68,
  };

  let ip_repr =
    InternetRepresentation::InternetProtocolVersion6(InternetProtocolVersion6Representation {
      src_addr: src_ip,
      dst_addr: IPV6_LINK_LOCAL_ALL_NODES,
      next_header: InternetProtocol::UserDatagramProtocol,
      payload_len: udp_repr.header_len() + UDP_PAYLOAD.len(),
      hop_limit: 0x40,
    });
  let dst_addr = ip_repr.dst_addr();

  let socket = sockets.get_mut::<user_datagram_protocol::Socket>(socket_handle);
  assert_eq!(socket.bind(68), Ok(()));
  assert!(!socket.can_receive());
  assert!(socket.can_send());

  udp_repr.emit(
    &mut packet,
    &ip_repr.src_addr(),
    &ip_repr.dst_addr(),
    UDP_PAYLOAD.len(),
    |buf| buf.copy_from_slice(&UDP_PAYLOAD),
    &ChecksumCapabilities::default(),
  );

  assert_eq!(
    interface.inner.process_udp(
      &mut sockets,
      DevicePacketMetadata::default(),
      false,
      ip_repr,
      packet.into_inner(),
    ),
    None
  );

  let socket = sockets.get_mut::<user_datagram_protocol::Socket>(socket_handle);
  assert!(socket.can_receive());
  assert_eq!(
    socket.receive(),
    Ok((
      ::core::convert::AsRef::<[_]>::as_ref(&UDP_PAYLOAD),
      user_datagram_protocol::UserDatagramProtocolMetadata {
        local_address: Some(dst_addr),
        ..<crate::socket::user_datagram_protocol::UserDatagramProtocolMetadata as ::core::convert::From<crate::wire::internet_protocol::Endpoint>>::from(InternetEndpoint::new(<_ as ::core::convert::Into<crate::wire::internet_protocol::Address>>::into(src_ip), 67))
      }
    ))
  );
}

#[test]
pub fn tcp_not_accepted() {
  let (mut interface, mut sockets, _) = setup(Medium::Internet);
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

  let mut tcp_bytes = vec![0u8; transmission_control_protocol.buffer_len()];

  transmission_control_protocol.emit(
    &mut TransmissionControlProtocolPacket::new_unchecked(&mut tcp_bytes),
    &InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 2).into(),
    &InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 1).into(),
    &ChecksumCapabilities::default(),
  );

  assert_eq!(
    interface.inner.process_tcp(
      &mut sockets,
      false,
      InternetRepresentation::InternetProtocolVersion6(InternetProtocolVersion6Representation {
        src_addr: InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 2),
        dst_addr: InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 1),
        next_header: InternetProtocol::TransmissionControlProtocol,
        payload_len: transmission_control_protocol.buffer_len(),
        hop_limit: 64,
      }),
      &tcp_bytes,
    ),
    Some(Packet::new_ipv6(
      InternetProtocolVersion6Representation {
        src_addr: InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 1),
        dst_addr: InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 2),
        next_header: InternetProtocol::TransmissionControlProtocol,
        payload_len: transmission_control_protocol.buffer_len(),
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
      })
    ))
  );

  transmission_control_protocol.emit(
    &mut TransmissionControlProtocolPacket::new_unchecked(&mut tcp_bytes),
    &InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 2).into(),
    &InternetProtocolVersion6Address::UNSPECIFIED.into(),
    &ChecksumCapabilities::default(),
  );

  assert_eq!(
    interface.inner.process_tcp(
      &mut sockets,
      false,
      InternetRepresentation::InternetProtocolVersion6(InternetProtocolVersion6Representation {
        src_addr: InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 2),
        dst_addr: InternetProtocolVersion6Address::UNSPECIFIED,
        next_header: InternetProtocol::TransmissionControlProtocol,
        payload_len: transmission_control_protocol.buffer_len(),
        hop_limit: 64,
      }),
      &tcp_bytes,
    ),
    None,
  );
}

#[test]
pub fn tcp_listen_drops_unspecified_src() {
  use crate::socket::transmission_control_protocol;

  let (mut interface, mut sockets, _) = setup(Medium::Internet);

  let tcp_socket = transmission_control_protocol::Socket::new(
    transmission_control_protocol::SocketBuffer::new(vec![0; 64]),
    transmission_control_protocol::SocketBuffer::new(vec![0; 64]),
  );
  let handle = sockets.add(tcp_socket);
  sockets
    .get_mut::<transmission_control_protocol::Socket>(handle)
    .listen(1234)
    .unwrap();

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

  let mut tcp_bytes = vec![0u8; transmission_control_protocol.buffer_len()];
  transmission_control_protocol.emit(
    &mut TransmissionControlProtocolPacket::new_unchecked(&mut tcp_bytes),
    &InternetProtocolVersion4Address::UNSPECIFIED.into(),
    &InternetProtocolVersion4Address::new(127, 0, 0, 1).into(),
    &ChecksumCapabilities::default(),
  );

  let reply = interface.inner.process_tcp(
    &mut sockets,
    false,
    InternetRepresentation::InternetProtocolVersion4(InternetProtocolVersion4Representation {
      src_addr: InternetProtocolVersion4Address::UNSPECIFIED,
      dst_addr: InternetProtocolVersion4Address::new(127, 0, 0, 1),
      next_header: InternetProtocol::TransmissionControlProtocol,
      payload_len: transmission_control_protocol.buffer_len(),
      hop_limit: 64,
    }),
    &tcp_bytes,
  );

  assert_eq!(reply, None);
  assert!(
    sockets
      .get_mut::<transmission_control_protocol::Socket>(handle)
      .is_listening()
  );
}
