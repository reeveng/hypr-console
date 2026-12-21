use super::*;

#[test]
fn test_duplicate_seq_ack() {
  let Ok(mut s) = socket_recved();

  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      payload: b"abcdef".as_slice(),
      ..SEND_TEMPL
    },
    Some(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1 + 6),
      window_len: 58,
      ..RECV_TEMPL
    })
  );
}

#[test]
fn test_data_retransmit()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::SendError> {
  let Ok(mut s) = socket_established();
  s.send_slice(b"abcdef")?;
  receive!(s, time 1000, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      payload:    b"abcdef".as_slice(),
      ..RECV_TEMPL
  }));
  recv_nothing!(s, time 1050);
  receive!(s, time 2000, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      payload:    b"abcdef".as_slice(),
      ..RECV_TEMPL
  }));
  Ok(())
}

#[test]
fn test_congestion_window_limits_data_in_flight()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::SendError> {
  let Ok(mut s) = socket_established_with_buffer_sizes(BufferSizes {
    tx_len: 8192,
    rx_len: 64,
  });
  let Ok(()) = s.set_congestion_control(CongestionControl::Reno);
  s.remote_win_len = 65535;
  s.remote_mss = 1024;

  let data = [b'x'; 8192];
  s.send_slice(data.as_slice())?;

  receive!(s, time 0, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      payload: {let Ok(bytes)=crate::slice_storage::region(&data,..1024);bytes},
      ..RECV_TEMPL
  }));
  receive!(s, time 0, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1 + 1024,
      ack_number: Some(REMOTE_SEQ + 1),
      payload: {let Ok(bytes)=crate::slice_storage::region(&data,..1024);bytes},
      ..RECV_TEMPL
  }));
  recv_nothing!(s, time 0);

  send!(s, time 10, TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1 + 1024),
      window_len: 65535,
      ..SEND_TEMPL
  });
  receive!(s, time 10, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1 + 2048,
      ack_number: Some(REMOTE_SEQ + 1),
      payload: {let Ok(bytes)=crate::slice_storage::region(&data,..1024);bytes},
      ..RECV_TEMPL
  }));
  Ok(())
}

#[test]
fn test_congestion_window_doesnt_limit_fast_retransmit()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::SendError> {
  let Ok(mut s) = socket_established_with_buffer_sizes(BufferSizes {
    tx_len: 8192,
    rx_len: 64,
  });
  let Ok(()) = s.set_congestion_control(CongestionControl::Reno);
  s.remote_win_len = 65535;
  s.remote_mss = 1024;

  send!(s, time 0, TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      window_len: 65535,
      ..SEND_TEMPL
  });

  let data = [b'x'; 8192];
  s.send_slice(data.as_slice())?;

  receive!(s, time 0, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      payload: {let Ok(bytes)=crate::slice_storage::region(&data,..1024);bytes},
      ..RECV_TEMPL
  }));

  receive!(s, time 0, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1 + 1024,
      ack_number: Some(REMOTE_SEQ + 1),
      payload: {let Ok(bytes)=crate::slice_storage::region(&data,..1024);bytes},
      ..RECV_TEMPL
  }));
  recv_nothing!(s, time 0);

  send!(s, time 10, TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      window_len: 65535,
      ..SEND_TEMPL
  });
  send!(s, time 10, TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      window_len: 65535,
      ..SEND_TEMPL
  });
  send!(s, time 10, TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      window_len: 65535,
      ..SEND_TEMPL
  });

  receive!(s, time 20, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      payload: {let Ok(bytes)=crate::slice_storage::region(&data,..1024);bytes},
      ..RECV_TEMPL
  }));
  Ok(())
}

