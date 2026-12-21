use super::*;

#[test]
fn test_maximum_segment_size()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::SendError> {
  let Ok(mut s) = socket_listen();
  let Ok(socket_buffer) = SocketBuffer::new(vec![0; 32767]);
  s.tx_buffer = socket_buffer;
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Syn,
      seq_number: REMOTE_SEQ,
      ack_number: None,
      max_seg_size: Some(1000),
      ..SEND_TEMPL
    }
  );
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
      window_len: 32767,
      ..SEND_TEMPL
    }
  );
  s.send_slice(&[0; 1200])?;
  receive!(
    s,
    Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      payload: &[0; 1000],
      ..RECV_TEMPL
    })
  );
  Ok(())
}

#[test]
fn test_recv_out_of_recv_win()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::ReceiveError> {
  let Ok(mut s) = socket_established();
  let Ok(()) = s.set_acknowledgment_delay(Some(ACK_DELAY_DEFAULT));
  s.remote_mss = 32;

  send!(
    s,
    TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Psh,
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      payload: &[0; 32],
      ..SEND_TEMPL
    }
  );
  recv_nothing!(s);

  send!(
    s,
    TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Psh,
      seq_number: REMOTE_SEQ + 33,
      ack_number: Some(LOCAL_SEQ + 1),
      payload: &[0; 1],
      ..SEND_TEMPL
    }
  );
  receive!(
    s,
    Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 34),
      window_len: 31,
      ..RECV_TEMPL
    })
  );

  s.receive_slice(&mut [0; 1])?;
  recv_nothing!(s);

  send!(
    s,
    TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Psh,
      seq_number: REMOTE_SEQ + 34,
      ack_number: Some(LOCAL_SEQ + 1),
      payload: &[0; 32],
      ..SEND_TEMPL
    }
  );
  receive!(
    s,
    Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 65),
      window_len: 1,
      ..RECV_TEMPL
    })
  );
  Ok(())
}

#[test]
fn test_close_wait_no_window_update() {
  let Ok(mut s) = socket_established();
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Fin,
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      payload: &[1, 2, 3, 4],
      ..SEND_TEMPL
    }
  );
  assert_eq!(s.state, State::CloseWait);

  receive!(
    s,
    Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 6),
      window_len: 60,
      ..RECV_TEMPL
    })
  );

  let rx_buf = &mut [0; 32];
  assert_eq!(s.receive_slice(rx_buf), Ok(4));

  recv_nothing!(s);
}

#[test]
fn test_time_wait_no_window_update() {
  let Ok(mut s) = socket_fin_wait_2();
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Fin,
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 2),
      payload: &[1, 2, 3, 4],
      ..SEND_TEMPL
    }
  );
  assert_eq!(s.state, State::TimeWait);

  receive!(
    s,
    Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 2,
      ack_number: Some(REMOTE_SEQ + 6),
      window_len: 60,
      ..RECV_TEMPL
    })
  );

  let rx_buf = &mut [0; 32];
  assert_eq!(s.receive_slice(rx_buf), Ok(4));

  recv_nothing!(s);
}

#[test]
fn test_psh_transmit()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::SendError> {
  let Ok(mut s) = socket_established();
  s.remote_mss = 6;
  s.send_slice(b"abcdef")?;
  s.send_slice(b"123456")?;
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
            payload:    b"123456".as_slice(),
            ..RECV_TEMPL
        }), exact);
  Ok(())
}

#[test]
fn test_psh_receive() {
  let Ok(mut s) = socket_established();
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Psh,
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
      ack_number: Some(REMOTE_SEQ + 1 + 6),
      window_len: 58,
      ..RECV_TEMPL
    }]
  );
}

#[test]
fn test_zero_window_ack() {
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
      payload: b"abcdef".as_slice(),
      ..SEND_TEMPL
    }
  );
  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1 + 6),
      window_len: 0,
      ..RECV_TEMPL
    }]
  );
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1 + 6,
      ack_number: Some(LOCAL_SEQ + 1),
      payload: b"123456".as_slice(),
      ..SEND_TEMPL
    },
    Some(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1 + 6),
      window_len: 0,
      ..RECV_TEMPL
    })
  );
}

#[test]
fn test_zero_window_ack_not_rate_limited() {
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
      payload: b"abcdef".as_slice(),
      ..SEND_TEMPL
    }
  );
  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1 + 6),
      window_len: 0,
      ..RECV_TEMPL
    }]
  );
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1 + 6,
      ack_number: Some(LOCAL_SEQ + 1),
      payload: b"123456".as_slice(),
      ..SEND_TEMPL
    },
    Some(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1 + 6),
      window_len: 0,
      ..RECV_TEMPL
    })
  );

  send!(
      s,
      time 100,
      TransmissionControlProtocolRepresentation {
          seq_number: REMOTE_SEQ + 1 + 6,
          ack_number: Some(LOCAL_SEQ + 1),
          payload: b"123456".as_slice(),
          ..SEND_TEMPL
      },
      Some(TransmissionControlProtocolRepresentation {
          seq_number: LOCAL_SEQ + 1,
          ack_number: Some(REMOTE_SEQ + 1 + 6),
          window_len: 0,
          ..RECV_TEMPL
      })
  );
}

#[test]
fn test_zero_window_fin() {
  let Ok(mut s) = socket_established();
  let Ok(socket_buffer) = SocketBuffer::new(vec![0; 6]);
  s.rx_buffer = socket_buffer;
  let Ok(assembler) = Assembler::new();
  s.assembler = assembler;
  s.acknowledgment_delay = None;

  send!(
    s,
    TransmissionControlProtocolRepresentation {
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
      ack_number: Some(REMOTE_SEQ + 1 + 6),
      window_len: 0,
      ..RECV_TEMPL
    }]
  );

  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1 + 6,
      ack_number: Some(LOCAL_SEQ + 1),
      payload: &[],
      control: TransmissionControlProtocolControl::Fin,
      ..SEND_TEMPL
    }
  );
  assert_eq!(s.state, State::CloseWait);

  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1 + 7),
      window_len: 0,
      ..RECV_TEMPL
    }]
  );
}

