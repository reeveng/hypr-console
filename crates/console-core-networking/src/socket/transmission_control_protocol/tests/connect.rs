use super::*;

#[test]
fn test_connect_validation() {
  let Ok(mut s) = socket();
  assert_eq!(
    s.socket.connect(
      &mut s.cx,
      REMOTE_END,
      (crate::wire::InternetProtocolVersion4Address::UNSPECIFIED, 0)
    ),
    Err(ConnectError::Unaddressable)
  );
  assert_eq!(
    s.socket.connect(
      &mut s.cx,
      REMOTE_END,
      (
        crate::wire::InternetProtocolVersion4Address::UNSPECIFIED,
        1024
      )
    ),
    Err(ConnectError::Unaddressable)
  );
  assert_eq!(
    s.socket.connect(
      &mut s.cx,
      (crate::wire::InternetProtocolVersion4Address::UNSPECIFIED, 0),
      LOCAL_END
    ),
    Err(ConnectError::Unaddressable)
  );
  assert_eq!(s.socket.connect(&mut s.cx, REMOTE_END, LOCAL_END), Ok(()));
  assert_eq!(s.tuple, Some(TUPLE));
}

#[test]
fn test_connect()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::ConnectError> {
  let Ok(mut s) = socket();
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
      ..SEND_TEMPL
    }
  );
  assert_eq!(s.tuple, Some(TUPLE));
  Ok(())
}

#[test]
fn test_connect_synack_tiny_mss_is_clamped()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::ConnectError> {
  let Ok(mut s) = socket();
  s.local_seq_no = LOCAL_SEQ;
  s.socket.connect(&mut s.cx, REMOTE_END, LOCAL_END.port)?;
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
      max_seg_size: Some(10),
      window_scale: Some(0),
      ..SEND_TEMPL
    }
  );
  assert_eq!(s.state, State::Established);
  assert_eq!(s.remote_mss, MIN_REMOTE_MSS);
  Ok(())
}

#[test]
fn test_connect_synack_zero_mss_is_ignored()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::ConnectError> {
  let Ok(mut s) = socket();
  s.local_seq_no = LOCAL_SEQ;
  s.socket.connect(&mut s.cx, REMOTE_END, LOCAL_END.port)?;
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
      max_seg_size: Some(0),
      window_scale: Some(0),
      ..SEND_TEMPL
    }
  );
  assert_eq!(s.state, State::Established);
  assert_eq!(s.remote_mss, DEFAULT_MSS);
  Ok(())
}

#[test]
fn test_connect_unspecified_local() {
  let Ok(mut s) = socket();
  assert_eq!(s.socket.connect(&mut s.cx, REMOTE_END, 80), Ok(()));
}

#[test]
fn test_connect_specified_local() {
  let Ok(mut s) = socket();
  assert_eq!(
    s.socket.connect(&mut s.cx, REMOTE_END, (REMOTE_ADDR, 80)),
    Ok(())
  );
}

#[test]
fn test_connect_twice() {
  let Ok(mut s) = socket();
  assert_eq!(s.socket.connect(&mut s.cx, REMOTE_END, 80), Ok(()));
  assert_eq!(
    s.socket.connect(&mut s.cx, REMOTE_END, 80),
    Err(ConnectError::InvalidState)
  );
}

#[test]
fn test_syn_sent_sanity()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::ConnectError> {
  let Ok(mut s) = socket();
  s.local_seq_no = LOCAL_SEQ;
  s.socket.connect(&mut s.cx, REMOTE_END, LOCAL_END)?;
  sanity!(s, {
    let Ok(explicit_value) = socket_syn_sent();
    explicit_value
  });
  Ok(())
}

#[test]
fn test_syn_sent_syn_ack() {
  let Ok(mut s) = socket_syn_sent();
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
      ..SEND_TEMPL
    }
  );
  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      ..RECV_TEMPL
    }]
  );
  recv_nothing!(s, time 1000);
  assert_eq!(s.state, State::Established);
  sanity!(s, {
    let Ok(explicit_value) = socket_established();
    explicit_value
  });
}

