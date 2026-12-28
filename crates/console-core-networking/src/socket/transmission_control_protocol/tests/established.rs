use super::*;
use console_core_arithmetic::WithinLimitsSubtract;

#[test]
fn test_established_recv() {
  let Ok(mut s) = socket_established();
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
      window_len: 58,
      ..RECV_TEMPL
    }]
  );
  let Ok(dequeue_many) = s.rx_buffer.dequeue_many(6);
  assert_eq!(dequeue_many, b"abcdef".as_slice());
}

#[test]
fn test_peek_slice()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::ReceiveError> {
  const BUF_SIZE: u32 = 10;

  let send_buf = b"0123456";

  let Ok(mut s) = socket_established_with_buffer_sizes(BufferSizes {
    tx_len: BUF_SIZE,
    rx_len: BUF_SIZE,
  });

  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      payload: {
        let _explicit_part = send_buf;
        let _explicit_slice: &[_] = _explicit_part;
        _explicit_slice
      },
      ..SEND_TEMPL
    }
  );

  let mut peeked_buf = [0u8; 10];
  let actually_peeked = s.peek_slice({
    let _explicit_part = &mut peeked_buf;
    let _explicit_slice: &mut [_] = _explicit_part;
    _explicit_slice
  })?;
  let mut recv_buf = [0u8; 10];
  let actually_recvd = s.receive_slice({
    let _explicit_part = &mut recv_buf;
    let _explicit_slice: &mut [_] = _explicit_part;
    _explicit_slice
  })?;
  assert_eq!(
    {
      let Ok(part) = crate::slice_storage::region_mut(&mut peeked_buf, ..actually_peeked);
      part
    },
    {
      let Ok(part) = crate::slice_storage::region_mut(&mut recv_buf, ..actually_recvd);
      part
    }
  );
  Ok(())
}

#[test]
fn test_peek_slice_buffer_wrap()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::ReceiveError> {
  const BUF_SIZE: u32 = 10;

  let send_buf = b"0123456789";

  let Ok(mut s) = socket_established_with_buffer_sizes(BufferSizes {
    tx_len: BUF_SIZE,
    rx_len: BUF_SIZE,
  });

  let Ok(_) = s.rx_buffer.enqueue_slice({
    let Ok(part) = crate::slice_storage::region(send_buf, ..8);
    part
  });
  let Ok(_) = s.rx_buffer.dequeue_many(6);
  let Ok(_) = s.rx_buffer.enqueue_slice({
    let Ok(part) = crate::slice_storage::region(send_buf, ..5);
    part
  });

  let mut peeked_buf = [0u8; 10];
  let actually_peeked = s.peek_slice({
    let _explicit_part = &mut peeked_buf;
    let _explicit_slice: &mut [_] = _explicit_part;
    _explicit_slice
  })?;
  let mut recv_buf = [0u8; 10];
  let actually_recvd = s.receive_slice({
    let _explicit_part = &mut recv_buf;
    let _explicit_slice: &mut [_] = _explicit_part;
    _explicit_slice
  })?;
  assert_eq!(
    {
      let Ok(part) = crate::slice_storage::region_mut(&mut peeked_buf, ..actually_peeked);
      part
    },
    {
      let Ok(part) = crate::slice_storage::region_mut(&mut recv_buf, ..actually_recvd);
      part
    }
  );
  Ok(())
}

