use super::*;

#[test]
fn test_any_ip_accept_arp() {
  let medium = Medium::Ethernet;
  let mut buffer = [0u8; 64];

  #[allow(non_snake_case)]
  fn ETHERNET_FRAME_ARP(buffer: &mut [u8]) -> &[u8] {
    let ethernet_repr = EthernetRepresentation {
      src_addr: EthernetAddress::from_bytes(&[0x02, 0x02, 0x02, 0x02, 0x02, 0x03]),
      dst_addr: EthernetAddress::from_bytes(&[0x02, 0x02, 0x02, 0x02, 0x02, 0x02]),
      ethertype: EthernetProtocol::AddressResolutionProtocol,
    };
    let frame_repr = AddressResolutionProtocolRepresentation::EthernetIpv4 {
      operation: AddressResolutionProtocolOperation::Request,
      source_hardware_addr: EthernetAddress::from_bytes(&[0x02, 0x02, 0x02, 0x02, 0x02, 0x03]),
      source_protocol_addr: InternetProtocolVersion4Address::from_octets([192, 168, 1, 2]),
      target_hardware_addr: EthernetAddress::from_bytes(&[0x02, 0x02, 0x02, 0x02, 0x02, 0x02]),
      target_protocol_addr: InternetProtocolVersion4Address::from_octets([192, 168, 1, 3]),
    };
    let mut frame = EthernetFrame::new_unchecked(&mut *buffer);
    ethernet_repr.emit(&mut frame);

    let mut frame =
      AddressResolutionProtocolPacket::new_unchecked(&mut buffer[ethernet_repr.buffer_len()..]);
    frame_repr.emit(&mut frame);

    &buffer[..ethernet_repr.buffer_len() + frame_repr.buffer_len()]
  }

  let (mut interface, mut sockets, _) = setup(medium);

  assert!(
    interface
      .inner
      .process_ethernet(
        &mut sockets,
        DevicePacketMetadata::default(),
        ETHERNET_FRAME_ARP(buffer.as_mut()),
      )
      .is_none()
  );

  interface.set_any_ip(true);

  assert!(
    interface
      .inner
      .process_ethernet(
        &mut sockets,
        DevicePacketMetadata::default(),
        ETHERNET_FRAME_ARP(buffer.as_mut()),
      )
      .is_some()
  );
}

#[test]
fn test_no_icmp_no_unicast_ip() {
  test_no_icmp_no_unicast(Medium::Internet);
}

#[test]
fn test_no_icmp_no_unicast_ethernet() {
  test_no_icmp_no_unicast(Medium::Ethernet);
}

fn test_no_icmp_no_unicast(medium: Medium) {
  let (mut interface, mut sockets, _) = setup(medium);

  let repr =
    InternetRepresentation::InternetProtocolVersion4(InternetProtocolVersion4Representation {
      src_addr: InternetProtocolVersion4Address::new(0x7f, 0x00, 0x00, 0x01),
      dst_addr: InternetProtocolVersion4Address::BROADCAST,
      next_header: InternetProtocol::Unknown(0x0c),
      payload_len: 0,
      hop_limit: 0x40,
    });

  let mut bytes = vec![0u8; 54];
  repr.emit(&mut bytes, &ChecksumCapabilities::default());
  let frame =
    InternetProtocolVersion4Packet::new_unchecked(::core::convert::AsRef::<[_]>::as_ref(&bytes));

  assert_eq!(
    interface.inner.process_ipv4(
      &mut sockets,
      DevicePacketMetadata::default(),
      HardwareAddress::default(),
      &frame
    ),
    None
  );
}

#[test]
fn test_icmp_error_no_payload_ip() {
  test_icmp_error_no_payload(Medium::Internet);
}

#[test]
fn test_icmp_error_no_payload_ethernet() {
  test_icmp_error_no_payload(Medium::Ethernet);
}