#[test]
fn test_data_retransmit_bursts()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::SendError> {
  let Ok(mut s) = socket_established();
  s.remote_mss = 6;
  s.send_slice(b"abcdef012345")?;

  receive!(s, time 0, Ok(TransmissionControlProtocolRepresentation {
            control:    TransmissionControlProtocolControl::None,
            seq_number: LOCAL_SEQ + 1,
            ack_number: Some(REMOTE_SEQ + 1),
            payload:    b"abcdef".as_slice(),
            ..RECV_TEMPL
        }), exact);
  receive!(s, time 0, Ok(TransmissionControlProtocolRepresentation {
            control:    TransmissionControlProtocolControl::Psh,
            seq_number: LOCAL_SEQ + 1 + 6,
            ack_number: Some(REMOTE_SEQ + 1),
            payload:    b"012345".as_slice(),
            ..RECV_TEMPL
        }), exact);
  recv_nothing!(s, time 0);

  recv_nothing!(s, time 50);

  receive!(s, time 1000, Ok(TransmissionControlProtocolRepresentation {
            control:    TransmissionControlProtocolControl::None,
            seq_number: LOCAL_SEQ + 1,
            ack_number: Some(REMOTE_SEQ + 1),
            payload:    b"abcdef".as_slice(),
            ..RECV_TEMPL
        }), exact);
  receive!(s, time 1500, Ok(TransmissionControlProtocolRepresentation {
            control:    TransmissionControlProtocolControl::Psh,
            seq_number: LOCAL_SEQ + 1 + 6,
            ack_number: Some(REMOTE_SEQ + 1),
            payload:    b"012345".as_slice(),
            ..RECV_TEMPL
        }), exact);
  recv_nothing!(s, time 1550);
  Ok(())
}

#[test]
fn test_data_retransmit_bursts_half_ack()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::SendError> {
  let Ok(mut s) = socket_established();
  s.remote_mss = 6;
  s.send_slice(b"abcdef012345")?;

  receive!(s, time 0, Ok(TransmissionControlProtocolRepresentation {
            control:    TransmissionControlProtocolControl::None,
            seq_number: LOCAL_SEQ + 1,
            ack_number: Some(REMOTE_SEQ + 1),
            payload:    b"abcdef".as_slice(),
            ..RECV_TEMPL
        }), exact);
  receive!(s, time 0, Ok(TransmissionControlProtocolRepresentation {
            control:    TransmissionControlProtocolControl::Psh,
            seq_number: LOCAL_SEQ + 1 + 6,
            ack_number: Some(REMOTE_SEQ + 1),
            payload:    b"012345".as_slice(),
            ..RECV_TEMPL
        }), exact);

  send!(s, time 5, TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1 + 6),
      window_len: 6,
      ..SEND_TEMPL
  });

  receive!(s, time 1500, Ok(TransmissionControlProtocolRepresentation {
            control:    TransmissionControlProtocolControl::Psh,
            seq_number: LOCAL_SEQ + 1 + 6,
            ack_number: Some(REMOTE_SEQ + 1),
            payload:    b"012345".as_slice(),
            ..RECV_TEMPL
        }), exact);

  recv_nothing!(s, time 1550);
  Ok(())
}

#[test]
fn test_retransmit_timer_restart_on_partial_ack()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::SendError> {
  let Ok(mut s) = socket_established();
  s.remote_mss = 6;
  s.send_slice(b"abcdef012345")?;

  receive!(s, time 0, Ok(TransmissionControlProtocolRepresentation {
            control:    TransmissionControlProtocolControl::None,
            seq_number: LOCAL_SEQ + 1,
            ack_number: Some(REMOTE_SEQ + 1),
            payload:    b"abcdef".as_slice(),
            ..RECV_TEMPL
        }), exact);
  receive!(s, time 0, Ok(TransmissionControlProtocolRepresentation {
            control:    TransmissionControlProtocolControl::Psh,
            seq_number: LOCAL_SEQ + 1 + 6,
            ack_number: Some(REMOTE_SEQ + 1),
            payload:    b"012345".as_slice(),
            ..RECV_TEMPL
        }), exact);

  send!(s, time 600, TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1 + 6),
      window_len: 6,
      ..SEND_TEMPL
  });

  recv_nothing!(s, time 2399);

  receive!(s, time 2400, Ok(TransmissionControlProtocolRepresentation {
            control:    TransmissionControlProtocolControl::Psh,
            seq_number: LOCAL_SEQ + 1 + 6,
            ack_number: Some(REMOTE_SEQ + 1),
            payload:    b"012345".as_slice(),
            ..RECV_TEMPL
        }), exact);
  Ok(())
}

