use super::*;

#[test]
fn test_listen()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::ListenError> {
  let Ok(mut s) = socket();
  s.listen(LISTEN_END)?;
  assert_eq!(s.state, State::PassiveOpen);
  Ok(())
}

#[test]
fn test_three_way_handshake() {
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
fn test_remote_close() {
  let Ok(mut s) = socket_established();
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Fin,
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      ..SEND_TEMPL
    }
  );
  assert_eq!(s.state, State::CloseWait);
  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1 + 1),
      ..RECV_TEMPL
    }]
  );
  let Ok(()) = s.close();
  assert_eq!(s.state, State::LastAck);
  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Fin,
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1 + 1),
      ..RECV_TEMPL
    }]
  );
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1 + 1,
      ack_number: Some(LOCAL_SEQ + 1 + 1),
      ..SEND_TEMPL
    }
  );
  assert_eq!(s.state, State::Closed);
}

#[test]
fn test_local_close() {
  let Ok(mut s) = socket_established();
  let Ok(()) = s.close();
  assert_eq!(s.state, State::FinWait1);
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
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1 + 1),
      ..SEND_TEMPL
    }
  );
  assert_eq!(s.state, State::FinWait2);
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Fin,
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1 + 1),
      ..SEND_TEMPL
    }
  );
  assert_eq!(s.state, State::TimeWait);
  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1 + 1,
      ack_number: Some(REMOTE_SEQ + 1 + 1),
      ..RECV_TEMPL
    }]
  );
}

#[test]
fn test_simultaneous_close() {
  let Ok(mut s) = socket_established();
  let Ok(()) = s.close();
  assert_eq!(s.state, State::FinWait1);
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
  assert_eq!(s.state, State::Closing);
  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1 + 1,
      ack_number: Some(REMOTE_SEQ + 1 + 1),
      ..RECV_TEMPL
    }]
  );

  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1 + 1,
      ack_number: Some(LOCAL_SEQ + 1 + 1),
      ..SEND_TEMPL
    }
  );
  assert_eq!(s.state, State::TimeWait);
  receive!(s, []);
}

#[test]
fn test_simultaneous_close_combined_fin_ack() {
  let Ok(mut s) = socket_established();
  let Ok(()) = s.close();
  assert_eq!(s.state, State::FinWait1);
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
      ack_number: Some(LOCAL_SEQ + 1 + 1),
      ..SEND_TEMPL
    }
  );
  assert_eq!(s.state, State::TimeWait);
  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1 + 1,
      ack_number: Some(REMOTE_SEQ + 1 + 1),
      ..RECV_TEMPL
    }]
  );
}

#[test]
fn test_simultaneous_close_raced() {
  let Ok(mut s) = socket_established();
  let Ok(()) = s.close();
  assert_eq!(s.state, State::FinWait1);

  send!(
    s,
    TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Fin,
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      ..SEND_TEMPL
    }
  );
  assert_eq!(s.state, State::Closing);

  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Fin,
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1 + 1),
      ..RECV_TEMPL
    }]
  );
  assert_eq!(s.state, State::Closing);

  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1 + 1,
      ack_number: Some(LOCAL_SEQ + 1 + 1),
      ..SEND_TEMPL
    }
  );
  assert_eq!(s.state, State::TimeWait);
  receive!(s, []);
}

#[test]
fn test_simultaneous_close_raced_with_data()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::SendError> {
  let Ok(mut s) = socket_established();
  s.send_slice(b"abcdef")?;
  let Ok(()) = s.close();
  assert_eq!(s.state, State::FinWait1);

  send!(
    s,
    TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Fin,
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      ..SEND_TEMPL
    }
  );
  assert_eq!(s.state, State::Closing);

  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Fin,
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1 + 1),
      payload: b"abcdef".as_slice(),
      ..RECV_TEMPL
    }]
  );
  assert_eq!(s.state, State::Closing);

  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1 + 1,
      ack_number: Some(LOCAL_SEQ + 1 + 6 + 1),
      ..SEND_TEMPL
    }
  );
  assert_eq!(s.state, State::TimeWait);
  receive!(s, []);
  Ok(())
}

#[test]
fn test_fin_with_data() {
  let Ok(mut s) = socket_established();
  assert_eq!(s.send_slice(b"abcdef"), Ok(6));
  let Ok(()) = s.close();

  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Fin,
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      payload: b"abcdef".as_slice(),
      ..RECV_TEMPL
    }]
  )
}

#[test]
fn test_mutual_close_with_data_1()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::SendError> {
  let Ok(mut s) = socket_established();
  s.send_slice(b"abcdef")?;
  let Ok(()) = s.close();
  assert_eq!(s.state, State::FinWait1);
  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Fin,
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      payload: b"abcdef".as_slice(),
      ..RECV_TEMPL
    }]
  );
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Fin,
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1 + 6 + 1),
      ..SEND_TEMPL
    }
  );
  Ok(())
}

#[test]
fn test_mutual_close_with_data_2()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::SendError> {
  let Ok(mut s) = socket_established();
  s.send_slice(b"abcdef")?;
  let Ok(()) = s.close();
  assert_eq!(s.state, State::FinWait1);
  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Fin,
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      payload: b"abcdef".as_slice(),
      ..RECV_TEMPL
    }]
  );
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1 + 6 + 1),
      ..SEND_TEMPL
    }
  );
  assert_eq!(s.state, State::FinWait2);
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Fin,
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1 + 6 + 1),
      ..SEND_TEMPL
    }
  );
  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1 + 6 + 1,
      ack_number: Some(REMOTE_SEQ + 1 + 1),
      ..RECV_TEMPL
    }]
  );
  assert_eq!(s.state, State::TimeWait);
  Ok(())
}