fn test_icmp_error_no_payload(medium: Medium) {
  static NO_BYTES: [u8; 0] = [];
  let (mut interface, mut sockets, _device) = setup(medium);

  let repr =
    InternetRepresentation::InternetProtocolVersion4(InternetProtocolVersion4Representation {
      src_addr: InternetProtocolVersion4Address::new(0x7f, 0x00, 0x00, 0x02),
      dst_addr: InternetProtocolVersion4Address::new(0x7f, 0x00, 0x00, 0x01),
      next_header: InternetProtocol::Unknown(0x0c),
      payload_len: 0,
      hop_limit: 0x40,
    });

  let mut bytes = vec![0u8; 34];
  repr.emit(&mut bytes, &ChecksumCapabilities::default());
  let frame =
    InternetProtocolVersion4Packet::new_unchecked(::core::convert::AsRef::<[_]>::as_ref(&bytes));

  let icmp_repr = InternetControlMessageProtocolVersion4Representation::DstUnreachable {
    reason: InternetControlMessageProtocolVersion4DstUnreachable::ProtoUnreachable,
    header: InternetProtocolVersion4Representation {
      src_addr: InternetProtocolVersion4Address::new(0x7f, 0x00, 0x00, 0x02),
      dst_addr: InternetProtocolVersion4Address::new(0x7f, 0x00, 0x00, 0x01),
      next_header: InternetProtocol::Unknown(12),
      payload_len: 0,
      hop_limit: 64,
    },
    data: &NO_BYTES,
  };

  let expected_repr = Packet::new_ipv4(
    InternetProtocolVersion4Representation {
      src_addr: InternetProtocolVersion4Address::new(0x7f, 0x00, 0x00, 0x01),
      dst_addr: InternetProtocolVersion4Address::new(0x7f, 0x00, 0x00, 0x02),
      next_header: InternetProtocol::InternetControlMessageProtocol,
      payload_len: icmp_repr.buffer_len(),
      hop_limit: 64,
    },
    InternetPayload::InternetControlMessageProtocolVersion4(icmp_repr),
  );

  assert_eq!(
    interface.inner.process_ipv4(
      &mut sockets,
      DevicePacketMetadata::default(),
      HardwareAddress::default(),
      &frame
    ),
    Some(expected_repr)
  );
}

#[test]
fn test_local_subnet_broadcasts_ip() {
  test_local_subnet_broadcasts(Medium::Internet);
}

#[test]
fn test_local_subnet_broadcasts_ethernet() {
  test_local_subnet_broadcasts(Medium::Ethernet);
}

