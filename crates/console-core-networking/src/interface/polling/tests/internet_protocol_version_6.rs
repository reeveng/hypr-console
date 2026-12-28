use super::*;

fn parse_ipv6(data: &[u8]) -> crate::wire::Result<Packet<'_>> {
  let ipv6_header = InternetProtocolVersion6Packet::new_checked(data)?;
  let internet_protocol_version_6 = InternetProtocolVersion6Representation::parse(&ipv6_header)?;

  match internet_protocol_version_6.next_header {
    InternetProtocol::HopByHop => Err(crate::wire::Error),
    InternetProtocol::InternetControlMessageProtocol => Err(crate::wire::Error),
    InternetProtocol::InternetGroupManagementProtocol => Err(crate::wire::Error),
    InternetProtocol::TransmissionControlProtocol => Err(crate::wire::Error),
    InternetProtocol::UserDatagramProtocol => Err(crate::wire::Error),
    InternetProtocol::InternetProtocolVersion6Route => Err(crate::wire::Error),
    InternetProtocol::InternetProtocolVersion6Frag => Err(crate::wire::Error),
    InternetProtocol::InternetSecEsp => Err(crate::wire::Error),
    InternetProtocol::InternetSecAh => Err(crate::wire::Error),
    InternetProtocol::InternetControlMessageProtocolVersion6 => {
      let Ok(payload) = ipv6_header.payload();
      parse_payload(internet_protocol_version_6, payload)
    }
    InternetProtocol::InternetProtocolVersion6NoNxt => Err(crate::wire::Error),
    InternetProtocol::InternetProtocolVersion6Opts => Err(crate::wire::Error),
    InternetProtocol::Unknown(_) => Err(crate::wire::Error),
  }
}

fn parse_payload(
  internet_protocol_version_6: InternetProtocolVersion6Representation,
  payload: &[u8],
) -> crate::wire::Result<Packet<'_>> {
  let packet_header = InternetControlMessageProtocolVersion6Packet::new_checked(payload)?;
  let internet_control_message_protocol =
    InternetControlMessageProtocolVersion6Representation::parse(
      &internet_protocol_version_6.src_addr,
      &internet_protocol_version_6.dst_addr,
      &packet_header,
      &Default::default(),
    )?;
  let Ok(packet) = Packet::new_ipv6(
    internet_protocol_version_6,
    InternetPayload::InternetControlMessageProtocolVersion6(internet_control_message_protocol),
  );

  Ok(packet)
}

#[test]
fn any_ip_ip() {
  assert_eq!(any_ip(Medium::Internet), Ok(()));
}

#[test]
fn any_ip_ethernet() {
  assert_eq!(any_ip(Medium::Ethernet), Ok(()));
}

fn any_ip(medium: Medium) -> crate::wire::Result<()> {
  {
    let data = [
      0x60, 0x0, 0x0, 0x0, 0x0, 0x8, 0x3a, 0x40, 0xfd, 0xbe, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
      0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x2, 0xfd, 0xbe, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
      0x0, 0x0, 0x0, 0x0, 0x3, 0x80, 0x0, 0x84, 0x3a, 0x0, 0x0, 0x0, 0x0,
    ];

    let Ok(expected) = Packet::new_ipv6(
      InternetProtocolVersion6Representation {
        src_addr: InternetProtocolVersion6Address::new(0xfdbe, 0, 0, 0, 0, 0, 0, 0x0002),
        dst_addr: InternetProtocolVersion6Address::new(0xfdbe, 0, 0, 0, 0, 0, 0, 0x0003),
        hop_limit: 64,
        next_header: InternetProtocol::InternetControlMessageProtocolVersion6,
        payload_len: 8,
      },
      InternetPayload::InternetControlMessageProtocolVersion6(
        InternetControlMessageProtocolVersion6Representation::EchoRequest {
          ident: 0,
          seq_no: 0,
          data: b"",
        },
      ),
    );
    assert_eq!(parse_ipv6(&data), Ok(expected));

    let Ok((mut interface, mut sockets, _device)) = setup(medium);

    let Ok(routes_mut) = interface.routes_mut();
    let Ok(()) = routes_mut.update(|routes| {
      let Ok(internet_protocol_version6subnet) = InternetProtocolVersion6Subnet::new(
        InternetProtocolVersion6Address::new(0xfdbe, 0, 0, 0, 0, 0, 0, 0),
        64,
      );
      assert!(matches!(
        routes.try_push(crate::interface::Route {
          cidr: InternetSubnet::InternetProtocolVersion6(internet_protocol_version6subnet),
          via_router: InternetAddress::InternetProtocolVersion6(
            InternetProtocolVersion6Address::new(0xfdbe, 0, 0, 0, 0, 0, 0, 0x0001),
          ),
          preferred_until: None,
          expires_at: None,
        }),
        Ok(())
      ));
    });

    let Ok(process_ipv6) = interface.inner.process_ipv6(
      &mut sockets,
      DevicePacketMetadata::default(),
      HardwareAddress::default(),
      &{ InternetProtocolVersion6Packet::new_checked(data.as_slice())? },
    );
    assert_eq!(process_ipv6, None);

    let Ok(()) = interface.set_any_ip(crate::explicit_answers::AnyInternetAddress::Enabled);
    let Ok(interface_process_ipv6) = interface.inner.process_ipv6(
      &mut sockets,
      DevicePacketMetadata::default(),
      HardwareAddress::default(),
      &{ InternetProtocolVersion6Packet::new_checked(data.as_slice())? },
    );
    assert!(interface_process_ipv6.is_some());
  };

  Ok(())
}

#[test]
fn multicast_source_address_ip() {
  assert_eq!(multicast_source_address(Medium::Internet), Ok(()));
}

#[test]
fn multicast_source_address_ethernet() {
  assert_eq!(multicast_source_address(Medium::Ethernet), Ok(()));
}

