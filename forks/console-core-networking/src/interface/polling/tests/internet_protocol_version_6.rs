use super::*;

fn parse_ipv6(data: &[u8]) -> crate::wire::Result<Packet<'_>> {
  let ipv6_header = InternetProtocolVersion6Packet::new_checked(data)?;
  let internet_protocol_version_6 = InternetProtocolVersion6Representation::parse(&ipv6_header)?;

  match internet_protocol_version_6.next_header {
    InternetProtocol::HopByHop => todo!(),
    InternetProtocol::InternetControlMessageProtocol => todo!(),
    InternetProtocol::InternetGroupManagementProtocol => todo!(),
    InternetProtocol::TransmissionControlProtocol => todo!(),
    InternetProtocol::UserDatagramProtocol => todo!(),
    InternetProtocol::InternetProtocolVersion6Route => todo!(),
    InternetProtocol::InternetProtocolVersion6Frag => todo!(),
    InternetProtocol::InternetSecEsp => todo!(),
    InternetProtocol::InternetSecAh => todo!(),
    InternetProtocol::InternetControlMessageProtocolVersion6 => {
      let internet_control_message_protocol =
        InternetControlMessageProtocolVersion6Representation::parse(
          &internet_protocol_version_6.src_addr,
          &internet_protocol_version_6.dst_addr,
          &InternetControlMessageProtocolVersion6Packet::new_checked(ipv6_header.payload())?,
          &Default::default(),
        )?;
      Ok(Packet::new_ipv6(
        internet_protocol_version_6,
        InternetPayload::InternetControlMessageProtocolVersion6(
          internet_control_message_protocol,
        ),
      ))
    }
    InternetProtocol::InternetProtocolVersion6NoNxt => todo!(),
    InternetProtocol::InternetProtocolVersion6Opts => todo!(),
    InternetProtocol::Unknown(_) => todo!(),
  }
}

#[test]
fn any_ip_ip() {
  any_ip(Medium::Internet);
}

#[test]
fn any_ip_ethernet() {
  any_ip(Medium::Ethernet);
}

fn any_ip(medium: Medium) {
  let data = [
    0x60, 0x0, 0x0, 0x0, 0x0, 0x8, 0x3a, 0x40, 0xfd, 0xbe, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
    0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x2, 0xfd, 0xbe, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
    0x0, 0x0, 0x0, 0x0, 0x3, 0x80, 0x0, 0x84, 0x3a, 0x0, 0x0, 0x0, 0x0,
  ];

  assert_eq!(
    parse_ipv6(&data),
    Ok(Packet::new_ipv6(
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
        }
      )
    ))
  );

  let (mut interface, mut sockets, _device) = setup(medium);

  interface.routes_mut().update(|routes| {
    routes
      .try_push(crate::interface::Route {
        cidr: InternetSubnet::InternetProtocolVersion6(InternetProtocolVersion6Subnet::new(
          InternetProtocolVersion6Address::new(0xfdbe, 0, 0, 0, 0, 0, 0, 0),
          64,
        )),
        via_router: InternetAddress::InternetProtocolVersion6(
          InternetProtocolVersion6Address::new(0xfdbe, 0, 0, 0, 0, 0, 0, 0x0001),
        ),
        preferred_until: None,
        expires_at: None,
      })
      .unwrap();
  });

  assert_eq!(
    interface.inner.process_ipv6(
      &mut sockets,
      DevicePacketMetadata::default(),
      HardwareAddress::default(),
      &InternetProtocolVersion6Packet::new_checked({
        let _explicit_part = &data;
        let _explicit_slice: &[_] = _explicit_part;
        _explicit_slice
      })
      .unwrap()
    ),
    None
  );

  interface.set_any_ip(true);
  assert!(
    interface
      .inner
      .process_ipv6(
        &mut sockets,
        DevicePacketMetadata::default(),
        HardwareAddress::default(),
        &InternetProtocolVersion6Packet::new_checked({
          let _explicit_part = &data;
          let _explicit_slice: &[_] = _explicit_part;
          _explicit_slice
        })
        .unwrap()
      )
      .is_some()
  );
}

#[test]
fn multicast_source_address_ip() {
  multicast_source_address(Medium::Internet);
}

#[test]
fn multicast_source_address_ethernet() {
  multicast_source_address(Medium::Ethernet);
}

fn multicast_source_address(medium: Medium) {
  let data = [
    0x60, 0x0, 0x0, 0x0, 0x0, 0x0, 0xc, 0x40, 0xff, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
    0x0, 0x0, 0x0, 0x0, 0x0, 0x1, 0xfd, 0xbe, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
    0x0, 0x0, 0x0, 0x1,
  ];

  let response = None;

  let (mut interface, mut sockets, _device) = setup(medium);

  assert_eq!(
    interface.inner.process_ipv6(
      &mut sockets,
      DevicePacketMetadata::default(),
      HardwareAddress::default(),
      &InternetProtocolVersion6Packet::new_checked({
        let _explicit_part = &data;
        let _explicit_slice: &[_] = _explicit_part;
        _explicit_slice
      })
      .unwrap()
    ),
    response
  );
}

