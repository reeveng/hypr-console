use super::*;

#[test]
fn test_listen_timeout() {
  let Ok(mut s) = socket_listen();
  let Ok(duration) = Duration::from_millis(100);
  let Ok(()) = s.set_timeout(Some(duration));
  let Ok(poll_at) = s.socket.poll_at(&mut s.cx);
  assert_eq!(poll_at, PollAt::Ingress);
}

#[test]
fn test_connect_timeout()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::ConnectError> {
  let Ok(mut s) = socket();
  s.local_seq_no = LOCAL_SEQ;
  s.socket.connect(&mut s.cx, REMOTE_END, LOCAL_END.port)?;
  let Ok(duration) = Duration::from_millis(100);
  let Ok(()) = s.set_timeout(Some(duration));
  receive!(s, time 150, Ok(TransmissionControlProtocolRepresentation {
      control:    TransmissionControlProtocolControl::Syn,
      seq_number: LOCAL_SEQ,
      ack_number: None,
      max_seg_size: Some(BASE_MSS),
      window_scale: Some(0),
      sack_permitted: true,
      ..RECV_TEMPL
  }));
  assert_eq!(s.state, State::SynSent);
  let Ok(poll_at) = s.socket.poll_at(&mut s.cx);
  let Ok(instant) = Instant::from_millis(250);
  assert_eq!(poll_at, PollAt::Time(instant));
  receive!(s, time 250, Ok(TransmissionControlProtocolRepresentation {
      control:    TransmissionControlProtocolControl::Rst,
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(TransmissionControlProtocolSeqNumber(0)),
      window_scale: None,
      ..RECV_TEMPL
  }));
  assert_eq!(s.state, State::Closed);
  Ok(())
}

#[test]
fn test_established_timeout()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::SendError> {
  let Ok(mut s) = socket_established();
  let Ok(duration) = Duration::from_millis(2000);
  let Ok(()) = s.set_timeout(Some(duration));
  recv_nothing!(s, time 250);
  let Ok(poll_at) = s.socket.poll_at(&mut s.cx);
  let Ok(instant) = Instant::from_millis(2250);
  assert_eq!(poll_at, PollAt::Time(instant));
  s.send_slice(b"abcdef")?;
  let Ok(s_poll_at) = s.socket.poll_at(&mut s.cx);
  assert_eq!(s_poll_at, PollAt::Now);
  receive!(s, time 255, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      payload:    b"abcdef".as_slice(),
      ..RECV_TEMPL
  }));
  assert_eq!(
    {
      let Ok(explicit_value) = s.socket.poll_at(&mut s.cx);
      explicit_value
    },
    PollAt::Time({
      let Ok(explicit_value) = Instant::from_millis(1255);
      explicit_value
    })
  );
  receive!(s, time 1255, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      payload:    b"abcdef".as_slice(),
      ..RECV_TEMPL
  }));
  assert_eq!(
    {
      let Ok(explicit_value) = s.socket.poll_at(&mut s.cx);
      explicit_value
    },
    PollAt::Time({
      let Ok(explicit_value) = Instant::from_millis(2255);
      explicit_value
    })
  );
  receive!(s, time 2255, Ok(TransmissionControlProtocolRepresentation {
      control:    TransmissionControlProtocolControl::Rst,
      seq_number: LOCAL_SEQ + 1 + 6,
      ack_number: Some(REMOTE_SEQ + 1),
      ..RECV_TEMPL
  }));
  assert_eq!(s.state, State::Closed);
  Ok(())
}

#[test]
fn test_established_keep_alive_timeout() {
  let Ok(mut s) = socket_established();
  let Ok(duration) = Duration::from_millis(50);
  let Ok(()) = s.set_keep_alive(Some(duration));
  let Ok(()) = s.set_timeout(Some({
    let Ok(explicit_value) = Duration::from_millis(100);
    explicit_value
  }));
  receive!(s, time 100, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ,
      ack_number: Some(REMOTE_SEQ + 1),
      payload:    &[0],
      ..RECV_TEMPL
  }));
  recv_nothing!(s, time 100);
  let Ok(poll_at) = s.socket.poll_at(&mut s.cx);
  let Ok(instant) = Instant::from_millis(150);
  assert_eq!(poll_at, PollAt::Time(instant));
  send!(s, time 105, TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      ..SEND_TEMPL
  });
  let Ok(s_poll_at) = s.socket.poll_at(&mut s.cx);
  assert_eq!(
    s_poll_at,
    PollAt::Time({
      let Ok(explicit_value) = Instant::from_millis(155);
      explicit_value
    })
  );
  receive!(s, time 155, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ,
      ack_number: Some(REMOTE_SEQ + 1),
      payload:    &[0],
      ..RECV_TEMPL
  }));
  recv_nothing!(s, time 155);
  assert_eq!(
    {
      let Ok(explicit_value) = s.socket.poll_at(&mut s.cx);
      explicit_value
    },
    PollAt::Time({
      let Ok(explicit_value) = Instant::from_millis(205);
      explicit_value
    })
  );
  recv_nothing!(s, time 200);
  receive!(s, time 205, Ok(TransmissionControlProtocolRepresentation {
      control:    TransmissionControlProtocolControl::Rst,
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      ..RECV_TEMPL
  }));
  recv_nothing!(s, time 205);
  assert_eq!(s.state, State::Closed);
}