#[test]
fn test_syn_sent_syn_received_ack() {
  let Ok(mut s) = socket_syn_sent();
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
      ack_number: None,
      max_seg_size: Some(u16::wrapping_sub(BASE_MSS, 80)),
      window_scale: Some(0),
      ..SEND_TEMPL
    }
  );
  assert_eq!(s.state, State::SynReceived);

  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Syn,
      seq_number: LOCAL_SEQ,
      ack_number: Some(REMOTE_SEQ + 1),
      max_seg_size: Some(BASE_MSS),
      window_scale: Some(0),
      ..RECV_TEMPL
    }]
  );
  recv_nothing!(s);

  receive!(
      s,
      time 1001,
      Ok(TransmissionControlProtocolRepresentation {
          control: TransmissionControlProtocolControl::Syn,
          seq_number: LOCAL_SEQ,
          ack_number: Some(REMOTE_SEQ + 1),
          max_seg_size: Some(BASE_MSS),
          window_scale: Some(0),
          ..RECV_TEMPL
      })
  );

  send!(
    s,
    TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::None,
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      ..SEND_TEMPL
    }
  );
  assert_eq!(s.state, State::Established);
  sanity!(s, {
    let Ok(explicit_value) = socket_established();
    explicit_value
  });
}

#[test]
fn test_syn_sent_syn_ack_not_incremented() {
  let Ok(mut s) = socket_syn_sent();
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
      ack_number: Some(LOCAL_SEQ),
      max_seg_size: Some(u16::wrapping_sub(BASE_MSS, 80)),
      window_scale: Some(0),
      ..SEND_TEMPL
    },
    Some(TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Rst,
      seq_number: LOCAL_SEQ,
      ack_number: None,
      window_len: 0,
      ..RECV_TEMPL
    })
  );
  assert_eq!(s.state, State::SynSent);
}

#[test]
fn test_syn_sent_syn_received_rst() {
  let Ok(mut s) = socket_syn_sent();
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
      ack_number: None,
      max_seg_size: Some(u16::wrapping_sub(BASE_MSS, 80)),
      window_scale: Some(0),
      ..SEND_TEMPL
    }
  );
  assert_eq!(s.state, State::SynReceived);

  send!(
    s,
    TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Rst,
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ),
      ..SEND_TEMPL
    }
  );
  assert_eq!(s.state, State::Closed);
}

#[test]
fn test_syn_sent_rst() {
  let Ok(mut s) = socket_syn_sent();
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Rst,
      seq_number: REMOTE_SEQ,
      ack_number: Some(LOCAL_SEQ + 1),
      ..SEND_TEMPL
    }
  );
  assert_eq!(s.state, State::Closed);
}

#[test]
fn test_syn_sent_rst_no_ack() {
  let Ok(mut s) = socket_syn_sent();
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Rst,
      seq_number: REMOTE_SEQ,
      ack_number: None,
      ..SEND_TEMPL
    }
  );
  assert_eq!(s.state, State::SynSent);
}

#[test]
fn test_syn_sent_rst_bad_ack() {
  let Ok(mut s) = socket_syn_sent();
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Rst,
      seq_number: REMOTE_SEQ,
      ack_number: Some(TransmissionControlProtocolSeqNumber(1234)),
      ..SEND_TEMPL
    }
  );
  assert_eq!(s.state, State::SynSent);
}

#[test]
fn test_syn_sent_bad_ack() {
  let Ok(mut s) = socket_syn_sent();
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
      control: TransmissionControlProtocolControl::None,
      seq_number: REMOTE_SEQ,
      ack_number: Some(LOCAL_SEQ + 1),
      ..SEND_TEMPL
    }
  );

  receive!(s, []);
  assert_eq!(s.state, State::SynSent);
}

#[test]
fn test_syn_sent_bad_ack_seq_1() {
  let Ok(mut s) = socket_syn_sent();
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
      control: TransmissionControlProtocolControl::None,
      seq_number: REMOTE_SEQ,
      ack_number: Some(LOCAL_SEQ),
      ..SEND_TEMPL
    },
    Some(TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Rst,
      seq_number: LOCAL_SEQ,
      ack_number: None,
      window_len: 0,
      ..RECV_TEMPL
    })
  );

  assert_eq!(s.state, State::SynSent);
}