#[test]
fn hop_by_hop_skip_with_icmp_ip() {
  hop_by_hop_skip_with_icmp(Medium::Internet);
}

#[test]
fn hop_by_hop_skip_with_icmp_ethernet() {
  hop_by_hop_skip_with_icmp(Medium::Ethernet);
}

fn hop_by_hop_skip_with_icmp(medium: Medium) {
  let data = [
    0x60, 0x0, 0x0, 0x0, 0x0, 0x1b, 0x0, 0x40, 0xfd, 0xbe, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
    0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x2, 0xfd, 0xbe, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
    0x0, 0x0, 0x0, 0x0, 0x1, 0x3a, 0x0, 0x1, 0x0, 0xf, 0x0, 0x1, 0x0, 0x80, 0x0, 0x2c, 0x88, 0x0,
    0x2a, 0x1, 0xa4, 0x4c, 0x6f, 0x72, 0x65, 0x6d, 0x20, 0x49, 0x70, 0x73, 0x75, 0x6d,
  ];

  let response = Some(Packet::new_ipv6(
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
  ));

  let (mut interface, mut sockets, _device) = setup(medium);

  assert_eq!(
    interface.inner.process_ipv6(
      &mut sockets,
      DevicePacketMetadata::default(),
      HardwareAddress::default(),
      &InternetProtocolVersion6Packet::new_checked({
        let _explicit_part = &data;
        let _explicit_slice: &[_] = _explicit_part;
        _explicit_slice
      })
      .unwrap()
    ),
    response
  );
}

#[test]
fn hop_by_hop_discard_with_icmp_ip() {
  hop_by_hop_discard_with_icmp(Medium::Internet);
}

#[test]
fn hop_by_hop_discard_with_icmp_ethernet() {
  hop_by_hop_discard_with_icmp(Medium::Ethernet);
}

fn hop_by_hop_discard_with_icmp(medium: Medium) {
  let data = [
    0x60, 0x0, 0x0, 0x0, 0x0, 0x1b, 0x0, 0x40, 0xfd, 0xbe, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
    0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x2, 0xfd, 0xbe, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
    0x0, 0x0, 0x0, 0x0, 0x1, 0x3a, 0x0, 0x1, 0x0, 0x40, 0x0, 0x1, 0x0, 0x80, 0x0, 0x2c, 0x88,
    0x0, 0x2a, 0x1, 0xa4, 0x4c, 0x6f, 0x72, 0x65, 0x6d, 0x20, 0x49, 0x70, 0x73, 0x75, 0x6d,
  ];

  let response = None;

  let (mut interface, mut sockets, _device) = setup(medium);

  assert_eq!(
    interface.inner.process_ipv6(
      &mut sockets,
      DevicePacketMetadata::default(),
      HardwareAddress::default(),
      &InternetProtocolVersion6Packet::new_checked({
        let _explicit_part = &data;
        let _explicit_slice: &[_] = _explicit_part;
        _explicit_slice
      })
      .unwrap()
    ),
    response
  );
}

#[test]
fn hop_by_hop_discard_param_problem() {
  let medium = Medium::Internet;

  let data = [
    0x60, 0x0, 0x0, 0x0, 0x0, 0x1b, 0x0, 0x40, 0xfd, 0xbe, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
    0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x2, 0xfd, 0xbe, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
    0x0, 0x0, 0x0, 0x0, 0x1, 0x3a, 0x0, 0xC0, 0x0, 0x40, 0x0, 0x1, 0x0, 0x80, 0x0, 0x2c, 0x88,
    0x0, 0x2a, 0x1, 0xa4, 0x4c, 0x6f, 0x72, 0x65, 0x6d, 0x20, 0x49, 0x70, 0x73, 0x75, 0x6d,
  ];

  let response = Some(Packet::new_ipv6(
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
  ));

  let (mut interface, mut sockets, _device) = setup(medium);

  assert_eq!(
    interface.inner.process_ipv6(
      &mut sockets,
      DevicePacketMetadata::default(),
      HardwareAddress::default(),
      &InternetProtocolVersion6Packet::new_checked({
        let _explicit_part = &data;
        let _explicit_slice: &[_] = _explicit_part;
        _explicit_slice
      })
      .unwrap()
    ),
    response
  );
}

