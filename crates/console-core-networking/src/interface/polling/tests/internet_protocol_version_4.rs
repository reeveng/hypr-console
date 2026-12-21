use super::*;

#[test]
fn test_any_ip_accept_arp() {
  let medium = Medium::Ethernet;
  let mut buffer = [0u8; 64];

  fn ethernet_frame_arp(
    buffer: &mut [u8],
  ) -> core::result::Result<&[u8], console_core_never::Never> {
    let Ok(src_addr) = EthernetAddress::from_bytes(&[0x02, 0x02, 0x02, 0x02, 0x02, 0x03]);
    let Ok(dst_addr) = EthernetAddress::from_bytes(&[0x02, 0x02, 0x02, 0x02, 0x02, 0x02]);
    let ethernet_repr = EthernetRepresentation {
      src_addr,
      dst_addr,
      ethertype: EthernetProtocol::AddressResolutionProtocol,
    };
    let Ok(source_hardware_addr) =
      EthernetAddress::from_bytes(&[0x02, 0x02, 0x02, 0x02, 0x02, 0x03]);
    let frame_repr = AddressResolutionProtocolRepresentation::EthernetIpv4 {
      operation: AddressResolutionProtocolOperation::Request,
      source_hardware_addr,
      source_protocol_addr: InternetProtocolVersion4Address::from_octets([192, 168, 1, 2]),
      target_hardware_addr: {
        let Ok(explicit_value) =
          EthernetAddress::from_bytes(&[0x02, 0x02, 0x02, 0x02, 0x02, 0x02]);
        explicit_value
      },
      target_protocol_addr: InternetProtocolVersion4Address::from_octets([192, 168, 1, 3]),
    };
    let Ok(mut frame) = EthernetFrame::new_unchecked(&mut *buffer);
    let Ok(()) = ethernet_repr.emit(&mut frame);

    let Ok(buffer_len) = ethernet_repr.buffer_len();
    let Ok(mut arp_packet) = AddressResolutionProtocolPacket::new_unchecked({
      let Ok(part) = crate::slice_storage::region_mut(buffer, buffer_len..);
      part
    });
    let Ok(()) = frame_repr.emit(&mut arp_packet);

    let Ok(ethernet_repr_buffer_len) = ethernet_repr.buffer_len();
    let Ok(frame_repr_buffer_len) = frame_repr.buffer_len();

    crate::slice_storage::region(
      buffer,
      ..u32::wrapping_add(ethernet_repr_buffer_len, frame_repr_buffer_len),
    )
  }

  let Ok((mut interface, mut sockets, _)) = setup(medium);

  let Ok(process_ethernet) =
    interface
      .inner
      .process_ethernet(&mut sockets, DevicePacketMetadata::default(), {
        let Ok(explicit_value) = ethernet_frame_arp(buffer.as_mut());
        explicit_value
      });
  assert!(process_ethernet.is_none());

  let Ok(()) = interface.set_any_ip(crate::explicit_answers::AnyInternetAddress::Enabled);

  let Ok(interface_process_ethernet) =
    interface
      .inner
      .process_ethernet(&mut sockets, DevicePacketMetadata::default(), {
        let Ok(explicit_value) = ethernet_frame_arp(buffer.as_mut());
        explicit_value
      });
  assert!(interface_process_ethernet.is_some());
}

#[test]
fn test_no_icmp_no_unicast_ip() {
  let Ok(()) = test_no_icmp_no_unicast(Medium::Internet);
}

#[test]
fn test_no_icmp_no_unicast_ethernet() {
  let Ok(()) = test_no_icmp_no_unicast(Medium::Ethernet);
}

fn test_no_icmp_no_unicast(
  medium: Medium,
) -> core::result::Result<(), console_core_never::Never> {
  {
    let Ok((mut interface, mut sockets, _)) = setup(medium);

    let repr =
      InternetRepresentation::InternetProtocolVersion4(InternetProtocolVersion4Representation {
        src_addr: InternetProtocolVersion4Address::new(0x7f, 0x00, 0x00, 0x01),
        dst_addr: InternetProtocolVersion4Address::BROADCAST,
        next_header: InternetProtocol::Unknown(0x0c),
        payload_len: 0,
        hop_limit: 0x40,
      });

    let mut bytes = vec![0u8; 54];
    let Ok(()) = repr.emit(&mut bytes, &ChecksumCapabilities::default());
    let Ok(frame) = InternetProtocolVersion4Packet::new_unchecked(
      ::core::convert::AsRef::<[_]>::as_ref(&bytes),
    );

    let Ok(process_ipv4) = interface.inner.process_ipv4(
      &mut sockets,
      DevicePacketMetadata::default(),
      HardwareAddress::default(),
      &frame,
    );
    assert_eq!(process_ipv4, None);
  };

  Ok(())
}