fn test_local_subnet_broadcasts(medium: Medium) {
  let (mut interface, _, _device) = setup(medium);
  interface.update_internet_addresses(|addrs| {
    addrs.iter_mut().next().map(|addr| {
      *addr = InternetSubnet::InternetProtocolVersion4(InternetProtocolVersion4Subnet::new(
        InternetProtocolVersion4Address::new(192, 168, 1, 23),
        24,
      ));
    });
  });

  assert!(
    interface
      .inner
      .is_broadcast_v4(InternetProtocolVersion4Address::new(255, 255, 255, 255))
  );
  assert!(
    !interface
      .inner
      .is_broadcast_v4(InternetProtocolVersion4Address::new(255, 255, 255, 254))
  );
  assert!(
    interface
      .inner
      .is_broadcast_v4(InternetProtocolVersion4Address::new(192, 168, 1, 255))
  );
  assert!(
    !interface
      .inner
      .is_broadcast_v4(InternetProtocolVersion4Address::new(192, 168, 1, 254))
  );

  interface.update_internet_addresses(|addrs| {
    addrs.iter_mut().next().map(|addr| {
      *addr = InternetSubnet::InternetProtocolVersion4(InternetProtocolVersion4Subnet::new(
        InternetProtocolVersion4Address::new(192, 168, 23, 24),
        16,
      ));
    });
  });
  assert!(
    interface
      .inner
      .is_broadcast_v4(InternetProtocolVersion4Address::new(255, 255, 255, 255))
  );
  assert!(
    !interface
      .inner
      .is_broadcast_v4(InternetProtocolVersion4Address::new(255, 255, 255, 254))
  );
  assert!(
    !interface
      .inner
      .is_broadcast_v4(InternetProtocolVersion4Address::new(192, 168, 23, 255))
  );
  assert!(
    !interface
      .inner
      .is_broadcast_v4(InternetProtocolVersion4Address::new(192, 168, 23, 254))
  );
  assert!(
    !interface
      .inner
      .is_broadcast_v4(InternetProtocolVersion4Address::new(192, 168, 255, 254))
  );
  assert!(
    interface
      .inner
      .is_broadcast_v4(InternetProtocolVersion4Address::new(192, 168, 255, 255))
  );

  interface.update_internet_addresses(|addrs| {
    addrs.iter_mut().next().map(|addr| {
      *addr = InternetSubnet::InternetProtocolVersion4(InternetProtocolVersion4Subnet::new(
        InternetProtocolVersion4Address::new(192, 168, 23, 24),
        8,
      ));
    });
  });
  assert!(
    interface
      .inner
      .is_broadcast_v4(InternetProtocolVersion4Address::new(255, 255, 255, 255))
  );
  assert!(
    !interface
      .inner
      .is_broadcast_v4(InternetProtocolVersion4Address::new(255, 255, 255, 254))
  );
  assert!(
    !interface
      .inner
      .is_broadcast_v4(InternetProtocolVersion4Address::new(192, 23, 1, 255))
  );
  assert!(
    !interface
      .inner
      .is_broadcast_v4(InternetProtocolVersion4Address::new(192, 23, 1, 254))
  );
  assert!(
    !interface
      .inner
      .is_broadcast_v4(InternetProtocolVersion4Address::new(192, 255, 255, 254))
  );
  assert!(
    interface
      .inner
      .is_broadcast_v4(InternetProtocolVersion4Address::new(192, 255, 255, 255))
  );
}

#[test]
fn test_icmp_error_port_unreachable_ip() {
  test_icmp_error_port_unreachable(Medium::Internet);
}

#[test]
fn test_icmp_error_port_unreachable_ethernet() {
  test_icmp_error_port_unreachable(Medium::Ethernet);
}