#[test]
fn hop_by_hop_discard_with_multicast() {
  let medium = Medium::Internet;

  let data = [
    0x60, 0x0, 0x0, 0x0, 0x0, 0x1b, 0x0, 0x40, 0xfd, 0xbe, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
    0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x2, 0xff, 0x02, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
    0x0, 0x0, 0x0, 0x0, 0x1, 0x3a, 0x0, 0x80, 0x0, 0x40, 0x0, 0x1, 0x0, 0x80, 0x0, 0x2c, 0x88,
    0x0, 0x2a, 0x1, 0xa4, 0x4c, 0x6f, 0x72, 0x65, 0x6d, 0x20, 0x49, 0x70, 0x73, 0x75, 0x6d,
  ];

  let response = Some(Packet::new_ipv6(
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
  ));

  let (mut interface, mut sockets, _device) = setup(medium);

  assert_eq!(
    interface.inner.process_ipv6(
      &mut sockets,
      DevicePacketMetadata::default(),
      HardwareAddress::default(),
      &InternetProtocolVersion6Packet::new_checked({
        let _explicit_part = &data;
        let _explicit_slice: &[_] = _explicit_part;
        _explicit_slice
      })
      .unwrap()
    ),
    response
  );
}

#[test]
fn imcp_empty_echo_request_ip() {
  imcp_empty_echo_request(Medium::Internet);
}

#[test]
fn imcp_empty_echo_request_ethernet() {
  imcp_empty_echo_request(Medium::Ethernet);
}

fn imcp_empty_echo_request(medium: Medium) {
  let data = [
    0x60, 0x0, 0x0, 0x0, 0x0, 0x8, 0x3a, 0x40, 0xfd, 0xbe, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
    0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x2, 0xfd, 0xbe, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
    0x0, 0x0, 0x0, 0x0, 0x1, 0x80, 0x0, 0x84, 0x3c, 0x0, 0x0, 0x0, 0x0,
  ];

  assert_eq!(
    parse_ipv6(&data),
    Ok(Packet::new_ipv6(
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
        }
      )
    ))
  );

  let response = Some(Packet::new_ipv6(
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
  ));

  let (mut interface, mut sockets, _device) = setup(medium);

  assert_eq!(
    interface.inner.process_ipv6(
      &mut sockets,
      DevicePacketMetadata::default(),
      HardwareAddress::default(),
      &InternetProtocolVersion6Packet::new_checked({
        let _explicit_part = &data;
        let _explicit_slice: &[_] = _explicit_part;
        _explicit_slice
      })
      .unwrap()
    ),
    response
  );
}

#[test]
fn icmp_echo_request_ip() {
  icmp_echo_request(Medium::Internet);
}

#[test]
fn icmp_echo_request_ethernet() {
  icmp_echo_request(Medium::Ethernet);
}

fn icmp_echo_request(medium: Medium) {
  let data = [
    0x60, 0x0, 0x0, 0x0, 0x0, 0x13, 0x3a, 0x40, 0xfd, 0xbe, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
    0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x2, 0xfd, 0xbe, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
    0x0, 0x0, 0x0, 0x0, 0x1, 0x80, 0x0, 0x2c, 0x88, 0x0, 0x2a, 0x1, 0xa4, 0x4c, 0x6f, 0x72, 0x65,
    0x6d, 0x20, 0x49, 0x70, 0x73, 0x75, 0x6d,
  ];

  assert_eq!(
    parse_ipv6(&data),
    Ok(Packet::new_ipv6(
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
        }
      )
    ))
  );

  let response = Some(Packet::new_ipv6(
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
  ));

  let (mut interface, mut sockets, _device) = setup(medium);

  assert_eq!(
    interface.inner.process_ipv6(
      &mut sockets,
      DevicePacketMetadata::default(),
      HardwareAddress::default(),
      &InternetProtocolVersion6Packet::new_checked({
        let _explicit_part = &data;
        let _explicit_slice: &[_] = _explicit_part;
        _explicit_slice
      })
      .unwrap()
    ),
    response
  );
}

#[test]
fn icmp_echo_reply_as_input_ip() {
  icmp_echo_reply_as_input(Medium::Internet);
}

#[test]
fn icmp_echo_reply_as_input_ethernet() {
  icmp_echo_reply_as_input(Medium::Ethernet);
}

fn icmp_echo_reply_as_input(medium: Medium) {
  let data = [
    0x60, 0x0, 0x0, 0x0, 0x0, 0x13, 0x3a, 0x40, 0xfd, 0xbe, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
    0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x2, 0xfd, 0xbe, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
    0x0, 0x0, 0x0, 0x0, 0x1, 0x81, 0x0, 0x2d, 0x56, 0x0, 0x0, 0x0, 0x0, 0x4c, 0x6f, 0x72, 0x65,
    0x6d, 0x20, 0x49, 0x70, 0x73, 0x75, 0x6d,
  ];

  assert_eq!(
    parse_ipv6(&data),
    Ok(Packet::new_ipv6(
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
        }
      )
    ))
  );

  let response = None;

  let (mut interface, mut sockets, _device) = setup(medium);

  assert_eq!(
    interface.inner.process_ipv6(
      &mut sockets,
      DevicePacketMetadata::default(),
      HardwareAddress::default(),
      &InternetProtocolVersion6Packet::new_checked({
        let _explicit_part = &data;
        let _explicit_slice: &[_] = _explicit_part;
        _explicit_slice
      })
      .unwrap()
    ),
    response
  );
}

