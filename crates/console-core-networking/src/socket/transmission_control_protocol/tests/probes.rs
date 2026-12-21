use super::*;

#[test]
fn test_zero_window_probe_enter_on_win_update()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::SendError> {
  let Ok(mut s) = socket_established();

  let Ok(is_zero_window_probe) = s.timer.is_zero_window_probe();
  assert!(!matches!(
    is_zero_window_probe,
    crate::explicit_answers::ZeroWindowProbeTimer::Probe
  ));

  s.send_slice(b"abcdef123456!@#$%^")?;

  let Ok(s_is_zero_window_probe) = s.timer.is_zero_window_probe();
  assert!(!matches!(
    s_is_zero_window_probe,
    crate::explicit_answers::ZeroWindowProbeTimer::Probe
  ));

  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      window_len: 0,
      ..SEND_TEMPL
    }
  );

  assert!(matches!(
    {
      let Ok(explicit_value) = s.timer.is_zero_window_probe();
      explicit_value
    },
    crate::explicit_answers::ZeroWindowProbeTimer::Probe
  ));
  Ok(())
}

#[test]
fn test_zero_window_probe_enter_on_send()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::SendError> {
  let Ok(mut s) = socket_established();

  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      window_len: 0,
      ..SEND_TEMPL
    }
  );

  let Ok(is_zero_window_probe) = s.timer.is_zero_window_probe();
  assert!(!matches!(
    is_zero_window_probe,
    crate::explicit_answers::ZeroWindowProbeTimer::Probe
  ));

  s.send_slice(b"abcdef123456!@#$%^")?;

  let Ok(s_is_zero_window_probe) = s.timer.is_zero_window_probe();
  assert!(matches!(
    s_is_zero_window_probe,
    crate::explicit_answers::ZeroWindowProbeTimer::Probe
  ));
  Ok(())
}

#[test]
fn test_zero_window_probe_exit()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::SendError> {
  let Ok(mut s) = socket_established();

  s.send_slice(b"abcdef123456!@#$%^")?;

  let Ok(is_zero_window_probe) = s.timer.is_zero_window_probe();
  assert!(!matches!(
    is_zero_window_probe,
    crate::explicit_answers::ZeroWindowProbeTimer::Probe
  ));

  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      window_len: 0,
      ..SEND_TEMPL
    }
  );

  let Ok(s_is_zero_window_probe) = s.timer.is_zero_window_probe();
  assert!(matches!(
    s_is_zero_window_probe,
    crate::explicit_answers::ZeroWindowProbeTimer::Probe
  ));

  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      window_len: 6,
      ..SEND_TEMPL
    }
  );

  assert!(!matches!(
    {
      let Ok(explicit_value) = s.timer.is_zero_window_probe();
      explicit_value
    },
    crate::explicit_answers::ZeroWindowProbeTimer::Probe
  ));
  Ok(())
}

#[test]
fn test_zero_window_probe_exit_ack()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::SendError> {
  let Ok(mut s) = socket_established();

  s.send_slice(b"abcdef123456!@#$%^")?;
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      window_len: 0,
      ..SEND_TEMPL
    }
  );

  receive!(
      s,
      time 1000,
      [TransmissionControlProtocolRepresentation {
          seq_number: LOCAL_SEQ + 1,
          ack_number: Some(REMOTE_SEQ + 1),
          payload: b"a".as_slice(),
          ..RECV_TEMPL
      }]
  );

  send!(
      s,
      time 1010,
      TransmissionControlProtocolRepresentation {
          seq_number: REMOTE_SEQ + 1,
          ack_number: Some(LOCAL_SEQ + 2),
          window_len: 6,
          ..SEND_TEMPL
      }
  );

  receive!(
      s,
      time 1010,
      [TransmissionControlProtocolRepresentation {
          seq_number: LOCAL_SEQ + 2,
          ack_number: Some(REMOTE_SEQ + 1),
          payload: b"bcdef1".as_slice(),
          ..RECV_TEMPL
      }]
  );
  Ok(())
}

#[test]
fn test_zero_window_probe_not_capped_by_cwnd()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::SendError> {
  let Ok(mut s) = socket_established_with_buffer_sizes(BufferSizes {
    tx_len: 8192,
    rx_len: 64,
  });
  let Ok(()) = s.set_congestion_control(CongestionControl::Reno);
  s.remote_win_len = 65535;
  s.remote_mss = 1024;

  let data = [b'x'; 4096];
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
      window_len: 0,
      ..SEND_TEMPL
  });

  let Ok(instant) = Instant::from_millis(10);
  let Ok(duration) = Duration::from_millis(100);
  let Ok(()) = s.timer.set_for_zero_window_probe(instant, duration);

  receive!(s, time 110, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1 + 2048,
      ack_number: Some(REMOTE_SEQ + 1),
      payload: {let Ok(bytes)=crate::slice_storage::region(&data,..1);bytes},
      ..RECV_TEMPL
  }));
  Ok(())
}

