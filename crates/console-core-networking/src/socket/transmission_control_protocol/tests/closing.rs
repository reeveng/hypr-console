use super::*;

#[test]
fn test_established_fin() {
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
  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1 + 1),
      ..RECV_TEMPL
    }]
  );
  assert_eq!(s.state, State::CloseWait);
  sanity!(s, {
    let Ok(explicit_value) = socket_close_wait();
    explicit_value
  });
}

#[test]
fn test_established_fin_after_missing() {
  let Ok(mut s) = socket_established();
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Fin,
      seq_number: REMOTE_SEQ + 1 + 6,
      ack_number: Some(LOCAL_SEQ + 1),
      payload: b"123456".as_slice(),
      ..SEND_TEMPL
    },
    Some(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      ..RECV_TEMPL
    })
  );
  assert_eq!(s.state, State::Established);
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
      ack_number: Some(REMOTE_SEQ + 1 + 6 + 6),
      window_len: 52,
      ..RECV_TEMPL
    })
  );
  assert_eq!(s.state, State::Established);
}

#[test]
fn test_established_send_fin()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::SendError> {
  let Ok(mut s) = socket_established();
  s.send_slice(b"abcdef")?;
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
      payload: b"abcdef".as_slice(),
      ..RECV_TEMPL
    }]
  );
  Ok(())
}

#[test]
fn test_established_rst() {
  let Ok(mut s) = socket_established();
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Rst,
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      ..SEND_TEMPL
    }
  );
  assert_eq!(s.state, State::Closed);
}

#[test]
fn test_established_rst_no_ack() {
  let Ok(mut s) = socket_established();
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Rst,
      seq_number: REMOTE_SEQ + 1,
      ack_number: None,
      ..SEND_TEMPL
    }
  );
  assert_eq!(s.state, State::Closed);
}

#[test]
fn test_established_close() {
  let Ok(mut s) = socket_established();
  let Ok(()) = s.close();
  assert_eq!(s.state, State::FinWait1);
  sanity!(s, {
    let Ok(explicit_value) = socket_fin_wait_1();
    explicit_value
  });
}

#[test]
fn test_established_abort() {
  let Ok(mut s) = socket_established();
  let Ok(()) = s.abort();
  assert_eq!(s.state, State::Closed);
  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Rst,
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      ..RECV_TEMPL
    }]
  );
}

#[test]
fn test_established_rst_bad_seq() {
  let Ok(mut s) = socket_established();

  send!(
    s,
    TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Rst,
      seq_number: REMOTE_SEQ,
      ack_number: None,
      ..SEND_TEMPL
    }
  );

  assert_eq!(s.state, State::Established);

  send!(
      s,
      time 2000,
      TransmissionControlProtocolRepresentation {
          control: TransmissionControlProtocolControl::Rst,
          seq_number: REMOTE_SEQ + 1,
          ack_number: None,
          ..SEND_TEMPL
      }
  );

  assert_eq!(s.state, State::Closed);
}

#[test]
fn test_established_bad_seq_challenge_ack_updated() {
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

  assert_eq!(s.state, State::Established);

  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      payload: b"a".as_slice(),
      ..SEND_TEMPL
    }
  );

  send!(
      s,
      time 2000,
      TransmissionControlProtocolRepresentation {
          seq_number: REMOTE_SEQ,
          ack_number: Some(LOCAL_SEQ + 1),
          ..SEND_TEMPL
      },
      Some(TransmissionControlProtocolRepresentation {
          seq_number: LOCAL_SEQ + 1,
          ack_number: Some(REMOTE_SEQ + 2),
          window_len: 63,
          ..RECV_TEMPL
      })
  );
}

#[test]
fn test_fin_wait_1_fin_ack() {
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
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1 + 1),
      ..SEND_TEMPL
    }
  );
  assert_eq!(s.state, State::FinWait2);
  sanity!(s, {
    let Ok(explicit_value) = socket_fin_wait_2();
    explicit_value
  });
}

#[test]
fn test_fin_wait_1_fin_fin() {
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
  assert_eq!(s.state, State::Closing);
  sanity!(s, {
    let Ok(explicit_value) = socket_closing();
    explicit_value
  });
}