#[test]
fn unknown_proto_with_multicast_dst_address_ip() {
  unknown_proto_with_multicast_dst_address(Medium::Internet);
}

#[test]
fn unknown_proto_with_multicast_dst_address_ethernet() {
  unknown_proto_with_multicast_dst_address(Medium::Ethernet);
}

fn unknown_proto_with_multicast_dst_address(medium: Medium) {
  let data = [
    0x60, 0x0, 0x0, 0x0, 0x0, 0x0, 0xc, 0x40, 0xfd, 0xbe, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
    0x0, 0x0, 0x0, 0x0, 0x0, 0x2, 0xff, 0x2, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
    0x0, 0x0, 0x0, 0x1,
  ];

  let response = Some(Packet::new_ipv6(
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
  ));

  let (mut interface, mut sockets, _device) = setup(medium);

  assert_eq!(
    interface.inner.process_ipv6(
      &mut sockets,
      DevicePacketMetadata::default(),
      HardwareAddress::default(),
      &InternetProtocolVersion6Packet::new_checked({
        let _explicit_part = &data;
        let _explicit_slice: &[_] = _explicit_part;
        _explicit_slice
      })
      .unwrap()
    ),
    response
  );
}

#[test]
fn unknown_proto_ip() {
  unknown_proto(Medium::Internet);
}

#[test]
fn unknown_proto_ethernet() {
  unknown_proto(Medium::Ethernet);
}

fn unknown_proto(medium: Medium) {
  let data = [
    0x60, 0x0, 0x0, 0x0, 0x0, 0x0, 0xc, 0x40, 0xfd, 0xbe, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
    0x0, 0x0, 0x0, 0x0, 0x0, 0x2, 0xfd, 0xbe, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
    0x0, 0x0, 0x0, 0x1,
  ];

  let response = Some(Packet::new_ipv6(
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
  ));

  let (mut interface, mut sockets, _device) = setup(medium);

  assert_eq!(
    interface.inner.process_ipv6(
      &mut sockets,
      DevicePacketMetadata::default(),
      HardwareAddress::default(),
      &InternetProtocolVersion6Packet::new_checked({
        let _explicit_part = &data;
        let _explicit_slice: &[_] = _explicit_part;
        _explicit_slice
      })
      .unwrap()
    ),
    response
  );
}

#[test]
fn ndisc_neighbor_advertisement_ethernet() {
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
    Ok(Packet::new_ipv6(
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
            lladdr: Some(RawHardwareAddress::from_bytes(&[0, 0, 0, 0, 0, 1])),
          }
        )
      )
    ))
  );

  let response = None;

  let (mut interface, mut sockets, _device) = setup(medium);

  assert_eq!(
    interface.inner.process_ipv6(
      &mut sockets,
      DevicePacketMetadata::default(),
      HardwareAddress::default(),
      &InternetProtocolVersion6Packet::new_checked({
        let _explicit_part = &data;
        let _explicit_slice: &[_] = _explicit_part;
        _explicit_slice
      })
      .unwrap()
    ),
    response
  );

  assert_eq!(
    interface.inner.neighbor_cache.lookup(
      &InternetAddress::InternetProtocolVersion6(InternetProtocolVersion6Address::new(
        0xfdbe, 0, 0, 0, 0, 0, 0, 0x0002
      )),
      interface.inner.now,
    ),
    NeighborAnswer::Found(HardwareAddress::Ethernet(EthernetAddress::from_bytes(&[
      0, 0, 0, 0, 0, 1
    ]))),
  );
}

#[test]
fn ndisc_neighbor_advertisement_ethernet_multicast_addr() {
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
    Ok(Packet::new_ipv6(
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
            lladdr: Some(RawHardwareAddress::from_bytes(&[
              0xff, 0xff, 0xff, 0xff, 0xff, 0xff
            ])),
          }
        )
      )
    ))
  );

  let response = None;

  let (mut interface, mut sockets, _device) = setup(medium);

  assert_eq!(
    interface.inner.process_ipv6(
      &mut sockets,
      DevicePacketMetadata::default(),
      HardwareAddress::default(),
      &InternetProtocolVersion6Packet::new_checked({
        let _explicit_part = &data;
        let _explicit_slice: &[_] = _explicit_part;
        _explicit_slice
      })
      .unwrap()
    ),
    response
  );

  assert_eq!(
    interface.inner.neighbor_cache.lookup(
      &InternetAddress::InternetProtocolVersion6(InternetProtocolVersion6Address::new(
        0xfdbe, 0, 0, 0, 0, 0, 0, 0x0002
      )),
      interface.inner.now,
    ),
    NeighborAnswer::NotFound,
  );
}

