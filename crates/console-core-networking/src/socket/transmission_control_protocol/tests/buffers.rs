use super::*;

#[test]
fn test_set_hop_limit() {
  let Ok(mut s) = socket_syn_received();

  assert_eq!(s.set_hop_limit(Some(0x2a)), Ok(()));
  assert_eq!(
    s.socket.dispatch(&mut s.cx, |_, _, (ip_repr, _)| {
      let Ok(hop_limit) = ip_repr.hop_limit();
      assert_eq!(hop_limit, 0x2a);
      Ok::<_, ()>(())
    }),
    Ok(())
  );

  let Ok(()) = s.reset();
  let Ok(hop_limit) = s.hop_limit();
  assert_eq!(hop_limit, Some(0x2a));
}

#[test]
fn test_set_hop_limit_zero() {
  let Ok(mut s) = socket_syn_received();
  assert_eq!(s.set_hop_limit(Some(0)), Err(crate::socket::ZeroHopLimit));
  assert_eq!(s.hop_limit(), Ok(None));
}

#[test]
fn test_out_of_order()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::ReceiveError> {
  let Ok(mut s) = socket_established();
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1 + 3,
      ack_number: Some(LOCAL_SEQ + 1),
      payload: b"def".as_slice(),
      ..SEND_TEMPL
    },
    Some(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      ..RECV_TEMPL
    })
  );
  s.receive(|buffer| {
    assert_eq!(buffer, b"");
    (
      {
        let Ok(length) = console_core_number_conversion::fitted::<_, u32>(buffer.len());
        length
      },
      (),
    )
  })?;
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
  s.receive(|buffer| {
    assert_eq!(buffer, b"abcdef");
    (
      {
        let Ok(length) = console_core_number_conversion::fitted::<_, u32>(buffer.len());
        length
      },
      (),
    )
  })?;
  Ok(())
}

#[test]
fn test_buffer_wraparound_rx()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::ReceiveError> {
  let Ok(mut s) = socket_established();
  let Ok(socket_buffer) = SocketBuffer::new(vec![0; 6]);
  s.rx_buffer = socket_buffer;
  let Ok(assembler) = Assembler::new();
  s.assembler = assembler;
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      payload: b"abc".as_slice(),
      ..SEND_TEMPL
    }
  );
  s.receive(|buffer| {
    assert_eq!(buffer, b"abc");
    (
      {
        let Ok(length) = console_core_number_conversion::fitted::<_, u32>(buffer.len());
        length
      },
      (),
    )
  })?;
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1 + 3,
      ack_number: Some(LOCAL_SEQ + 1),
      payload: b"defghi".as_slice(),
      ..SEND_TEMPL
    }
  );
  let mut data = [0; 6];
  assert_eq!(
    s.receive_slice({
      let _explicit_part = &mut data;
      let _explicit_slice: &mut [_] = _explicit_part;
      _explicit_slice
    }),
    Ok(6)
  );
  assert_eq!(data, b"defghi".as_slice());
  Ok(())
}

#[test]
fn test_buffer_wraparound_tx() {
  let Ok(mut s) = socket_established();
  let Ok(()) = s.set_nagle_enabled(crate::explicit_answers::Nagle::Disabled);

  let Ok(socket_buffer) = SocketBuffer::new(vec![b'.'; 9]);
  s.tx_buffer = socket_buffer;
  assert_eq!(s.send_slice(b"xxxyyy"), Ok(6));
  let Ok(dequeue_many) = s.tx_buffer.dequeue_many(3);
  assert_eq!(dequeue_many, b"xxx".as_slice());
  let Ok(length) = s.tx_buffer.len();
  assert_eq!(length, 3);

  assert_eq!(s.send_slice(b"abcdef"), Ok(6));
  receive!(
    s,
    Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      payload: b"yyyabc".as_slice(),
      ..RECV_TEMPL
    })
  );
  receive!(
    s,
    Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1 + 6,
      ack_number: Some(REMOTE_SEQ + 1),
      payload: b"def".as_slice(),
      ..RECV_TEMPL
    })
  );
}