#[test]
fn test_icmp_error_no_payload_ip() {
  let Ok(()) = test_icmp_error_no_payload(Medium::Internet);
}

#[test]
fn test_icmp_error_no_payload_ethernet() {
  let Ok(()) = test_icmp_error_no_payload(Medium::Ethernet);
}

fn test_icmp_error_no_payload(
  medium: Medium,
) -> core::result::Result<(), console_core_never::Never> {
  {
    static NO_BYTES: [u8; 0] = [];
    let Ok((mut interface, mut sockets, _device)) = setup(medium);

    let repr =
      InternetRepresentation::InternetProtocolVersion4(InternetProtocolVersion4Representation {
        src_addr: InternetProtocolVersion4Address::new(0x7f, 0x00, 0x00, 0x02),
        dst_addr: InternetProtocolVersion4Address::new(0x7f, 0x00, 0x00, 0x01),
        next_header: InternetProtocol::Unknown(0x0c),
        payload_len: 0,
        hop_limit: 0x40,
      });

    let mut bytes = vec![0u8; 34];
    let Ok(()) = repr.emit(&mut bytes, &ChecksumCapabilities::default());
    let Ok(frame) = InternetProtocolVersion4Packet::new_unchecked(
      ::core::convert::AsRef::<[_]>::as_ref(&bytes),
    );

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

    let Ok(expected_repr) = Packet::new_ipv4(
      InternetProtocolVersion4Representation {
        src_addr: InternetProtocolVersion4Address::new(0x7f, 0x00, 0x00, 0x01),
        dst_addr: InternetProtocolVersion4Address::new(0x7f, 0x00, 0x00, 0x02),
        next_header: InternetProtocol::InternetControlMessageProtocol,
        payload_len: ({ icmp_repr.buffer_len()? }),
        hop_limit: 64,
      },
      InternetPayload::InternetControlMessageProtocolVersion4(icmp_repr),
    );

    let Ok(process_ipv4) = interface.inner.process_ipv4(
      &mut sockets,
      DevicePacketMetadata::default(),
      HardwareAddress::default(),
      &frame,
    );
    assert_eq!(process_ipv4, Some(expected_repr));
  };

  Ok(())
}

#[test]
fn test_local_subnet_broadcasts_ip() {
  let Ok(()) = test_local_subnet_broadcasts(Medium::Internet);
}

#[test]
fn test_local_subnet_broadcasts_ethernet() {
  let Ok(()) = test_local_subnet_broadcasts(Medium::Ethernet);
}

fn test_local_subnet_broadcasts(
  medium: Medium,
) -> core::result::Result<(), console_core_never::Never> {
  {
    let Ok((mut interface, _, _device)) = setup(medium);
    use crate::explicit_answers::Broadcast;

    for (address, prefix, broadcast, others) in [
      (
        [192, 168, 1, 23],
        24,
        [192, 168, 1, 255],
        [[192, 168, 1, 254]].as_slice(),
      ),
      (
        [192, 168, 23, 24],
        16,
        [192, 168, 255, 255],
        [
          [192, 168, 23, 255],
          [192, 168, 23, 254],
          [192, 168, 255, 254],
        ]
        .as_slice(),
      ),
      (
        [192, 168, 23, 24],
        8,
        [192, 255, 255, 255],
        [[192, 23, 1, 255], [192, 23, 1, 254], [192, 255, 255, 254]].as_slice(),
      ),
    ] {
      let Ok(subnet) = InternetProtocolVersion4Subnet::new(
        InternetProtocolVersion4Address::from_octets(address),
        prefix,
      );
      assert_eq!(
        interface.update_internet_addresses(|addresses| {
          match addresses.iter_mut().next() {
            Some(first) => *first = InternetSubnet::InternetProtocolVersion4(subnet),
            None => {}
          }
        }),
        Ok(())
      );

      for destination in [[255; 4], broadcast] {
        assert_eq!(
          interface
            .inner
            .is_broadcast_v4(InternetProtocolVersion4Address::from_octets(destination)),
          Ok(Broadcast::Broadcast)
        );
      }

      for &destination in others.iter().chain([[255, 255, 255, 254]].iter()) {
        assert_eq!(
          interface
            .inner
            .is_broadcast_v4(InternetProtocolVersion4Address::from_octets(destination)),
          Ok(Broadcast::Other)
        );
      }
    }
  };

  Ok(())
}