#[test]
fn test_handle_valid_ndisc_request() {
  let medium = Medium::Ethernet;
  let (mut interface, mut sockets, _device) = setup(medium);

  let mut eth_bytes = vec![0u8; 86];

  let local_ip_addr = InternetProtocolVersion6Address::new(0xfdbe, 0, 0, 0, 0, 0, 0, 1);
  let remote_ip_addr = InternetProtocolVersion6Address::new(0xfdbe, 0, 0, 0, 0, 0, 0, 2);
  let local_hw_addr = EthernetAddress([0x02, 0x02, 0x02, 0x02, 0x02, 0x02]);
  let remote_hw_addr = EthernetAddress([0x52, 0x54, 0x00, 0x00, 0x00, 0x00]);

  let solicit = InternetControlMessageProtocolVersion6Representation::NeighborDiscovery(
    NeighborDiscoveryRepresentation::NeighborSolicit {
      target_addr: local_ip_addr,
      lladdr: Some(<_ as ::core::convert::Into<
        crate::wire::RawHardwareAddress,
      >>::into(remote_hw_addr)),
    },
  );
  let ip_repr =
    InternetRepresentation::InternetProtocolVersion6(InternetProtocolVersion6Representation {
      src_addr: remote_ip_addr,
      dst_addr: local_ip_addr.solicited_node(),
      next_header: InternetProtocol::InternetControlMessageProtocolVersion6,
      hop_limit: 0xff,
      payload_len: solicit.buffer_len(),
    });

  let mut frame = EthernetFrame::new_unchecked(&mut eth_bytes);
  frame.set_dst_addr(EthernetAddress([0x33, 0x33, 0x00, 0x00, 0x00, 0x00]));
  frame.set_src_addr(remote_hw_addr);
  frame.set_ethertype(EthernetProtocol::InternetProtocolVersion6);
  ip_repr.emit(frame.payload_mut(), &ChecksumCapabilities::default());
  solicit.emit(
    &remote_ip_addr,
    &local_ip_addr.solicited_node(),
    &mut InternetControlMessageProtocolVersion6Packet::new_unchecked(
      &mut frame.payload_mut()[ip_repr.header_len()..],
    ),
    &ChecksumCapabilities::default(),
  );

  let icmpv6_expected = InternetControlMessageProtocolVersion6Representation::NeighborDiscovery(
    NeighborDiscoveryRepresentation::NeighborAdvert {
      flags: NeighborDiscoveryNeighborFlags::SOLICITED,
      target_addr: local_ip_addr,
      lladdr: Some(<_ as ::core::convert::Into<
        crate::wire::RawHardwareAddress,
      >>::into(local_hw_addr)),
    },
  );

  let ipv6_expected = InternetProtocolVersion6Representation {
    src_addr: local_ip_addr,
    dst_addr: remote_ip_addr,
    next_header: InternetProtocol::InternetControlMessageProtocolVersion6,
    hop_limit: 0xff,
    payload_len: icmpv6_expected.buffer_len(),
  };

  assert_eq!(
    interface.inner.process_ethernet(
      &mut sockets,
      DevicePacketMetadata::default(),
      frame.into_inner()
    ),
    Some(EthernetPacket::Internet(Packet::new_ipv6(
      ipv6_expected,
      InternetPayload::InternetControlMessageProtocolVersion6(icmpv6_expected)
    )))
  );

  assert_eq!(
    interface.inner.lookup_hardware_addr(
      MockTxToken,
      &InternetAddress::InternetProtocolVersion6(remote_ip_addr),
    ),
    Ok((HardwareAddress::Ethernet(remote_hw_addr), MockTxToken))
  );
}

#[test]
fn test_solicited_node_addrs_ip() {
  test_solicited_node_addrs(Medium::Internet);
}

#[test]
fn test_solicited_node_addrs_ethernet() {
  test_solicited_node_addrs(Medium::Ethernet);
}

