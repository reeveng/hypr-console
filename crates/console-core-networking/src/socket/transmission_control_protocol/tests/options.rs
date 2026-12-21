use super::*;

#[test]
fn test_doesnt_accept_wrong_port() {
  let Ok(mut s) = socket_established();
  let Ok(socket_buffer) = SocketBuffer::new(vec![0; 6]);
  s.rx_buffer = socket_buffer;
  let Ok(assembler) = Assembler::new();
  s.assembler = assembler;

  let tcp_repr = TransmissionControlProtocolRepresentation {
    seq_number: REMOTE_SEQ + 1,
    ack_number: Some(LOCAL_SEQ + 1),
    dst_port: u16::wrapping_add(LOCAL_PORT, 1),
    ..SEND_TEMPL
  };
  let Ok(accepts) = s.socket.accepts(&mut s.cx, &SEND_IP_TEMPL, &tcp_repr);
  assert!(!matches!(
    accepts,
    crate::explicit_answers::Acceptance::Accepted
  ));

  let tcp_repr_2 = TransmissionControlProtocolRepresentation {
    seq_number: REMOTE_SEQ + 1,
    ack_number: Some(LOCAL_SEQ + 1),
    src_port: u16::wrapping_add(REMOTE_PORT, 1),
    ..SEND_TEMPL
  };
  let Ok(s_accepts) = s.socket.accepts(&mut s.cx, &SEND_IP_TEMPL, &tcp_repr_2);
  assert!(!matches!(
    s_accepts,
    crate::explicit_answers::Acceptance::Accepted
  ));
}

#[test]
fn test_doesnt_accept_wrong_ip() {
  let Ok(mut s) = socket_established();

  let tcp_repr = TransmissionControlProtocolRepresentation {
    seq_number: REMOTE_SEQ + 1,
    ack_number: Some(LOCAL_SEQ + 1),
    payload: b"abcdef".as_slice(),
    ..SEND_TEMPL
  };

  let Ok(payload_len) = tcp_repr.buffer_len();
  let ip_repr = InternetRepresentation::InternetProtocolVersion4(
    crate::wire::InternetProtocolVersion4Representation {
      src_addr: REMOTE_ADDR,
      dst_addr: LOCAL_ADDR,
      next_header: InternetProtocol::TransmissionControlProtocol,
      payload_len,
      hop_limit: 64,
    },
  );
  let Ok(accepts) = s.socket.accepts(&mut s.cx, &ip_repr, &tcp_repr);
  assert!(matches!(
    accepts,
    crate::explicit_answers::Acceptance::Accepted
  ));

  let Ok(buffer_len) = tcp_repr.buffer_len();
  let ip_repr_wrong_src = InternetRepresentation::InternetProtocolVersion4(
    crate::wire::InternetProtocolVersion4Representation {
      src_addr: OTHER_ADDR,
      dst_addr: LOCAL_ADDR,
      next_header: InternetProtocol::TransmissionControlProtocol,
      payload_len: buffer_len,
      hop_limit: 64,
    },
  );
  let Ok(s_accepts) = s.socket.accepts(&mut s.cx, &ip_repr_wrong_src, &tcp_repr);
  assert!(!matches!(
    s_accepts,
    crate::explicit_answers::Acceptance::Accepted
  ));

  let Ok(tcp_repr_buffer_len) = tcp_repr.buffer_len();
  let ip_repr_wrong_dst = InternetRepresentation::InternetProtocolVersion4(
    crate::wire::InternetProtocolVersion4Representation {
      src_addr: REMOTE_ADDR,
      dst_addr: OTHER_ADDR,
      next_header: InternetProtocol::TransmissionControlProtocol,
      payload_len: tcp_repr_buffer_len,
      hop_limit: 64,
    },
  );
  assert!(!matches!(
    {
      let Ok(explicit_value) = s.socket.accepts(&mut s.cx, &ip_repr_wrong_dst, &tcp_repr);
      explicit_value
    },
    crate::explicit_answers::Acceptance::Accepted
  ));
}

#[test]
fn test_timer_retransmit() {
  use crate::explicit_answers::Retransmit;
  let Ok(timeout) = Duration::from_millis(100);
  let Ok(mut timer) = Timer::new();
  let Ok(start) = Instant::from_millis(1000);
  assert_eq!(timer.should_retransmit(start), Ok(Retransmit::Waiting));
  let Ok(()) = timer.set_for_retransmit(start, timeout);

  for millis in [1000, 1050] {
    let Ok(now) = Instant::from_millis(millis);
    assert_eq!(timer.should_retransmit(now), Ok(Retransmit::Waiting));
  }

  let Ok(retry) = Instant::from_millis(1101);
  assert_eq!(timer.should_retransmit(retry), Ok(Retransmit::Due));
  let Ok(()) = timer.set_for_retransmit(retry, timeout);

  for millis in [1101, 1150, 1200] {
    let Ok(now) = Instant::from_millis(millis);
    assert_eq!(timer.should_retransmit(now), Ok(Retransmit::Waiting));
  }

  let Ok(end) = Instant::from_millis(1301);
  assert_eq!(timer.should_retransmit(end), Ok(Retransmit::Due));
  let Ok(()) = timer.set_for_idle(end, None);
  let Ok(later) = Instant::from_millis(1350);
  assert_eq!(timer.should_retransmit(later), Ok(Retransmit::Waiting));
}