#[test]
fn test_icmp_error_port_unreachable_ip() {
  let Ok(()) = test_icmp_error_port_unreachable(Medium::Internet);
}

#[test]
fn test_icmp_error_port_unreachable_ethernet() {
  let Ok(()) = test_icmp_error_port_unreachable(Medium::Ethernet);
}

fn test_icmp_error_port_unreachable(
  medium: Medium,
) -> core::result::Result<(), console_core_never::Never> {
  {
    const UDP_PAYLOAD: &[u8; 12] = b"Hello, Wold!";
    let Ok((mut interface, mut sockets, _device)) = setup(medium);
    let udp = UserDatagramProtocolRepresentation {
      src_port: 67,
      dst_port: 68,
    };
    let local = InternetProtocolVersion4Address::LOCALHOST;
    let peer = InternetProtocolVersion4Address::new(127, 0, 0, 2);

    for destination in [local, InternetProtocolVersion4Address::BROADCAST] {
      let mut bytes = [0; 20];
      let Ok(mut packet) = UserDatagramProtocolPacket::new_unchecked(bytes.as_mut_slice());
      let header = InternetProtocolVersion4Representation {
        src_addr: peer,
        dst_addr: destination,
        next_header: InternetProtocol::UserDatagramProtocol,
        payload_len: 20,
        hop_limit: 64,
      };
      let Ok(()) = udp.emit(
        &mut packet,
        &InternetAddress::from(peer),
        &InternetAddress::from(destination),
        12,
        |buf| {
          let Ok(()) = crate::slice_storage::copy(buf, UDP_PAYLOAD);
        },
        &ChecksumCapabilities::default(),
      );
      let Ok(reply) = interface.inner.process_udp(
        &mut sockets,
        DevicePacketMetadata::default(),
        crate::explicit_answers::RawSocket::Unhandled,
        InternetRepresentation::InternetProtocolVersion4(header),
        &bytes,
      );

      match destination {
        InternetProtocolVersion4Address::BROADCAST => assert_eq!(reply, None),
        _unicast => {
          let error = InternetControlMessageProtocolVersion4Representation::DstUnreachable {
            reason: InternetControlMessageProtocolVersion4DstUnreachable::PortUnreachable,
            header,
            data: &bytes,
          };
          let Ok(payload_len) = error.buffer_len();
          let Ok(expected) = Packet::new_ipv4(
            InternetProtocolVersion4Representation {
              src_addr: local,
              dst_addr: peer,
              next_header: InternetProtocol::InternetControlMessageProtocol,
              payload_len,
              hop_limit: 64,
            },
            InternetPayload::InternetControlMessageProtocolVersion4(error),
          );
          assert_eq!(reply, Some(expected));
        }
      }
    }
  };

  Ok(())
}

#[test]
fn test_handle_ipv4_broadcast_ip() {
  let Ok(()) = test_handle_ipv4_broadcast(Medium::Internet);
}

#[test]
fn test_handle_ipv4_broadcast_ethernet() {
  let Ok(()) = test_handle_ipv4_broadcast(Medium::Ethernet);
}