fn test_solicited_node_addrs(medium: Medium) {
  let (mut interface, _, _) = setup(medium);
  let mut new_addrs = console_core_fixed_capacity_vectors::FixedVec::<
    InternetSubnet,
    INTERFACE_ADDRESS_CAPACITY,
  >::new();
  new_addrs
    .try_push(InternetSubnet::new(
      InternetAddress::v6(0xfe80, 0, 0, 0, 1, 2, 0, 2),
      64,
    ))
    .unwrap();
  new_addrs
    .try_push(InternetSubnet::new(
      InternetAddress::v6(0xfe80, 0, 0, 0, 3, 4, 0, 0xffff),
      64,
    ))
    .unwrap();
  interface.update_internet_addresses(|addrs| {
    new_addrs.extend(addrs.to_vec());
    *addrs = new_addrs;
  });
  assert!(
    interface
      .inner
      .has_solicited_node(InternetProtocolVersion6Address::new(
        0xff02, 0, 0, 0, 0, 1, 0xff00, 0x0002
      ))
  );
  assert!(
    interface
      .inner
      .has_solicited_node(InternetProtocolVersion6Address::new(
        0xff02, 0, 0, 0, 0, 1, 0xff00, 0xffff
      ))
  );
  assert!(
    !interface
      .inner
      .has_solicited_node(InternetProtocolVersion6Address::new(
        0xff02, 0, 0, 0, 0, 1, 0xff00, 0x0003
      ))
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
  use crate::wire::IPV6_MIN_MTU as MIN_MTU;
  use crate::wire::InternetControlMessageProtocolVersion6DstUnreachable;
  const MAX_PAYLOAD_LEN: usize = 1192;

  let (mut interface, mut sockets, _device) = setup(medium);

  let src_addr = InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 1);
  let dst_addr = InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 2);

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

  let ip_repr = InternetProtocolVersion6Representation {
    src_addr,
    dst_addr,
    next_header: InternetProtocol::UserDatagramProtocol,
    hop_limit: 64,
    payload_len: udp_repr.header_len() + MAX_PAYLOAD_LEN,
  };
  let payload = packet.into_inner();

  let expected_icmp_repr = InternetControlMessageProtocolVersion6Representation::DstUnreachable {
    reason: InternetControlMessageProtocolVersion6DstUnreachable::PortUnreachable,
    header: ip_repr,
    data: &payload[..MAX_PAYLOAD_LEN],
  };

  let expected_ip_repr = InternetProtocolVersion6Representation {
    src_addr: dst_addr,
    dst_addr: src_addr,
    next_header: InternetProtocol::InternetControlMessageProtocolVersion6,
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
        crate::wire::internet_protocol_version_6::Representation,
      >>::from(ip_repr),
      payload,
    ),
    Some(Packet::new_ipv6(
      expected_ip_repr,
      InternetPayload::InternetControlMessageProtocolVersion6(expected_icmp_repr)
    ))
  );
}

#[test]
fn get_source_address() {
  let (mut interface, _, _) = setup(Medium::Internet);

  const OWN_LINK_LOCAL_ADDR: InternetProtocolVersion6Address =
    InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 1);
  const OWN_UNIQUE_LOCAL_ADDR1: InternetProtocolVersion6Address =
    InternetProtocolVersion6Address::new(0xfd00, 0, 0, 201, 1, 1, 1, 2);
  const OWN_UNIQUE_LOCAL_ADDR2: InternetProtocolVersion6Address =
    InternetProtocolVersion6Address::new(0xfd01, 0, 0, 201, 1, 1, 1, 2);
  const OWN_GLOBAL_UNICAST_ADDR1: InternetProtocolVersion6Address =
    InternetProtocolVersion6Address::new(0x2001, 0x0db8, 0x0003, 0, 0, 0, 0, 1);

  interface.update_internet_addresses(|addrs| {
    addrs.clear();

    addrs
      .try_push(InternetSubnet::InternetProtocolVersion6(
        InternetProtocolVersion6Subnet::new(OWN_LINK_LOCAL_ADDR, 64),
      ))
      .unwrap();
    addrs
      .try_push(InternetSubnet::InternetProtocolVersion6(
        InternetProtocolVersion6Subnet::new(OWN_UNIQUE_LOCAL_ADDR1, 64),
      ))
      .unwrap();
    addrs
      .try_push(InternetSubnet::InternetProtocolVersion6(
        InternetProtocolVersion6Subnet::new(OWN_UNIQUE_LOCAL_ADDR2, 64),
      ))
      .unwrap();
    addrs
      .try_push(InternetSubnet::InternetProtocolVersion6(
        InternetProtocolVersion6Subnet::new(OWN_GLOBAL_UNICAST_ADDR1, 64),
      ))
      .unwrap();
  });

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

  assert_eq!(
    interface
      .inner
      .get_version_6_source_address(&InternetProtocolVersion6Address::LOCALHOST),
    InternetProtocolVersion6Address::LOCALHOST
  );

  assert_eq!(
    interface
      .inner
      .get_version_6_source_address(&LINK_LOCAL_ADDR),
    OWN_LINK_LOCAL_ADDR
  );
  assert_eq!(
    interface
      .inner
      .get_version_6_source_address(&UNIQUE_LOCAL_ADDR1),
    OWN_UNIQUE_LOCAL_ADDR1
  );
  assert_eq!(
    interface
      .inner
      .get_version_6_source_address(&UNIQUE_LOCAL_ADDR2),
    OWN_UNIQUE_LOCAL_ADDR2
  );
  assert_eq!(
    interface
      .inner
      .get_version_6_source_address(&UNIQUE_LOCAL_ADDR3),
    OWN_UNIQUE_LOCAL_ADDR1
  );
  assert_eq!(
    interface
      .inner
      .get_version_6_source_address(&UNIQUE_LOCAL_ADDR4),
    OWN_UNIQUE_LOCAL_ADDR2
  );
  assert_eq!(
    interface
      .inner
      .get_version_6_source_address(&IPV6_LINK_LOCAL_ALL_NODES),
    OWN_LINK_LOCAL_ADDR
  );
  assert_eq!(
    interface
      .inner
      .get_version_6_source_address(&GLOBAL_UNICAST_ADDR1),
    OWN_GLOBAL_UNICAST_ADDR1
  );
  assert_eq!(
    interface
      .inner
      .get_version_6_source_address(&GLOBAL_UNICAST_ADDR2),
    OWN_GLOBAL_UNICAST_ADDR1
  );

  assert_eq!(
    interface.get_version_6_source_address(&LINK_LOCAL_ADDR),
    OWN_LINK_LOCAL_ADDR
  );
  assert_eq!(
    interface.get_version_6_source_address(&UNIQUE_LOCAL_ADDR1),
    OWN_UNIQUE_LOCAL_ADDR1
  );
  assert_eq!(
    interface.get_version_6_source_address(&UNIQUE_LOCAL_ADDR2),
    OWN_UNIQUE_LOCAL_ADDR2
  );
  assert_eq!(
    interface.get_version_6_source_address(&UNIQUE_LOCAL_ADDR3),
    OWN_UNIQUE_LOCAL_ADDR1
  );
  assert_eq!(
    interface.get_version_6_source_address(&IPV6_LINK_LOCAL_ALL_NODES),
    OWN_LINK_LOCAL_ADDR
  );
  assert_eq!(
    interface.get_version_6_source_address(&GLOBAL_UNICAST_ADDR1),
    OWN_GLOBAL_UNICAST_ADDR1
  );
  assert_eq!(
    interface.get_version_6_source_address(&GLOBAL_UNICAST_ADDR2),
    OWN_GLOBAL_UNICAST_ADDR1
  );
}