fn setup_rfc2018_cases() -> core::result::Result<(TestSocket, Vec<u8>), console_core_never::Never>
{
  let Ok(mut s) = socket_established_with_buffer_sizes(BufferSizes {
    tx_len: 4000,
    rx_len: 4000,
  });
  s.remote_has_sack = true;

  let mut segment: Vec<u8> = Vec::with_capacity(500);

  for _ in 0..50 {
    segment.extend_from_slice(b"abcdefghij")
  }

  for offset in (0..5000).step_by(500) {
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1 + offset,
        ack_number: Some(LOCAL_SEQ + 1),
        payload: &segment,
        ..SEND_TEMPL
      }
    );
    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1 + offset + 500),
        window_len: 3500,
        ..RECV_TEMPL
      }]
    );
    assert_eq!(
      s.receive(|data| {
        assert_eq!(
          {
            let Ok(length) = console_core_number_conversion::fitted::<_, u32>(data.len());
            length
          },
          500
        );
        assert_eq!(data, segment.as_slice());
        (500, ())
      }),
      Ok(())
    );
  }

  assert_eq!(s.remote_last_win, 3500);

  Ok((s, segment))
}

#[test]
fn test_established_rfc2018_cases() {
  let Ok((mut s, segment)) = setup_rfc2018_cases();

  for offset in (500..3500).step_by(500) {
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1 + offset + 5000,
        ack_number: Some(LOCAL_SEQ + 1),
        payload: &segment,
        ..SEND_TEMPL
      },
      Some(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1 + 5000),
        window_len: 4000,
        sack_ranges: [
          Some((
            u32::wrapping_add(u32::wrapping_add(i32::cast_unsigned(REMOTE_SEQ.0), 1), 5500),
            u32::wrapping_add(
              u32::wrapping_add(i32::cast_unsigned(REMOTE_SEQ.0).wrapping_add(1), 5500),
              offset
            )
          )),
          None,
          None
        ],
        ..RECV_TEMPL
      })
    );
  }
}

#[test]
fn test_established_sack_no_overflow_on_near_max_seqnumber() {
  let Ok(mut s) = socket_established();
  s.remote_has_sack = true;
  s.remote_seq_no = TransmissionControlProtocolSeqNumber(-4);
  s.remote_last_ack = Some(TransmissionControlProtocolSeqNumber(-4));

  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: TransmissionControlProtocolSeqNumber(i32::wrapping_add(-4, 10)),
      ack_number: Some(LOCAL_SEQ + 1),
      payload: b"AAAAAAAAAA".as_slice(),
      ..SEND_TEMPL
    },
    Some(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(TransmissionControlProtocolSeqNumber(-4)),
      window_len: 64,
      sack_ranges: [
        Some((
          i32::cast_unsigned(i32::wrapping_add(-4_i32, 10)),
          i32::cast_unsigned(i32::wrapping_add(-4_i32, 20)),
        )),
        None,
        None,
      ],
      ..RECV_TEMPL
    })
  );
}

#[test]
fn test_established_sliding_window_recv() {
  let Ok(mut s) = socket_established();

  let Ok(length) = s.rx_buffer.len();
  assert_eq!(length, 0);
  let Ok(socket_buffer) = SocketBuffer::new(vec![0; 262143]);
  s.rx_buffer = socket_buffer;
  let Ok(assembler) = Assembler::new();
  s.assembler = assembler;
  s.remote_win_scale = Some(0);
  s.remote_last_win = 65535;
  s.remote_win_shift = 2;

  let mut segment: Vec<u8> = Vec::with_capacity(1400);

  for _ in 0..100 {
    segment.extend_from_slice(b"abcdefghijklmn")
  }

  assert_eq!(
    {
      let Ok(length_2) = console_core_number_conversion::fitted::<_, u32>(segment.len());
      length_2
    },
    1400
  );

  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      payload: &segment,
      ..SEND_TEMPL
    }
  );

  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1 + 1400),
      window_len: 65185,
      ..RECV_TEMPL
    }]
  );
}

#[test]
fn test_established_send()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::SendError> {
  let Ok(mut s) = socket_established();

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
  let Ok(length) = s.tx_buffer.len();
  assert_eq!(length, 6);
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1 + 6),
      ..SEND_TEMPL
    }
  );
  let Ok(s_length) = s.tx_buffer.len();
  assert_eq!(s_length, 0);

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
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1 + 6 + 6),
      ..SEND_TEMPL
    }
  );
  assert_eq!(
    {
      let Ok(explicit_value) = s.tx_buffer.len();
      explicit_value
    },
    0
  );
  Ok(())
}