#[test]
fn test_data_retransmit_bursts_half_ack_close()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::SendError> {
  let Ok(mut s) = socket_established();
  s.remote_mss = 6;
  s.send_slice(b"abcdef012345")?;
  let Ok(()) = s.close();

  receive!(s, time 0, Ok(TransmissionControlProtocolRepresentation {
            control:    TransmissionControlProtocolControl::None,
            seq_number: LOCAL_SEQ + 1,
            ack_number: Some(REMOTE_SEQ + 1),
            payload:    b"abcdef".as_slice(),
            ..RECV_TEMPL
        }), exact);
  receive!(s, time 0, Ok(TransmissionControlProtocolRepresentation {
            control:    TransmissionControlProtocolControl::Fin,
            seq_number: LOCAL_SEQ + 1 + 6,
            ack_number: Some(REMOTE_SEQ + 1),
            payload:    b"012345".as_slice(),
            ..RECV_TEMPL
        }), exact);

  send!(s, time 5, TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1 + 6),
      window_len: 6,
      ..SEND_TEMPL
  });

  receive!(s, time 1500, Ok(TransmissionControlProtocolRepresentation {
            control:    TransmissionControlProtocolControl::Fin,
            seq_number: LOCAL_SEQ + 1 + 6,
            ack_number: Some(REMOTE_SEQ + 1),
            payload:    b"012345".as_slice(),
            ..RECV_TEMPL
        }), exact);

  recv_nothing!(s, time 1550);
  Ok(())
}

#[test]
fn test_send_data_after_syn_ack_retransmit() {
  let Ok(mut s) = socket_syn_received();
  receive!(s, time 50, Ok(TransmissionControlProtocolRepresentation {
      control:    TransmissionControlProtocolControl::Syn,
      seq_number: LOCAL_SEQ,
      ack_number: Some(REMOTE_SEQ + 1),
      max_seg_size: Some(BASE_MSS),
      ..RECV_TEMPL
  }));
  receive!(s, time 1050, Ok(TransmissionControlProtocolRepresentation {
      control:    TransmissionControlProtocolControl::Syn,
      seq_number: LOCAL_SEQ,
      ack_number: Some(REMOTE_SEQ + 1),
      max_seg_size: Some(BASE_MSS),
      ..RECV_TEMPL
  }));
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      ..SEND_TEMPL
    }
  );
  let Ok(state) = s.state();
  assert_eq!(state, State::Established);
  assert_eq!(s.send_slice(b"abcdef"), Ok(6));

  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      payload: b"abcdef".as_slice(),
      ..RECV_TEMPL
    }]
  )
}

#[test]
fn test_established_retransmit_for_dup_ack()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::SendError> {
  let Ok(mut s) = socket_established();

  s.send_slice(b"abc")?;
  receive!(s, time 1000, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      payload:    b"abc".as_slice(),
      ..RECV_TEMPL
  }));

  let Ok(length) = s.tx_buffer.len();
  assert_eq!(length, 3);

  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      ..SEND_TEMPL
    }
  );

  receive!(s, time 4000, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      payload:    b"abc".as_slice(),
      ..RECV_TEMPL
  }));
  Ok(())
}

#[test]
fn test_established_retransmit_reset_after_ack()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::SendError> {
  let Ok(mut s) = socket_established();
  s.remote_win_len = 6;
  s.send_slice(b"abcdef")?;
  s.send_slice(b"123456")?;
  s.send_slice(b"ABCDEF")?;
  receive!(s, time 1000, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      payload:    b"abcdef".as_slice(),
      ..RECV_TEMPL
  }));
  send!(s, time 1005, TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1 + 6),
      window_len: 6,
      ..SEND_TEMPL
  });
  receive!(s, time 1010, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1 + 6,
      ack_number: Some(REMOTE_SEQ + 1),
      payload:    b"123456".as_slice(),
      ..RECV_TEMPL
  }));
  send!(s, time 1015, TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1 + 6 + 6),
      window_len: 6,
      ..SEND_TEMPL
  });
  receive!(s, time 1020, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1 + 6 + 6,
      ack_number: Some(REMOTE_SEQ + 1),
      payload:    b"ABCDEF".as_slice(),
      ..RECV_TEMPL
  }));
  Ok(())
}