fn multicast_source_address(medium: Medium) -> crate::wire::Result<()> {
  {
    let data = [
      0x60, 0x0, 0x0, 0x0, 0x0, 0x0, 0xc, 0x40, 0xff, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
      0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x1, 0xfd, 0xbe, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
      0x0, 0x0, 0x0, 0x0, 0x1,
    ];

    let response = None;

    let Ok((mut interface, mut sockets, _device)) = setup(medium);

    let Ok(process_ipv6) = interface.inner.process_ipv6(
      &mut sockets,
      DevicePacketMetadata::default(),
      HardwareAddress::default(),
      &{ InternetProtocolVersion6Packet::new_checked(data.as_slice())? },
    );
    assert_eq!(process_ipv6, response);
  };

  Ok(())
}

#[test]
fn hop_by_hop_skip_with_icmp_ip() {
  assert_eq!(hop_by_hop_skip_with_icmp(Medium::Internet), Ok(()));
}

#[test]
fn hop_by_hop_skip_with_icmp_ethernet() {
  assert_eq!(hop_by_hop_skip_with_icmp(Medium::Ethernet), Ok(()));
}

fn hop_by_hop_skip_with_icmp(medium: Medium) -> crate::wire::Result<()> {
  {
    let data = [
      0x60, 0x0, 0x0, 0x0, 0x0, 0x1b, 0x0, 0x40, 0xfd, 0xbe, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
      0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x2, 0xfd, 0xbe, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
      0x0, 0x0, 0x0, 0x0, 0x1, 0x3a, 0x0, 0x1, 0x0, 0xf, 0x0, 0x1, 0x0, 0x80, 0x0, 0x2c, 0x88,
      0x0, 0x2a, 0x1, 0xa4, 0x4c, 0x6f, 0x72, 0x65, 0x6d, 0x20, 0x49, 0x70, 0x73, 0x75, 0x6d,
    ];

    let Ok(packet) = Packet::new_ipv6(
      InternetProtocolVersion6Representation {
        src_addr: InternetProtocolVersion6Address::new(0xfdbe, 0, 0, 0, 0, 0, 0, 0x0001),
        dst_addr: InternetProtocolVersion6Address::new(0xfdbe, 0, 0, 0, 0, 0, 0, 0x0002),
        hop_limit: 64,
        next_header: InternetProtocol::InternetControlMessageProtocolVersion6,
        payload_len: 19,
      },
      InternetPayload::InternetControlMessageProtocolVersion6(
        InternetControlMessageProtocolVersion6Representation::EchoReply {
          ident: 42,
          seq_no: 420,
          data: b"Lorem Ipsum",
        },
      ),
    );
    let response = Some(packet);

    let Ok((mut interface, mut sockets, _device)) = setup(medium);

    let Ok(process_ipv6) = interface.inner.process_ipv6(
      &mut sockets,
      DevicePacketMetadata::default(),
      HardwareAddress::default(),
      &{ InternetProtocolVersion6Packet::new_checked(data.as_slice())? },
    );
    assert_eq!(process_ipv6, response);
  };

  Ok(())
}

#[test]
fn hop_by_hop_discard_with_icmp_ip() {
  assert_eq!(hop_by_hop_discard_with_icmp(Medium::Internet), Ok(()));
}

#[test]
fn hop_by_hop_discard_with_icmp_ethernet() {
  assert_eq!(hop_by_hop_discard_with_icmp(Medium::Ethernet), Ok(()));
}

fn hop_by_hop_discard_with_icmp(medium: Medium) -> crate::wire::Result<()> {
  {
    let data = [
      0x60, 0x0, 0x0, 0x0, 0x0, 0x1b, 0x0, 0x40, 0xfd, 0xbe, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
      0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x2, 0xfd, 0xbe, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
      0x0, 0x0, 0x0, 0x0, 0x1, 0x3a, 0x0, 0x1, 0x0, 0x40, 0x0, 0x1, 0x0, 0x80, 0x0, 0x2c, 0x88,
      0x0, 0x2a, 0x1, 0xa4, 0x4c, 0x6f, 0x72, 0x65, 0x6d, 0x20, 0x49, 0x70, 0x73, 0x75, 0x6d,
    ];

    let response = None;

    let Ok((mut interface, mut sockets, _device)) = setup(medium);

    let Ok(process_ipv6) = interface.inner.process_ipv6(
      &mut sockets,
      DevicePacketMetadata::default(),
      HardwareAddress::default(),
      &{ InternetProtocolVersion6Packet::new_checked(data.as_slice())? },
    );
    assert_eq!(process_ipv6, response);
  };

  Ok(())
}

#[test]
fn hop_by_hop_discard_param_problem() -> ::core::result::Result<(), crate::wire::Error> {
  let medium = Medium::Internet;

  let data = [
    0x60, 0x0, 0x0, 0x0, 0x0, 0x1b, 0x0, 0x40, 0xfd, 0xbe, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
    0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x2, 0xfd, 0xbe, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
    0x0, 0x0, 0x0, 0x0, 0x1, 0x3a, 0x0, 0xC0, 0x0, 0x40, 0x0, 0x1, 0x0, 0x80, 0x0, 0x2c, 0x88,
    0x0, 0x2a, 0x1, 0xa4, 0x4c, 0x6f, 0x72, 0x65, 0x6d, 0x20, 0x49, 0x70, 0x73, 0x75, 0x6d,
  ];

  let Ok(packet) = Packet::new_ipv6(
    InternetProtocolVersion6Representation {
      src_addr: InternetProtocolVersion6Address::new(0xfdbe, 0, 0, 0, 0, 0, 0, 1),
      dst_addr: InternetProtocolVersion6Address::new(0xfdbe, 0, 0, 0, 0, 0, 0, 2),
      next_header: InternetProtocol::InternetControlMessageProtocolVersion6,
      payload_len: 75,
      hop_limit: 64,
    },
    InternetPayload::InternetControlMessageProtocolVersion6(
      InternetControlMessageProtocolVersion6Representation::ParamProblem {
        reason: InternetControlMessageProtocolVersion6ParamProblem::UnrecognizedOption,
        pointer: 40,
        header: InternetProtocolVersion6Representation {
          src_addr: InternetProtocolVersion6Address::new(0xfdbe, 0, 0, 0, 0, 0, 0, 2),
          dst_addr: InternetProtocolVersion6Address::new(0xfdbe, 0, 0, 0, 0, 0, 0, 1),
          next_header: InternetProtocol::HopByHop,
          payload_len: 27,
          hop_limit: 64,
        },
        data: &[
          0x3a, 0x0, 0xC0, 0x0, 0x40, 0x0, 0x1, 0x0, 0x80, 0x0, 0x2c, 0x88, 0x0, 0x2a, 0x1, 0xa4,
          0x4c, 0x6f, 0x72, 0x65, 0x6d, 0x20, 0x49, 0x70, 0x73, 0x75, 0x6d,
        ],
      },
    ),
  );
  let response = Some(packet);

  let Ok((mut interface, mut sockets, _device)) = setup(medium);

  let incoming = InternetProtocolVersion6Packet::new_checked(data.as_slice())?;
  let Ok(process_ipv6) = interface.inner.process_ipv6(
    &mut sockets,
    DevicePacketMetadata::default(),
    HardwareAddress::default(),
    &incoming,
  );
  assert_eq!(process_ipv6, response);
  Ok(())
}