#[test]
fn test_rx_close_fin()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::ReceiveError> {
  let Ok(mut s) = socket_established();
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Fin,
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
  assert_eq!(s.receive(|_| (0, ())), Err(ReceiveError::Finished));
  Ok(())
}

#[test]
fn test_rx_close_fin_in_fin_wait_1()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::ReceiveError> {
  let Ok(mut s) = socket_fin_wait_1();
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Fin,
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      payload: b"abc".as_slice(),
      ..SEND_TEMPL
    }
  );
  assert_eq!(s.state, State::Closing);
  s.receive(|data| {
    assert_eq!(data, b"abc");
    (3, ())
  })?;
  assert_eq!(s.receive(|_| (0, ())), Err(ReceiveError::Finished));
  Ok(())
}

#[test]
fn test_rx_close_fin_in_fin_wait_2()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::ReceiveError> {
  let Ok(mut s) = socket_fin_wait_2();
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Fin,
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1 + 1),
      payload: b"abc".as_slice(),
      ..SEND_TEMPL
    }
  );
  assert_eq!(s.state, State::TimeWait);
  s.receive(|data| {
    assert_eq!(data, b"abc");
    (3, ())
  })?;
  assert_eq!(s.receive(|_| (0, ())), Err(ReceiveError::Finished));
  Ok(())
}

#[test]
fn test_rx_close_fin_with_hole()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::ReceiveError> {
  let Ok(mut s) = socket_established();
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      payload: b"abc".as_slice(),
      ..SEND_TEMPL
    }
  );
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Fin,
      seq_number: REMOTE_SEQ + 1 + 6,
      ack_number: Some(LOCAL_SEQ + 1),
      payload: b"ghi".as_slice(),
      ..SEND_TEMPL
    },
    Some(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1 + 3),
      window_len: 61,
      ..RECV_TEMPL
    })
  );
  s.receive(|data| {
    assert_eq!(data, b"abc");
    (3, ())
  })?;
  s.receive(|data| {
    assert_eq!(data, b"");
    (0, ())
  })?;
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Rst,
      seq_number: REMOTE_SEQ + 1 + 9,
      ack_number: Some(LOCAL_SEQ + 1),
      ..SEND_TEMPL
    }
  );

  assert_eq!(s.receive(|_| (0, ())), Err(ReceiveError::InvalidState));
  Ok(())
}

#[test]
fn test_rx_close_rst()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::ReceiveError> {
  let Ok(mut s) = socket_established();
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      payload: b"abc".as_slice(),
      ..SEND_TEMPL
    }
  );
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Rst,
      seq_number: REMOTE_SEQ + 1 + 3,
      ack_number: Some(LOCAL_SEQ + 1),
      ..SEND_TEMPL
    }
  );
  s.receive(|data| {
    assert_eq!(data, b"abc");
    (3, ())
  })?;
  assert_eq!(s.receive(|_| (0, ())), Err(ReceiveError::InvalidState));
  Ok(())
}

#[test]
fn test_rx_close_rst_with_hole()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::ReceiveError> {
  let Ok(mut s) = socket_established();
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      payload: b"abc".as_slice(),
      ..SEND_TEMPL
    }
  );
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1 + 6,
      ack_number: Some(LOCAL_SEQ + 1),
      payload: b"ghi".as_slice(),
      ..SEND_TEMPL
    },
    Some(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1 + 3),
      window_len: 61,
      ..RECV_TEMPL
    })
  );
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Rst,
      seq_number: REMOTE_SEQ + 1 + 9,
      ack_number: Some(LOCAL_SEQ + 1),
      ..SEND_TEMPL
    }
  );
  s.receive(|data| {
    assert_eq!(data, b"abc");
    (3, ())
  })?;
  assert_eq!(s.receive(|_| (0, ())), Err(ReceiveError::InvalidState));
  Ok(())
}