#[test]
fn test_established_queue_during_retransmission()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::SendError> {
  let Ok(mut s) = socket_established();
  s.remote_mss = 6;
  s.send_slice(b"abcdef123456ABCDEF")?;
  receive!(s, time 1000, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      payload:    b"abcdef".as_slice(),
      ..RECV_TEMPL
  }));
  receive!(s, time 1005, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1 + 6,
      ack_number: Some(REMOTE_SEQ + 1),
      payload:    b"123456".as_slice(),
      ..RECV_TEMPL
  }));
  receive!(s, time 1010, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1 + 6 + 6,
      ack_number: Some(REMOTE_SEQ + 1),
      payload:    b"ABCDEF".as_slice(),
      ..RECV_TEMPL
  }));
  receive!(s, time 3000, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      payload:    b"abcdef".as_slice(),
      ..RECV_TEMPL
  }));
  send!(s, time 3005, TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1 + 6 + 6),
      ..SEND_TEMPL
  });
  receive!(s, time 3010, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1 + 6 + 6,
      ack_number: Some(REMOTE_SEQ + 1),
      payload:    b"ABCDEF".as_slice(),
      ..RECV_TEMPL
  }));
  Ok(())
}

#[test]
fn test_close_wait_retransmit_reset_after_ack()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::SendError> {
  let Ok(mut s) = socket_close_wait();
  s.remote_win_len = 6;
  s.send_slice(b"abcdef")?;
  s.send_slice(b"123456")?;
  s.send_slice(b"ABCDEF")?;
  receive!(s, time 1000, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1 + 1),
      payload:    b"abcdef".as_slice(),
      ..RECV_TEMPL
  }));
  send!(s, time 1005, TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1 + 1,
      ack_number: Some(LOCAL_SEQ + 1 + 6),
      window_len: 6,
      ..SEND_TEMPL
  });
  receive!(s, time 1010, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1 + 6,
      ack_number: Some(REMOTE_SEQ + 1 + 1),
      payload:    b"123456".as_slice(),
      ..RECV_TEMPL
  }));
  send!(s, time 1015, TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1 + 1,
      ack_number: Some(LOCAL_SEQ + 1 + 6 + 6),
      window_len: 6,
      ..SEND_TEMPL
  });
  receive!(s, time 1020, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1 + 6 + 6,
      ack_number: Some(REMOTE_SEQ + 1 + 1),
      payload:    b"ABCDEF".as_slice(),
      ..RECV_TEMPL
  }));
  Ok(())
}

#[test]
fn test_fin_wait_1_retransmit_reset_after_ack()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::SendError> {
  let Ok(mut s) = socket_established();
  s.remote_win_len = 6;
  s.send_slice(b"abcdef")?;
  s.send_slice(b"123456")?;
  s.send_slice(b"ABCDEF")?;
  let Ok(()) = s.close();
  receive!(s, time 1000, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      payload:    b"abcdef".as_slice(),
      ..RECV_TEMPL
  }));
  send!(s, time 1005, TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1 + 6),
      window_len: 6,
      ..SEND_TEMPL
  });
  receive!(s, time 1010, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1 + 6,
      ack_number: Some(REMOTE_SEQ + 1),
      payload:    b"123456".as_slice(),
      ..RECV_TEMPL
  }));
  send!(s, time 1015, TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1 + 6 + 6),
      window_len: 6,
      ..SEND_TEMPL
  });
  receive!(s, time 1020, Ok(TransmissionControlProtocolRepresentation {
      control:    TransmissionControlProtocolControl::Fin,
      seq_number: LOCAL_SEQ + 1 + 6 + 6,
      ack_number: Some(REMOTE_SEQ + 1),
      payload:    b"ABCDEF".as_slice(),
      ..RECV_TEMPL
  }));
  Ok(())
}

