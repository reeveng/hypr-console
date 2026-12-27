use console_core_arithmetic::WithinLimitsAdd;
use super::*;
use crate::capacity::INTERFACE_ADDRESS_CAPACITY;
use crate::wire::{InternetRepresentation, InternetSubnet};
use std::ops::{Deref, DerefMut};
use std::vec::Vec;

const LOCAL_PORT: u16 = 80;
const REMOTE_PORT: u16 = 49500;
const LISTEN_END: InternetListenEndpoint = InternetListenEndpoint {
  addr: None,
  port: LOCAL_PORT,
};
const TUPLE: Tuple = Tuple {
  local: LOCAL_END,
  remote: REMOTE_END,
};
const LOCAL_SEQ: TransmissionControlProtocolSeqNumber =
  TransmissionControlProtocolSeqNumber(10000);
const REMOTE_SEQ: TransmissionControlProtocolSeqNumber =
  TransmissionControlProtocolSeqNumber(-10001);

const LOCAL_ADDR: crate::wire::InternetProtocolVersion4Address =
  crate::wire::InternetProtocolVersion4Address::new(192, 168, 1, 1);
const REMOTE_ADDR: crate::wire::InternetProtocolVersion4Address =
  crate::wire::InternetProtocolVersion4Address::new(192, 168, 1, 2);
const OTHER_ADDR: crate::wire::InternetProtocolVersion4Address =
  crate::wire::InternetProtocolVersion4Address::new(192, 168, 1, 3);

const BASE_MSS: u16 = 1460;

const LOCAL_END: InternetEndpoint = InternetEndpoint {
  addr: InternetAddress::InternetProtocolVersion4(LOCAL_ADDR),
  port: LOCAL_PORT,
};
const REMOTE_END: InternetEndpoint = InternetEndpoint {
  addr: InternetAddress::InternetProtocolVersion4(REMOTE_ADDR),
  port: REMOTE_PORT,
};

const SEND_IP_TEMPL: InternetRepresentation = InternetRepresentation::InternetProtocolVersion4(
  crate::wire::InternetProtocolVersion4Representation {
    src_addr: LOCAL_ADDR,
    dst_addr: REMOTE_ADDR,
    next_header: InternetProtocol::TransmissionControlProtocol,
    payload_len: 20,
    hop_limit: 64,
  },
);
const SEND_TEMPL: TransmissionControlProtocolRepresentation<'static> =
  TransmissionControlProtocolRepresentation {
    src_port: REMOTE_PORT,
    dst_port: LOCAL_PORT,
    control: TransmissionControlProtocolControl::None,
    seq_number: TransmissionControlProtocolSeqNumber(0),
    ack_number: Some(TransmissionControlProtocolSeqNumber(0)),
    window_len: 256,
    window_scale: None,
    max_seg_size: None,
    sack_permitted: false,
    sack_ranges: [None, None, None],
    timestamp: None,
    payload: &[],
  };
const _RECV_IP_TEMPL: InternetRepresentation = InternetRepresentation::InternetProtocolVersion4(
  crate::wire::InternetProtocolVersion4Representation {
    src_addr: LOCAL_ADDR,
    dst_addr: REMOTE_ADDR,
    next_header: InternetProtocol::TransmissionControlProtocol,
    payload_len: 20,
    hop_limit: 64,
  },
);
const RECV_TEMPL: TransmissionControlProtocolRepresentation<'static> =
  TransmissionControlProtocolRepresentation {
    src_port: LOCAL_PORT,
    dst_port: REMOTE_PORT,
    control: TransmissionControlProtocolControl::None,
    seq_number: TransmissionControlProtocolSeqNumber(0),
    ack_number: Some(TransmissionControlProtocolSeqNumber(0)),
    window_len: 64,
    window_scale: None,
    max_seg_size: None,
    sack_permitted: false,
    sack_ranges: [None, None, None],
    timestamp: None,
    payload: &[],
  };

struct TestSocket {
  socket: Socket<'static>,
  cx: Context,
}

impl Deref for TestSocket {
  type Target = Socket<'static>;

  fn deref(&self) -> &Self::Target {
    &self.socket
  }
}

impl DerefMut for TestSocket {
  fn deref_mut(&mut self) -> &mut Self::Target {
    &mut self.socket
  }
}

#[track_caller]
fn send(
  socket: &mut TestSocket,
  timestamp: Instant,
  repr: &TransmissionControlProtocolRepresentation,
) -> core::result::Result<
  Option<TransmissionControlProtocolRepresentation<'static>>,
  console_core_never::Never,