#[test]
fn test_established_send_no_ack_send()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::SendError> {
  let Ok(mut s) = socket_established();
  let Ok(()) = s.set_nagle_enabled(crate::explicit_answers::Nagle::Disabled);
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
  Ok(())
}

#[test]
fn test_established_send_buf_gt_win()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::SendError> {
  let mut data = [0; 32];

  for (i, elem) in data.iter_mut().enumerate() {
    *elem = match console_core_number_conversion::wrapped::<_, u8>(i) {
      Ok(converted_position) => converted_position,
    }
  }

  let Ok(mut s) = socket_established();
  s.remote_win_len = 16;
  s.send_slice(data.as_slice())?;
  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      payload: {
        let Ok(part) = crate::slice_storage::region(&data, 0..16);
        part
      },
      ..RECV_TEMPL
    }]
  );
  Ok(())
}

#[test]
fn test_established_send_window_shrink()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::SendError> {
  let Ok(mut s) = socket_established();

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
  let Ok(length) = s.tx_buffer.len();
  assert_eq!(length, 6);

  println!(
    "local_seq_no={} remote_win_len={} remote_last_seq={}",
    s.local_seq_no, s.remote_win_len, s.remote_last_seq
  );

  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      window_len: 3,
      payload: b"xyzxyz".as_slice(),
      ..SEND_TEMPL
    }
  );
  let Ok(s_length) = s.tx_buffer.len();
  assert_eq!(s_length, 6);

  println!(
    "local_seq_no={} remote_win_len={} remote_last_seq={}",
    s.local_seq_no, s.remote_win_len, s.remote_last_seq
  );

  s.send_slice(b"foobar")?;
  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1 + 6,
      ack_number: Some(REMOTE_SEQ + 1 + 6),
      window_len: u16::wrapping_sub(64, 6),
      ..RECV_TEMPL
    }]
  );
  Ok(())
}

#[test]
fn test_established_receive_partially_outside_window()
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

  s.receive(|data| {
    assert_eq!(data, b"abc");
    (3, ())
  })?;

  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      payload: b"abcdef".as_slice(),
      ..SEND_TEMPL
    }
  );

  s.receive(|data| {
    assert_eq!(data, b"def");
    (3, ())
  })?;
  Ok(())
}

#[test]
fn test_established_receive_partially_outside_window_fin()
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

  s.receive(|data| {
    assert_eq!(data, b"abc");
    (3, ())
  })?;

  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      control: TransmissionControlProtocolControl::Fin,
      payload: b"abcdef".as_slice(),
      ..SEND_TEMPL
    }
  );

  s.receive(|data| {
    assert_eq!(data, b"def");
    (3, ())
  })?;

  assert_eq!(s.state, State::CloseWait);
  Ok(())
}

#[test]
fn test_established_send_wrap()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::SendError> {
  let Ok(mut s) = socket_established();
  let local_seq_start = TransmissionControlProtocolSeqNumber(i32::wrapping_sub(i32::MAX, 1));
  s.local_seq_no = local_seq_start + 1;
  s.remote_last_seq = local_seq_start + 1;
  s.send_slice(b"abc")?;
  receive!(s, time 1000, Ok(TransmissionControlProtocolRepresentation {
      seq_number: local_seq_start + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      payload:    b"abc".as_slice(),
      ..RECV_TEMPL
  }));
  Ok(())
}

#[test]
fn test_established_no_ack() {
  let Ok(mut s) = socket_established();
  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: None,
      ..SEND_TEMPL
    }
  );
}