#[test]
fn hop_by_hop_discard_with_multicast() -> ::core::result::Result<(), crate::wire::Error> {
  let medium = Medium::Internet;

  let data = [
    0x60, 0x0, 0x0, 0x0, 0x0, 0x1b, 0x0, 0x40, 0xfd, 0xbe, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
    0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x2, 0xff, 0x02, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
    0x0, 0x0, 0x0, 0x0, 0x1, 0x3a, 0x0, 0x80, 0x0, 0x40, 0x0, 0x1, 0x0, 0x80, 0x0, 0x2c, 0x88,
    0x0, 0x2a, 0x1, 0xa4, 0x4c, 0x6f, 0x72, 0x65, 0x6d, 0x20, 0x49, 0x70, 0x73, 0x75, 0x6d,
  ];

  let Ok(packet) = Packet::new_ipv6(
    InternetProtocolVersion6Representation {
      src_addr: InternetProtocolVersion6Address::new(0xfdbe, 0, 0, 0, 0, 0, 0, 1),
      dst_addr: InternetProtocolVersion6Address::new(0xfdbe, 0, 0, 0, 0, 0, 0, 2),
      next_header: InternetProtocol::InternetControlMessageProtocolVersion6,
      payload_len: 75,
      hop_limit: 64,
    },
    InternetPayload::InternetControlMessageProtocolVersion6(
      InternetControlMessageProtocolVersion6Representation::ParamProblem {
        reason: InternetControlMessageProtocolVersion6ParamProblem::UnrecognizedOption,
        pointer: 40,
        header: InternetProtocolVersion6Representation {
          src_addr: InternetProtocolVersion6Address::new(0xfdbe, 0, 0, 0, 0, 0, 0, 2),
          dst_addr: InternetProtocolVersion6Address::new(0xff02, 0, 0, 0, 0, 0, 0, 1),
          next_header: InternetProtocol::HopByHop,
          payload_len: 27,
          hop_limit: 64,
        },
        data: &[
          0x3a, 0x0, 0x80, 0x0, 0x40, 0x0, 0x1, 0x0, 0x80, 0x0, 0x2c, 0x88, 0x0, 0x2a, 0x1, 0xa4,
          0x4c, 0x6f, 0x72, 0x65, 0x6d, 0x20, 0x49, 0x70, 0x73, 0x75, 0x6d,
        ],
      },
    ),
  );
  let response = Some(packet);

  let Ok((mut interface, mut sockets, _device)) = setup(medium);

  let incoming = InternetProtocolVersion6Packet::new_checked(data.as_slice())?;
  let Ok(process_ipv6) = interface.inner.process_ipv6(
    &mut sockets,
    DevicePacketMetadata::default(),
    HardwareAddress::default(),
    &incoming,
  );
  assert_eq!(process_ipv6, response);
  Ok(())
}

#[test]
fn imcp_empty_echo_request_ip() {
  assert_eq!(imcp_empty_echo_request(Medium::Internet), Ok(()));
}

#[test]
fn imcp_empty_echo_request_ethernet() {
  assert_eq!(imcp_empty_echo_request(Medium::Ethernet), Ok(()));
}

fn imcp_empty_echo_request(medium: Medium) -> crate::wire::Result<()> {
  {
    let data = [
      0x60, 0x0, 0x0, 0x0, 0x0, 0x8, 0x3a, 0x40, 0xfd, 0xbe, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
      0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x2, 0xfd, 0xbe, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
      0x0, 0x0, 0x0, 0x0, 0x1, 0x80, 0x0, 0x84, 0x3c, 0x0, 0x0, 0x0, 0x0,
    ];

    assert_eq!(
      parse_ipv6(&data),
      Ok({
        let Ok(explicit_value) = Packet::new_ipv6(
          InternetProtocolVersion6Representation {
            src_addr: InternetProtocolVersion6Address::new(0xfdbe, 0, 0, 0, 0, 0, 0, 0x0002),
            dst_addr: InternetProtocolVersion6Address::new(0xfdbe, 0, 0, 0, 0, 0, 0, 0x0001),
            hop_limit: 64,
            next_header: InternetProtocol::InternetControlMessageProtocolVersion6,
            payload_len: 8,
          },
          InternetPayload::InternetControlMessageProtocolVersion6(
            InternetControlMessageProtocolVersion6Representation::EchoRequest {
              ident: 0,
              seq_no: 0,
              data: b"",
            },
          ),
        );
        explicit_value
      })
    );

    let Ok(packet) = Packet::new_ipv6(
      InternetProtocolVersion6Representation {
        src_addr: InternetProtocolVersion6Address::new(0xfdbe, 0, 0, 0, 0, 0, 0, 0x0001),
        dst_addr: InternetProtocolVersion6Address::new(0xfdbe, 0, 0, 0, 0, 0, 0, 0x0002),
        hop_limit: 64,
        next_header: InternetProtocol::InternetControlMessageProtocolVersion6,
        payload_len: 8,
      },
      InternetPayload::InternetControlMessageProtocolVersion6(
        InternetControlMessageProtocolVersion6Representation::EchoReply {
          ident: 0,
          seq_no: 0,
          data: b"",
        },
      ),
    );
    let response = Some(packet);

    let Ok((mut interface, mut sockets, _device)) = setup(medium);

    let Ok(process_ipv6) = interface.inner.process_ipv6(
      &mut sockets,
      DevicePacketMetadata::default(),
      HardwareAddress::default(),
      &{ InternetProtocolVersion6Packet::new_checked(data.as_slice())? },
    );
    assert_eq!(process_ipv6, response);
  };

  Ok(())
}