> {
  let Ok(()) = socket.cx.set_now(timestamp);

  let Ok(payload_len) = repr.buffer_len();
  let ip_repr = InternetRepresentation::InternetProtocolVersion4(
    crate::wire::InternetProtocolVersion4Representation {
      src_addr: REMOTE_ADDR,
      dst_addr: LOCAL_ADDR,
      next_header: InternetProtocol::TransmissionControlProtocol,
      payload_len,
      hop_limit: 64,
    },
  );
  net_trace!("send: {}", repr);

  let Ok(accepts) = socket.socket.accepts(&mut socket.cx, &ip_repr, repr);
  assert!(matches!(
    accepts,
    crate::explicit_answers::Acceptance::Accepted
  ));

  let Ok(process) = socket.socket.process(&mut socket.cx, &ip_repr, repr);

  Ok(match process {
    Some((_ip_repr, response)) => {
      net_trace!("receive: {}", response);
      Some(response)
    }
    None => None,
  })
}

#[track_caller]
fn receive<F>(
  socket: &mut TestSocket,
  timestamp: Instant,
  mut f: F,
) -> core::result::Result<(), console_core_never::Never>
where
  F: FnMut(Result<TransmissionControlProtocolRepresentation, ()>),
{
  {
    let Ok(()) = socket.cx.set_now(timestamp);

    let sent = core::cell::Cell::new(0_u32);
    let callback = &mut f;
    let count = &sent;
    let result = socket
      .socket
      .dispatch(&mut socket.cx, move |_, _, (ip_repr, tcp_repr)| {
        let Ok(header) = ip_repr.next_header();
        assert_eq!(header, InternetProtocol::TransmissionControlProtocol);
        let Ok(src_addr) = ip_repr.src_addr();
        assert_eq!(
          src_addr,
          Into::<crate::wire::InternetAddress>::into(LOCAL_ADDR)
        );
        let Ok(dst_addr) = ip_repr.dst_addr();
        assert_eq!(
          dst_addr,
          Into::<crate::wire::InternetAddress>::into(REMOTE_ADDR)
        );
        let Ok(payload_len) = ip_repr.payload_len();
        let Ok(buffer_len) = tcp_repr.buffer_len();
        assert_eq!(payload_len, buffer_len);

        net_trace!("receive: {}", tcp_repr);
        count.set(count.get().within_limits_add(1));
        callback(Ok(tcp_repr));
        Ok(())
      });

    match result {
      Ok(()) => assert_eq!(sent.get(), 1, "Exactly one packet should be sent"),
      Err(e) => f(Err(e)),
    }
  };

  Ok(())
}

#[track_caller]
fn recv_nothing(
  socket: &mut TestSocket,
  timestamp: Instant,
) -> core::result::Result<(), console_core_never::Never> {
  {
    let Ok(()) = socket.cx.set_now(timestamp);

    let result: Result<(), ()> = socket.socket.dispatch(&mut socket.cx, |_, _, _| Err(()));

    assert_eq!(result, Ok(()), "Should not send a packet")
  };

  Ok(())
}

#[collapse_debuginfo(yes)]
#[cfg_attr(
  dylint_lib = "explicit080_macro_budget",
  allow(
    explicit080_macro_budget,
    reason = "The packet traces specify optional delivery time and reply inline while sharing the same socket injection and assertion."
  )
)]
macro_rules! send {
        ($socket:ident, $repr:expr) =>
            (send!($socket, time 0, $repr));
        ($socket:ident, $repr:expr, $result:expr) =>
            (send!($socket, time 0, $repr, $result));
        ($socket:ident, time $time:expr, $repr:expr) =>
            (send!($socket, time $time, $repr, None));
        ($socket:ident, time $time:expr, $repr:expr, $result:expr) =>
            ({
              let Ok(instant) = Instant::from_millis($time);
              let Ok(sent) = send(&mut $socket, instant, &$repr);
              assert_eq!(sent, $result);
            });
    }

#[collapse_debuginfo(yes)]
#[cfg_attr(
  dylint_lib = "explicit080_macro_budget",
  allow(
    explicit080_macro_budget,
    reason = "A trace can expect a packet sequence at a given instant and assert that no additional packet was sent."
  )
)]
macro_rules! receive {
        ($socket:ident, [$( $repr:expr ),*]) => ({
            $( receive!($socket, Ok($repr)); )*
            recv_nothing!($socket)
        });
        ($socket:ident, time $time:expr, [$( $repr:expr ),*]) => ({
            $( receive!($socket, time $time, Ok($repr)); )*
            recv_nothing!($socket, time $time)
        });
        ($socket:ident, $result:expr) =>
            (receive!($socket, time 0, $result));
        ($socket:ident, time $time:expr, $result:expr) =>
            ({
              let Ok(instant) = Instant::from_millis($time);
              let Ok(()) = receive(&mut $socket, instant, |result| {
                let result = result.map(|mut repr| {
                    let Ok(control) = repr.control.quash_psh();
                    repr.control = control;
                    repr
                });
                assert_eq!(result, $result)
              });
            });
        ($socket:ident, time $time:expr, $result:expr, exact) =>
            ({
              let Ok(instant) = Instant::from_millis($time);
              let Ok(()) = receive(&mut $socket, instant, |repr| assert_eq!(repr, $result));
            });
    }