#[test]
fn test_zero_window_ack_on_window_growth()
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
      payload: b"abcdef".as_slice(),
      ..SEND_TEMPL
    }
  );
  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1 + 6),
      window_len: 0,
      ..RECV_TEMPL
    }]
  );
  recv_nothing!(s, time 0);
  s.receive(|buffer| {
    assert_eq!(
      {
        let Ok(part) = crate::slice_storage::region(buffer, ..3);
        part
      },
      b"abc"
    );
    (3, ())
  })?;
  receive!(s, time 0, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1 + 6),
      window_len: 3,
      ..RECV_TEMPL
  }));
  recv_nothing!(s, time 0);
  s.receive(|buffer| {
    assert_eq!(buffer, b"def");
    (
      {
        let Ok(length) = console_core_number_conversion::fitted::<_, u32>(buffer.len());
        length
      },
      (),
    )
  })?;
  receive!(s, time 0, Ok(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1 + 6),
      window_len: 6,
      ..RECV_TEMPL
  }));
  Ok(())
}

#[test]
fn test_window_update_with_delay_ack()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::ReceiveError> {
  let Ok(mut s) = socket_established_with_buffer_sizes(BufferSizes {
    tx_len: 6,
    rx_len: 6,
  });
  let Ok(duration) = Duration::from_millis(10);
  s.acknowledgment_delay = Some(duration);

  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      payload: b"abcdef".as_slice(),
      ..SEND_TEMPL
    }
  );

  recv_nothing!(s, time 5);

  s.receive(|buffer| {
    assert_eq!(
      {
        let Ok(part) = crate::slice_storage::region(buffer, ..2);
        part
      },
      b"ab"
    );
    (2, ())
  })?;
  receive!(
      s,
      time 5,
      Ok(TransmissionControlProtocolRepresentation {
          seq_number: LOCAL_SEQ + 1,
          ack_number: Some(REMOTE_SEQ + 1 + 6),
          window_len: 2,
          ..RECV_TEMPL
      })
  );

  s.receive(|buffer| {
    assert_eq!(
      {
        let Ok(part) = crate::slice_storage::region(buffer, ..1);
        part
      },
      b"c"
    );
    (1, ())
  })?;
  recv_nothing!(s, time 5);

  s.receive(|buffer| {
    assert_eq!(
      {
        let Ok(part) = crate::slice_storage::region(buffer, ..1);
        part
      },
      b"d"
    );
    (1, ())
  })?;
  receive!(
      s,
      time 5,
      Ok(TransmissionControlProtocolRepresentation {
          seq_number: LOCAL_SEQ + 1,
          ack_number: Some(REMOTE_SEQ + 1 + 6),
          window_len: 4,
          ..RECV_TEMPL
      })
  );
  Ok(())
}

#[test]
fn test_fill_peer_window()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::SendError> {
  let Ok(mut s) = socket_established();
  s.remote_mss = 6;
  s.send_slice(b"abcdef123456!@#$%^")?;
  receive!(
    s,
    [
      TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1),
        payload: b"abcdef".as_slice(),
        ..RECV_TEMPL
      },
      TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1 + 6,
        ack_number: Some(REMOTE_SEQ + 1),
        payload: b"123456".as_slice(),
        ..RECV_TEMPL
      },
      TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1 + 6 + 6,
        ack_number: Some(REMOTE_SEQ + 1),
        payload: b"!@#$%^".as_slice(),
        ..RECV_TEMPL
      }
    ]
  );
  Ok(())
}

#[test]
fn test_announce_window_after_read()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::ReceiveError> {
  let Ok(mut s) = socket_established_with_buffer_sizes(BufferSizes {
    tx_len: 64,
    rx_len: 6,
  });
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      payload: b"abc".as_slice(),
      ..SEND_TEMPL
    }
  );
  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1 + 3),
      window_len: 3,
      ..RECV_TEMPL
    }]
  );

  assert_eq!(s.rx_buffer.window(), Ok(u32::from(s.remote_last_win)));
  read_and_expect_update(&mut s)?;
  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1 + 3),
      window_len: 6,
      ..RECV_TEMPL
    }]
  );
  assert_eq!(s.rx_buffer.window(), Ok(u32::from(s.remote_last_win)));

  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1 + 6,
      ack_number: Some(LOCAL_SEQ + 1),
      payload: b"def".as_slice(),
      ..SEND_TEMPL
    },
    Some(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1 + 3),
      window_len: 6,
      ..RECV_TEMPL
    })
  );
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1 + 3,
      ack_number: Some(LOCAL_SEQ + 1),
      payload: b"abc".as_slice(),
      ..SEND_TEMPL
    },
    Some(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1 + 9),
      window_len: 0,
      ..RECV_TEMPL
    })
  );
  assert_eq!(s.rx_buffer.window(), Ok(u32::from(s.remote_last_win)));
  read_and_expect_update(&mut s)?;
  Ok(())
}

fn read_and_expect_update(s: &mut TestSocket) -> Result<(), ReceiveError> {
  s.receive(|buffer| {
    let Ok(length) = console_core_number_conversion::fitted::<_, u32>(buffer.len());
    (length, ())
  })?;
  assert_eq!(
    s.window_to_update(),
    Ok(crate::explicit_answers::WindowUpdate::Pending)
  );
  Ok(())
}