#[test]
fn icmp_echo_request_ip() {
  assert_eq!(icmp_echo_request(Medium::Internet), Ok(()));
}

#[test]
fn icmp_echo_request_ethernet() {
  assert_eq!(icmp_echo_request(Medium::Ethernet), Ok(()));
}

fn icmp_echo_request(medium: Medium) -> crate::wire::Result<()> {
  {
    let data = [
      0x60, 0x0, 0x0, 0x0, 0x0, 0x13, 0x3a, 0x40, 0xfd, 0xbe, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
      0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x2, 0xfd, 0xbe, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
      0x0, 0x0, 0x0, 0x0, 0x1, 0x80, 0x0, 0x2c, 0x88, 0x0, 0x2a, 0x1, 0xa4, 0x4c, 0x6f, 0x72,
      0x65, 0x6d, 0x20, 0x49, 0x70, 0x73, 0x75, 0x6d,
    ];

    assert_eq!(
      parse_ipv6(&data),
      Ok({
        let Ok(explicit_value) = Packet::new_ipv6(
          InternetProtocolVersion6Representation {
            src_addr: InternetProtocolVersion6Address::new(0xfdbe, 0, 0, 0, 0, 0, 0, 0x0002),
            dst_addr: InternetProtocolVersion6Address::new(0xfdbe, 0, 0, 0, 0, 0, 0, 0x0001),
            hop_limit: 64,
            next_header: InternetProtocol::InternetControlMessageProtocolVersion6,
            payload_len: 19,
          },
          InternetPayload::InternetControlMessageProtocolVersion6(
            InternetControlMessageProtocolVersion6Representation::EchoRequest {
              ident: 42,
              seq_no: 420,
              data: b"Lorem Ipsum",
            },
          ),
        );
        explicit_value
      })
    );

    let Ok(packet) = Packet::new_ipv6(
      InternetProtocolVersion6Representation {
        src_addr: InternetProtocolVersion6Address::new(0xfdbe, 0, 0, 0, 0, 0, 0, 0x0001),
        dst_addr: InternetProtocolVersion6Address::new(0xfdbe, 0, 0, 0, 0, 0, 0, 0x0002),
        hop_limit: 64,
        next_header: InternetProtocol::InternetControlMessageProtocolVersion6,
        payload_len: 19,
      },
      InternetPayload::InternetControlMessageProtocolVersion6(
        InternetControlMessageProtocolVersion6Representation::EchoReply {
          ident: 42,
          seq_no: 420,
          data: b"Lorem Ipsum",
        },
      ),
    );
    let response = Some(packet);

    let Ok((mut interface, mut sockets, _device)) = setup(medium);

    let Ok(process_ipv6) = interface.inner.process_ipv6(
      &mut sockets,
      DevicePacketMetadata::default(),
      HardwareAddress::default(),
      &{ InternetProtocolVersion6Packet::new_checked(data.as_slice())? },
    );
    assert_eq!(process_ipv6, response);
  };

  Ok(())
}

#[test]
fn icmp_echo_reply_as_input_ip() {
  assert_eq!(icmp_echo_reply_as_input(Medium::Internet), Ok(()));
}

#[test]
fn icmp_echo_reply_as_input_ethernet() {
  assert_eq!(icmp_echo_reply_as_input(Medium::Ethernet), Ok(()));
}

fn icmp_echo_reply_as_input(medium: Medium) -> crate::wire::Result<()> {
  {
    let data = [
      0x60, 0x0, 0x0, 0x0, 0x0, 0x13, 0x3a, 0x40, 0xfd, 0xbe, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
      0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x2, 0xfd, 0xbe, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
      0x0, 0x0, 0x0, 0x0, 0x1, 0x81, 0x0, 0x2d, 0x56, 0x0, 0x0, 0x0, 0x0, 0x4c, 0x6f, 0x72, 0x65,
      0x6d, 0x20, 0x49, 0x70, 0x73, 0x75, 0x6d,
    ];

    assert_eq!(
      parse_ipv6(&data),
      Ok({
        let Ok(explicit_value) = Packet::new_ipv6(
          InternetProtocolVersion6Representation {
            src_addr: InternetProtocolVersion6Address::new(0xfdbe, 0, 0, 0, 0, 0, 0, 0x0002),
            dst_addr: InternetProtocolVersion6Address::new(0xfdbe, 0, 0, 0, 0, 0, 0, 0x0001),
            hop_limit: 64,
            next_header: InternetProtocol::InternetControlMessageProtocolVersion6,
            payload_len: 19,
          },
          InternetPayload::InternetControlMessageProtocolVersion6(
            InternetControlMessageProtocolVersion6Representation::EchoReply {
              ident: 0,
              seq_no: 0,
              data: b"Lorem Ipsum",
            },
          ),
        );
        explicit_value
      })
    );

    let response = None;

    let Ok((mut interface, mut sockets, _device)) = setup(medium);

    let Ok(process_ipv6) = interface.inner.process_ipv6(
      &mut sockets,
      DevicePacketMetadata::default(),
      HardwareAddress::default(),
      &{ InternetProtocolVersion6Packet::new_checked(data.as_slice())? },
    );
    assert_eq!(process_ipv6, response);
  };

  Ok(())
}

#[test]
fn unknown_proto_with_multicast_dst_address_ip() {
  assert_eq!(
    unknown_proto_with_multicast_dst_address(Medium::Internet),
    Ok(())
  );
}

#[test]
fn unknown_proto_with_multicast_dst_address_ethernet() {
  assert_eq!(
    unknown_proto_with_multicast_dst_address(Medium::Ethernet),
    Ok(())
  );
}