#[collapse_debuginfo(yes)]
#[cfg_attr(
  dylint_lib = "explicit080_macro_budget",
  allow(
    explicit080_macro_budget,
    reason = "The same silence check supports implicit and explicit timestamps in the packet traces."
  )
)]
macro_rules! recv_nothing {
        ($socket:ident) => (recv_nothing!($socket, time 0));
        ($socket:ident, time $time:expr) => ({
          let Ok(instant) = Instant::from_millis($time);
          let Ok(()) = recv_nothing(&mut $socket, instant);
        });
    }

#[collapse_debuginfo(yes)]
#[cfg_attr(
  dylint_lib = "explicit080_macro_budget",
  allow(
    explicit080_macro_budget,
    reason = "Compare the connection and timer fields separately so a trace failure names the first divergent field."
  )
)]
macro_rules! sanity {
  ($socket1:expr, $socket2:expr) => {{
    let (s1, s2) = ($socket1, $socket2);
    assert_eq!(s1.state, s2.state, "state");
    assert_eq!(s1.tuple, s2.tuple, "tuple");
    assert_eq!(s1.local_seq_no, s2.local_seq_no, "local_seq_no");
    assert_eq!(s1.remote_seq_no, s2.remote_seq_no, "remote_seq_no");
    assert_eq!(s1.remote_last_seq, s2.remote_last_seq, "remote_last_seq");
    assert_eq!(s1.remote_last_ack, s2.remote_last_ack, "remote_last_ack");
    assert_eq!(s1.remote_last_win, s2.remote_last_win, "remote_last_win");
    assert_eq!(s1.remote_win_len, s2.remote_win_len, "remote_win_len");
    assert_eq!(s1.timer, s2.timer, "timer");
  }};
}

fn socket() -> core::result::Result<TestSocket, console_core_never::Never> {
  socket_with_buffer_sizes(BufferSizes {
    tx_len: 64,
    rx_len: 64,
  })
}

struct BufferSizes {
  tx_len: u32,
  rx_len: u32,
}

fn socket_with_buffer_sizes(
  BufferSizes { tx_len, rx_len }: BufferSizes,
) -> core::result::Result<TestSocket, console_core_never::Never> {
  let Ok((interface, _, _)) = crate::tests::setup(crate::device::Medium::Internet);

  let Ok(rx_buffer) = SocketBuffer::new(vec![
    0;
    {
      let Ok(native) = console_core_number_conversion::index(rx_len);
      native
    }
    .min(1_048_576)
  ]);
  let Ok(tx_buffer) = SocketBuffer::new(vec![
    0;
    {
      let Ok(native) = console_core_number_conversion::index(tx_len);
      native
    }
    .min(1_048_576)
  ]);
  let Ok(mut socket) = Socket::new(rx_buffer, tx_buffer);
  let Ok(()) = socket.set_acknowledgment_delay(None);

  Ok(TestSocket {
    socket,
    cx: interface.inner,
  })
}

fn socket_syn_received_with_buffer_sizes(
  BufferSizes { tx_len, rx_len }: BufferSizes,
) -> core::result::Result<TestSocket, console_core_never::Never> {
  let Ok(mut s) = socket_with_buffer_sizes(BufferSizes { tx_len, rx_len });
  let Ok(()) = s.set_state(State::SynReceived);
  s.tuple = Some(TUPLE);
  s.local_seq_no = LOCAL_SEQ;
  s.remote_seq_no = REMOTE_SEQ + 1;
  s.remote_last_seq = LOCAL_SEQ;
  s.remote_win_len = 256;

  Ok(s)
}

fn socket_syn_received() -> core::result::Result<TestSocket, console_core_never::Never> {
  socket_syn_received_with_buffer_sizes(BufferSizes {
    tx_len: 64,
    rx_len: 64,
  })
}