#[test]
fn test_fin_wait_1_fin_with_data_queued()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::SendError> {
  let Ok(mut s) = socket_established();
  s.remote_win_len = 6;
  s.send_slice(b"abcdef123456")?;
  let Ok(()) = s.close();
  receive!(
    s,
    Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      payload: b"abcdef".as_slice(),
      ..RECV_TEMPL
    })
  );
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1 + 6),
      ..SEND_TEMPL
    }
  );
  assert_eq!(s.state, State::FinWait1);
  Ok(())
}

#[test]
fn test_fin_wait_1_recv()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::ReceiveError> {
  let Ok(mut s) = socket_fin_wait_1();
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      payload: b"abc".as_slice(),
      ..SEND_TEMPL
    }
  );
  assert_eq!(s.state, State::FinWait1);
  s.receive(|data| {
    assert_eq!(data, b"abc");
    (3, ())
  })?;
  Ok(())
}

#[test]
fn test_fin_wait_1_close() {
  let Ok(mut s) = socket_fin_wait_1();
  let Ok(()) = s.close();
  assert_eq!(s.state, State::FinWait1);
}

#[test]
fn test_fin_wait_2_fin() {
  let Ok(mut s) = socket_fin_wait_2();
  send!(s, time 1_000, TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Fin,
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1 + 1),
      ..SEND_TEMPL
  });
  assert_eq!(s.state, State::TimeWait);
  sanity!(s, {
    let Ok(explicit_value) =
      socket_time_wait(crate::explicit_answers::TimeWaitOrigin::FinWaitTwo);
    explicit_value
  });
}

#[test]
fn test_fin_wait_2_recv()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::ReceiveError> {
  let Ok(mut s) = socket_fin_wait_2();
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1 + 1),
      payload: b"abc".as_slice(),
      ..SEND_TEMPL
    }
  );
  assert_eq!(s.state, State::FinWait2);
  s.receive(|data| {
    assert_eq!(data, b"abc");
    (3, ())
  })?;
  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1 + 1,
      ack_number: Some(REMOTE_SEQ + 1 + 3),
      ..RECV_TEMPL
    }]
  );
  Ok(())
}

#[test]
fn test_fin_wait_2_close() {
  let Ok(mut s) = socket_fin_wait_2();
  let Ok(()) = s.close();
  assert_eq!(s.state, State::FinWait2);
}

#[test]
fn test_closing_ack_fin() {
  let Ok(mut s) = socket_closing();
  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1 + 1,
      ack_number: Some(REMOTE_SEQ + 1 + 1),
      ..RECV_TEMPL
    }]
  );
  send!(s, time 1_000, TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1 + 1,
      ack_number: Some(LOCAL_SEQ + 1 + 1),
      ..SEND_TEMPL
  });
  assert_eq!(s.state, State::TimeWait);
  sanity!(s, {
    let Ok(explicit_value) = socket_time_wait(crate::explicit_answers::TimeWaitOrigin::Closing);
    explicit_value
  });
}

#[test]
fn test_closing_close() {
  let Ok(mut s) = socket_closing();
  let Ok(()) = s.close();
  assert_eq!(s.state, State::Closing);
}

#[test]
fn test_time_wait_from_fin_wait_2_ack() {
  let Ok(mut s) = socket_time_wait(crate::explicit_answers::TimeWaitOrigin::FinWaitTwo);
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
fn test_time_wait_from_closing_no_ack() {
  let Ok(mut s) = socket_time_wait(crate::explicit_answers::TimeWaitOrigin::Closing);
  receive!(s, []);
}

#[test]
fn test_time_wait_close() {
  let Ok(mut s) = socket_time_wait(crate::explicit_answers::TimeWaitOrigin::FinWaitTwo);
  let Ok(()) = s.close();
  assert_eq!(s.state, State::TimeWait);
}

#[test]
fn test_time_wait_retransmit() {
  let Ok(mut s) = socket_time_wait(crate::explicit_answers::TimeWaitOrigin::FinWaitTwo);
  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1 + 1,
      ack_number: Some(REMOTE_SEQ + 1 + 1),
      ..RECV_TEMPL
    }]
  );
  send!(s, time 5_000, TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Fin,
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1 + 1),
      ..SEND_TEMPL
  }, Some(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1 + 1,
      ack_number: Some(REMOTE_SEQ + 1 + 1),
      ..RECV_TEMPL
  }));
  let Ok(instant) = Instant::from_secs(5);
  assert_eq!(
    s.timer,
    Timer::Close {
      expires_at: {
        let Ok(deadline) = instant.within_limits_add(CLOSE_DELAY);
        deadline
      }
    }
  );
}