#[test]
fn test_syn_sent_bad_ack_seq_2() {
  let Ok(mut s) = socket_syn_sent();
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
      control: TransmissionControlProtocolControl::None,
      seq_number: REMOTE_SEQ,
      ack_number: Some(LOCAL_SEQ + 123456),
      ..SEND_TEMPL
    },
    Some(TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Rst,
      seq_number: LOCAL_SEQ + 123456,
      ack_number: None,
      window_len: 0,
      ..RECV_TEMPL
    })
  );

  assert_eq!(s.state, State::SynSent);
}

#[test]
fn test_syn_sent_close() {
  let Ok(mut s) = socket();
  let Ok(()) = s.close();
  assert_eq!(s.state, State::Closed);
}

#[test]
fn test_syn_sent_sack_option() {
  let Ok(mut s) = socket_syn_sent();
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
      sack_permitted: true,
      ..SEND_TEMPL
    }
  );
  assert!(s.remote_has_sack);

  let Ok(mut second_socket) = socket_syn_sent();
  receive!(
    second_socket,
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
    second_socket,
    TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Syn,
      seq_number: REMOTE_SEQ,
      ack_number: Some(LOCAL_SEQ + 1),
      max_seg_size: Some(u16::wrapping_sub(BASE_MSS, 80)),
      window_scale: Some(0),
      sack_permitted: false,
      ..SEND_TEMPL
    }
  );
  assert!(!second_socket.remote_has_sack);
}

#[test]
fn test_syn_sent_win_scale_buffers() {
  for (buffer_size, shift_amt) in &[
    (64, 0),
    (128, 0),
    (1024, 0),
    (65535, 0),
    (65536, 1),
    (65537, 1),
    (131071, 1),
    (131072, 2),
    (524287, 3),
    (524288, 4),
    (655350, 4),
    (1048576, 5),
  ] {
    let Ok(mut s) = socket_with_buffer_sizes(BufferSizes {
      tx_len: 64,
      rx_len: *buffer_size,
    });
    s.local_seq_no = LOCAL_SEQ;
    assert_eq!(s.remote_win_shift, *shift_amt);
    assert_eq!(s.socket.connect(&mut s.cx, REMOTE_END, LOCAL_END), Ok(()));
    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Syn,
        seq_number: LOCAL_SEQ,
        ack_number: None,
        max_seg_size: Some(BASE_MSS),
        window_scale: Some(*shift_amt),
        window_len: {
          let Ok(limited) = console_core_number_conversion::fitted::<_, u16>(*buffer_size);
          limited
        },
        sack_permitted: true,
        ..RECV_TEMPL
      }]
    );
  }
}

#[test]
fn test_syn_sent_syn_ack_no_window_scaling() {
  let Ok(mut s) = socket_syn_sent_with_buffer_sizes(BufferSizes {
    tx_len: 1048576,
    rx_len: 1048576,
  });
  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Syn,
      seq_number: LOCAL_SEQ,
      ack_number: None,
      max_seg_size: Some(BASE_MSS),

      window_len: 65535,
      window_scale: Some(5),
      sack_permitted: true,
      ..RECV_TEMPL
    }]
  );
  assert_eq!(s.remote_win_shift, 5);
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Syn,
      seq_number: REMOTE_SEQ,
      ack_number: Some(LOCAL_SEQ + 1),
      max_seg_size: Some(u16::wrapping_sub(BASE_MSS, 80)),
      window_scale: None,
      window_len: 42,
      ..SEND_TEMPL
    }
  );
  assert_eq!(s.state, State::Established);
  assert_eq!(s.remote_win_shift, 0);
  assert_eq!(s.remote_win_scale, None);
  assert_eq!(s.remote_win_len, 42);
}

#[test]
fn test_syn_sent_syn_ack_window_scaling() {
  let Ok(mut s) = socket_syn_sent();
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
      window_scale: Some(7),
      window_len: 42,
      ..SEND_TEMPL
    }
  );
  assert_eq!(s.state, State::Established);
  assert_eq!(s.remote_win_scale, Some(7));

  assert_eq!(s.remote_win_len, 42);
}