fn test_icmp_error_port_unreachable(medium: Medium) {
  static UDP_PAYLOAD: [u8; 12] = [
    0x48, 0x65, 0x6c, 0x6c, 0x6f, 0x2c, 0x20, 0x57, 0x6f, 0x6c, 0x64, 0x21,
  ];
  let (mut interface, mut sockets, _device) = setup(medium);

  let mut udp_bytes_unicast = vec![0u8; 20];
  let mut udp_bytes_broadcast = vec![0u8; 20];
  let mut packet_unicast = UserDatagramProtocolPacket::new_unchecked(&mut udp_bytes_unicast);
  let mut packet_broadcast = UserDatagramProtocolPacket::new_unchecked(&mut udp_bytes_broadcast);

  let udp_repr = UserDatagramProtocolRepresentation {
    src_port: 67,
    dst_port: 68,
  };

  let ip_repr =
    InternetRepresentation::InternetProtocolVersion4(InternetProtocolVersion4Representation {
      src_addr: InternetProtocolVersion4Address::new(0x7f, 0x00, 0x00, 0x02),
      dst_addr: InternetProtocolVersion4Address::new(0x7f, 0x00, 0x00, 0x01),
      next_header: InternetProtocol::UserDatagramProtocol,
      payload_len: udp_repr.header_len() + UDP_PAYLOAD.len(),
      hop_limit: 64,
    });

  udp_repr.emit(
    &mut packet_unicast,
    &ip_repr.src_addr(),
    &ip_repr.dst_addr(),
    UDP_PAYLOAD.len(),
    |buf| buf.copy_from_slice(&UDP_PAYLOAD),
    &ChecksumCapabilities::default(),
  );

  let data = packet_unicast.into_inner();

  let icmp_repr = InternetControlMessageProtocolVersion4Representation::DstUnreachable {
    reason: InternetControlMessageProtocolVersion4DstUnreachable::PortUnreachable,
    header: InternetProtocolVersion4Representation {
      src_addr: InternetProtocolVersion4Address::new(0x7f, 0x00, 0x00, 0x02),
      dst_addr: InternetProtocolVersion4Address::new(0x7f, 0x00, 0x00, 0x01),
      next_header: InternetProtocol::UserDatagramProtocol,
      payload_len: udp_repr.header_len() + UDP_PAYLOAD.len(),
      hop_limit: 64,
    },
    data,
  };
  let expected_repr = Packet::new_ipv4(
    InternetProtocolVersion4Representation {
      src_addr: InternetProtocolVersion4Address::new(0x7f, 0x00, 0x00, 0x01),
      dst_addr: InternetProtocolVersion4Address::new(0x7f, 0x00, 0x00, 0x02),
      next_header: InternetProtocol::InternetControlMessageProtocol,
      payload_len: icmp_repr.buffer_len(),
      hop_limit: 64,
    },
    InternetPayload::InternetControlMessageProtocolVersion4(icmp_repr),
  );

  assert_eq!(
    interface.inner.process_udp(
      &mut sockets,
      DevicePacketMetadata::default(),
      false,
      ip_repr,
      data
    ),
    Some(expected_repr)
  );

  let ip_repr_2 =
    InternetRepresentation::InternetProtocolVersion4(InternetProtocolVersion4Representation {
      src_addr: InternetProtocolVersion4Address::new(0x7f, 0x00, 0x00, 0x02),
      dst_addr: InternetProtocolVersion4Address::BROADCAST,
      next_header: InternetProtocol::UserDatagramProtocol,
      payload_len: udp_repr.header_len() + UDP_PAYLOAD.len(),
      hop_limit: 64,
    });

  udp_repr.emit(
    &mut packet_broadcast,
    &ip_repr_2.src_addr(),
    &InternetAddress::InternetProtocolVersion4(InternetProtocolVersion4Address::BROADCAST),
    UDP_PAYLOAD.len(),
    |buf| buf.copy_from_slice(&UDP_PAYLOAD),
    &ChecksumCapabilities::default(),
  );

  assert_eq!(
    interface.inner.process_udp(
      &mut sockets,
      DevicePacketMetadata::default(),
      false,
      ip_repr_2,
      packet_broadcast.into_inner(),
    ),
    None
  );
}

#[test]
fn test_handle_ipv4_broadcast_ip() {
  test_handle_ipv4_broadcast(Medium::Internet);
}

#[test]
fn test_handle_ipv4_broadcast_ethernet() {
  test_handle_ipv4_broadcast(Medium::Ethernet);
}