#[test]
fn test_fast_retransmit_after_triple_duplicate_ack()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::SendError> {
  let Ok(mut s) = socket_established();
  s.remote_mss = 3;

  send!(s, time 0, TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      ..SEND_TEMPL
  });

  s.send_slice(b"aaaBBBcccDDDeeeFFF")?;

  receive!(s, time 1000, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      payload:    b"aaa".as_slice(),
      ..RECV_TEMPL
  }));

  receive!(s, time 1005, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1 + 3,
      ack_number: Some(REMOTE_SEQ + 1),
      payload:    b"BBB".as_slice(),
      ..RECV_TEMPL
  }));
  receive!(s, time 1010, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1 + u32::wrapping_mul(3, 2),
      ack_number: Some(REMOTE_SEQ + 1),
      payload:    b"ccc".as_slice(),
      ..RECV_TEMPL
  }));
  receive!(s, time 1015, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1 + u32::wrapping_mul(3, 3),
      ack_number: Some(REMOTE_SEQ + 1),
      payload:    b"DDD".as_slice(),
      ..RECV_TEMPL
  }));

  for instant in [1050, 1055, 1060] {
    send!(s, time instant, TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      ..SEND_TEMPL
    });
  }

  receive!(s, time 1100, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      payload:    b"aaa".as_slice(),
      ..RECV_TEMPL
  }));

  receive!(s, time 1105, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1 + u32::wrapping_mul(3, 4),
      ack_number: Some(REMOTE_SEQ + 1),
      payload:    b"eee".as_slice(),
      ..RECV_TEMPL
  }));
  receive!(s, time 1110, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1 + u32::wrapping_mul(3, 5),
      ack_number: Some(REMOTE_SEQ + 1),
      payload:    b"FFF".as_slice(),
      ..RECV_TEMPL
  }));

  send!(s, time 1120, TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1 + u32::wrapping_mul(3, 5)),
      ..SEND_TEMPL
  });
  Ok(())
}

#[test]
fn test_fast_retransmit_duplicate_detection_with_data()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::SendError> {
  let Ok(mut s) = socket_established();

  s.send_slice(b"abc")?;
  receive!(s, time 1000, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      payload:    b"abc".as_slice(),
      ..RECV_TEMPL
  }));

  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      ..SEND_TEMPL
    }
  );

  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      ..SEND_TEMPL
    }
  );

  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      ..SEND_TEMPL
    }
  );

  assert_eq!(s.local_rx_dup_acks, 2, "duplicate ACK counter is not set");

  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      payload: b"xxxxxx".as_slice(),
      ..SEND_TEMPL
    }
  );

  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1 + 3,
      ack_number: Some(REMOTE_SEQ + 1 + 6),
      window_len: 58,
      ..RECV_TEMPL
    }]
  );

  assert_eq!(
    s.local_rx_dup_acks, 0,
    "duplicate ACK counter is not reset when receiving data"
  );
  Ok(())
}

#[test]
fn test_fast_retransmit_duplicate_detection_with_window_update()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::SendError> {
  let Ok(mut s) = socket_established();

  s.send_slice(b"abc")?;
  receive!(s, time 1000, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      payload:    b"abc".as_slice(),
      ..RECV_TEMPL
  }));

  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      ..SEND_TEMPL
    }
  );

  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      ..SEND_TEMPL
    }
  );

  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      ..SEND_TEMPL
    }
  );

  assert_eq!(s.local_rx_dup_acks, 2, "duplicate ACK counter is not set");

  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      window_len: 400,
      ..SEND_TEMPL
    }
  );

  assert_eq!(
    s.local_rx_dup_acks, 0,
    "duplicate ACK counter is not reset when receiving a window update"
  );
  Ok(())
}