fn unknown_proto_with_multicast_dst_address(medium: Medium) -> crate::wire::Result<()> {
  {
    let data = [
      0x60, 0x0, 0x0, 0x0, 0x0, 0x0, 0xc, 0x40, 0xfd, 0xbe, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
      0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x2, 0xff, 0x2, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
      0x0, 0x0, 0x0, 0x0, 0x1,
    ];

    let Ok(packet) = Packet::new_ipv6(
      InternetProtocolVersion6Representation {
        src_addr: InternetProtocolVersion6Address::new(0xfdbe, 0, 0, 0, 0, 0, 0, 0x0001),
        dst_addr: InternetProtocolVersion6Address::new(0xfdbe, 0, 0, 0, 0, 0, 0, 0x0002),
        hop_limit: 64,
        next_header: InternetProtocol::InternetControlMessageProtocolVersion6,
        payload_len: 48,
      },
      InternetPayload::InternetControlMessageProtocolVersion6(
        InternetControlMessageProtocolVersion6Representation::ParamProblem {
          reason: InternetControlMessageProtocolVersion6ParamProblem::UnrecognizedNxtHdr,
          pointer: 40,
          header: InternetProtocolVersion6Representation {
            src_addr: InternetProtocolVersion6Address::new(0xfdbe, 0, 0, 0, 0, 0, 0, 0x0002),
            dst_addr: InternetProtocolVersion6Address::new(0xff02, 0, 0, 0, 0, 0, 0, 0x0001),
            hop_limit: 64,
            next_header: InternetProtocol::Unknown(0x0c),
            payload_len: 0,
          },
          data: &[],
        },
      ),
    );
    let response = Some(packet);

    let Ok((mut interface, mut sockets, _device)) = setup(medium);

    let Ok(process_ipv6) = interface.inner.process_ipv6(
      &mut sockets,
      DevicePacketMetadata::default(),
      HardwareAddress::default(),
      &{ InternetProtocolVersion6Packet::new_checked(data.as_slice())? },
    );
    assert_eq!(process_ipv6, response);
  };

  Ok(())
}

#[test]
fn unknown_proto_ip() {
  assert_eq!(unknown_proto(Medium::Internet), Ok(()));
}

#[test]
fn unknown_proto_ethernet() {
  assert_eq!(unknown_proto(Medium::Ethernet), Ok(()));
}

fn unknown_proto(medium: Medium) -> crate::wire::Result<()> {
  {
    let data = [
      0x60, 0x0, 0x0, 0x0, 0x0, 0x0, 0xc, 0x40, 0xfd, 0xbe, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
      0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x2, 0xfd, 0xbe, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
      0x0, 0x0, 0x0, 0x0, 0x1,
    ];

    let Ok(packet) = Packet::new_ipv6(
      InternetProtocolVersion6Representation {
        src_addr: InternetProtocolVersion6Address::new(0xfdbe, 0, 0, 0, 0, 0, 0, 0x0001),
        dst_addr: InternetProtocolVersion6Address::new(0xfdbe, 0, 0, 0, 0, 0, 0, 0x0002),
        hop_limit: 64,
        next_header: InternetProtocol::InternetControlMessageProtocolVersion6,
        payload_len: 48,
      },
      InternetPayload::InternetControlMessageProtocolVersion6(
        InternetControlMessageProtocolVersion6Representation::ParamProblem {
          reason: InternetControlMessageProtocolVersion6ParamProblem::UnrecognizedNxtHdr,
          pointer: 40,
          header: InternetProtocolVersion6Representation {
            src_addr: InternetProtocolVersion6Address::new(0xfdbe, 0, 0, 0, 0, 0, 0, 0x0002),
            dst_addr: InternetProtocolVersion6Address::new(0xfdbe, 0, 0, 0, 0, 0, 0, 0x0001),
            hop_limit: 64,
            next_header: InternetProtocol::Unknown(0x0c),
            payload_len: 0,
          },
          data: &[],
        },
      ),
    );
    let response = Some(packet);

    let Ok((mut interface, mut sockets, _device)) = setup(medium);

    let Ok(process_ipv6) = interface.inner.process_ipv6(
      &mut sockets,
      DevicePacketMetadata::default(),
      HardwareAddress::default(),
      &{ InternetProtocolVersion6Packet::new_checked(data.as_slice())? },
    );
    assert_eq!(process_ipv6, response);
  };

  Ok(())
}

#[test]
fn ndisc_neighbor_advertisement_ethernet() -> ::core::result::Result<(), crate::wire::Error> {
  let medium = Medium::Ethernet;
  let data = [
    0x60, 0x0, 0x0, 0x0, 0x0, 0x20, 0x3a, 0xff, 0xfd, 0xbe, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
    0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x2, 0xfd, 0xbe, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
    0x0, 0x0, 0x0, 0x0, 0x1, 0x88, 0x0, 0x3b, 0x9f, 0x40, 0x0, 0x0, 0x0, 0xfe, 0x80, 0x0, 0x0,
    0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x2, 0x2, 0x1, 0x0, 0x0, 0x0, 0x0,
    0x0, 0x1,
  ];

  assert_eq!(
    parse_ipv6(&data),
    Ok({
      let Ok(explicit_value) = Packet::new_ipv6(
        InternetProtocolVersion6Representation {
          src_addr: InternetProtocolVersion6Address::new(0xfdbe, 0, 0, 0, 0, 0, 0, 0x0002),
          dst_addr: InternetProtocolVersion6Address::new(0xfdbe, 0, 0, 0, 0, 0, 0, 0x0001),
          hop_limit: 255,
          next_header: InternetProtocol::InternetControlMessageProtocolVersion6,
          payload_len: 32,
        },
        InternetPayload::InternetControlMessageProtocolVersion6(
          InternetControlMessageProtocolVersion6Representation::NeighborDiscovery(
            NeighborDiscoveryRepresentation::NeighborAdvert {
              flags: NeighborDiscoveryNeighborFlags::SOLICITED,
              target_addr: InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 0x0002),
              lladdr: Some({
                let Ok(explicit_value) = RawHardwareAddress::from_bytes(&[0, 0, 0, 0, 0, 1]);
                explicit_value
              }),
            },
          ),
        ),
      );
      explicit_value
    })
  );

  let response = None;

  let Ok((mut interface, mut sockets, _device)) = setup(medium);

  let incoming = InternetProtocolVersion6Packet::new_checked(data.as_slice())?;
  let Ok(process_ipv6) = interface.inner.process_ipv6(
    &mut sockets,
    DevicePacketMetadata::default(),
    HardwareAddress::default(),
    &incoming,
  );
  assert_eq!(process_ipv6, response);

  let Ok(lookup) = interface.inner.neighbor_cache.lookup(
    &InternetAddress::InternetProtocolVersion6(InternetProtocolVersion6Address::new(
      0xfdbe, 0, 0, 0, 0, 0, 0, 0x0002,
    )),
    interface.inner.now,
  );
  let Ok(ethernet_address) = EthernetAddress::from_bytes(&[0, 0, 0, 0, 0, 1]);
  assert_eq!(
    lookup,
    neighbor::Answer::Found(HardwareAddress::Ethernet(ethernet_address)),
  );
  Ok(())
}