fn test_handle_ipv4_broadcast(medium: Medium) {
  use crate::wire::{
    InternetControlMessageProtocolVersion4Packet,
    InternetControlMessageProtocolVersion4Representation,
  };

  let (mut interface, mut sockets, _device) = setup(medium);

  let our_ipv4_addr = interface.version_4_address().unwrap();
  let src_ipv4_addr = InternetProtocolVersion4Address::new(127, 0, 0, 2);

  let icmpv4_data: [u8; 4] = [0xaa, 0x00, 0x00, 0xff];
  let icmpv4_repr = InternetControlMessageProtocolVersion4Representation::EchoRequest {
    ident: 0x1234,
    seq_no: 0xabcd,
    data: &icmpv4_data,
  };

  let ipv4_repr = InternetProtocolVersion4Representation {
    src_addr: src_ipv4_addr,
    dst_addr: InternetProtocolVersion4Address::BROADCAST,
    next_header: InternetProtocol::InternetControlMessageProtocol,
    hop_limit: 64,
    payload_len: icmpv4_repr.buffer_len(),
  };

  let mut bytes = vec![0u8; ipv4_repr.buffer_len() + icmpv4_repr.buffer_len()];
  let frame = {
    ipv4_repr.emit(
      &mut InternetProtocolVersion4Packet::new_unchecked(::core::convert::AsMut::<[_]>::as_mut(
        &mut bytes,
      )),
      &ChecksumCapabilities::default(),
    );
    icmpv4_repr.emit(
      &mut InternetControlMessageProtocolVersion4Packet::new_unchecked(
        &mut bytes[ipv4_repr.buffer_len()..],
      ),
      &ChecksumCapabilities::default(),
    );
    InternetProtocolVersion4Packet::new_unchecked(::core::convert::AsRef::<[_]>::as_ref(&bytes))
  };

  let expected_icmpv4_repr = InternetControlMessageProtocolVersion4Representation::EchoReply {
    ident: 0x1234,
    seq_no: 0xabcd,
    data: &icmpv4_data,
  };
  let expected_ipv4_repr = InternetProtocolVersion4Representation {
    src_addr: our_ipv4_addr,
    dst_addr: src_ipv4_addr,
    next_header: InternetProtocol::InternetControlMessageProtocol,
    hop_limit: 64,
    payload_len: expected_icmpv4_repr.buffer_len(),
  };
  let expected_packet = Packet::new_ipv4(
    expected_ipv4_repr,
    InternetPayload::InternetControlMessageProtocolVersion4(expected_icmpv4_repr),
  );

  assert_eq!(
    interface.inner.process_ipv4(
      &mut sockets,
      DevicePacketMetadata::default(),
      HardwareAddress::default(),
      &frame
    ),
    Some(expected_packet)
  );
}

#[test]
fn test_handle_valid_arp_request() {
  let medium = Medium::Ethernet;
  let (mut interface, mut sockets, _device) = setup(medium);

  let mut eth_bytes = vec![0u8; 42];

  let local_ip_addr = InternetProtocolVersion4Address::new(0x7f, 0x00, 0x00, 0x01);
  let remote_ip_addr = InternetProtocolVersion4Address::new(0x7f, 0x00, 0x00, 0x02);
  let local_hw_addr = EthernetAddress([0x02, 0x02, 0x02, 0x02, 0x02, 0x02]);
  let remote_hw_addr = EthernetAddress([0x52, 0x54, 0x00, 0x00, 0x00, 0x00]);

  let repr = AddressResolutionProtocolRepresentation::EthernetIpv4 {
    operation: AddressResolutionProtocolOperation::Request,
    source_hardware_addr: remote_hw_addr,
    source_protocol_addr: remote_ip_addr,
    target_hardware_addr: EthernetAddress::default(),
    target_protocol_addr: local_ip_addr,
  };

  let mut frame = EthernetFrame::new_unchecked(&mut eth_bytes);
  frame.set_dst_addr(EthernetAddress::BROADCAST);
  frame.set_src_addr(remote_hw_addr);
  frame.set_ethertype(EthernetProtocol::AddressResolutionProtocol);
  let mut packet = AddressResolutionProtocolPacket::new_unchecked(frame.payload_mut());
  repr.emit(&mut packet);

  assert_eq!(
    interface.inner.process_ethernet(
      &mut sockets,
      DevicePacketMetadata::default(),
      frame.into_inner()
    ),
    Some(EthernetPacket::AddressResolutionProtocol(
      AddressResolutionProtocolRepresentation::EthernetIpv4 {
        operation: AddressResolutionProtocolOperation::Reply,
        source_hardware_addr: local_hw_addr,
        source_protocol_addr: local_ip_addr,
        target_hardware_addr: remote_hw_addr,
        target_protocol_addr: remote_ip_addr
      }
    ))
  );

  assert_eq!(
    interface.inner.lookup_hardware_addr(
      MockTxToken,
      &InternetAddress::InternetProtocolVersion4(remote_ip_addr),
    ),
    Ok((HardwareAddress::Ethernet(remote_hw_addr), MockTxToken))
  );
}