#[test]
fn get_source_address_only_link_local() {
  let (mut interface, _, _) = setup(Medium::Internet);

  const OWN_LINK_LOCAL_ADDR: InternetProtocolVersion6Address =
    InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 1);
  interface.update_internet_addresses(|ips| {
    ips.clear();
    ips
      .try_push(InternetSubnet::InternetProtocolVersion6(
        InternetProtocolVersion6Subnet::new(OWN_LINK_LOCAL_ADDR, 64),
      ))
      .unwrap();
  });

  const LINK_LOCAL_ADDR: InternetProtocolVersion6Address =
    InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 42);
  const UNIQUE_LOCAL_ADDR1: InternetProtocolVersion6Address =
    InternetProtocolVersion6Address::new(0xfd00, 0, 0, 201, 1, 1, 1, 1);
  const UNIQUE_LOCAL_ADDR2: InternetProtocolVersion6Address =
    InternetProtocolVersion6Address::new(0xfd01, 0, 0, 201, 1, 1, 1, 1);
  const UNIQUE_LOCAL_ADDR3: InternetProtocolVersion6Address =
    InternetProtocolVersion6Address::new(0xfd02, 0, 0, 201, 1, 1, 1, 1);
  const GLOBAL_UNICAST_ADDR1: InternetProtocolVersion6Address =
    InternetProtocolVersion6Address::new(0x2001, 0x0db8, 0x0003, 0, 0, 0, 0, 2);
  const GLOBAL_UNICAST_ADDR2: InternetProtocolVersion6Address =
    InternetProtocolVersion6Address::new(0x2001, 0x0db9, 0x0003, 0, 0, 0, 0, 2);

  assert_eq!(
    interface
      .inner
      .get_version_6_source_address(&InternetProtocolVersion6Address::LOCALHOST),
    InternetProtocolVersion6Address::LOCALHOST
  );

  assert_eq!(
    interface
      .inner
      .get_version_6_source_address(&LINK_LOCAL_ADDR),
    OWN_LINK_LOCAL_ADDR
  );
  assert_eq!(
    interface
      .inner
      .get_version_6_source_address(&UNIQUE_LOCAL_ADDR1),
    OWN_LINK_LOCAL_ADDR
  );
  assert_eq!(
    interface
      .inner
      .get_version_6_source_address(&UNIQUE_LOCAL_ADDR2),
    OWN_LINK_LOCAL_ADDR
  );
  assert_eq!(
    interface
      .inner
      .get_version_6_source_address(&UNIQUE_LOCAL_ADDR3),
    OWN_LINK_LOCAL_ADDR
  );
  assert_eq!(
    interface
      .inner
      .get_version_6_source_address(&IPV6_LINK_LOCAL_ALL_NODES),
    OWN_LINK_LOCAL_ADDR
  );
  assert_eq!(
    interface
      .inner
      .get_version_6_source_address(&GLOBAL_UNICAST_ADDR1),
    OWN_LINK_LOCAL_ADDR
  );
  assert_eq!(
    interface
      .inner
      .get_version_6_source_address(&GLOBAL_UNICAST_ADDR2),
    OWN_LINK_LOCAL_ADDR
  );

  assert_eq!(
    interface.get_version_6_source_address(&LINK_LOCAL_ADDR),
    OWN_LINK_LOCAL_ADDR
  );
  assert_eq!(
    interface.get_version_6_source_address(&UNIQUE_LOCAL_ADDR1),
    OWN_LINK_LOCAL_ADDR
  );
  assert_eq!(
    interface.get_version_6_source_address(&UNIQUE_LOCAL_ADDR2),
    OWN_LINK_LOCAL_ADDR
  );
  assert_eq!(
    interface.get_version_6_source_address(&UNIQUE_LOCAL_ADDR3),
    OWN_LINK_LOCAL_ADDR
  );
  assert_eq!(
    interface.get_version_6_source_address(&IPV6_LINK_LOCAL_ALL_NODES),
    OWN_LINK_LOCAL_ADDR
  );
  assert_eq!(
    interface.get_version_6_source_address(&GLOBAL_UNICAST_ADDR1),
    OWN_LINK_LOCAL_ADDR
  );
  assert_eq!(
    interface.get_version_6_source_address(&GLOBAL_UNICAST_ADDR2),
    OWN_LINK_LOCAL_ADDR
  );
}