#[test]
fn ndisc_neighbor_advertisement_ethernet_multicast_addr()
-> ::core::result::Result<(), crate::wire::Error> {
  let medium = Medium::Ethernet;
  let data = [
    0x60, 0x0, 0x0, 0x0, 0x0, 0x20, 0x3a, 0xff, 0xfd, 0xbe, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
    0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x2, 0xfd, 0xbe, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
    0x0, 0x0, 0x0, 0x0, 0x1, 0x88, 0x0, 0x3b, 0xa0, 0x40, 0x0, 0x0, 0x0, 0xfe, 0x80, 0x0, 0x0,
    0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x2, 0x2, 0x1, 0xff, 0xff, 0xff, 0xff,
    0xff, 0xff,
  ];

  assert_eq!(
    parse_ipv6(&data),
    Ok({
      let Ok(explicit_value) = Packet::new_ipv6(
        InternetProtocolVersion6Representation {
          src_addr: InternetProtocolVersion6Address::new(0xfdbe, 0, 0, 0, 0, 0, 0, 0x0002),
          dst_addr: InternetProtocolVersion6Address::new(0xfdbe, 0, 0, 0, 0, 0, 0, 0x0001),
          hop_limit: 255,
          next_header: InternetProtocol::InternetControlMessageProtocolVersion6,
          payload_len: 32,
        },
        InternetPayload::InternetControlMessageProtocolVersion6(
          InternetControlMessageProtocolVersion6Representation::NeighborDiscovery(
            NeighborDiscoveryRepresentation::NeighborAdvert {
              flags: NeighborDiscoveryNeighborFlags::SOLICITED,
              target_addr: InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 0x0002),
              lladdr: Some({
                let Ok(explicit_value) =
                  RawHardwareAddress::from_bytes(&[0xff, 0xff, 0xff, 0xff, 0xff, 0xff]);
                explicit_value
              }),
            },
          ),
        ),
      );
      explicit_value
    })
  );

  let response = None;

  let Ok((mut interface, mut sockets, _device)) = setup(medium);

  let incoming = InternetProtocolVersion6Packet::new_checked(data.as_slice())?;
  let Ok(process_ipv6) = interface.inner.process_ipv6(
    &mut sockets,
    DevicePacketMetadata::default(),
    HardwareAddress::default(),
    &incoming,
  );
  assert_eq!(process_ipv6, response);

  let Ok(lookup) = interface.inner.neighbor_cache.lookup(
    &InternetAddress::InternetProtocolVersion6(InternetProtocolVersion6Address::new(
      0xfdbe, 0, 0, 0, 0, 0, 0, 0x0002,
    )),
    interface.inner.now,
  );
  assert_eq!(lookup, neighbor::Answer::NotFound,);
  Ok(())
}

fn solicitation() -> Result<[u8; 86], Never> {
  let mut eth_bytes = [0; 86];
  let local_ip_addr = InternetProtocolVersion6Address::new(0xfdbe, 0, 0, 0, 0, 0, 0, 1);
  let remote_ip_addr = InternetProtocolVersion6Address::new(0xfdbe, 0, 0, 0, 0, 0, 0, 2);

  let remote_hw_addr = EthernetAddress([0x52, 0x54, 0x00, 0x00, 0x00, 0x00]);

  let solicit = InternetControlMessageProtocolVersion6Representation::NeighborDiscovery(
    NeighborDiscoveryRepresentation::NeighborSolicit {
      target_addr: local_ip_addr,
      lladdr: Some(Into::<crate::wire::RawHardwareAddress>::into(
        remote_hw_addr,
      )),
    },
  );
  let ip_repr =
    InternetRepresentation::InternetProtocolVersion6(InternetProtocolVersion6Representation {
      src_addr: remote_ip_addr,
      dst_addr: local_ip_addr.solicited_node(),
      next_header: InternetProtocol::InternetControlMessageProtocolVersion6,
      hop_limit: 0xff,

      payload_len: {
        let Ok(explicit_value) = solicit.buffer_len();
        explicit_value
      },
    });

  let Ok(mut frame) = EthernetFrame::new_unchecked(eth_bytes.as_mut_slice());
  let Ok(()) = frame.set_dst_addr(EthernetAddress([0x33, 0x33, 0x00, 0x00, 0x00, 0x00]));
  let Ok(()) = frame.set_src_addr(remote_hw_addr);
  let Ok(()) = frame.set_ethertype(EthernetProtocol::InternetProtocolVersion6);
  let Ok(payload_mut) = frame.payload_mut();
  let Ok(()) = ip_repr.emit(&mut *payload_mut, &ChecksumCapabilities::default());
  let Ok(()) = solicit.emit(
    &remote_ip_addr,
    &local_ip_addr.solicited_node(),
    &mut ({
      let Ok(explicit_value) = InternetControlMessageProtocolVersion6Packet::new_unchecked({
        let Ok(part) = crate::slice_storage::region_mut(
          payload_mut,
          {
            let Ok(explicit_value) = ip_repr.header_len();
            explicit_value
          }..,
        );
        part
      });
      explicit_value
    }),
    &ChecksumCapabilities::default(),
  );

  Ok(eth_bytes)
}

