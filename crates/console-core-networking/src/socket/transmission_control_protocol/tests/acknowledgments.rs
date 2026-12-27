use console_core_arithmetic::WithinLimitsSubtract;
use super::*;

#[test]
fn test_delayed_ack() {
  let Ok(mut s) = socket_established();
  let Ok(()) = s.set_acknowledgment_delay(Some(ACK_DELAY_DEFAULT));
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      payload: b"abc".as_slice(),
      ..SEND_TEMPL
    }
  );

  recv_nothing!(s);

  receive!(s, time 11, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1 + 3),
      window_len: 61,
      ..RECV_TEMPL
  }));
}

#[test]
fn test_delayed_ack_win()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::ReceiveError> {
  let Ok(mut s) = socket_established();
  let Ok(()) = s.set_acknowledgment_delay(Some(ACK_DELAY_DEFAULT));
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      payload: b"abc".as_slice(),
      ..SEND_TEMPL
    }
  );

  s.receive(|data| {
    assert_eq!(data, b"abc");
    (3, ())
  })?;

  recv_nothing!(s);

  receive!(s, time 11, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1 + 3),
      ..RECV_TEMPL
  }));
  Ok(())
}

#[test]
fn test_delayed_ack_reply()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::ReceiveError> {
  let Ok(mut s) = socket_established();
  let Ok(()) = s.set_acknowledgment_delay(Some(ACK_DELAY_DEFAULT));
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      payload: b"abc".as_slice(),
      ..SEND_TEMPL
    }
  );

  s.receive(|data| {
    assert_eq!(data, b"abc");
    (3, ())
  })?;

  assert_eq!(s.send_slice(b"xyz".as_slice()), Ok(3));

  receive!(
    s,
    Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1 + 3),
      payload: b"xyz".as_slice(),
      ..RECV_TEMPL
    })
  );
  Ok(())
}

#[test]
fn test_delayed_ack_every_rmss() {
  let Ok(mut s) = socket_established_with_buffer_sizes(BufferSizes {
    tx_len: u32::wrapping_mul(DEFAULT_MSS, 2),
    rx_len: u32::wrapping_mul(DEFAULT_MSS, 2),
  });
  let Ok(()) = s.set_acknowledgment_delay(Some(ACK_DELAY_DEFAULT));
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      payload: {
        let Ok(payload) =
          crate::slice_storage::region(&[0; 1460], ..DEFAULT_MSS.within_limits_subtract(1));
        payload
      },
      ..SEND_TEMPL
    }
  );

  recv_nothing!(s);

  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1 + u32::wrapping_sub(DEFAULT_MSS, 1),
      ack_number: Some(LOCAL_SEQ + 1),
      payload: b"a".as_slice(),
      ..SEND_TEMPL
    }
  );

  recv_nothing!(s);

  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1 + DEFAULT_MSS,
      ack_number: Some(LOCAL_SEQ + 1),
      payload: b"a".as_slice(),
      ..SEND_TEMPL
    }
  );

  receive!(
    s,
    Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1 + u32::wrapping_add(DEFAULT_MSS, 1)),
      window_len: match console_core_number_conversion::wrapped::<_, u16>(u32::wrapping_sub(
        DEFAULT_MSS,
        1
      )) {
        Ok(converted_position) => converted_position,
      },
      ..RECV_TEMPL
    })
  );
}

#[test]
fn test_delayed_ack_every_rmss_or_more() {
  let Ok(mut s) = socket_established_with_buffer_sizes(BufferSizes {
    tx_len: u32::wrapping_mul(DEFAULT_MSS, 2),
    rx_len: u32::wrapping_mul(DEFAULT_MSS, 2),
  });
  let Ok(()) = s.set_acknowledgment_delay(Some(ACK_DELAY_DEFAULT));
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      payload: {
        let Ok(payload) = crate::slice_storage::region(&[0; 1460], ..DEFAULT_MSS);
        payload
      },
      ..SEND_TEMPL
    }
  );

  recv_nothing!(s);

  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1 + DEFAULT_MSS,
      ack_number: Some(LOCAL_SEQ + 1),
      payload: b"a".as_slice(),
      ..SEND_TEMPL
    }
  );

  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1 + u32::wrapping_add(DEFAULT_MSS, 1),
      ack_number: Some(LOCAL_SEQ + 1),
      payload: b"b".as_slice(),
      ..SEND_TEMPL
    }
  );

  receive!(
    s,
    Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1 + u32::wrapping_add(DEFAULT_MSS, 2)),
      window_len: match console_core_number_conversion::wrapped::<_, u16>(u32::wrapping_sub(
        DEFAULT_MSS,
        2
      )) {
        Ok(converted_position) => converted_position,
      },
      ..RECV_TEMPL
    })
  );
}

#[test]
fn test_nagle()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::SendError> {
  let Ok(mut s) = socket_established();
  s.remote_mss = 6;

  s.send_slice(b"abcdef")?;
  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      payload: b"abcdef".as_slice(),
      ..RECV_TEMPL
    }]
  );

  s.send_slice(b"foobar")?;
  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1 + 6,
      ack_number: Some(REMOTE_SEQ + 1),
      payload: b"foobar".as_slice(),
      ..RECV_TEMPL
    }]
  );

  s.send_slice(b"aaabbbccc")?;

  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1 + 6 + 6,
      ack_number: Some(REMOTE_SEQ + 1),
      payload: b"aaabbb".as_slice(),
      ..RECV_TEMPL
    }]
  );

  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1 + 6 + 6 + 6),
      ..SEND_TEMPL
    }
  );

  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1 + 6 + 6 + 6,
      ack_number: Some(REMOTE_SEQ + 1),
      payload: b"ccc".as_slice(),
      ..RECV_TEMPL
    }]
  );
  Ok(())
}

#[test]
fn test_nagle_works_with_reduced_payload_from_options()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::SendError> {
  const EFFECTIVE_MSS: u32 = 64;

  let Ok(mut s) = socket_established_with_buffer_sizes(BufferSizes {
    tx_len: 256,
    rx_len: 64,
  });
  let Ok(()) = s.set_nagle_enabled(crate::explicit_answers::Nagle::Enabled);
  let Ok(()) = s.set_timestamp_generator(Some(|| 1));
  s.remote_mss = EFFECTIVE_MSS;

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

  s.send_slice({
    let Ok(payload) =
      crate::slice_storage::region(&[0; 1460], ..EFFECTIVE_MSS.within_limits_subtract(12));
    payload
  })?;
  receive!(
      s,
      time 0,
      [TransmissionControlProtocolRepresentation {
          seq_number: LOCAL_SEQ + 1 + 6,
          ack_number: Some(REMOTE_SEQ + 1),
          payload: {let Ok(payload)=crate::slice_storage::region(&[0;1460],..EFFECTIVE_MSS.within_limits_subtract(12));payload},
          timestamp: Some(TransmissionControlProtocolTimestampRepresentation { tsval: 1, tsecr: 0 }),
          ..RECV_TEMPL
      }]
  );
  Ok(())
}

#[test]
fn test_final_packet_in_stream_doesnt_wait_for_nagle()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::SendError> {
  let Ok(mut s) = socket_established();
  s.remote_mss = 6;
  s.send_slice(b"abcdef0")?;
  let Ok(()) = s.socket.close();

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
            payload:    b"0".as_slice(),
            ..RECV_TEMPL
        }), exact);
  Ok(())
}