#[test]
fn test_handle_other_arp_request() {
  let medium = Medium::Ethernet;
  let (mut interface, mut sockets, _device) = setup(medium);

  let mut eth_bytes = vec![0u8; 42];

  let remote_ip_addr = InternetProtocolVersion4Address::new(0x7f, 0x00, 0x00, 0x02);
  let remote_hw_addr = EthernetAddress([0x52, 0x54, 0x00, 0x00, 0x00, 0x00]);

  let repr = AddressResolutionProtocolRepresentation::EthernetIpv4 {
    operation: AddressResolutionProtocolOperation::Request,
    source_hardware_addr: remote_hw_addr,
    source_protocol_addr: remote_ip_addr,
    target_hardware_addr: EthernetAddress::default(),
    target_protocol_addr: InternetProtocolVersion4Address::new(0x7f, 0x00, 0x00, 0x03),
  };

  let mut frame = EthernetFrame::new_unchecked(&mut eth_bytes);
  frame.set_dst_addr(EthernetAddress::BROADCAST);
  frame.set_src_addr(remote_hw_addr);
  frame.set_ethertype(EthernetProtocol::AddressResolutionProtocol);
  let mut packet = AddressResolutionProtocolPacket::new_unchecked(frame.payload_mut());
  repr.emit(&mut packet);

  assert_eq!(
    interface.inner.process_ethernet(
      &mut sockets,
      DevicePacketMetadata::default(),
      frame.into_inner()
    ),
    None
  );

  assert_eq!(
    interface.inner.lookup_hardware_addr(
      MockTxToken,
      &InternetAddress::InternetProtocolVersion4(remote_ip_addr),
    ),
    Err(DispatchError::NeighborPending)
  );
}

#[test]
fn test_arp_flush_after_update_ip() {
  let medium = Medium::Ethernet;
  let (mut interface, mut sockets, _device) = setup(medium);

  let mut eth_bytes = vec![0u8; 42];

  let local_ip_addr = InternetProtocolVersion4Address::new(0x7f, 0x00, 0x00, 0x01);
  let remote_ip_addr = InternetProtocolVersion4Address::new(0x7f, 0x00, 0x00, 0x02);
  let local_hw_addr = EthernetAddress([0x02, 0x02, 0x02, 0x02, 0x02, 0x02]);
  let remote_hw_addr = EthernetAddress([0x52, 0x54, 0x00, 0x00, 0x00, 0x00]);

  let repr = AddressResolutionProtocolRepresentation::EthernetIpv4 {
    operation: AddressResolutionProtocolOperation::Request,
    source_hardware_addr: remote_hw_addr,
    source_protocol_addr: remote_ip_addr,
    target_hardware_addr: EthernetAddress::default(),
    target_protocol_addr: InternetProtocolVersion4Address::new(0x7f, 0x00, 0x00, 0x01),
  };

  let mut frame = EthernetFrame::new_unchecked(&mut eth_bytes);
  frame.set_dst_addr(EthernetAddress::BROADCAST);
  frame.set_src_addr(remote_hw_addr);
  frame.set_ethertype(EthernetProtocol::AddressResolutionProtocol);

  {
    let mut packet = AddressResolutionProtocolPacket::new_unchecked(frame.payload_mut());
    repr.emit(&mut packet);
  }

  assert_eq!(
    interface.inner.process_ethernet(
      &mut sockets,
      DevicePacketMetadata::default(),
      frame.into_inner()
    ),
    Some(EthernetPacket::AddressResolutionProtocol(
      AddressResolutionProtocolRepresentation::EthernetIpv4 {
        operation: AddressResolutionProtocolOperation::Reply,
        source_hardware_addr: local_hw_addr,
        source_protocol_addr: local_ip_addr,
        target_hardware_addr: remote_hw_addr,
        target_protocol_addr: remote_ip_addr
      }
    ))
  );

  assert_eq!(
    interface.inner.lookup_hardware_addr(
      MockTxToken,
      &InternetAddress::InternetProtocolVersion4(remote_ip_addr),
    ),
    Ok((HardwareAddress::Ethernet(remote_hw_addr), MockTxToken))
  );

  let local_ip_addr_new = InternetProtocolVersion4Address::new(0x7f, 0x00, 0x00, 0x01);
  interface.update_internet_addresses(|addrs| {
    addrs.iter_mut().next().map(|addr| {
      *addr = InternetSubnet::InternetProtocolVersion4(InternetProtocolVersion4Subnet::new(
        local_ip_addr_new,
        24,
      ));
    });
  });

  assert!(
    !interface
      .inner
      .has_neighbor(&InternetAddress::InternetProtocolVersion4(remote_ip_addr))
  );
}