#[test]
fn test_zero_window_probe_backoff_nack_reply()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::SendError> {
  let Ok(mut s) = socket_established();
  s.send_slice(b"abcdef123456!@#$%^")?;
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      window_len: 0,
      ..SEND_TEMPL
    }
  );

  recv_nothing!(s, time 999);
  receive!(
      s,
      time 1000,
      [TransmissionControlProtocolRepresentation {
          seq_number: LOCAL_SEQ + 1,
          ack_number: Some(REMOTE_SEQ + 1),
          payload: b"a".as_slice(),
          ..RECV_TEMPL
      }]
  );
  send!(
      s,
      time 1100,
      TransmissionControlProtocolRepresentation {
          seq_number: REMOTE_SEQ + 1,
          ack_number: Some(LOCAL_SEQ + 1),
          window_len: 0,
          ..SEND_TEMPL
      }
  );

  recv_nothing!(s, time 2999);
  receive!(
      s,
      time 3000,
      [TransmissionControlProtocolRepresentation {
          seq_number: LOCAL_SEQ + 1,
          ack_number: Some(REMOTE_SEQ + 1),
          payload: b"a".as_slice(),
          ..RECV_TEMPL
      }]
  );
  send!(
      s,
      time 3100,
      TransmissionControlProtocolRepresentation {
          seq_number: REMOTE_SEQ + 1,
          ack_number: Some(LOCAL_SEQ + 1),
          window_len: 0,
          ..SEND_TEMPL
      }
  );

  recv_nothing!(s, time 6999);
  receive!(
      s,
      time 7000,
      [TransmissionControlProtocolRepresentation {
          seq_number: LOCAL_SEQ + 1,
          ack_number: Some(REMOTE_SEQ + 1),
          payload: b"a".as_slice(),
          ..RECV_TEMPL
      }]
  );
  Ok(())
}

#[test]
fn test_zero_window_probe_backoff_no_reply()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::SendError> {
  let Ok(mut s) = socket_established();
  s.send_slice(b"abcdef123456!@#$%^")?;
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      window_len: 0,
      ..SEND_TEMPL
    }
  );

  recv_nothing!(s, time 999);
  receive!(
      s,
      time 1000,
      [TransmissionControlProtocolRepresentation {
          seq_number: LOCAL_SEQ + 1,
          ack_number: Some(REMOTE_SEQ + 1),
          payload: b"a".as_slice(),
          ..RECV_TEMPL
      }]
  );

  recv_nothing!(s, time 2999);
  receive!(
      s,
      time 3000,
      [TransmissionControlProtocolRepresentation {
          seq_number: LOCAL_SEQ + 1,
          ack_number: Some(REMOTE_SEQ + 1),
          payload: b"a".as_slice(),
          ..RECV_TEMPL
      }]
  );
  Ok(())
}

#[test]
fn test_zero_window_probe_shift()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::SendError> {
  let Ok(mut s) = socket_established();

  s.send_slice(b"abcdef123456!@#$%^")?;
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      window_len: 0,
      ..SEND_TEMPL
    }
  );

  recv_nothing!(s, time 999);
  receive!(
      s,
      time 1000,
      [TransmissionControlProtocolRepresentation {
          seq_number: LOCAL_SEQ + 1,
          ack_number: Some(REMOTE_SEQ + 1),
          payload: b"a".as_slice(),
          ..RECV_TEMPL
      }]
  );

  recv_nothing!(s, time 2999);
  receive!(
      s,
      time 3000,
      [TransmissionControlProtocolRepresentation {
          seq_number: LOCAL_SEQ + 1,
          ack_number: Some(REMOTE_SEQ + 1),
          payload: b"a".as_slice(),
          ..RECV_TEMPL
      }]
  );

  send!(
      s,
      time 3100,
      TransmissionControlProtocolRepresentation {
          seq_number: REMOTE_SEQ + 1,
          ack_number: Some(LOCAL_SEQ + 2),
          window_len: 0,
          ..SEND_TEMPL
      }
  );

  recv_nothing!(s, time 4099);
  receive!(
      s,
      time 4100,
      [TransmissionControlProtocolRepresentation {
          seq_number: LOCAL_SEQ + 2,
          ack_number: Some(REMOTE_SEQ + 1),
          payload: b"b".as_slice(),
          ..RECV_TEMPL
      }]
  );
  Ok(())
}