#[test]
fn test_fast_retransmit_duplicate_detection()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::SendError> {
  let Ok(mut s) = socket_established();
  s.remote_mss = 6;

  send!(s, time 0, TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      ..SEND_TEMPL
  });

  send!(s, time 0, TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      ..SEND_TEMPL
  });

  assert_eq!(
    s.local_rx_dup_acks, 0,
    "duplicate ACK counter is set but wound not transmit data"
  );

  s.send_slice(b"xxxxxxyyyyyywwwwwwzzzzzz")?;

  receive!(s, time 1000, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      payload:    b"xxxxxx".as_slice(),
      ..RECV_TEMPL
  }));
  receive!(s, time 1005, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1 + 6,
      ack_number: Some(REMOTE_SEQ + 1),
      payload:    b"yyyyyy".as_slice(),
      ..RECV_TEMPL
  }));
  receive!(s, time 1010, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1 + u32::wrapping_mul(6, 2),
      ack_number: Some(REMOTE_SEQ + 1),
      payload:    b"wwwwww".as_slice(),
      ..RECV_TEMPL
  }));
  receive!(s, time 1015, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1 + u32::wrapping_mul(6, 3),
      ack_number: Some(REMOTE_SEQ + 1),
      payload:    b"zzzzzz".as_slice(),
      ..RECV_TEMPL
  }));

  send!(s, time 1050, TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      ..SEND_TEMPL
  });

  send!(s, time 1055, TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      ..SEND_TEMPL
  });

  send!(s, time 1060, TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1 + u32::wrapping_mul(6, 3)),
      ..SEND_TEMPL
  });

  assert_eq!(
    s.local_rx_dup_acks, 0,
    "duplicate ACK counter is not reset when receiving ACK which updates send window"
  );

  send!(s, time 1120, TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1 + u32::wrapping_mul(6, 4)),
      ..SEND_TEMPL
  });
  Ok(())
}

#[test]
fn test_fast_retransmit_dup_acks_counter()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::SendError> {
  let Ok(mut s) = socket_established();

  s.send_slice(b"abc")?;
  receive!(s, time 0, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      payload:    b"abc".as_slice(),
      ..RECV_TEMPL
  }));

  send!(s, time 0, TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      ..SEND_TEMPL
  });

  s.local_rx_dup_acks = u8::wrapping_sub(u8::MAX, 1);

  send!(s, time 0, TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      ..SEND_TEMPL
  });
  send!(s, time 0, TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      ..SEND_TEMPL
  });
  send!(s, time 0, TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      ..SEND_TEMPL
  });
  assert_eq!(
    s.local_rx_dup_acks,
    u8::MAX,
    "duplicate ACK count should not overflow but saturate"
  );
  Ok(())
}

#[test]
fn test_fast_retransmit_zero_window()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::SendError> {
  let Ok(mut s) = socket_established();

  send!(s, time 1000, TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      ..SEND_TEMPL
  });

  s.send_slice(b"abc")?;

  receive!(s, time 0, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      payload:    b"abc".as_slice(),
      ..RECV_TEMPL
  }));

  send!(s, time 1050, TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      ..SEND_TEMPL
  });
  send!(s, time 1050, TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      ..SEND_TEMPL
  });
  send!(s, time 1050, TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      window_len: 0,
      ..SEND_TEMPL
  });

  recv_nothing!(s);
  Ok(())
}

#[test]
fn test_retransmit_exponential_backoff()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::SendError> {
  let Ok(mut s) = socket_established();
  s.send_slice(b"abcdef")?;
  receive!(s, time 0, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      payload:    b"abcdef".as_slice(),
      ..RECV_TEMPL
  }));

  let Ok(retransmission_timeout) = s.rtte.retransmission_timeout();
  let Ok(total_millis) = retransmission_timeout.total_millis();
  let expected_retransmission_instant = u64::cast_signed(total_millis);
  recv_nothing!(s, time i64::wrapping_sub(expected_retransmission_instant, 1));
  receive!(s, time expected_retransmission_instant, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      payload:    b"abcdef".as_slice(),
      ..RECV_TEMPL
  }));

  let second_deadline = i64::wrapping_mul(3, expected_retransmission_instant);

  recv_nothing!(s, time i64::wrapping_sub(second_deadline, 1));
  receive!(s, time second_deadline, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      payload:    b"abcdef".as_slice(),
      ..RECV_TEMPL
  }));
  Ok(())
}