#[test]
fn test_icmp_reply_size_ip() {
  test_icmp_reply_size(Medium::Internet);
}

#[test]
fn test_icmp_reply_size_ethernet() {
  test_icmp_reply_size(Medium::Ethernet);
}

fn test_icmp_reply_size(medium: Medium) {
  use crate::wire::IPV4_MIN_MTU as MIN_MTU;
  const MAX_PAYLOAD_LEN: usize = 528;

  let (mut interface, mut sockets, _device) = setup(medium);

  let src_addr = InternetProtocolVersion4Address::new(192, 168, 1, 1);
  let dst_addr = InternetProtocolVersion4Address::new(192, 168, 1, 2);

  let udp_repr = UserDatagramProtocolRepresentation {
    src_port: 67,
    dst_port: 68,
  };
  let mut bytes = vec![0xff; udp_repr.header_len() + MAX_PAYLOAD_LEN];
  let mut packet =
    UserDatagramProtocolPacket::new_unchecked(::core::convert::AsMut::<[_]>::as_mut(&mut bytes));
  udp_repr.emit(
    &mut packet,
    &<_ as ::core::convert::Into<crate::wire::internet_protocol::Address>>::into(src_addr),
    &<_ as ::core::convert::Into<crate::wire::internet_protocol::Address>>::into(dst_addr),
    MAX_PAYLOAD_LEN,
    |buf| fill_slice(buf, 0x2a),
    &ChecksumCapabilities::default(),
  );

  let ip_repr = InternetProtocolVersion4Representation {
    src_addr,
    dst_addr,
    next_header: InternetProtocol::UserDatagramProtocol,
    hop_limit: 64,
    payload_len: udp_repr.header_len() + MAX_PAYLOAD_LEN,
  };
  let payload = packet.into_inner();

  let expected_icmp_repr = InternetControlMessageProtocolVersion4Representation::DstUnreachable {
    reason: InternetControlMessageProtocolVersion4DstUnreachable::PortUnreachable,
    header: ip_repr,
    data: &payload[..MAX_PAYLOAD_LEN],
  };

  let expected_ip_repr = InternetProtocolVersion4Representation {
    src_addr: dst_addr,
    dst_addr: src_addr,
    next_header: InternetProtocol::InternetControlMessageProtocol,
    hop_limit: 64,
    payload_len: expected_icmp_repr.buffer_len(),
  };

  assert_eq!(
    expected_ip_repr.buffer_len() + expected_icmp_repr.buffer_len(),
    MIN_MTU
  );

  assert_eq!(
    interface.inner.process_udp(
      &mut sockets,
      DevicePacketMetadata::default(),
      false,
      <crate::wire::internet_protocol::Representation as ::core::convert::From<
        crate::wire::internet_protocol_version_4::Representation,
      >>::from(ip_repr),
      payload,
    ),
    Some(Packet::new_ipv4(
      expected_ip_repr,
      InternetPayload::InternetControlMessageProtocolVersion4(expected_icmp_repr)
    ))
  );
}