#[test]
fn test_fin_wait_1_timeout() {
  let Ok(mut s) = socket_fin_wait_1();
  let Ok(duration) = Duration::from_millis(1000);
  let Ok(()) = s.set_timeout(Some(duration));
  receive!(s, time 100, Ok(TransmissionControlProtocolRepresentation {
      control:    TransmissionControlProtocolControl::Fin,
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      ..RECV_TEMPL
  }));
  receive!(s, time 1100, Ok(TransmissionControlProtocolRepresentation {
      control:    TransmissionControlProtocolControl::Rst,
      seq_number: LOCAL_SEQ + 1 + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      ..RECV_TEMPL
  }));
  assert_eq!(s.state, State::Closed);
}

#[test]
fn test_last_ack_timeout() {
  let Ok(mut s) = socket_last_ack();
  let Ok(duration) = Duration::from_millis(1000);
  let Ok(()) = s.set_timeout(Some(duration));
  receive!(s, time 100, Ok(TransmissionControlProtocolRepresentation {
      control:    TransmissionControlProtocolControl::Fin,
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1 + 1),
      ..RECV_TEMPL
  }));
  receive!(s, time 1100, Ok(TransmissionControlProtocolRepresentation {
      control:    TransmissionControlProtocolControl::Rst,
      seq_number: LOCAL_SEQ + 1 + 1,
      ack_number: Some(REMOTE_SEQ + 1 + 1),
      ..RECV_TEMPL
  }));
  assert_eq!(s.state, State::Closed);
}

#[test]
fn test_closed_timeout() {
  let Ok(mut s) = socket_established();
  let Ok(duration) = Duration::from_millis(200);
  let Ok(()) = s.set_timeout(Some(duration));
  let Ok(instant) = Instant::from_millis(100);
  s.remote_last_ts = Some(instant);
  let Ok(()) = s.abort();
  let Ok(poll_at) = s.socket.poll_at(&mut s.cx);
  assert_eq!(poll_at, PollAt::Now);
  receive!(s, time 100, Ok(TransmissionControlProtocolRepresentation {
      control:    TransmissionControlProtocolControl::Rst,
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      ..RECV_TEMPL
  }));
  let Ok(s_poll_at) = s.socket.poll_at(&mut s.cx);
  assert_eq!(s_poll_at, PollAt::Ingress);
}

#[test]
fn test_responds_to_keep_alive() {
  let Ok(mut s) = socket_established();
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ,
      ack_number: Some(LOCAL_SEQ + 1),
      ..SEND_TEMPL
    },
    Some(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      ..RECV_TEMPL
    })
  );
}

#[test]
fn test_sends_keep_alive() {
  let Ok(mut s) = socket_established();
  let Ok(duration) = Duration::from_millis(100);
  let Ok(()) = s.set_keep_alive(Some(duration));

  let Ok(poll_at) = s.socket.poll_at(&mut s.cx);
  assert_eq!(poll_at, PollAt::Now);
  receive!(s, time 0, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ,
      ack_number: Some(REMOTE_SEQ + 1),
      payload:    &[0],
      ..RECV_TEMPL
  }));

  let Ok(s_poll_at) = s.socket.poll_at(&mut s.cx);
  let Ok(instant) = Instant::from_millis(100);
  assert_eq!(s_poll_at, PollAt::Time(instant));
  recv_nothing!(s, time 95);
  receive!(s, time 100, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ,
      ack_number: Some(REMOTE_SEQ + 1),
      payload:    &[0],
      ..RECV_TEMPL
  }));

  assert_eq!(
    {
      let Ok(explicit_value) = s.socket.poll_at(&mut s.cx);
      explicit_value
    },
    PollAt::Time({
      let Ok(explicit_value) = Instant::from_millis(200);
      explicit_value
    })
  );
  recv_nothing!(s, time 195);
  receive!(s, time 200, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ,
      ack_number: Some(REMOTE_SEQ + 1),
      payload:    &[0],
      ..RECV_TEMPL
  }));

  send!(s, time 250, TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      ..SEND_TEMPL
  });
  assert_eq!(
    {
      let Ok(explicit_value) = s.socket.poll_at(&mut s.cx);
      explicit_value
    },
    PollAt::Time({
      let Ok(explicit_value) = Instant::from_millis(350);
      explicit_value
    })
  );
  recv_nothing!(s, time 345);
  receive!(s, time 350, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ,
      ack_number: Some(REMOTE_SEQ + 1),
      payload:    b"\x00".as_slice(),
      ..RECV_TEMPL
  }));
}