fn socket_syn_sent_with_buffer_sizes(
  BufferSizes { tx_len, rx_len }: BufferSizes,
) -> core::result::Result<TestSocket, console_core_never::Never> {
  let Ok(mut s) = socket_with_buffer_sizes(BufferSizes { tx_len, rx_len });
  let Ok(()) = s.set_state(State::SynSent);
  s.tuple = Some(TUPLE);
  s.local_seq_no = LOCAL_SEQ;
  s.remote_last_seq = LOCAL_SEQ;

  Ok(s)
}

fn socket_syn_sent() -> core::result::Result<TestSocket, console_core_never::Never> {
  socket_syn_sent_with_buffer_sizes(BufferSizes {
    tx_len: 64,
    rx_len: 64,
  })
}

fn socket_established_with_buffer_sizes(
  BufferSizes { tx_len, rx_len }: BufferSizes,
) -> core::result::Result<TestSocket, console_core_never::Never> {
  let Ok(mut s) = socket_syn_received_with_buffer_sizes(BufferSizes { tx_len, rx_len });
  let Ok(()) = s.set_state(State::Established);
  s.local_seq_no = LOCAL_SEQ + 1;
  s.remote_last_seq = LOCAL_SEQ + 1;
  s.remote_last_ack = Some(REMOTE_SEQ + 1);
  let Ok(scaled_window) = s.scaled_window();
  s.remote_last_win = scaled_window;

  Ok(s)
}

fn socket_established() -> core::result::Result<TestSocket, console_core_never::Never> {
  socket_established_with_buffer_sizes(BufferSizes {
    tx_len: 64,
    rx_len: 64,
  })
}

fn socket_fin_wait_1() -> core::result::Result<TestSocket, console_core_never::Never> {
  let Ok(mut s) = socket_established();
  let Ok(()) = s.set_state(State::FinWait1);

  Ok(s)
}

fn socket_fin_wait_2() -> core::result::Result<TestSocket, console_core_never::Never> {
  let Ok(mut s) = socket_fin_wait_1();
  let Ok(()) = s.set_state(State::FinWait2);
  s.local_seq_no = LOCAL_SEQ + 1 + 1;
  s.remote_last_seq = LOCAL_SEQ + 1 + 1;

  Ok(s)
}

fn socket_closing() -> core::result::Result<TestSocket, console_core_never::Never> {
  let Ok(mut s) = socket_fin_wait_1();
  let Ok(()) = s.set_state(State::Closing);
  s.remote_last_seq = LOCAL_SEQ + 1 + 1;
  s.remote_seq_no = REMOTE_SEQ + 1 + 1;
  let Ok(expires_at) = Instant::from_millis_const(1000);
  s.timer = Timer::Retransmit { expires_at };

  Ok(s)
}

fn socket_time_wait(
  from_closing: crate::explicit_answers::TimeWaitOrigin,
) -> core::result::Result<TestSocket, console_core_never::Never> {
  let Ok(mut s) = socket_fin_wait_2();
  let Ok(()) = s.set_state(State::TimeWait);
  s.remote_seq_no = REMOTE_SEQ + 1 + 1;

  match from_closing {
    crate::explicit_answers::TimeWaitOrigin::Closing => {
      s.remote_last_ack = Some(REMOTE_SEQ + 1 + 1);
    }
    crate::explicit_answers::TimeWaitOrigin::FinWaitTwo => {}
  }

  let Ok(instant) = Instant::from_secs(1);
  s.timer = Timer::Close {
    expires_at: {
      let Ok(deadline) = instant.within_limits_add(CLOSE_DELAY);
      deadline
    },
  };

  Ok(s)
}

fn socket_close_wait() -> core::result::Result<TestSocket, console_core_never::Never> {
  let Ok(mut s) = socket_established();
  let Ok(()) = s.set_state(State::CloseWait);
  s.remote_seq_no = REMOTE_SEQ + 1 + 1;
  s.remote_last_ack = Some(REMOTE_SEQ + 1 + 1);

  Ok(s)
}

fn socket_last_ack() -> core::result::Result<TestSocket, console_core_never::Never> {
  let Ok(mut s) = socket_close_wait();
  let Ok(()) = s.set_state(State::LastAck);

  Ok(s)
}

fn socket_recved() -> core::result::Result<TestSocket, console_core_never::Never> {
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

  Ok(s)
}

fn socket_listen() -> core::result::Result<TestSocket, console_core_never::Never> {
  let Ok(mut s) = socket();
  let Ok(()) = s.set_state(State::PassiveOpen);
  s.listen_endpoint = LISTEN_END;

  Ok(s)
}

mod acknowledgments;
mod buffers;
mod closing;
mod connect;
mod established;
mod handshake;
mod listen;
mod options;
mod probes;
mod retransmission;
mod timeouts;
mod windows;
