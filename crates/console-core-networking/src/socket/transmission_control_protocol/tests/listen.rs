use super::*;

#[test]
fn test_closed_reject() {
  let Ok(mut s) = socket();
  assert_eq!(s.state, State::Closed);

  let tcp_repr = TransmissionControlProtocolRepresentation {
    control: TransmissionControlProtocolControl::Syn,
    ..SEND_TEMPL
  };
  let Ok(accepts) = s.socket.accepts(&mut s.cx, &SEND_IP_TEMPL, &tcp_repr);
  assert!(!matches!(
    accepts,
    crate::explicit_answers::Acceptance::Accepted
  ));
}

#[test]
fn test_closed_reject_after_listen()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::ListenError> {
  let Ok(mut s) = socket();
  s.listen(LOCAL_END)?;
  let Ok(()) = s.close();

  let tcp_repr = TransmissionControlProtocolRepresentation {
    control: TransmissionControlProtocolControl::Syn,
    ..SEND_TEMPL
  };
  let Ok(accepts) = s.socket.accepts(&mut s.cx, &SEND_IP_TEMPL, &tcp_repr);
  assert!(!matches!(
    accepts,
    crate::explicit_answers::Acceptance::Accepted
  ));
  Ok(())
}

#[test]
fn test_closed_close() {
  let Ok(mut s) = socket();
  let Ok(()) = s.close();
  assert_eq!(s.state, State::Closed);
}

#[test]
fn test_listen_sack_option() {
  let Ok(mut s) = socket_listen();
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Syn,
      seq_number: REMOTE_SEQ,
      ack_number: None,
      sack_permitted: false,
      ..SEND_TEMPL
    }
  );
  assert!(!s.remote_has_sack);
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

  let Ok(mut second_socket) = socket_listen();
  send!(
    second_socket,
    TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Syn,
      seq_number: REMOTE_SEQ,
      ack_number: None,
      sack_permitted: true,
      ..SEND_TEMPL
    }
  );
  assert!(second_socket.remote_has_sack);
  receive!(
    second_socket,
    [TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Syn,
      seq_number: LOCAL_SEQ,
      ack_number: Some(REMOTE_SEQ + 1),
      max_seg_size: Some(BASE_MSS),
      sack_permitted: true,
      ..RECV_TEMPL
    }]
  );
}

#[test]
fn test_listen_syn_win_scale_buffers() {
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
    let Ok(()) = s.set_state(State::PassiveOpen);
    s.listen_endpoint = LISTEN_END;
    assert_eq!(s.remote_win_shift, *shift_amt);
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Syn,
        seq_number: REMOTE_SEQ,
        ack_number: None,
        window_scale: Some(0),
        ..SEND_TEMPL
      }
    );
    assert_eq!(s.remote_win_shift, *shift_amt);
    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Syn,
        seq_number: LOCAL_SEQ,
        ack_number: Some(REMOTE_SEQ + 1),
        max_seg_size: Some(BASE_MSS),
        window_scale: Some(*shift_amt),
        window_len: {
          let Ok(limited) = console_core_number_conversion::fitted::<_, u16>(*buffer_size);
          limited
        },
        ..RECV_TEMPL
      }]
    );
  }
}

#[test]
fn test_listen_syn_tiny_mss_is_clamped() {
  let Ok(mut s) = socket_listen();
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Syn,
      seq_number: REMOTE_SEQ,
      ack_number: None,
      max_seg_size: Some(10),
      ..SEND_TEMPL
    }
  );
  assert_eq!(s.state, State::SynReceived);
  assert_eq!(s.remote_mss, MIN_REMOTE_MSS);
}

#[test]
fn test_listen_syn_zero_mss_is_ignored() {
  let Ok(mut s) = socket_listen();
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Syn,
      seq_number: REMOTE_SEQ,
      ack_number: None,
      max_seg_size: Some(0),
      ..SEND_TEMPL
    }
  );
  assert_eq!(s.state, State::SynReceived);
  assert_eq!(s.remote_mss, DEFAULT_MSS);
}

#[test]
fn test_listen_sanity()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::ListenError> {
  let Ok(mut s) = socket();
  s.listen(LOCAL_PORT)?;
  sanity!(s, {
    let Ok(explicit_value) = socket_listen();
    explicit_value
  });
  Ok(())
}

#[test]
fn test_listen_validation() {
  let Ok(mut s) = socket();
  assert_eq!(s.listen(0), Err(ListenError::Unaddressable));
}

#[test]
fn test_listen_twice() {
  let Ok(mut s) = socket();
  assert_eq!(s.listen(80), Ok(()));

  assert_eq!(s.listen(80), Ok(()));
  let Ok(()) = s.set_state(State::SynReceived);
  assert_eq!(s.listen(80), Err(ListenError::InvalidState));
}

#[test]
fn test_listen_syn() {
  let Ok(mut s) = socket_listen();
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Syn,
      seq_number: REMOTE_SEQ,
      ack_number: None,
      ..SEND_TEMPL
    }
  );
  sanity!(s, {
    let Ok(explicit_value) = socket_syn_received();
    explicit_value
  });
}