fn test_handle_ipv4_broadcast(
  medium: Medium,
) -> core::result::Result<(), console_core_never::Never> {
  {
    use crate::wire::{
      InternetControlMessageProtocolVersion4Packet,
      InternetControlMessageProtocolVersion4Representation,
    };

    let Ok((mut interface, mut sockets, _device)) = setup(medium);

    let Ok(version_4_address) = interface.version_4_address();
    let our_ipv4_addr = InternetProtocolVersion4Address::new(192, 168, 1, 1);
    assert_eq!(version_4_address, Some(our_ipv4_addr));
    let src_ipv4_addr = InternetProtocolVersion4Address::new(127, 0, 0, 2);

    let icmpv4_data: [u8; 4] = [0xaa, 0x00, 0x00, 0xff];
    let icmpv4_repr = InternetControlMessageProtocolVersion4Representation::EchoRequest {
      ident: 0x1234,
      seq_no: 0xabcd,
      data: &icmpv4_data,
    };

    let Ok(payload_len) = icmpv4_repr.buffer_len();
    let ipv4_repr = InternetProtocolVersion4Representation {
      src_addr: src_ipv4_addr,
      dst_addr: InternetProtocolVersion4Address::BROADCAST,
      next_header: InternetProtocol::InternetControlMessageProtocol,
      hop_limit: 64,
      payload_len,
    };

    let mut bytes = [0; 32];
    let Ok(mut header) = InternetProtocolVersion4Packet::new_unchecked(bytes.as_mut_slice());
    let Ok(()) = ipv4_repr.emit(&mut header, &ChecksumCapabilities::default());
    let Ok(payload) = header.payload_mut();
    let Ok(mut message) = InternetControlMessageProtocolVersion4Packet::new_unchecked(payload);
    let Ok(()) = icmpv4_repr.emit(&mut message, &ChecksumCapabilities::default());
    let Ok(frame) = InternetProtocolVersion4Packet::new_unchecked(bytes.as_slice());

    let expected_icmpv4_repr = InternetControlMessageProtocolVersion4Representation::EchoReply {
      ident: 0x1234,
      seq_no: 0xabcd,
      data: &icmpv4_data,
    };
    let Ok(expected_icmpv4_repr_buffer_len) = expected_icmpv4_repr.buffer_len();
    let expected_ipv4_repr = InternetProtocolVersion4Representation {
      src_addr: our_ipv4_addr,
      dst_addr: src_ipv4_addr,
      next_header: InternetProtocol::InternetControlMessageProtocol,
      hop_limit: 64,
      payload_len: expected_icmpv4_repr_buffer_len,
    };
    let Ok(expected_packet) = Packet::new_ipv4(
      expected_ipv4_repr,
      InternetPayload::InternetControlMessageProtocolVersion4(expected_icmpv4_repr),
    );

    let Ok(process_ipv4) = interface.inner.process_ipv4(
      &mut sockets,
      DevicePacketMetadata::default(),
      HardwareAddress::default(),
      &frame,
    );
    assert_eq!(process_ipv4, Some(expected_packet));
  };

  Ok(())
}

#[test]
fn test_handle_valid_arp_request() {
  let medium = Medium::Ethernet;
  let Ok((mut interface, mut sockets, _device)) = setup(medium);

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

  let Ok(mut frame) = EthernetFrame::new_unchecked(&mut eth_bytes);
  let Ok(()) = frame.set_dst_addr(EthernetAddress::BROADCAST);
  let Ok(()) = frame.set_src_addr(remote_hw_addr);
  let Ok(()) = frame.set_ethertype(EthernetProtocol::AddressResolutionProtocol);
  let Ok(payload_mut) = frame.payload_mut();
  let Ok(mut packet) = AddressResolutionProtocolPacket::new_unchecked(payload_mut);
  let Ok(()) = repr.emit(&mut packet);

  let Ok(process_ethernet) =
    interface
      .inner
      .process_ethernet(&mut sockets, DevicePacketMetadata::default(), {
        let Ok(explicit_value) = frame.into_inner();
        explicit_value
      });
  assert_eq!(
    process_ethernet,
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
    Ok((remote_hw_addr, MockTxToken))
  );
}

#[test]
fn test_handle_other_arp_request() {
  let medium = Medium::Ethernet;
  let Ok((mut interface, mut sockets, _device)) = setup(medium);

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

  let Ok(mut frame) = EthernetFrame::new_unchecked(&mut eth_bytes);
  let Ok(()) = frame.set_dst_addr(EthernetAddress::BROADCAST);
  let Ok(()) = frame.set_src_addr(remote_hw_addr);
  let Ok(()) = frame.set_ethertype(EthernetProtocol::AddressResolutionProtocol);
  let Ok(payload_mut) = frame.payload_mut();
  let Ok(mut packet) = AddressResolutionProtocolPacket::new_unchecked(payload_mut);
  let Ok(()) = repr.emit(&mut packet);

  let Ok(process_ethernet) =
    interface
      .inner
      .process_ethernet(&mut sockets, DevicePacketMetadata::default(), {
        let Ok(explicit_value) = frame.into_inner();
        explicit_value
      });
  assert_eq!(process_ethernet, None);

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
  let Ok((mut interface, mut sockets, _device)) = setup(medium);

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

  let Ok(mut frame) = EthernetFrame::new_unchecked(&mut eth_bytes);
  let Ok(()) = frame.set_dst_addr(EthernetAddress::BROADCAST);
  let Ok(()) = frame.set_src_addr(remote_hw_addr);
  let Ok(()) = frame.set_ethertype(EthernetProtocol::AddressResolutionProtocol);

  {
    let Ok(payload_mut) = frame.payload_mut();
    let Ok(mut packet) = AddressResolutionProtocolPacket::new_unchecked(payload_mut);
    let Ok(()) = repr.emit(&mut packet);
  }

  let Ok(process_ethernet) =
    interface
      .inner
      .process_ethernet(&mut sockets, DevicePacketMetadata::default(), {
        let Ok(explicit_value) = frame.into_inner();
        explicit_value
      });
  assert_eq!(
    process_ethernet,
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
    Ok((remote_hw_addr, MockTxToken))
  );

  let local_ip_addr_new = InternetProtocolVersion4Address::new(0x7f, 0x00, 0x00, 0x01);
  assert_eq!(
    interface.update_internet_addresses(|addrs| {
      match addrs.iter_mut().next() {
        Some(addr) => {
          let Ok(internet_protocol_version4subnet) =
            InternetProtocolVersion4Subnet::new(local_ip_addr_new, 24);
          *addr = InternetSubnet::InternetProtocolVersion4(internet_protocol_version4subnet);
        }
        None => {}
      }
    }),
    Ok(())
  );

  let Ok(has_neighbor) = interface
    .inner
    .has_neighbor(&InternetAddress::InternetProtocolVersion4(remote_ip_addr));
  assert!(!matches!(
    has_neighbor,
    crate::explicit_answers::Presence::Present
  ));
}