#[test]
fn test_rtt_estimator() {
  let mut r = RoundTripTimeEstimator::default();

  let rtos = &[
    6000, 5000, 4252, 3692, 3272, 2956, 2720, 2540, 2408, 2308, 2232, 2176, 2132, 2100, 2076,
    2060, 2048, 2036, 2028, 2024, 2020, 2016, 2012, 2012,
  ];

  for &rto in rtos {
    let Ok(()) = r.sample(2000);
    let Ok(retransmission_timeout) = r.retransmission_timeout();
    let Ok(duration) = Duration::from_millis(rto);
    assert_eq!(retransmission_timeout, duration);
  }
}

#[test]
fn test_set_get_congestion_control() {
  let Ok(mut s) = socket_established();

  {
    let Ok(()) = s.set_congestion_control(CongestionControl::Reno);
    let Ok(congestion_control) = s.congestion_control();
    assert_eq!(congestion_control, CongestionControl::Reno);
  }

  let Ok(()) = s.set_congestion_control(CongestionControl::None);
  let Ok(congestion_control) = s.congestion_control();
  assert_eq!(congestion_control, CongestionControl::None);
}

#[test]
fn test_tsval_established_connection()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::SendError> {
  let Ok(mut s) = socket_established();
  let Ok(()) = s.set_timestamp_generator(Some(|| 1));

  let Ok(timestamp_enabled) = s.timestamp_enabled();
  assert!(matches!(
    timestamp_enabled,
    crate::explicit_answers::Timestamp::Enabled
  ));

  s.send_slice(b"abcdef")?;
  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      payload: b"abcdef".as_slice(),
      timestamp: Some(TransmissionControlProtocolTimestampRepresentation { tsval: 1, tsecr: 0 }),
      ..RECV_TEMPL
    }]
  );
  let Ok(length) = s.tx_buffer.len();
  assert_eq!(length, 6);
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1 + 6),
      timestamp: Some(TransmissionControlProtocolTimestampRepresentation {
        tsval: 500,
        tsecr: 1
      }),
      ..SEND_TEMPL
    }
  );
  let Ok(s_length) = s.tx_buffer.len();
  assert_eq!(s_length, 0);

  s.send_slice(b"foobar")?;
  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1 + 6,
      ack_number: Some(REMOTE_SEQ + 1),
      payload: b"foobar".as_slice(),
      timestamp: Some(TransmissionControlProtocolTimestampRepresentation {
        tsval: 1,
        tsecr: 500
      }),
      ..RECV_TEMPL
    }]
  );
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1 + 6 + 6),
      ..SEND_TEMPL
    }
  );
  assert_eq!(
    {
      let Ok(explicit_value) = s.tx_buffer.len();
      explicit_value
    },
    0
  );
  Ok(())
}

#[test]
fn test_tsval_disabled_in_remote_client() {
  let Ok(mut s) = socket_listen();
  let Ok(()) = s.set_timestamp_generator(Some(|| 1));
  let Ok(timestamp_enabled) = s.timestamp_enabled();
  assert!(matches!(
    timestamp_enabled,
    crate::explicit_answers::Timestamp::Enabled
  ));
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Syn,
      seq_number: REMOTE_SEQ,
      ack_number: None,
      ..SEND_TEMPL
    }
  );
  let Ok(state) = s.state();
  assert_eq!(state, State::SynReceived);
  assert_eq!(s.tuple, Some(TUPLE));
  let Ok(s_timestamp_enabled) = s.timestamp_enabled();
  assert!(!matches!(
    s_timestamp_enabled,
    crate::explicit_answers::Timestamp::Enabled
  ));
  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Syn,
      seq_number: LOCAL_SEQ,
      ack_number: Some(REMOTE_SEQ + 1),
      max_seg_size: Some(BASE_MSS),
      ..RECV_TEMPL
    }]
  );
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      ..SEND_TEMPL
    }
  );
  let Ok(s_state) = s.state();
  assert_eq!(s_state, State::Established);
  assert_eq!(s.local_seq_no, LOCAL_SEQ + 1);
  assert_eq!(s.remote_seq_no, REMOTE_SEQ + 1);
}