#[test]
fn test_handle_valid_ndisc_request() {
  let medium = Medium::Ethernet;
  let Ok((mut interface, mut sockets, _device)) = setup(medium);

  let Ok(eth_bytes) = solicitation();

  let local_ip_addr = InternetProtocolVersion6Address::new(0xfdbe, 0, 0, 0, 0, 0, 0, 1);
  let remote_ip_addr = InternetProtocolVersion6Address::new(0xfdbe, 0, 0, 0, 0, 0, 0, 2);
  let local_hw_addr = EthernetAddress([0x02, 0x02, 0x02, 0x02, 0x02, 0x02]);
  let remote_hw_addr = EthernetAddress([0x52, 0x54, 0x00, 0x00, 0x00, 0x00]);

  let icmpv6_expected = InternetControlMessageProtocolVersion6Representation::NeighborDiscovery(
    NeighborDiscoveryRepresentation::NeighborAdvert {
      flags: NeighborDiscoveryNeighborFlags::SOLICITED,
      target_addr: local_ip_addr,
      lladdr: Some(Into::<crate::wire::RawHardwareAddress>::into(local_hw_addr)),
    },
  );

  let Ok(payload_len) = icmpv6_expected.buffer_len();
  let ipv6_expected = InternetProtocolVersion6Representation {
    src_addr: local_ip_addr,
    dst_addr: remote_ip_addr,
    next_header: InternetProtocol::InternetControlMessageProtocolVersion6,
    hop_limit: 0xff,
    payload_len,
  };

  let Ok(process_ethernet) =
    interface
      .inner
      .process_ethernet(&mut sockets, DevicePacketMetadata::default(), &eth_bytes);
  let Ok(packet) = Packet::new_ipv6(
    ipv6_expected,
    InternetPayload::InternetControlMessageProtocolVersion6(icmpv6_expected),
  );
  assert_eq!(process_ethernet, Some(EthernetPacket::Internet(packet)));

  assert_eq!(
    interface.inner.lookup_hardware_addr(
      MockTxToken,
      &InternetAddress::InternetProtocolVersion6(remote_ip_addr),
    ),
    Ok((remote_hw_addr, MockTxToken))
  );
}

#[test]
fn test_solicited_node_addrs_ip() {
  let Ok(()) = test_solicited_node_addrs(Medium::Internet);
}

#[test]
fn test_solicited_node_addrs_ethernet() {
  let Ok(()) = test_solicited_node_addrs(Medium::Ethernet);
}

fn test_solicited_node_addrs(
  medium: Medium,
) -> core::result::Result<(), console_core_never::Never> {
  {
    let Ok((mut interface, _, _)) = setup(medium);
    let mut new_addrs = console_core_fixed_capacity_vectors::FixedVec::<
      InternetSubnet,
      INTERFACE_ADDRESS_CAPACITY,
    >::new();
    let Ok(v6) = InternetAddress::v6([0xfe80, 0, 0, 0, 1, 2, 0, 2]);
    let Ok(internet_subnet) = InternetSubnet::new(v6, 64);
    assert!(matches!(new_addrs.try_push(internet_subnet), Ok(())));
    let Ok(internet_address_v6) = InternetAddress::v6([0xfe80, 0, 0, 0, 3, 4, 0, 0xffff]);
    assert!(matches!(
      new_addrs.try_push({
        let Ok(explicit_value) = InternetSubnet::new(internet_address_v6, 64);
        explicit_value
      }),
      Ok(())
    ));
    assert_eq!(
      interface.update_internet_addresses(|addrs| {
        new_addrs.extend(addrs.to_vec());
        *addrs = new_addrs;
      }),
      Ok(())
    );
    let Ok(has_solicited_node) =
      interface
        .inner
        .has_solicited_node(InternetProtocolVersion6Address::new(
          0xff02, 0, 0, 0, 0, 1, 0xff00, 0x0002,
        ));
    assert!(matches!(
      has_solicited_node,
      crate::explicit_answers::Presence::Present
    ));
    let Ok(interface_has_solicited_node) =
      interface
        .inner
        .has_solicited_node(InternetProtocolVersion6Address::new(
          0xff02, 0, 0, 0, 0, 1, 0xff00, 0xffff,
        ));
    assert!(matches!(
      interface_has_solicited_node,
      crate::explicit_answers::Presence::Present
    ));
    assert!(!matches!(
      {
        let Ok(explicit_value) =
          interface
            .inner
            .has_solicited_node(InternetProtocolVersion6Address::new(
              0xff02, 0, 0, 0, 0, 1, 0xff00, 0x0003,
            ));
        explicit_value
      },
      crate::explicit_answers::Presence::Present
    ));
  };

  Ok(())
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
    use crate::wire::InternetControlMessageProtocolVersion6DstUnreachable;
    const MAX_PAYLOAD_LEN: u32 = 1192;

    let Ok((mut interface, mut sockets, _device)) = setup(medium);

    let src_addr = InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 1);
    let dst_addr = InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 2);

    let Ok(bytes) = datagram_for_error(
      (
        InternetAddress::from(src_addr),
        InternetAddress::from(dst_addr),
      ),
      MAX_PAYLOAD_LEN,
    );
    let payload = bytes.as_slice();
    let Ok(datagram_len) = console_core_number_conversion::fitted::<_, u32>(payload.len());
    let ip_repr = InternetProtocolVersion6Representation {
      src_addr,
      dst_addr,
      next_header: InternetProtocol::UserDatagramProtocol,
      hop_limit: 64,
      payload_len: datagram_len,
    };

    let expected_icmp_repr =
      InternetControlMessageProtocolVersion6Representation::DstUnreachable {
        reason: InternetControlMessageProtocolVersion6DstUnreachable::PortUnreachable,
        header: ip_repr,
        data: {
          let Ok(part) = crate::slice_storage::region(payload, ..MAX_PAYLOAD_LEN);
          part
        },
      };

    let Ok(payload_len_2) = expected_icmp_repr.buffer_len();
    let expected_ip_repr = InternetProtocolVersion6Representation {
      src_addr: dst_addr,
      dst_addr: src_addr,
      next_header: InternetProtocol::InternetControlMessageProtocolVersion6,
      hop_limit: 64,
      payload_len: payload_len_2,
    };

    let Ok(buffer_len) = expected_ip_repr.buffer_len();
    let Ok(expected_icmp_repr_buffer_len) = expected_icmp_repr.buffer_len();
    assert_eq!(
      u32::wrapping_add(buffer_len, expected_icmp_repr_buffer_len),
      IPV6_MIN_MTU
    );

    let Ok(process_udp) = interface.inner.process_udp(
      &mut sockets,
      DevicePacketMetadata::default(),
      crate::explicit_answers::RawSocket::Unhandled,
      <crate::wire::InternetRepresentation as ::core::convert::From<
        crate::wire::internet_protocol_version_6::InternetProtocolVersion6Representation,
      >>::from(ip_repr),
      payload,
    );
    assert_eq!(
      process_udp,
      Some({
        let Ok(explicit_value) = Packet::new_ipv6(
          expected_ip_repr,
          InternetPayload::InternetControlMessageProtocolVersion6(expected_icmp_repr),
        );
        explicit_value
      })
    );
  };

  Ok(())
}