#[test]
fn test_icmp_reply_size_ip() {
  let Ok(()) = test_icmp_reply_size(Medium::Internet);
}

#[test]
fn test_icmp_reply_size_ethernet() {
  let Ok(()) = test_icmp_reply_size(Medium::Ethernet);
}

fn test_icmp_reply_size(medium: Medium) -> core::result::Result<(), console_core_never::Never> {
  {
    const MAX_PAYLOAD_LEN: u32 = 528;

    let Ok((mut interface, mut sockets, _device)) = setup(medium);

    let src_addr = InternetProtocolVersion4Address::new(192, 168, 1, 1);
    let dst_addr = InternetProtocolVersion4Address::new(192, 168, 1, 2);

    let Ok(bytes) = datagram_for_error(
      (
        InternetAddress::from(src_addr),
        InternetAddress::from(dst_addr),
      ),
      MAX_PAYLOAD_LEN,
    );
    let payload = bytes.as_slice();
    let Ok(datagram_len) = console_core_number_conversion::fitted::<_, u32>(payload.len());
    let ip_repr = InternetProtocolVersion4Representation {
      src_addr,
      dst_addr,
      next_header: InternetProtocol::UserDatagramProtocol,
      hop_limit: 64,
      payload_len: datagram_len,
    };

    let expected_icmp_repr =
      InternetControlMessageProtocolVersion4Representation::DstUnreachable {
        reason: InternetControlMessageProtocolVersion4DstUnreachable::PortUnreachable,
        header: ip_repr,
        data: {
          let Ok(part) = crate::slice_storage::region(payload, ..MAX_PAYLOAD_LEN);
          part
        },
      };

    let Ok(payload_len_2) = expected_icmp_repr.buffer_len();
    let expected_ip_repr = InternetProtocolVersion4Representation {
      src_addr: dst_addr,
      dst_addr: src_addr,
      next_header: InternetProtocol::InternetControlMessageProtocol,
      hop_limit: 64,
      payload_len: payload_len_2,
    };

    let Ok(buffer_len) = expected_ip_repr.buffer_len();
    let Ok(expected_icmp_repr_buffer_len) = expected_icmp_repr.buffer_len();
    assert_eq!(
      u32::wrapping_add(buffer_len, expected_icmp_repr_buffer_len),
      IPV4_MIN_MTU
    );

    let Ok(process_udp) = interface.inner.process_udp(
      &mut sockets,
      DevicePacketMetadata::default(),
      crate::explicit_answers::RawSocket::Unhandled,
      <crate::wire::InternetRepresentation as ::core::convert::From<
        crate::wire::internet_protocol_version_4::InternetProtocolVersion4Representation,
      >>::from(ip_repr),
      payload,
    );
    assert_eq!(
      process_udp,
      Some({
        let Ok(explicit_value) = Packet::new_ipv4(
          expected_ip_repr,
          InternetPayload::InternetControlMessageProtocolVersion4(expected_icmp_repr),
        );
        explicit_value
      })
    );
  };

  Ok(())
}

#[test]
fn get_source_address_ip() {
  let Ok(()) = get_source_address(Medium::Internet);
}