#[test]
fn get_source_address_ip() {
  get_source_address(Medium::Internet);
}

#[test]
fn get_source_address_ethernet() {
  get_source_address(Medium::Ethernet);
}

fn get_source_address(medium: Medium) {
  let (mut interface, _, _) = setup(medium);

  const OWN_UNIQUE_LOCAL_ADDR1: InternetProtocolVersion4Address =
    InternetProtocolVersion4Address::new(172, 18, 1, 2);
  const OWN_UNIQUE_LOCAL_ADDR2: InternetProtocolVersion4Address =
    InternetProtocolVersion4Address::new(172, 24, 24, 14);

  interface.update_internet_addresses(|addrs| {
    addrs.clear();

    addrs
      .try_push(InternetSubnet::InternetProtocolVersion4(
        InternetProtocolVersion4Subnet::new(OWN_UNIQUE_LOCAL_ADDR1, 24),
      ))
      .unwrap();
    addrs
      .try_push(InternetSubnet::InternetProtocolVersion4(
        InternetProtocolVersion4Subnet::new(OWN_UNIQUE_LOCAL_ADDR2, 24),
      ))
      .unwrap();
  });

  const UNIQUE_LOCAL_ADDR1: InternetProtocolVersion4Address =
    InternetProtocolVersion4Address::new(172, 18, 1, 254);
  const UNIQUE_LOCAL_ADDR2: InternetProtocolVersion4Address =
    InternetProtocolVersion4Address::new(172, 24, 24, 12);
  const UNIQUE_LOCAL_ADDR3: InternetProtocolVersion4Address =
    InternetProtocolVersion4Address::new(172, 24, 23, 254);

  assert_eq!(
    interface
      .inner
      .get_version_4_source_address(&UNIQUE_LOCAL_ADDR1),
    Some(OWN_UNIQUE_LOCAL_ADDR1)
  );

  assert_eq!(
    interface
      .inner
      .get_version_4_source_address(&UNIQUE_LOCAL_ADDR2),
    Some(OWN_UNIQUE_LOCAL_ADDR2)
  );
  assert_eq!(
    interface
      .inner
      .get_version_4_source_address(&UNIQUE_LOCAL_ADDR3),
    Some(OWN_UNIQUE_LOCAL_ADDR1)
  );
}

#[test]
fn get_source_address_empty_interface_ip() {
  get_source_address_empty_interface(Medium::Internet);
}

#[test]
fn get_source_address_empty_interface_ethernet() {
  get_source_address_empty_interface(Medium::Ethernet);
}

fn get_source_address_empty_interface(medium: Medium) {
  let (mut interface, _, _) = setup(medium);

  interface.update_internet_addresses(|ips| ips.clear());

  const UNIQUE_LOCAL_ADDR1: InternetProtocolVersion4Address =
    InternetProtocolVersion4Address::new(172, 18, 1, 254);
  const UNIQUE_LOCAL_ADDR2: InternetProtocolVersion4Address =
    InternetProtocolVersion4Address::new(172, 24, 24, 12);
  const UNIQUE_LOCAL_ADDR3: InternetProtocolVersion4Address =
    InternetProtocolVersion4Address::new(172, 24, 23, 254);

  assert_eq!(
    interface
      .inner
      .get_version_4_source_address(&UNIQUE_LOCAL_ADDR1),
    None
  );
  assert_eq!(
    interface
      .inner
      .get_version_4_source_address(&UNIQUE_LOCAL_ADDR2),
    None
  );
  assert_eq!(
    interface
      .inner
      .get_version_4_source_address(&UNIQUE_LOCAL_ADDR3),
    None
  );
}