#[test]
fn test_established_bad_ack() {
  let Ok(mut s) = socket_established();

  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(TransmissionControlProtocolSeqNumber(i32::wrapping_sub(
        LOCAL_SEQ.0,
        1
      ))),
      ..SEND_TEMPL
    }
  );
  assert_eq!(s.local_seq_no, LOCAL_SEQ + 1);

  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 10),
      ..SEND_TEMPL
    },
    Some(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      ..RECV_TEMPL
    })
  );
  assert_eq!(s.local_seq_no, LOCAL_SEQ + 1);
}

#[test]
fn test_established_bad_seq() {
  let Ok(mut s) = socket_established();

  send!(
    s,
    TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1 + 256,
      ack_number: Some(LOCAL_SEQ + 1),
      ..SEND_TEMPL
    },
    Some(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      ..RECV_TEMPL
    })
  );
  assert_eq!(s.remote_seq_no, REMOTE_SEQ + 1);

  send!(
      s,
      time 100,
      TransmissionControlProtocolRepresentation {
          seq_number: REMOTE_SEQ + 1 + 256,
          ack_number: Some(LOCAL_SEQ + 1),
          ..SEND_TEMPL
      }
  );

  send!(
      s,
      time 2000,
      TransmissionControlProtocolRepresentation {
          seq_number: REMOTE_SEQ + 1 + 256,
          ack_number: Some(LOCAL_SEQ + 1),
          ..SEND_TEMPL
      },
      Some(TransmissionControlProtocolRepresentation {
          seq_number: LOCAL_SEQ + 1,
          ack_number: Some(REMOTE_SEQ + 1),
          ..RECV_TEMPL
      })
  );
  assert_eq!(s.remote_seq_no, REMOTE_SEQ + 1);
}

#[test]
fn test_old_data_ack_not_rate_limited()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::ReceiveError> {
  let Ok(mut s) = socket_established();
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
      window_len: 58,
      ..RECV_TEMPL
    }]
  );
  s.receive(|data| {
    assert_eq!(data, b"abcdef");
    (6, ())
  })?;

  send!(
      s,
      time 100,
      TransmissionControlProtocolRepresentation {
          seq_number: REMOTE_SEQ + 1,
          ack_number: Some(LOCAL_SEQ + 1),
          payload: b"abcdef".as_slice(),
          ..SEND_TEMPL
      },
      Some(TransmissionControlProtocolRepresentation {
          seq_number: LOCAL_SEQ + 1,
          ack_number: Some(REMOTE_SEQ + 1 + 6),
          ..RECV_TEMPL
      })
  );
  send!(
      s,
      time 200,
      TransmissionControlProtocolRepresentation {
          seq_number: REMOTE_SEQ + 1,
          ack_number: Some(LOCAL_SEQ + 1),
          payload: b"abcdef".as_slice(),
          ..SEND_TEMPL
      },
      Some(TransmissionControlProtocolRepresentation {
          seq_number: LOCAL_SEQ + 1,
          ack_number: Some(REMOTE_SEQ + 1 + 6),
          ..RECV_TEMPL
      })
  );
  Ok(())
}

#[test]
fn test_bad_seq_rst_dropped_silently() {
  let Ok(mut s) = socket_established();

  send!(
    s,
    TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Rst,
      seq_number: REMOTE_SEQ + 1 + 256,
      ack_number: Some(LOCAL_SEQ + 1),
      ..SEND_TEMPL
    }
  );
  assert_eq!(s.state, State::Established);

  send!(
      s,
      time 100,
      TransmissionControlProtocolRepresentation {
          control: TransmissionControlProtocolControl::Rst,
          seq_number: REMOTE_SEQ + 1 + 256,
          ack_number: Some(LOCAL_SEQ + 1),
          payload: b"abcdef".as_slice(),
          ..SEND_TEMPL
      }
  );
  assert_eq!(s.state, State::Established);
}