#[test]
fn test_data_retransmit_ack_more_than_expected()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::SendError> {
  let Ok(mut s) = socket_established();
  s.remote_mss = 6;
  s.send_slice(b"aaaaaabbbbbbcccccc")?;

  for (offset, data) in [(0, b"aaaaaa"), (6, b"bbbbbb"), (12, b"cccccc")] {
    receive!(s, time 0, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1 + offset,
      ack_number: Some(REMOTE_SEQ + 1),
      payload: data.as_slice(),
      ..RECV_TEMPL
    }));
  }

  recv_nothing!(s, time 0);

  recv_nothing!(s, time 50);

  let Ok(is_retransmit) = s.timer.is_retransmit();
  assert!(matches!(
    is_retransmit,
    crate::explicit_answers::RetransmitTimer::Retransmit
  ));
  receive!(s, time 1000, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      payload:    b"aaaaaa".as_slice(),
      ..RECV_TEMPL
  }));
  receive!(s, time 1000, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1 + 6,
      ack_number: Some(REMOTE_SEQ + 1),
      payload:    b"bbbbbb".as_slice(),
      ..RECV_TEMPL
  }));

  send!(
      s,
      time 3000,
      TransmissionControlProtocolRepresentation {
          seq_number: REMOTE_SEQ + 1,
          ack_number: Some(LOCAL_SEQ + 1 + 6),
          ..SEND_TEMPL
      }
  );

  let Ok(s_is_retransmit) = s.timer.is_retransmit();
  assert!(matches!(
    s_is_retransmit,
    crate::explicit_answers::RetransmitTimer::Retransmit
  ));

  send!(
      s,
      time 3000,
      TransmissionControlProtocolRepresentation {
          seq_number: REMOTE_SEQ + 1,
          ack_number: Some(LOCAL_SEQ + 1 + 18),
          ..SEND_TEMPL
      }
  );

  assert!(!matches!(
    {
      let Ok(explicit_value) = s.timer.is_retransmit();
      explicit_value
    },
    crate::explicit_answers::RetransmitTimer::Retransmit
  ));

  let Ok(is_empty) = s.tx_buffer.is_empty();
  assert!(matches!(
    is_empty,
    crate::explicit_answers::Emptiness::Empty
  ));
  recv_nothing!(s, time 5000);
  Ok(())
}

#[test]
fn test_retransmit_fin() {
  let Ok(mut s) = socket_established();
  let Ok(()) = s.close();
  receive!(s, time 0, Ok(TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Fin,
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      ..RECV_TEMPL
  }));

  recv_nothing!(s, time 999);
  receive!(s, time 1000, Ok(TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Fin,
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      ..RECV_TEMPL
  }));
}

#[test]
fn test_retransmit_fin_wait() {
  let Ok(mut s) = socket_fin_wait_1();

  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Fin,
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      ..RECV_TEMPL
    }]
  );

  send!(
    s,
    TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Fin,
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      ..SEND_TEMPL
    }
  );

  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::None,
      seq_number: LOCAL_SEQ + 2,
      ack_number: Some(REMOTE_SEQ + 2),
      ..RECV_TEMPL
    }]
  );

  recv_nothing!(s, time 999);
  receive!(
      s,
      time 1000,
      [TransmissionControlProtocolRepresentation {
          control: TransmissionControlProtocolControl::Fin,
          seq_number: LOCAL_SEQ + 1,
          ack_number: Some(REMOTE_SEQ + 2),
          ..RECV_TEMPL
      }]
  );
  recv_nothing!(s, time 2999);
  receive!(
      s,
      time 3000,
      [TransmissionControlProtocolRepresentation {
          control: TransmissionControlProtocolControl::Fin,
          seq_number: LOCAL_SEQ + 1,
          ack_number: Some(REMOTE_SEQ + 2),
          ..RECV_TEMPL
      }]
  );
}