#[test]
fn test_tsval_disabled_in_local_server() {
  let Ok(mut s) = socket_listen();

  let Ok(timestamp_enabled) = s.timestamp_enabled();
  assert!(!matches!(
    timestamp_enabled,
    crate::explicit_answers::Timestamp::Enabled
  ));
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Syn,
      seq_number: REMOTE_SEQ,
      ack_number: None,
      timestamp: Some(TransmissionControlProtocolTimestampRepresentation {
        tsval: 500,
        tsecr: 0
      }),
      ..SEND_TEMPL
    }
  );
  let Ok(state) = s.state();
  assert_eq!(state, State::SynReceived);
  assert_eq!(s.tuple, Some(TUPLE));
  let Ok(s_timestamp_enabled) = s.timestamp_enabled();
  assert!(!matches!(
    s_timestamp_enabled,
    crate::explicit_answers::Timestamp::Enabled
  ));
  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Syn,
      seq_number: LOCAL_SEQ,
      ack_number: Some(REMOTE_SEQ + 1),
      max_seg_size: Some(BASE_MSS),
      ..RECV_TEMPL
    }]
  );
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      ..SEND_TEMPL
    }
  );
  let Ok(s_state) = s.state();
  assert_eq!(s_state, State::Established);
  assert_eq!(s.local_seq_no, LOCAL_SEQ + 1);
  assert_eq!(s.remote_seq_no, REMOTE_SEQ + 1);
}

#[test]
fn test_tsval_disabled_in_remote_server()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::ConnectError> {
  let Ok(mut s) = socket();
  let Ok(()) = s.set_timestamp_generator(Some(|| 1));
  let Ok(timestamp_enabled) = s.timestamp_enabled();
  assert!(matches!(
    timestamp_enabled,
    crate::explicit_answers::Timestamp::Enabled
  ));
  s.local_seq_no = LOCAL_SEQ;
  s.socket.connect(&mut s.cx, REMOTE_END, LOCAL_END.port)?;
  assert_eq!(s.tuple, Some(TUPLE));
  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Syn,
      seq_number: LOCAL_SEQ,
      ack_number: None,
      max_seg_size: Some(BASE_MSS),
      window_scale: Some(0),
      sack_permitted: true,
      timestamp: Some(TransmissionControlProtocolTimestampRepresentation { tsval: 1, tsecr: 0 }),
      ..RECV_TEMPL
    }]
  );
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Syn,
      seq_number: REMOTE_SEQ,
      ack_number: Some(LOCAL_SEQ + 1),
      max_seg_size: Some(u16::wrapping_sub(BASE_MSS, 80)),
      window_scale: Some(0),
      timestamp: None,
      ..SEND_TEMPL
    }
  );
  let Ok(s_timestamp_enabled) = s.timestamp_enabled();
  assert!(!matches!(
    s_timestamp_enabled,
    crate::explicit_answers::Timestamp::Enabled
  ));
  assert_eq!(s.send_slice(b"abcdef"), Ok(6));
  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      payload: b"abcdef".as_slice(),
      timestamp: None,
      ..RECV_TEMPL
    }]
  );
  Ok(())
}

#[test]
fn test_tsval_disabled_in_local_client()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::ConnectError> {
  let Ok(mut s) = socket();

  let Ok(timestamp_enabled) = s.timestamp_enabled();
  assert!(!matches!(
    timestamp_enabled,
    crate::explicit_answers::Timestamp::Enabled
  ));
  s.local_seq_no = LOCAL_SEQ;
  s.socket.connect(&mut s.cx, REMOTE_END, LOCAL_END.port)?;
  assert_eq!(s.tuple, Some(TUPLE));
  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Syn,
      seq_number: LOCAL_SEQ,
      ack_number: None,
      max_seg_size: Some(BASE_MSS),
      window_scale: Some(0),
      sack_permitted: true,
      ..RECV_TEMPL
    }]
  );
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Syn,
      seq_number: REMOTE_SEQ,
      ack_number: Some(LOCAL_SEQ + 1),
      max_seg_size: Some(u16::wrapping_sub(BASE_MSS, 80)),
      window_scale: Some(0),
      timestamp: Some(TransmissionControlProtocolTimestampRepresentation {
        tsval: 500,
        tsecr: 0
      }),
      ..SEND_TEMPL
    }
  );
  let Ok(s_timestamp_enabled) = s.timestamp_enabled();
  assert!(!matches!(
    s_timestamp_enabled,
    crate::explicit_answers::Timestamp::Enabled
  ));
  assert_eq!(s.send_slice(b"abcdef"), Ok(6));
  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      payload: b"abcdef".as_slice(),
      timestamp: None,
      ..RECV_TEMPL
    }]
  );
  Ok(())
}

#[test]
fn test_established_close_on_src_ip_change()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::SendError> {
  let Ok(mut s) = socket_established();

  s.send_slice(b"abc")?;
  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      payload: b"abc".as_slice(),
      ..RECV_TEMPL
    }]
  );

  let mut new_addrs = console_core_fixed_capacity_vectors::FixedVec::<
    InternetSubnet,
    INTERFACE_ADDRESS_CAPACITY,
  >::new();
  let Ok(internet_subnet) =
    InternetSubnet::new(Into::<crate::wire::InternetAddress>::into(OTHER_ADDR), 24);
  assert!(matches!(new_addrs.try_push(internet_subnet), Ok(())));
  let Ok(()) = s.cx.set_ip_addrs(new_addrs);

  s.send_slice(b"def")?;
  recv_nothing!(s);
  assert_eq!(s.state, State::Closed);
  Ok(())
}