#[test]
fn get_source_address_ethernet() {
  let Ok(()) = get_source_address(Medium::Ethernet);
}

fn get_source_address(medium: Medium) -> core::result::Result<(), console_core_never::Never> {
  {
    let Ok((mut interface, _, _)) = setup(medium);

    const OWN_UNIQUE_LOCAL_ADDR1: InternetProtocolVersion4Address =
      InternetProtocolVersion4Address::new(172, 18, 1, 2);
    const OWN_UNIQUE_LOCAL_ADDR2: InternetProtocolVersion4Address =
      InternetProtocolVersion4Address::new(172, 24, 24, 14);

    assert_eq!(
      interface.update_internet_addresses(|addrs| {
        addrs.clear();

        let Ok(internet_protocol_version4subnet) =
          InternetProtocolVersion4Subnet::new(OWN_UNIQUE_LOCAL_ADDR1, 24);
        assert!(matches!(
          addrs.try_push(InternetSubnet::InternetProtocolVersion4(
            internet_protocol_version4subnet,
          )),
          Ok(())
        ));
        assert!(matches!(
          addrs.try_push(InternetSubnet::InternetProtocolVersion4({
            let Ok(explicit_value) =
              InternetProtocolVersion4Subnet::new(OWN_UNIQUE_LOCAL_ADDR2, 24);
            explicit_value
          },)),
          Ok(())
        ));
      }),
      Ok(())
    );

    const UNIQUE_LOCAL_ADDR1: InternetProtocolVersion4Address =
      InternetProtocolVersion4Address::new(172, 18, 1, 254);
    const UNIQUE_LOCAL_ADDR2: InternetProtocolVersion4Address =
      InternetProtocolVersion4Address::new(172, 24, 24, 12);
    const UNIQUE_LOCAL_ADDR3: InternetProtocolVersion4Address =
      InternetProtocolVersion4Address::new(172, 24, 23, 254);

    let Ok(version_4_source_address) = interface
      .inner
      .get_version_4_source_address(&UNIQUE_LOCAL_ADDR1);
    assert_eq!(version_4_source_address, Some(OWN_UNIQUE_LOCAL_ADDR1));

    let Ok(interface_version_4_source_address) = interface
      .inner
      .get_version_4_source_address(&UNIQUE_LOCAL_ADDR2);
    assert_eq!(
      interface_version_4_source_address,
      Some(OWN_UNIQUE_LOCAL_ADDR2)
    );
    assert_eq!(
      {
        let Ok(explicit_value) = interface
          .inner
          .get_version_4_source_address(&UNIQUE_LOCAL_ADDR3);
        explicit_value
      },
      Some(OWN_UNIQUE_LOCAL_ADDR1)
    );
  };

  Ok(())
}

#[test]
fn get_source_address_empty_interface_ip() {
  let Ok(()) = get_source_address_empty_interface(Medium::Internet);
}

#[test]
fn get_source_address_empty_interface_ethernet() {
  let Ok(()) = get_source_address_empty_interface(Medium::Ethernet);
}

fn get_source_address_empty_interface(
  medium: Medium,
) -> core::result::Result<(), console_core_never::Never> {
  {
    let Ok((mut interface, _, _)) = setup(medium);

    assert_eq!(
      interface.update_internet_addresses(|ips| ips.clear()),
      Ok(())
    );

    const UNIQUE_LOCAL_ADDR1: InternetProtocolVersion4Address =
      InternetProtocolVersion4Address::new(172, 18, 1, 254);
    const UNIQUE_LOCAL_ADDR2: InternetProtocolVersion4Address =
      InternetProtocolVersion4Address::new(172, 24, 24, 12);
    const UNIQUE_LOCAL_ADDR3: InternetProtocolVersion4Address =
      InternetProtocolVersion4Address::new(172, 24, 23, 254);

    let Ok(version_4_source_address) = interface
      .inner
      .get_version_4_source_address(&UNIQUE_LOCAL_ADDR1);
    assert_eq!(version_4_source_address, None);
    let Ok(interface_version_4_source_address) = interface
      .inner
      .get_version_4_source_address(&UNIQUE_LOCAL_ADDR2);
    assert_eq!(interface_version_4_source_address, None);
    assert_eq!(
      {
        let Ok(explicit_value) = interface
          .inner
          .get_version_4_source_address(&UNIQUE_LOCAL_ADDR3);
        explicit_value
      },
      None
    );
  };

  Ok(())
}