#[test]
fn get_source_address_empty_interface() {
  let (mut interface, _, _) = setup(Medium::Internet);

  interface.update_internet_addresses(|ips| ips.clear());

  const LINK_LOCAL_ADDR: InternetProtocolVersion6Address =
    InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 42);
  const UNIQUE_LOCAL_ADDR1: InternetProtocolVersion6Address =
    InternetProtocolVersion6Address::new(0xfd00, 0, 0, 201, 1, 1, 1, 1);
  const UNIQUE_LOCAL_ADDR2: InternetProtocolVersion6Address =
    InternetProtocolVersion6Address::new(0xfd01, 0, 0, 201, 1, 1, 1, 1);
  const UNIQUE_LOCAL_ADDR3: InternetProtocolVersion6Address =
    InternetProtocolVersion6Address::new(0xfd02, 0, 0, 201, 1, 1, 1, 1);
  const GLOBAL_UNICAST_ADDR1: InternetProtocolVersion6Address =
    InternetProtocolVersion6Address::new(0x2001, 0x0db8, 0x0003, 0, 0, 0, 0, 2);
  const GLOBAL_UNICAST_ADDR2: InternetProtocolVersion6Address =
    InternetProtocolVersion6Address::new(0x2001, 0x0db9, 0x0003, 0, 0, 0, 0, 2);

  assert_eq!(
    interface
      .inner
      .get_version_6_source_address(&InternetProtocolVersion6Address::LOCALHOST),
    InternetProtocolVersion6Address::LOCALHOST
  );

  assert_eq!(
    interface
      .inner
      .get_version_6_source_address(&LINK_LOCAL_ADDR),
    InternetProtocolVersion6Address::LOCALHOST
  );
  assert_eq!(
    interface
      .inner
      .get_version_6_source_address(&UNIQUE_LOCAL_ADDR1),
    InternetProtocolVersion6Address::LOCALHOST
  );
  assert_eq!(
    interface
      .inner
      .get_version_6_source_address(&UNIQUE_LOCAL_ADDR2),
    InternetProtocolVersion6Address::LOCALHOST
  );
  assert_eq!(
    interface
      .inner
      .get_version_6_source_address(&UNIQUE_LOCAL_ADDR3),
    InternetProtocolVersion6Address::LOCALHOST
  );
  assert_eq!(
    interface
      .inner
      .get_version_6_source_address(&IPV6_LINK_LOCAL_ALL_NODES),
    InternetProtocolVersion6Address::LOCALHOST
  );
  assert_eq!(
    interface
      .inner
      .get_version_6_source_address(&GLOBAL_UNICAST_ADDR1),
    InternetProtocolVersion6Address::LOCALHOST
  );
  assert_eq!(
    interface
      .inner
      .get_version_6_source_address(&GLOBAL_UNICAST_ADDR2),
    InternetProtocolVersion6Address::LOCALHOST
  );

  assert_eq!(
    interface.get_version_6_source_address(&LINK_LOCAL_ADDR),
    InternetProtocolVersion6Address::LOCALHOST
  );
  assert_eq!(
    interface.get_version_6_source_address(&UNIQUE_LOCAL_ADDR1),
    InternetProtocolVersion6Address::LOCALHOST
  );
  assert_eq!(
    interface.get_version_6_source_address(&UNIQUE_LOCAL_ADDR2),
    InternetProtocolVersion6Address::LOCALHOST
  );
  assert_eq!(
    interface.get_version_6_source_address(&UNIQUE_LOCAL_ADDR3),
    InternetProtocolVersion6Address::LOCALHOST
  );
  assert_eq!(
    interface.get_version_6_source_address(&IPV6_LINK_LOCAL_ALL_NODES),
    InternetProtocolVersion6Address::LOCALHOST
  );
  assert_eq!(
    interface.get_version_6_source_address(&GLOBAL_UNICAST_ADDR1),
    InternetProtocolVersion6Address::LOCALHOST
  );
  assert_eq!(
    interface.get_version_6_source_address(&GLOBAL_UNICAST_ADDR2),
    InternetProtocolVersion6Address::LOCALHOST
  );
}