#[test]
fn test_listen_syn_reject_ack() {
  let Ok(mut s) = socket_listen();

  let tcp_repr = TransmissionControlProtocolRepresentation {
    control: TransmissionControlProtocolControl::Syn,
    seq_number: REMOTE_SEQ,
    ack_number: Some(LOCAL_SEQ),
    ..SEND_TEMPL
  };
  let Ok(accepts) = s.socket.accepts(&mut s.cx, &SEND_IP_TEMPL, &tcp_repr);
  assert!(!matches!(
    accepts,
    crate::explicit_answers::Acceptance::Accepted
  ));

  assert_eq!(s.state, State::PassiveOpen);
}

#[test]
fn test_listen_rst() {
  let Ok(mut s) = socket_listen();
  let tcp_repr = TransmissionControlProtocolRepresentation {
    control: TransmissionControlProtocolControl::Rst,
    seq_number: REMOTE_SEQ,
    ack_number: None,
    ..SEND_TEMPL
  };
  let Ok(accepts) = s.socket.accepts(&mut s.cx, &SEND_IP_TEMPL, &tcp_repr);
  assert!(!matches!(
    accepts,
    crate::explicit_answers::Acceptance::Accepted
  ));
  assert_eq!(s.state, State::PassiveOpen);
}

#[test]
fn test_listen_close() {
  let Ok(mut s) = socket_listen();
  let Ok(()) = s.close();
  assert_eq!(s.state, State::Closed);
}

#[test]
fn test_syn_received_ack() {
  let Ok(mut s) = socket_syn_received();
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
  assert_eq!(s.state, State::Established);
  sanity!(s, {
    let Ok(explicit_value) = socket_established();
    explicit_value
  });
}

#[test]
fn test_syn_paused_ack() {
  let Ok(mut s) = socket_syn_received();

  let Ok(()) = s.pause_syn_acknowledgment(crate::explicit_answers::SynAcknowledgment::Paused);
  recv_nothing!(s);
  assert_eq!(s.state, State::SynReceived);

  let Ok(()) = s.pause_syn_acknowledgment(crate::explicit_answers::SynAcknowledgment::Running);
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
  assert_eq!(s.state, State::Established);
}

#[test]
fn test_syn_received_ack_too_low() {
  let Ok(mut s) = socket_syn_received();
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
  assert_eq!(s.state, State::SynReceived);
}

#[test]
fn test_syn_received_ack_too_high() {
  let Ok(mut s) = socket_syn_received();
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
      ack_number: Some(LOCAL_SEQ + 2),
      ..SEND_TEMPL
    },
    Some(TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Rst,
      seq_number: LOCAL_SEQ + 2,
      ack_number: None,
      window_len: 0,
      ..RECV_TEMPL
    })
  );
  assert_eq!(s.state, State::SynReceived);
}

#[test]
fn test_syn_received_fin() {
  let Ok(mut s) = socket_syn_received();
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
      control: TransmissionControlProtocolControl::Fin,
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      payload: b"abcdef".as_slice(),
      ..SEND_TEMPL
    }
  );
  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1 + 6 + 1),
      window_len: 58,
      ..RECV_TEMPL
    }]
  );
  assert_eq!(s.state, State::CloseWait);

  let Ok(mut s2) = socket_close_wait();
  s2.remote_last_ack = Some(REMOTE_SEQ + 1 + 6 + 1);
  s2.remote_last_win = 58;
  sanity!(s, s2);
}

#[test]
fn test_syn_received_rst() {
  let Ok(mut s) = socket_syn_received();
  s.listen_endpoint = LISTEN_END;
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
      control: TransmissionControlProtocolControl::Rst,
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ),
      ..SEND_TEMPL
    }
  );
  assert_eq!(s.state, State::PassiveOpen);
  assert_eq!(s.listen_endpoint, LISTEN_END);
  assert_eq!(s.tuple, None);
}

#[test]
fn test_syn_received_no_window_scaling() {
  let Ok(mut s) = socket_listen();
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
  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Syn,
      seq_number: LOCAL_SEQ,
      ack_number: Some(REMOTE_SEQ + 1),
      max_seg_size: Some(BASE_MSS),
      window_scale: None,
      ..RECV_TEMPL
    }]
  );
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      window_scale: None,
      ..SEND_TEMPL
    }
  );
  assert_eq!(s.remote_win_shift, 0);
  assert_eq!(s.remote_win_scale, None);
}

#[test]
fn test_syn_received_window_scaling() {
  for scale in 0..14 {
    let Ok(mut s) = socket_listen();
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Syn,
        seq_number: REMOTE_SEQ,
        ack_number: None,
        window_scale: Some(scale),
        ..SEND_TEMPL
      }
    );
    let Ok(state) = s.state();
    assert_eq!(state, State::SynReceived);
    assert_eq!(s.tuple, Some(TUPLE));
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
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ + 1),
        window_scale: None,
        ..SEND_TEMPL
      }
    );
    assert_eq!(s.remote_win_scale, Some(scale));
  }
}

#[test]
fn test_syn_received_close() {
  let Ok(mut s) = socket_syn_received();
  let Ok(()) = s.close();
  assert_eq!(s.state, State::FinWait1);
}