#[test]
fn test_bad_seq_syn_with_data_rate_limited() {
  let Ok(mut s) = socket_established();

  send!(
    s,
    TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Syn,
      seq_number: REMOTE_SEQ + 1 + 256,
      ack_number: Some(LOCAL_SEQ + 1),
      payload: b"abcdef".as_slice(),
      ..SEND_TEMPL
    },
    Some(TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      ..RECV_TEMPL
    })
  );

  send!(
      s,
      time 100,
      TransmissionControlProtocolRepresentation {
          control: TransmissionControlProtocolControl::Syn,
          seq_number: REMOTE_SEQ + 1 + 256,
          ack_number: Some(LOCAL_SEQ + 1),
          payload: b"abcdef".as_slice(),
          ..SEND_TEMPL
      }
  );
  assert_eq!(s.state, State::Established);
}

#[test]
fn test_established_options_reduce_payload_when_local_mss_limited()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::SendError> {
  const EFFECTIVE_MSS: u32 = 64;

  let Ok(mut s) = socket_established();
  let Ok(()) = s.set_timestamp_generator(Some(|| 1));
  s.remote_mss = EFFECTIVE_MSS;

  s.send_slice({
    let Ok(payload) = crate::slice_storage::region(&[0; 1460], ..EFFECTIVE_MSS);
    payload
  })?;
  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      payload: {
        let Ok(payload) =
          crate::slice_storage::region(&[0; 1460], ..EFFECTIVE_MSS.within_limits_subtract(12));
        payload
      },
      timestamp: Some(TransmissionControlProtocolTimestampRepresentation { tsval: 1, tsecr: 0 }),
      ..RECV_TEMPL
    }]
  );
  Ok(())
}

#[test]
fn test_established_options_reduce_payload_when_remote_mss_limited()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::SendError> {
  const EFFECTIVE_MSS: u32 =
    console_core_number_conversion::const_wrapped_integer!(unsigned u16 => u32, BASE_MSS);

  let Ok(mut s) = socket_established_with_buffer_sizes(BufferSizes {
    tx_len: EFFECTIVE_MSS,
    rx_len: 64,
  });
  let Ok(()) = s.set_timestamp_generator(Some(|| 1));
  s.remote_mss = 9999;
  s.remote_win_len = 9999;

  s.send_slice({
    let Ok(payload) = crate::slice_storage::region(&[0; 1460], ..EFFECTIVE_MSS);
    payload
  })?;
  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      payload: {
        let Ok(payload) =
          crate::slice_storage::region(&[0; 1460], ..EFFECTIVE_MSS.within_limits_subtract(12));
        payload
      },
      timestamp: Some(TransmissionControlProtocolTimestampRepresentation { tsval: 1, tsecr: 0 }),
      ..RECV_TEMPL
    }]
  );
  Ok(())
}

#[test]
fn test_established_tiny_mss_with_options_makes_progress()
-> ::core::result::Result<(), crate::socket::transmission_control_protocol::ConnectError> {
  let Ok(mut s) = socket();
  let Ok(()) = s.set_timestamp_generator(Some(|| 1));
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
      timestamp: Some(TransmissionControlProtocolTimestampRepresentation { tsval: 1, tsecr: 0 }),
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
      timestamp: Some(TransmissionControlProtocolTimestampRepresentation {
        tsval: 500,
        tsecr: 1
      }),
      ..SEND_TEMPL
    }
  );
  assert_eq!(s.state, State::Established);
  assert_eq!(s.remote_mss, MIN_REMOTE_MSS);

  assert_eq!(s.send_slice(&[0; 64]), Ok(64));
  receive!(
    s,
    [TransmissionControlProtocolRepresentation {
      seq_number: LOCAL_SEQ + 1,
      ack_number: Some(REMOTE_SEQ + 1),
      payload: {
        let Ok(payload) =
          crate::slice_storage::region(&[0; 1460], ..MIN_REMOTE_MSS.within_limits_subtract(12));
        payload
      },
      timestamp: Some(TransmissionControlProtocolTimestampRepresentation {
        tsval: 1,
        tsecr: 500
      }),
      ..RECV_TEMPL
    }]
  );
  Ok(())
}