#[test]
fn test_time_wait_timeout() {
  let Ok(mut s) = socket_time_wait(crate::explicit_answers::TimeWaitOrigin::FinWaitTwo);
  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1 + 1,
      ack_number: Some(REMOTE_SEQ + 1 + 1),
      ..RECV_TEMPL
    }]
  );
  assert_eq!(s.state, State::TimeWait);
  recv_nothing!(s, time 60_000);
  assert_eq!(s.state, State::Closed);
}

#[test]
fn test_close_wait_ack()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::SendError> {
  let Ok(mut s) = socket_close_wait();
  s.send_slice(b"abcdef")?;
  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1 + 1),
      payload: b"abcdef".as_slice(),
      ..RECV_TEMPL
    }]
  );
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1 + 1,
      ack_number: Some(LOCAL_SEQ + 1 + 6),
      ..SEND_TEMPL
    }
  );
  Ok(())
}

#[test]
fn test_close_wait_close() {
  let Ok(mut s) = socket_close_wait();
  let Ok(()) = s.close();
  assert_eq!(s.state, State::LastAck);
  sanity!(s, {
    let Ok(explicit_value) = socket_last_ack();
    explicit_value
  });
}

#[test]
fn test_last_ack_fin_ack() {
  let Ok(mut s) = socket_last_ack();
  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Fin,
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1 + 1),
      ..RECV_TEMPL
    }]
  );
  assert_eq!(s.state, State::LastAck);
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
fn test_last_ack_ack_not_of_fin() {
  let Ok(mut s) = socket_last_ack();
  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Fin,
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1 + 1),
      ..RECV_TEMPL
    }]
  );
  assert_eq!(s.state, State::LastAck);

  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1 + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      ..SEND_TEMPL
    },
    Some(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1 + 1,
      ack_number: Some(REMOTE_SEQ + 1 + 1),
      ..RECV_TEMPL
    })
  );
  assert_eq!(s.state, State::LastAck);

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
fn test_last_ack_duplicate_ack_challenge_ack() {
  let Ok(mut s) = socket_last_ack();

  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Fin,
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1 + 1),
      ..RECV_TEMPL
    }]
  );
  assert_eq!(s.state, State::LastAck);

  let Ok(instant) = Instant::from_millis(0);
  let Ok(challenge) = send(
    &mut s,
    instant,
    &TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1 + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      ..SEND_TEMPL
    },
  );
  assert_eq!(
    challenge,
    Some(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1 + 1,
      ack_number: Some(REMOTE_SEQ + 1 + 1),
      ..RECV_TEMPL
    }),
    "expected challenge ACK in response to duplicate ACK in LAST-ACK"
  );

  assert_eq!(s.state, State::LastAck);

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
fn test_last_ack_partial_ack_no_challenge_ack() {
  let Ok(mut s) = socket_last_ack();

  let Ok(_) = s.tx_buffer.enqueue_slice(b"x");

  s.remote_last_seq = LOCAL_SEQ + 1 + 1 + 1;

  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1 + 1,
      ack_number: Some(LOCAL_SEQ + 1 + 1),
      ..SEND_TEMPL
    }
  );

  assert_eq!(s.state, State::LastAck);

  assert_eq!(s.local_seq_no, LOCAL_SEQ + 1 + 1);
}

#[test]
fn test_last_ack_close() {
  let Ok(mut s) = socket_last_ack();
  let Ok(()) = s.close();
  assert_eq!(s.state, State::LastAck);
}