const OWN_LINK_LOCAL_ADDR: InternetProtocolVersion6Address =
  InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 1);
const OWN_UNIQUE_LOCAL_ADDR1: InternetProtocolVersion6Address =
  InternetProtocolVersion6Address::new(0xfd00, 0, 0, 201, 1, 1, 1, 2);
const OWN_UNIQUE_LOCAL_ADDR2: InternetProtocolVersion6Address =
  InternetProtocolVersion6Address::new(0xfd01, 0, 0, 201, 1, 1, 1, 2);
const OWN_GLOBAL_UNICAST_ADDR1: InternetProtocolVersion6Address =
  InternetProtocolVersion6Address::new(0x2001, 0x0db8, 0x0003, 0, 0, 0, 0, 1);
const LINK_LOCAL_ADDR: InternetProtocolVersion6Address =
  InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 42);
const UNIQUE_LOCAL_ADDR1: InternetProtocolVersion6Address =
  InternetProtocolVersion6Address::new(0xfd00, 0, 0, 201, 1, 1, 1, 1);
const UNIQUE_LOCAL_ADDR2: InternetProtocolVersion6Address =
  InternetProtocolVersion6Address::new(0xfd01, 0, 0, 201, 1, 1, 1, 1);
const UNIQUE_LOCAL_ADDR3: InternetProtocolVersion6Address =
  InternetProtocolVersion6Address::new(0xfd02, 0, 0, 201, 1, 1, 1, 1);
const UNIQUE_LOCAL_ADDR4: InternetProtocolVersion6Address =
  InternetProtocolVersion6Address::new(0xfd01, 0, 0, 201, 1, 1, 1, 3);
const GLOBAL_UNICAST_ADDR1: InternetProtocolVersion6Address =
  InternetProtocolVersion6Address::new(0x2001, 0x0db8, 0x0003, 0, 0, 0, 0, 2);
const GLOBAL_UNICAST_ADDR2: InternetProtocolVersion6Address =
  InternetProtocolVersion6Address::new(0x2001, 0x0db9, 0x0003, 0, 0, 0, 0, 2);

fn check_sources(
  local: &[InternetProtocolVersion6Address],
  cases: &[(
    InternetProtocolVersion6Address,
    InternetProtocolVersion6Address,
  )],
) -> Result<(), Never> {
  let Ok((mut interface, _, _)) = setup(Medium::Internet);
  assert_eq!(
    interface.update_internet_addresses(|addresses| {
      addresses.clear();

      for &address in local {
        let Ok(subnet) = InternetProtocolVersion6Subnet::new(address, 64);
        assert!(matches!(
          addresses.try_push(InternetSubnet::InternetProtocolVersion6(subnet)),
          Ok(())
        ));
      }
    }),
    Ok(())
  );

  for &(destination, expected) in cases {
    assert_eq!(
      interface.inner.get_version_6_source_address(&destination),
      Ok(expected)
    );
    assert_eq!(
      interface.get_version_6_source_address(&destination),
      Ok(expected)
    );
  }

  Ok(())
}

#[test]
fn get_source_address() {
  let Ok(()) = check_sources(
    &[
      OWN_LINK_LOCAL_ADDR,
      OWN_UNIQUE_LOCAL_ADDR1,
      OWN_UNIQUE_LOCAL_ADDR2,
      OWN_GLOBAL_UNICAST_ADDR1,
    ],
    &[
      (
        InternetProtocolVersion6Address::LOCALHOST,
        InternetProtocolVersion6Address::LOCALHOST,
      ),
      (LINK_LOCAL_ADDR, OWN_LINK_LOCAL_ADDR),
      (UNIQUE_LOCAL_ADDR1, OWN_UNIQUE_LOCAL_ADDR1),
      (UNIQUE_LOCAL_ADDR2, OWN_UNIQUE_LOCAL_ADDR2),
      (UNIQUE_LOCAL_ADDR3, OWN_UNIQUE_LOCAL_ADDR1),
      (UNIQUE_LOCAL_ADDR4, OWN_UNIQUE_LOCAL_ADDR2),
      (IPV6_LINK_LOCAL_ALL_NODES, OWN_LINK_LOCAL_ADDR),
      (GLOBAL_UNICAST_ADDR1, OWN_GLOBAL_UNICAST_ADDR1),
      (GLOBAL_UNICAST_ADDR2, OWN_GLOBAL_UNICAST_ADDR1),
    ],
  );
}

fn check_fallback(
  local: &[InternetProtocolVersion6Address],
  fallback: InternetProtocolVersion6Address,
) -> Result<(), Never> {
  let localhost = InternetProtocolVersion6Address::LOCALHOST;
  check_sources(
    local,
    &[
      (localhost, localhost),
      (LINK_LOCAL_ADDR, fallback),
      (UNIQUE_LOCAL_ADDR1, fallback),
      (UNIQUE_LOCAL_ADDR2, fallback),
      (UNIQUE_LOCAL_ADDR3, fallback),
      (IPV6_LINK_LOCAL_ALL_NODES, fallback),
      (GLOBAL_UNICAST_ADDR1, fallback),
      (GLOBAL_UNICAST_ADDR2, fallback),
    ],
  )
}

#[test]
fn get_source_address_only_link_local() {
  let Ok(()) = check_fallback(&[OWN_LINK_LOCAL_ADDR], OWN_LINK_LOCAL_ADDR);
}

#[test]
fn get_source_address_empty_interface() {
  let Ok(()) = check_fallback(&[], InternetProtocolVersion6Address::LOCALHOST);
}
