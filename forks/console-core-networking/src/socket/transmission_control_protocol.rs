use core::fmt::Display;
use core::{fmt, mem};

use crate::device::DevicePacketMetadata;
use crate::socket::{Context, PollAt};
use crate::storage::{Assembler, RingBuffer};
use crate::time::{Duration, Instant};
use crate::wire::{
  InternetAddress, InternetEndpoint, InternetListenEndpoint, InternetProtocol,
  InternetRepresentation, TCP_HEADER_LEN, TransmissionControlProtocolControl,
  TransmissionControlProtocolRepresentation, TransmissionControlProtocolSeqNumber,
  TransmissionControlProtocolTimestampGenerator,
  TransmissionControlProtocolTimestampRepresentation,
};

mod congestion;

macro_rules! tcp_trace {
    ($($arg:expr),*) => (net_trace!( $($arg),*));
}

/// Error returned by [`Socket::listen`]
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum ListenError {
  InvalidState,
  Unaddressable,
}

impl Display for ListenError {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match *self {
      ListenError::InvalidState => write!(f, "invalid state"),
      ListenError::Unaddressable => write!(f, "unaddressable destination"),
    }
  }
}

impl core::error::Error for ListenError {}

/// Error returned by [`Socket::connect`]
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum ConnectError {
  InvalidState,
  Unaddressable,
}

impl Display for ConnectError {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match *self {
      ConnectError::InvalidState => write!(f, "invalid state"),
      ConnectError::Unaddressable => write!(f, "unaddressable destination"),
    }
  }
}

impl core::error::Error for ConnectError {}

/// Error returned by [`Socket::send`]
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum SendError {
  InvalidState,
}

impl Display for SendError {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match *self {
      SendError::InvalidState => write!(f, "invalid state"),
    }
  }
}

impl core::error::Error for SendError {}

/// Error returned by [`Socket::receive`]
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum ReceiveError {
  InvalidState,
  Finished,
}

impl Display for ReceiveError {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match *self {
      ReceiveError::InvalidState => write!(f, "invalid state"),
      ReceiveError::Finished => write!(f, "operation finished"),
    }
  }
}

impl core::error::Error for ReceiveError {}

/// A TCP socket ring buffer.
pub type SocketBuffer<'a> = RingBuffer<'a, u8>;

/// The state of a TCP socket, according to [RFC 793].
///
/// [RFC 793]: https://tools.ietf.org/html/rfc793
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum State {
  Closed,
  Listen,
  SynSent,
  SynReceived,
  Established,
  FinWait1,
  FinWait2,
  CloseWait,
  Closing,
  LastAck,
  TimeWait,
}

impl fmt::Display for State {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match *self {
      State::Closed => write!(f, "CLOSED"),
      State::Listen => write!(f, "LISTEN"),
      State::SynSent => write!(f, "SYN-SENT"),
      State::SynReceived => write!(f, "SYN-RECEIVED"),
      State::Established => write!(f, "ESTABLISHED"),
      State::FinWait1 => write!(f, "FIN-WAIT-1"),
      State::FinWait2 => write!(f, "FIN-WAIT-2"),
      State::CloseWait => write!(f, "CLOSE-WAIT"),
      State::Closing => write!(f, "CLOSING"),
      State::LastAck => write!(f, "LAST-ACK"),
      State::TimeWait => write!(f, "TIME-WAIT"),
    }
  }
}

/// RFC 6298: (2.1) Until a round-trip time (RTT) measurement has been made for a
/// segment sent between the sender and receiver, the sender SHOULD
/// set RTO <- 1 second,
const RTTE_INITIAL_RTO: u32 = 1000;

const RTTE_MIN_MARGIN: u32 = 5;

/// K, according to RFC 6298
const RTTE_K: u32 = 4;

const RTTE_MIN_RTO: u32 = 1000;

const RTTE_MAX_RTO: u32 = 60_000;

#[derive(Debug, Clone, Copy)]
struct RoundTripTimeEstimator {
  /// true if we have made at least one rtt measurement.
  have_measurement: bool,

  /// Smoothed RTT
  srtt: u32,
  /// RTT variance.
  rttvar: u32,
  /// Retransmission Time-Out
  rto: u32,
  timestamp: Option<(Instant, TransmissionControlProtocolSeqNumber)>,
  max_seq_sent: Option<TransmissionControlProtocolSeqNumber>,
  rto_count: u8,
}

impl Default for RoundTripTimeEstimator {
  fn default() -> Self {
    Self {
      have_measurement: false,
      srtt: 0,
      rttvar: 0,
      rto: RTTE_INITIAL_RTO,
      timestamp: None,
      max_seq_sent: None,
      rto_count: 0,
    }
  }
}

impl RoundTripTimeEstimator {
  #[must_use]
  fn retransmission_timeout(&self) -> Duration {
    Duration::from_millis(<::core::primitive::u64 as ::core::convert::From<
      ::core::primitive::u32,
    >>::from(self.rto))
  }

  fn sample(&mut self, new_rtt: u32) {
    match { ::core::primitive::bool::then_some(self.have_measurement, ()) } {
      ::core::option::Option::Some(()) => {
        let diff = (::core::primitive::u32::cast_signed(self.srtt)
          - ::core::primitive::u32::cast_signed(new_rtt))
        .unsigned_abs();
        self.rttvar = (self.rttvar * 3 + diff).div_ceil(4);
        self.srtt = (self.srtt * 7 + new_rtt).div_ceil(8);
      }
      ::core::option::Option::None => {
        self.have_measurement = true;
        self.srtt = new_rtt;
        self.rttvar = ::core::primitive::u32::wrapping_div(new_rtt, 2);
      }
    }

    let margin = RTTE_MIN_MARGIN.max(self.rttvar * RTTE_K);
    self.rto = (self.srtt + margin).clamp(RTTE_MIN_RTO, RTTE_MAX_RTO);

    self.rto_count = 0;

    tcp_trace!(
      "rtte: sample={:?} srtt={:?} rttvar={:?} rto={:?}",
      new_rtt,
      self.srtt,
      self.rttvar,
      self.rto
    );
  }

  fn on_send(&mut self, timestamp: Instant, seq: TransmissionControlProtocolSeqNumber) {
    match {
      ::core::primitive::bool::then_some(
        match self.max_seq_sent.map(|max_seq_sent| seq > max_seq_sent) {
          ::core::option::Option::Some(option_value) => option_value,
          ::core::option::Option::None => true,
        },
        (),
      )
    } {
      ::core::option::Option::Some(()) => {
        self.max_seq_sent = Some(seq);

        match { ::core::primitive::bool::then_some(self.timestamp.is_none(), ()) } {
          ::core::option::Option::Some(()) => {
            self.timestamp = Some((timestamp, seq));
            tcp_trace!("rtte: sampling at seq={:?}", seq);
          }
          ::core::option::Option::None => {}
        }
      }
      ::core::option::Option::None => {}
    }
  }

  fn on_ack(&mut self, timestamp: Instant, seq: TransmissionControlProtocolSeqNumber) {
    if let Some((sent_timestamp, sent_seq)) = self.timestamp
      && seq >= sent_seq
    {
      self.sample((timestamp - sent_timestamp).total_millis() as u32);
      self.timestamp = None;
    }
  }

  fn on_rto(&mut self) {
    self.rto = (self.rto * 2).min(RTTE_MAX_RTO);
    tcp_trace!("rtte: doubling rto to {:?}", self.rto);

    self.rto_count += 1;

    match { ::core::primitive::bool::then_some(self.rto_count >= 3, ()) } {
      ::core::option::Option::Some(()) => {
        self.rto_count = 0;
        self.have_measurement = false;
        tcp_trace!("rtte: too many retransmissions, clearing srtt, rttvar.");
      }
      ::core::option::Option::None => {}
    }
  }

  fn on_retransmit(&mut self) {
    match { ::core::primitive::bool::then_some(self.timestamp.is_some(), ()) } {
      ::core::option::Option::Some(()) => {
        tcp_trace!("rtte: abort sampling due to retransmit");
      }
      ::core::option::Option::None => {}
    }

    self.timestamp = None;
  }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Timer {
  Idle {
    keep_alive_at: Option<Instant>,
  },
  Retransmit {
    expires_at: Instant,
  },
  FastRetransmit,
  ZeroWindowProbe {
    expires_at: Instant,
    delay: Duration,
  },
  Close {
    expires_at: Instant,
  },
}

const ACK_DELAY_DEFAULT: Duration = Duration::from_millis(10);
const CLOSE_DELAY: Duration = Duration::from_millis(10_000);

impl Timer {
  #[must_use]
  fn new() -> Timer {
    Timer::Idle {
      keep_alive_at: None,
    }
  }

  #[must_use]
  fn should_keep_alive(&self, timestamp: Instant) -> bool {
    match *self {
      Timer::Idle {
        keep_alive_at: Some(keep_alive_at),
      } if timestamp >= keep_alive_at => true,
      Timer::Idle { .. }
      | Timer::Retransmit { .. }
      | Timer::FastRetransmit
      | Timer::ZeroWindowProbe { .. }
      | Timer::Close { .. } => false,
    }
  }

  #[must_use]
  fn should_retransmit(&self, timestamp: Instant) -> bool {
    match *self {
      Timer::Retransmit { expires_at } if timestamp >= expires_at => true,
      Timer::FastRetransmit => true,
      Timer::Idle { .. }
      | Timer::Retransmit { .. }
      | Timer::ZeroWindowProbe { .. }
      | Timer::Close { .. } => false,
    }
  }

  #[must_use]
  fn should_close(&self, timestamp: Instant) -> bool {
    match *self {
      Timer::Close { expires_at } if timestamp >= expires_at => true,
      Timer::Idle { .. }
      | Timer::Retransmit { .. }
      | Timer::FastRetransmit
      | Timer::ZeroWindowProbe { .. }
      | Timer::Close { .. } => false,
    }
  }

  #[must_use]
  fn should_zero_window_probe(&self, timestamp: Instant) -> bool {
    match *self {
      Timer::ZeroWindowProbe { expires_at, .. } if timestamp >= expires_at => true,
      Timer::Idle { .. }
      | Timer::Retransmit { .. }
      | Timer::FastRetransmit
      | Timer::ZeroWindowProbe { .. }
      | Timer::Close { .. } => false,
    }
  }

  #[must_use]
  fn poll_at(&self) -> PollAt {
    match *self {
      Timer::Idle {
        keep_alive_at: Some(keep_alive_at),
      } => PollAt::Time(keep_alive_at),
      Timer::Idle {
        keep_alive_at: None,
      } => PollAt::Ingress,
      Timer::ZeroWindowProbe { expires_at, .. } => PollAt::Time(expires_at),
      Timer::Retransmit { expires_at, .. } => PollAt::Time(expires_at),
      Timer::FastRetransmit => PollAt::Now,
      Timer::Close { expires_at } => PollAt::Time(expires_at),
    }
  }

  fn set_for_idle(&mut self, timestamp: Instant, interval: Option<Duration>) {
    *self = Timer::Idle {
      keep_alive_at: interval.map(|interval_2| timestamp + interval_2),
    }
  }

  fn set_keep_alive(&mut self) {
    if let Timer::Idle { keep_alive_at } = self
      && keep_alive_at.is_none()
    {
      *keep_alive_at = Some(Instant::from_millis(0))
    }
  }

  fn rewind_keep_alive(&mut self, timestamp: Instant, interval: Option<Duration>) {
    if let Timer::Idle { keep_alive_at } = self {
      *keep_alive_at = interval.map(|interval_2| timestamp + interval_2)
    }
  }

  fn set_for_retransmit(&mut self, timestamp: Instant, delay: Duration) {
    match *self {
      Timer::Idle { .. }
      | Timer::FastRetransmit
      | Timer::Retransmit { .. }
      | Timer::ZeroWindowProbe { .. } => {
        *self = Timer::Retransmit {
          expires_at: timestamp + delay,
        }
      }
      Timer::Close { .. } => (),
    }
  }

  fn set_for_fast_retransmit(&mut self) {
    *self = Timer::FastRetransmit
  }

  fn set_for_close(&mut self, timestamp: Instant) {
    *self = Timer::Close {
      expires_at: timestamp + CLOSE_DELAY,
    }
  }

  fn set_for_zero_window_probe(&mut self, timestamp: Instant, delay: Duration) {
    *self = Timer::ZeroWindowProbe {
      expires_at: timestamp + delay,
      delay,
    }
  }

  fn rewind_zero_window_probe(&mut self, timestamp: Instant) {
    if let Timer::ZeroWindowProbe { mut delay, .. } = *self {
      delay = (delay * 2).min(Duration::from_millis(
        <::core::primitive::u64 as ::core::convert::From<::core::primitive::u32>>::from(
          RTTE_MAX_RTO,
        ),
      ));
      *self = Timer::ZeroWindowProbe {
        expires_at: timestamp + delay,
        delay,
      }
    }
  }

  #[must_use]
  fn is_idle(&self) -> bool {
    matches!(self, Timer::Idle { .. })
  }

  #[must_use]
  fn is_zero_window_probe(&self) -> bool {
    matches!(self, Timer::ZeroWindowProbe { .. })
  }

  #[must_use]
  fn is_retransmit(&self) -> bool {
    matches!(self, Timer::Retransmit { .. } | Timer::FastRetransmit)
  }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum AckDelayTimer {
  Idle,
  Waiting(Instant),
  Immediate,
}

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
struct Tuple {
  local: InternetEndpoint,
  remote: InternetEndpoint,
}

impl Display for Tuple {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "{}:{}", self.local, self.remote)
  }
}

/// A congestion control algorithm.
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum CongestionControl {
  None,

  Reno,
}

/// A Transmission Control Protocol socket.
///
/// A TCP socket may passively listen for connections or actively connect to another endpoint.
/// Note that, for listening sockets, there is no "backlog"; to be able to simultaneously
/// accept several connections, as many sockets must be allocated, or any new connection
/// attempts will be reset.
#[derive(Debug)]
pub struct Socket<'a> {
  state: State,
  timer: Timer,
  rtte: RoundTripTimeEstimator,
  assembler: Assembler,
  rx_buffer: SocketBuffer<'a>,
  rx_fin_received: bool,
  tx_buffer: SocketBuffer<'a>,
  /// Interval after which, if no inbound packets are received, the connection is aborted.
  timeout: Option<Duration>,
  /// Interval at which keep-alive packets will be sent.
  keep_alive: Option<Duration>,
  /// The time-to-live (IPv4) or hop limit (IPv6) value used in outgoing packets.
  hop_limit: Option<u8>,
  /// Address passed to listen(). Listen address is set when listen() is called and
  /// used every time the socket is reset back to the LISTEN state.
  listen_endpoint: InternetListenEndpoint,
  /// Current 4-tuple (local and remote endpoints).
  tuple: Option<Tuple>,
  /// The sequence number corresponding to the beginning of the transmit buffer.
  /// I.e. an ACK(local_seq_no+n) packet removes n bytes from the transmit buffer.
  local_seq_no: TransmissionControlProtocolSeqNumber,
  /// The sequence number corresponding to the beginning of the receive buffer.
  /// I.e. userspace reading n bytes adds n to remote_seq_no.
  remote_seq_no: TransmissionControlProtocolSeqNumber,
  /// The last sequence number sent.
  /// I.e. in an idle socket, local_seq_no+tx_buffer.len().
  remote_last_seq: TransmissionControlProtocolSeqNumber,
  /// The last acknowledgement number sent.
  /// I.e. in an idle socket, remote_seq_no+rx_buffer.len().
  remote_last_ack: Option<TransmissionControlProtocolSeqNumber>,
  /// The last window length sent.
  remote_last_win: u16,
  /// The sending window scaling factor advertised to remotes which support RFC 1323.
  /// It is zero if the window <= 64KiB and/or the remote does not support it.
  remote_win_shift: u8,
  /// The remote window size, relative to local_seq_no
  /// I.e. we're allowed to send octets until local_seq_no+remote_win_len
  remote_win_len: usize,
  /// The receive window scaling factor for remotes which support RFC 1323, None if unsupported.
  remote_win_scale: Option<u8>,
  /// Whether or not the remote supports selective ACK as described in RFC 2018.
  remote_has_sack: bool,
  /// The maximum number of data octets that the remote side may receive.
  remote_mss: usize,
  /// The timestamp of the last packet received.
  remote_last_ts: Option<Instant>,
  /// The sequence number of the last packet received, used for sACK
  local_rx_last_seq: Option<TransmissionControlProtocolSeqNumber>,
  /// The ACK number of the last packet received.
  local_rx_last_ack: Option<TransmissionControlProtocolSeqNumber>,
  /// The number of packets received directly after
  /// each other which have the same ACK number.
  local_rx_dup_acks: u8,
  /// If a fast retransmit needs to occur
  pending_fast_retransmit: bool,

  /// Duration for Delayed ACK. If None no ACKs will be delayed.
  acknowledgment_delay: Option<Duration>,
  /// Delayed ack timer. If set, packets containing exclusively
  /// ACK or window updates (ie, no data) won't be sent until expiry.
  ack_delay_timer: AckDelayTimer,

  /// Used for rate-limiting: No more challenge ACKs will be sent until this instant.
  challenge_ack_timer: Instant,

  /// Nagle's Algorithm enabled.
  nagle: bool,

  /// The congestion control algorithm.
  congestion_controller: congestion::AnyController,

  /// tsval generator - if some, transmission_control_protocol timestamp is enabled
  tsval_generator: Option<TransmissionControlProtocolTimestampGenerator>,

  /// 0 if not seen or timestamp not enabled
  last_remote_tsval: u32,

  /// If this is set, we will not send a SYN|ACK until this is unset.
  synack_paused: bool,
}

const DEFAULT_MSS: usize = 536;

/// Minimum MSS we accept from the remote, same value as Linux's `TCP_MIN_SND_MSS`.
/// Without it, a peer advertising a tiny MSS could force segments to carry little
/// or no payload once the TCP options length is subtracted from the effective MSS,
/// stalling the connection in an endless stream of empty segments.
///
/// Must exceed the maximum possible length of the TCP options (currently 12, for
/// timestamps) so that every segment carries some payload.
const MIN_REMOTE_MSS: usize = 48;

impl<'a> Socket<'a> {
  #[allow(unused_comparisons)]
  /// Create a socket using the given buffers.
  #[must_use]
  pub fn new<T>(rx_buffer: T, tx_buffer: T) -> Socket<'a>
  where
    T: Into<SocketBuffer<'a>>,
  {
    let (rx_buffer, tx_buffer) = (rx_buffer.into(), tx_buffer.into());
    let rx_capacity = rx_buffer.capacity();

    #[cfg(not(target_pointer_width = "16"))]
    match { ::core::primitive::bool::then_some(rx_capacity > (1 << 30), ()) } {
      ::core::option::Option::Some(()) => {
        panic!("receiving buffer too large, cannot exceed 1 GiB")
      }
      ::core::option::Option::None => {}
    }

    let rx_cap_log2 = mem::size_of::<usize>() * 8 - rx_capacity.leading_zeros() as usize;

    Socket {
      state: State::Closed,
      timer: Timer::new(),
      rtte: RoundTripTimeEstimator::default(),
      assembler: Assembler::new(),
      tx_buffer,
      rx_buffer,
      rx_fin_received: false,
      timeout: None,
      keep_alive: None,
      hop_limit: None,
      listen_endpoint: InternetListenEndpoint::default(),
      tuple: None,
      local_seq_no: TransmissionControlProtocolSeqNumber::default(),
      remote_seq_no: TransmissionControlProtocolSeqNumber::default(),
      remote_last_seq: TransmissionControlProtocolSeqNumber::default(),
      remote_last_ack: None,
      remote_last_win: 0,
      remote_win_len: 0,
      remote_win_shift: rx_cap_log2.saturating_sub(16) as u8,
      remote_win_scale: None,
      remote_has_sack: false,
      remote_mss: DEFAULT_MSS,
      remote_last_ts: None,
      local_rx_last_ack: None,
      local_rx_last_seq: None,
      local_rx_dup_acks: 0,
      pending_fast_retransmit: false,
      acknowledgment_delay: Some(ACK_DELAY_DEFAULT),
      ack_delay_timer: AckDelayTimer::Idle,
      challenge_ack_timer: Instant::from_secs(0),
      nagle: true,
      tsval_generator: None,
      last_remote_tsval: 0,
      congestion_controller: congestion::AnyController::new(),

      synack_paused: false,
    }
  }

  /// Enable or disable TCP Timestamp.
  pub fn set_timestamp_generator(
    &mut self,
    generator: Option<TransmissionControlProtocolTimestampGenerator>,
  ) {
    self.tsval_generator = generator;
  }

  /// Return whether TCP Timestamp is enabled.
  #[must_use]
  pub fn timestamp_enabled(&self) -> bool {
    self.tsval_generator.is_some()
  }

  /// Set an algorithm for congestion control.
  ///
  /// `CongestionControl::None` indicates that no congestion control is applied.
  /// Options `CongestionControl::Cubic` and `CongestionControl::Reno` are also available.
  /// To use Reno and Cubic, please enable the `socket-transmission_control_protocol-reno` and `socket-transmission_control_protocol-cubic` features
  /// in the networking crate, respectively.
  ///
  /// `CongestionControl::Reno` is a classic congestion control algorithm valued for its simplicity.
  /// Despite having a lower algorithmic complexity than `Cubic`,
  /// it is less efficient in terms of bandwidth usage.
  ///
  /// `CongestionControl::Cubic` represents a modern congestion control algorithm designed to
  /// be more efficient and fair compared to `CongestionControl::Reno`.
  /// It is the default choice for Linux, Windows, and macOS.
  /// `CongestionControl::Cubic` relies on double precision (`f64`) floating point operations, which may cause issues in some contexts:
  /// * Small embedded processors (such as Cortex-M0, Cortex-M1, and Cortex-M3) do not have an FPU, and floating point operations consume significant amounts of CPU time and Flash space.
  /// * Interrupt handlers should almost always avoid floating-point operations.
  /// * Kernel-mode code on desktop processors usually avoids FPU operations to reduce the penalty of saving and restoring FPU registers.
  ///
  /// In all these cases, `CongestionControl::Reno` is a better choice of congestion control algorithm.
  pub fn set_congestion_control(&mut self, congestion_control: CongestionControl) {
    use congestion::*;

    self.congestion_controller = match congestion_control {
      CongestionControl::None => AnyController::None(no_control::NoControl),

      CongestionControl::Reno => AnyController::Reno(reno::Reno::new()),
    }
  }

  /// Return the current congestion control algorithm.
  #[must_use]
  pub fn congestion_control(&self) -> CongestionControl {
    use congestion::*;

    match self.congestion_controller {
      AnyController::None(_) => CongestionControl::None,

      AnyController::Reno(_) => CongestionControl::Reno,
    }
  }

  /// Return the timeout duration.
  ///
  /// See also the [set_timeout](#method.set_timeout) method.
  #[must_use]
  pub fn timeout(&self) -> Option<Duration> {
    self.timeout
  }

  /// Return the ACK delay duration.
  ///
  /// See also the [set_acknowledgment_delay](#method.set_acknowledgment_delay) method.
  #[must_use]
  pub fn acknowledgment_delay(&self) -> Option<Duration> {
    self.acknowledgment_delay
  }

  /// Return whether Nagle's Algorithm is enabled.
  ///
  /// See also the [set_nagle_enabled](#method.set_nagle_enabled) method.
  #[must_use]
  pub fn nagle_enabled(&self) -> bool {
    self.nagle
  }

  /// Pause sending of SYN|ACK packets.
  ///
  /// When this flag is set, the socket will get stuck in `SynReceived` state without sending
  /// any SYN|ACK packets back, until this flag is unset. This is useful for certain niche TCP
  /// proxy usecases.
  pub fn pause_syn_acknowledgment(&mut self, pause: bool) {
    self.synack_paused = pause;
  }

  /// Return the current window field value, including scaling according to RFC 1323.
  ///
  /// Used in internal calculations as well as packet generation.
  #[inline]
  #[must_use]
  fn scaled_window(&self) -> u16 {
    u16::try_from(self.rx_buffer.window() >> self.remote_win_shift).unwrap_or(u16::MAX)
  }

  /// Return the last window field value, including scaling according to RFC 1323.
  ///
  /// Used in internal calculations as well as packet generation.
  ///
  /// Unlike `remote_last_win`, we take into account new packets received (but not acknowledged)
  /// since the last window update and adjust the window length accordingly. This ensures a fair
  /// comparison between the last window length and the new window length we're going to
  /// advertise.
  #[inline]
  #[must_use]
  fn last_scaled_window(&self) -> Option<u16> {
    let last_ack = self.remote_last_ack?;
    let next_ack = self.remote_seq_no + self.rx_buffer.len();

    let last_win =
      <usize as ::core::convert::From<::core::primitive::u16>>::from(self.remote_last_win)
        << self.remote_win_shift;
    let last_win_adjusted = last_ack + last_win - next_ack;

    Some(u16::try_from(last_win_adjusted >> self.remote_win_shift).unwrap_or(u16::MAX))
  }

  /// Set the timeout duration.
  ///
  /// A socket with a timeout duration set will abort the connection if either of the following
  /// occurs:
  ///
  ///   * After a [connect](#method.connect) call, the remote endpoint does not respond within
  ///     the specified duration;
  ///   * After establishing a connection, there is data in the transmit buffer and the remote
  ///     endpoint exceeds the specified duration between any two packets it sends;
  ///   * After enabling [keep-alive](#method.set_keep_alive), the remote endpoint exceeds
  ///     the specified duration between any two packets it sends.
  pub fn set_timeout(&mut self, duration: Option<Duration>) {
    self.timeout = duration
  }

  /// Set the ACK delay duration.
  ///
  /// By default, the ACK delay is set to 10ms.
  pub fn set_acknowledgment_delay(&mut self, duration: Option<Duration>) {
    self.acknowledgment_delay = duration
  }

  /// Enable or disable Nagle's Algorithm.
  ///
  /// Also known as "tinygram prevention". By default, it is enabled.
  /// Disabling it is equivalent to Linux's TCP_NODELAY flag.
  ///
  /// When enabled, Nagle's Algorithm prevents sending segments smaller than MSS if
  /// there is data in flight (sent but not acknowledged). In other words, it ensures
  /// at most only one segment smaller than MSS is in flight at a time.
  ///
  /// It ensures better network utilization by preventing sending many very small packets,
  /// at the cost of increased latency in some situations, particularly when the remote peer
  /// has ACK delay enabled.
  pub fn set_nagle_enabled(&mut self, enabled: bool) {
    self.nagle = enabled
  }

  /// Return the keep-alive interval.
  ///
  /// See also the [set_keep_alive](#method.set_keep_alive) method.
  #[must_use]
  pub fn keep_alive(&self) -> Option<Duration> {
    self.keep_alive
  }

  /// Set the keep-alive interval.
  ///
  /// An idle socket with a keep-alive interval set will transmit a "keep-alive ACK" packet
  /// every time it receives no communication during that interval. As a result, three things
  /// may happen:
  ///
  ///   * The remote endpoint is fine and answers with an ACK packet.
  ///   * The remote endpoint has rebooted and answers with an RST packet.
  ///   * The remote endpoint has crashed and does not answer.
  ///
  /// The keep-alive functionality together with the timeout functionality allows to react
  /// to these error conditions.
  pub fn set_keep_alive(&mut self, interval: Option<Duration>) {
    self.keep_alive = interval;

    match { ::core::primitive::bool::then_some(self.keep_alive.is_some(), ()) } {
      ::core::option::Option::Some(()) => {
        self.timer.set_keep_alive();
      }
      ::core::option::Option::None => {}
    }
  }

  /// Return the time-to-live (IPv4) or hop limit (IPv6) value used in outgoing packets.
  ///
  /// See also the [set_hop_limit](#method.set_hop_limit) method
  #[must_use]
  pub fn hop_limit(&self) -> Option<u8> {
    self.hop_limit
  }

  /// Set the time-to-live (IPv4) or hop limit (IPv6) value used in outgoing packets.
  ///
  /// A socket without an explicitly set hop limit value uses the default [IANA recommended]
  /// value (64).
  ///
  /// # Panics
  ///
  /// This function panics if a hop limit value of 0 is given. See [RFC 1122 § 3.2.1.7].
  ///
  /// [IANA recommended]: https://www.iana.org/assignments/internet_protocol-parameters/internet_protocol-parameters.xhtml
  /// [RFC 1122 § 3.2.1.7]: https://tools.ietf.org/html/rfc1122#section-3.2.1.7
  pub fn set_hop_limit(&mut self, hop_limit: Option<u8>) {
    if let Some(0) = hop_limit {
      panic!("the time-to-live value of a packet must not be zero")
    }

    self.hop_limit = hop_limit
  }

  /// Return the listen endpoint
  #[inline]
  #[must_use]
  pub fn listen_endpoint(&self) -> InternetListenEndpoint {
    self.listen_endpoint
  }

  /// Return the local endpoint, or None if not connected.
  #[inline]
  #[must_use]
  pub fn local_endpoint(&self) -> Option<InternetEndpoint> {
    let checked_value = self.tuple?;
    Some(checked_value.local)
  }

  /// Return the remote endpoint, or None if not connected.
  #[inline]
  #[must_use]
  pub fn remote_endpoint(&self) -> Option<InternetEndpoint> {
    let checked_value = self.tuple?;
    Some(checked_value.remote)
  }

  /// Return the connection state, in terms of the TCP state machine.
  #[inline]
  #[must_use]
  pub fn state(&self) -> State {
    self.state
  }

  fn reset(&mut self) {
    let rx_cap_log2 =
      mem::size_of::<usize>() * 8 - self.rx_buffer.capacity().leading_zeros() as usize;

    self.state = State::Closed;
    self.timer = Timer::new();
    self.rtte = RoundTripTimeEstimator::default();
    self.assembler = Assembler::new();
    self.tx_buffer.clear();
    self.rx_buffer.clear();
    self.rx_fin_received = false;
    self.listen_endpoint = InternetListenEndpoint::default();
    self.tuple = None;
    self.local_seq_no = TransmissionControlProtocolSeqNumber::default();
    self.remote_seq_no = TransmissionControlProtocolSeqNumber::default();
    self.remote_last_seq = TransmissionControlProtocolSeqNumber::default();
    self.remote_last_ack = None;
    self.remote_last_win = 0;
    self.remote_win_len = 0;
    self.remote_win_scale = None;
    self.remote_win_shift = rx_cap_log2.saturating_sub(16) as u8;
    self.remote_mss = DEFAULT_MSS;
    self.remote_last_ts = None;
    self.ack_delay_timer = AckDelayTimer::Idle;
    self.challenge_ack_timer = Instant::from_secs(0);
  }

  /// Start listening on the given endpoint.
  ///
  /// This function returns `Err(Error::InvalidState)` if the socket was already open
  /// (see [is_open](#method.is_open)), and `Err(Error::Unaddressable)`
  /// if the port in the given endpoint is zero.
  pub fn listen<T>(&mut self, local_endpoint: T) -> Result<(), ListenError>
  where
    T: Into<InternetListenEndpoint>,
  {
    let local_endpoint_2 = <_ as ::core::convert::Into<
      crate::wire::internet_protocol::ListenEndpoint,
    >>::into(local_endpoint);

    match local_endpoint_2.port {
      0 => {
        return Err(ListenError::Unaddressable);
      }
      _ => {}
    }

    match { ::core::primitive::bool::then_some(self.is_open(), ()) } {
      ::core::option::Option::Some(()) => {
        match {
          ::core::primitive::bool::then_some(
            matches!(self.state, State::Listen) && self.listen_endpoint == local_endpoint_2,
            (),
          )
        } {
          ::core::option::Option::Some(()) => {
            return Ok(());
          }
          ::core::option::Option::None => {
            return Err(ListenError::InvalidState);
          }
        }
      }
      ::core::option::Option::None => {}
    }

    self.reset();
    self.listen_endpoint = local_endpoint_2;
    self.tuple = None;
    self.set_state(State::Listen);
    Ok(())
  }

  /// Connect to a given endpoint.
  ///
  /// The local port must be provided explicitly. Assuming `fn get_ephemeral_port() -> u16`
  /// allocates a port between 49152 and 65535, a connection may be established as follows:
  ///
  /// ```no_run
  /// # #[cfg(all(
  /// #     feature = "medium-ethernet",
  /// #     feature = "proto-internet_protocol_version_4",
  /// # ))]
  /// # {
  /// # use console_core_networking::socket::transmission_control_protocol::{Socket, SocketBuffer};
  /// # use console_core_networking::interface::Interface;
  /// # use console_core_networking::wire::InternetAddress;
  /// #
  /// # fn get_ephemeral_port() -> u16 {
  /// #     49152
  /// # }
  /// #
  /// # let mut socket = Socket::new(
  /// #     SocketBuffer::new(vec![0; 1200]),
  /// #     SocketBuffer::new(vec![0; 1200])
  /// # );
  /// #
  /// # let mut interface: Interface = todo!();
  /// #
  /// socket.connect(
  ///     interface.context(),
  ///     (InternetAddress::v4(10, 0, 0, 1), 80),
  ///     get_ephemeral_port()
  /// ).unwrap();
  /// # }
  /// ```
  ///
  /// The local address may optionally be provided.
  ///
  /// This function returns an error if the socket was open; see [is_open](#method.is_open).
  /// It also returns an error if the local or remote port is zero, or if the remote address
  /// is unspecified.
  pub fn connect<T, U>(
    &mut self,
    cx: &mut Context,
    remote_endpoint: T,
    local_endpoint: U,
  ) -> Result<(), ConnectError>
  where
    T: Into<InternetEndpoint>,
    U: Into<InternetListenEndpoint>,
  {
    let remote_endpoint_2: InternetEndpoint = <_ as ::core::convert::Into<
      crate::wire::internet_protocol::Endpoint,
    >>::into(remote_endpoint);
    let local_endpoint_2: InternetListenEndpoint = <_ as ::core::convert::Into<
      crate::wire::internet_protocol::ListenEndpoint,
    >>::into(local_endpoint);

    match { ::core::primitive::bool::then_some(self.is_open(), ()) } {
      ::core::option::Option::Some(()) => {
        return Err(ConnectError::InvalidState);
      }
      ::core::option::Option::None => {}
    }

    match {
      ::core::primitive::bool::then_some(
        remote_endpoint_2.port == 0 || remote_endpoint_2.addr.is_unspecified(),
        (),
      )
    } {
      ::core::option::Option::Some(()) => {
        return Err(ConnectError::Unaddressable);
      }
      ::core::option::Option::None => {}
    }

    match { ::core::primitive::bool::then_some(local_endpoint_2.port == 0, ()) } {
      ::core::option::Option::Some(()) => {
        return Err(ConnectError::Unaddressable);
      }
      ::core::option::Option::None => {}
    }

    let local_endpoint_3 = InternetEndpoint {
      addr: match local_endpoint_2.addr {
        Some(addr) => {
          match { ::core::primitive::bool::then_some(addr.is_unspecified(), ()) } {
            ::core::option::Option::Some(()) => {
              return Err(ConnectError::Unaddressable);
            }
            ::core::option::Option::None => {}
          }

          addr
        }
        None => cx
          .get_source_address(&remote_endpoint_2.addr)
          .ok_or(ConnectError::Unaddressable)?,
      },
      port: local_endpoint_2.port,
    };

    match {
      ::core::primitive::bool::then_some(
        local_endpoint_3.addr.version() != remote_endpoint_2.addr.version(),
        (),
      )
    } {
      ::core::option::Option::Some(()) => {
        return Err(ConnectError::Unaddressable);
      }
      ::core::option::Option::None => {}
    }

    self.reset();
    self.tuple = Some(Tuple {
      local: local_endpoint_3,
      remote: remote_endpoint_2,
    });
    self.set_state(State::SynSent);

    let seq = Self::random_seq_no(cx);
    self.local_seq_no = seq;
    self.remote_last_seq = seq;
    Ok(())
  }

  #[cfg(test)]
  fn random_seq_no(_cx: &mut Context) -> TransmissionControlProtocolSeqNumber {
    TransmissionControlProtocolSeqNumber(10000)
  }

  #[cfg(not(test))]
  fn random_seq_no(cx: &mut Context) -> TransmissionControlProtocolSeqNumber {
    TransmissionControlProtocolSeqNumber(::core::primitive::u32::cast_signed(
      cx.random().rand_u32(),
    ))
  }

  /// Close the transmit half of the full-duplex connection.
  ///
  /// Note that there is no corresponding function for the receive half of the full-duplex
  /// connection; only the remote end can close it. If you no longer wish to receive any
  /// data and would like to reuse the socket right away, use [abort](#method.abort).
  pub fn close(&mut self) {
    match self.state {
      State::Listen => self.set_state(State::Closed),

      State::SynSent => self.set_state(State::Closed),

      State::SynReceived | State::Established => self.set_state(State::FinWait1),
      State::CloseWait => self.set_state(State::LastAck),

      State::FinWait1
      | State::FinWait2
      | State::Closing
      | State::TimeWait
      | State::LastAck
      | State::Closed => (),
    }
  }

  /// Aborts the connection, if any.
  ///
  /// This function instantly closes the socket. One reset packet will be sent to the remote
  /// endpoint.
  ///
  /// In terms of the TCP state machine, the socket may be in any state and is moved to
  /// the `CLOSED` state.
  pub fn abort(&mut self) {
    self.set_state(State::Closed);
  }

  /// Return whether the socket is passively listening for incoming connections.
  ///
  /// In terms of the TCP state machine, the socket must be in the `LISTEN` state.
  #[inline]
  #[must_use]
  pub fn is_listening(&self) -> bool {
    match self.state {
      State::Listen => true,
      State::Closed
      | State::SynSent
      | State::SynReceived
      | State::Established
      | State::FinWait1
      | State::FinWait2
      | State::CloseWait
      | State::Closing
      | State::LastAck
      | State::TimeWait => false,
    }
  }

  /// Return whether the socket is open.
  ///
  /// This function returns true if the socket will process incoming or dispatch outgoing
  /// packets. Note that this does not mean that it is possible to send or receive data through
  /// the socket; for that, use [can_send](#method.can_send) or [can_receive](#method.can_receive).
  ///
  /// In terms of the TCP state machine, the socket must not be in the `CLOSED`
  /// or `TIME-WAIT` states.
  #[inline]
  #[must_use]
  pub fn is_open(&self) -> bool {
    match self.state {
      State::Closed => false,
      State::TimeWait => false,
      State::Listen
      | State::SynSent
      | State::SynReceived
      | State::Established
      | State::FinWait1
      | State::FinWait2
      | State::CloseWait
      | State::Closing
      | State::LastAck => true,
    }
  }

  /// Return whether a connection is active.
  ///
  /// This function returns true if the socket is actively exchanging packets with
  /// a remote endpoint. Note that this does not mean that it is possible to send or receive
  /// data through the socket; for that, use [can_send](#method.can_send) or
  /// [can_receive](#method.can_receive).
  ///
  /// If a connection is established, [abort](#method.close) will send a reset to
  /// the remote endpoint.
  ///
  /// In terms of the TCP state machine, the socket must not be in the `CLOSED`, `TIME-WAIT`,
  /// or `LISTEN` state.
  #[inline]
  #[must_use]
  pub fn is_active(&self) -> bool {
    match self.state {
      State::Closed => false,
      State::TimeWait => false,
      State::Listen => false,
      State::SynSent
      | State::SynReceived
      | State::Established
      | State::FinWait1
      | State::FinWait2
      | State::CloseWait
      | State::Closing
      | State::LastAck => true,
    }
  }

  /// Return whether the transmit half of the full-duplex connection is open.
  ///
  /// This function returns true if it's possible to send data and have it arrive
  /// to the remote endpoint. However, it does not make any guarantees about the state
  /// of the transmit buffer, and even if it returns true, [send](#method.send) may
  /// not be able to enqueue any octets.
  ///
  /// In terms of the TCP state machine, the socket must be in the `ESTABLISHED` or
  /// `CLOSE-WAIT` state.
  #[inline]
  #[must_use]
  pub fn may_send(&self) -> bool {
    match self.state {
      State::Established => true,

      State::CloseWait => true,
      State::Closed
      | State::Listen
      | State::SynSent
      | State::SynReceived
      | State::FinWait1
      | State::FinWait2
      | State::Closing
      | State::LastAck
      | State::TimeWait => false,
    }
  }

  /// Return whether the receive half of the full-duplex connection is open.
  ///
  /// This function returns true if it's possible to receive data from the remote endpoint.
  /// It will return true while there is data in the receive buffer, and if there isn't,
  /// as long as the remote endpoint has not closed the connection.
  ///
  /// In terms of the TCP state machine, the socket must be in the `ESTABLISHED`,
  /// `FIN-WAIT-1`, or `FIN-WAIT-2` state, or have data in the receive buffer instead.
  #[inline]
  #[must_use]
  pub fn may_receive(&self) -> bool {
    match self.state {
      State::Established => true,

      State::FinWait1 | State::FinWait2 => true,

      _ if self.can_receive() => true,
      State::Closed
      | State::Listen
      | State::SynSent
      | State::SynReceived
      | State::CloseWait
      | State::Closing
      | State::LastAck
      | State::TimeWait => false,
    }
  }

  /// Check whether the transmit half of the full-duplex connection is open
  /// (see [may_send](#method.may_send)), and the transmit buffer is not full.
  #[inline]
  #[must_use]
  pub fn can_send(&self) -> bool {
    match { ::core::primitive::bool::then_some(!self.may_send(), ()) } {
      ::core::option::Option::Some(()) => {
        return false;
      }
      ::core::option::Option::None => {}
    }

    !self.tx_buffer.is_full()
  }

  /// Return the maximum number of bytes inside the receive buffer.
  #[inline]
  #[must_use]
  pub fn receive_capacity(&self) -> usize {
    self.rx_buffer.capacity()
  }

  /// Return the maximum number of bytes inside the transmit buffer.
  #[inline]
  #[must_use]
  pub fn send_capacity(&self) -> usize {
    self.tx_buffer.capacity()
  }

  /// Check whether the receive buffer is not empty.
  #[inline]
  #[must_use]
  pub fn can_receive(&self) -> bool {
    !self.rx_buffer.is_empty()
  }

  fn send_impl<'b, F, R>(&'b mut self, f: F) -> Result<R, SendError>
  where
    F: FnOnce(&'b mut SocketBuffer<'a>) -> (usize, R),
  {
    match { ::core::primitive::bool::then_some(!self.may_send(), ()) } {
      ::core::option::Option::Some(()) => {
        return Err(SendError::InvalidState);
      }
      ::core::option::Option::None => {}
    }

    let old_length = self.tx_buffer.len();
    let (size, result) = f(&mut self.tx_buffer);

    match { ::core::primitive::bool::then_some(size > 0, ()) } {
      ::core::option::Option::Some(()) => {
        match old_length {
          0 => self.remote_last_ts = None,
          _ => {}
        }

        match {
          ::core::primitive::bool::then_some(self.remote_win_len == 0 && self.timer.is_idle(), ())
        } {
          ::core::option::Option::Some(()) => {
            let delay = self.rtte.retransmission_timeout();
            tcp_trace!("starting zero-window-probe timer for t+{}", delay);

            self.timer.set_for_zero_window_probe(Instant::ZERO, delay);
          }
          ::core::option::Option::None => {}
        }

        #[cfg(test)]
        tcp_trace!(
          "tx buffer: enqueueing {} octets (now {})",
          size,
          old_length + size
        );
      }
      ::core::option::Option::None => {}
    }

    Ok(result)
  }

  /// Call `f` with the largest contiguous slice of octets in the transmit buffer,
  /// and enqueue the amount of elements returned by `f`.
  ///
  /// This function returns `Err(Error::Illegal)` if the transmit half of
  /// the connection is not open; see [may_send](#method.may_send).
  pub fn send<'b, F, R>(&'b mut self, f: F) -> Result<R, SendError>
  where
    F: FnOnce(&'b mut [u8]) -> (usize, R),
  {
    self.send_impl(|tx_buffer| tx_buffer.enqueue_many_with(f))
  }

  /// Enqueue a sequence of octets to be sent, and fill it from a slice.
  ///
  /// This function returns the amount of octets actually enqueued, which is limited
  /// by the amount of free space in the transmit buffer; down to zero.
  ///
  /// See also [send](#method.send).
  pub fn send_slice(&mut self, data: &[u8]) -> Result<usize, SendError> {
    self.send_impl(|tx_buffer| {
      let size = tx_buffer.enqueue_slice(data);
      (size, size)
    })
  }

  fn recv_error_check(&mut self) -> Result<(), ReceiveError> {
    match { ::core::primitive::bool::then_some(!self.may_receive(), ()) } {
      ::core::option::Option::Some(()) => {
        match { ::core::primitive::bool::then_some(self.rx_fin_received, ()) } {
          ::core::option::Option::Some(()) => {
            return Err(ReceiveError::Finished);
          }
          ::core::option::Option::None => {}
        }

        return Err(ReceiveError::InvalidState);
      }
      ::core::option::Option::None => {}
    }

    Ok(())
  }

  fn recv_impl<'b, F, R>(&'b mut self, f: F) -> Result<R, ReceiveError>
  where
    F: FnOnce(&'b mut SocketBuffer<'a>) -> (usize, R),
  {
    self.recv_error_check()?;

    let _old_length = self.rx_buffer.len();
    let (size, result) = f(&mut self.rx_buffer);
    self.remote_seq_no += size;

    match { ::core::primitive::bool::then_some(size > 0, ()) } {
      ::core::option::Option::Some(()) => {
        #[cfg(test)]
        tcp_trace!(
          "rx buffer: dequeueing {} octets (now {})",
          size,
          _old_length - size
        );
      }
      ::core::option::Option::None => {}
    }

    Ok(result)
  }

  /// Call `f` with the largest contiguous slice of octets in the receive buffer,
  /// and dequeue the amount of elements returned by `f`.
  ///
  /// This function errors if the receive half of the connection is not open.
  ///
  /// If the receive half has been gracefully closed (with a FIN packet), `Err(Error::Finished)`
  /// is returned. In this case, the previously received data is guaranteed to be complete.
  ///
  /// In all other cases, `Err(Error::Illegal)` is returned and previously received data (if any)
  /// may be incomplete (truncated).
  pub fn receive<'b, F, R>(&'b mut self, f: F) -> Result<R, ReceiveError>
  where
    F: FnOnce(&'b mut [u8]) -> (usize, R),
  {
    self.recv_impl(|rx_buffer| rx_buffer.dequeue_many_with(f))
  }

  /// Dequeue a sequence of received octets, and fill a slice from it.
  ///
  /// This function returns the amount of octets actually dequeued, which is limited
  /// by the amount of occupied space in the receive buffer; down to zero.
  ///
  /// See also [receive](#method.receive).
  pub fn receive_slice(&mut self, data: &mut [u8]) -> Result<usize, ReceiveError> {
    self.recv_impl(|rx_buffer| {
      let size = rx_buffer.dequeue_slice(data);
      (size, size)
    })
  }

  /// Peek at a sequence of received octets without removing them from
  /// the receive buffer, and return a pointer to it.
  ///
  /// This function otherwise behaves identically to [receive](#method.receive).
  pub fn peek(&mut self, size: usize) -> Result<&[u8], ReceiveError> {
    self.recv_error_check()?;

    let buffer = self.rx_buffer.get_allocated(0, size);

    match buffer {
      [_, ..] => {
        #[cfg(test)]
        tcp_trace!("rx buffer: peeking at {} octets", buffer.len());
      }
      [] => {}
    }

    Ok(buffer)
  }

  /// Peek at a sequence of received octets without removing them from
  /// the receive buffer, and fill a slice from it.
  ///
  /// This function otherwise behaves identically to [receive_slice](#method.receive_slice).
  pub fn peek_slice(&mut self, data: &mut [u8]) -> Result<usize, ReceiveError> {
    Ok(self.rx_buffer.read_allocated(0, data))
  }

  /// Return the amount of octets queued in the transmit buffer.
  ///
  /// Note that the Berkeley sockets interface does not have an equivalent of this API.
  #[must_use]
  pub fn send_queue(&self) -> usize {
    self.tx_buffer.len()
  }

  /// Number of octets transmitted but not yet ACKed.
  #[must_use]
  fn flight_size(&self) -> usize {
    self.remote_last_seq - self.local_seq_no
  }

  #[must_use]
  fn cwnd_remaining(&self) -> usize {
    self
      .congestion_controller
      .inner()
      .window()
      .saturating_sub(self.flight_size())
  }

  /// Return the amount of octets queued in the receive buffer. This value can be larger than
  /// the slice read by the next `receive` or `peek` call because it includes all queued octets,
  /// and not only the octets that may be returned as a contiguous slice.
  ///
  /// Note that the Berkeley sockets interface does not have an equivalent of this API.
  #[must_use]
  pub fn receive_queue(&self) -> usize {
    self.rx_buffer.len()
  }

  fn set_state(&mut self, state: State) {
    match { ::core::primitive::bool::then_some(self.state != state, ()) } {
      ::core::option::Option::Some(()) => {
        tcp_trace!("state={}=>{}", self.state, state);
      }
      ::core::option::Option::None => {}
    }

    self.state = state;
  }

  #[must_use]
  pub(crate) fn reply(
    ip_repr: &InternetRepresentation,
    repr: &TransmissionControlProtocolRepresentation,
  ) -> (
    InternetRepresentation,
    TransmissionControlProtocolRepresentation<'static>,
  ) {
    let reply_repr = TransmissionControlProtocolRepresentation {
      src_port: repr.dst_port,
      dst_port: repr.src_port,
      control: TransmissionControlProtocolControl::None,
      seq_number: TransmissionControlProtocolSeqNumber(0),
      ack_number: None,
      window_len: 0,
      window_scale: None,
      max_seg_size: None,
      sack_permitted: false,
      sack_ranges: [None, None, None],
      timestamp: None,
      payload: &[],
    };
    let ip_reply_repr = InternetRepresentation::new(
      ip_repr.dst_addr(),
      ip_repr.src_addr(),
      InternetProtocol::TransmissionControlProtocol,
      reply_repr.buffer_len(),
      64,
    );
    (ip_reply_repr, reply_repr)
  }

  #[must_use]
  pub(crate) fn rst_reply(
    ip_repr: &InternetRepresentation,
    repr: &TransmissionControlProtocolRepresentation,
  ) -> (
    InternetRepresentation,
    TransmissionControlProtocolRepresentation<'static>,
  ) {
    debug_assert!(repr.control != TransmissionControlProtocolControl::Rst);

    let (ip_reply_repr, mut reply_repr) = Self::reply(ip_repr, repr);

    reply_repr.control = TransmissionControlProtocolControl::Rst;
    reply_repr.seq_number = repr.ack_number.unwrap_or_default();

    match {
      ::core::primitive::bool::then_some(
        repr.control == TransmissionControlProtocolControl::Syn && repr.ack_number.is_none(),
        (),
      )
    } {
      ::core::option::Option::Some(()) => {
        reply_repr.ack_number = Some(repr.seq_number + repr.segment_len());
      }
      ::core::option::Option::None => {}
    }

    (ip_reply_repr, reply_repr)
  }

  fn ack_reply(
    &mut self,
    ip_repr: &InternetRepresentation,
    repr: &TransmissionControlProtocolRepresentation,
  ) -> (
    InternetRepresentation,
    TransmissionControlProtocolRepresentation<'static>,
  ) {
    let (mut ip_reply_repr, mut reply_repr) = Self::reply(ip_repr, repr);
    reply_repr.timestamp = repr
      .timestamp
      .and_then(|tcp_ts| tcp_ts.generate_reply(self.tsval_generator));

    reply_repr.seq_number = self.remote_last_seq;
    reply_repr.ack_number = Some(self.remote_seq_no + self.rx_buffer.len());
    self.remote_last_ack = reply_repr.ack_number;

    reply_repr.window_len = self.scaled_window();
    self.remote_last_win = reply_repr.window_len;

    match { ::core::primitive::bool::then_some(self.remote_has_sack, ()) } {
      ::core::option::Option::Some(()) => {
        net_debug!("sending sACK option with current assembler ranges");

        *{
          let [_explicit_part, ..] = &mut reply_repr.sack_ranges;
          _explicit_part
        } = None;

        let ack = match (
          reply_repr.ack_number,
          TransmissionControlProtocolSeqNumber(0),
        ) {
          (::core::option::Option::Some(option_value), _) => option_value,
          (::core::option::Option::None, alternate) => alternate,
        };

        if let Some(last_seg_seq) = self.local_rx_last_seq {
          *{
            let [_explicit_part, ..] = &mut reply_repr.sack_ranges;
            _explicit_part
          } = self
            .assembler
            .iter_data()
            .map(|(left, right)| (ack + left, ack + right))
            .find(|&(left, right)| left <= last_seg_seq && right >= last_seg_seq)
            .map(|(left, right)| {
              (
                ::core::primitive::i32::cast_unsigned(left.0),
                ::core::primitive::i32::cast_unsigned(right.0),
              )
            });
        }

        match { ::core::primitive::bool::then_some(reply_repr.sack_ranges[0].is_none(), ()) } {
          ::core::option::Option::Some(()) => {
            *{
              let [_explicit_part, ..] = &mut reply_repr.sack_ranges;
              _explicit_part
            } = self
              .assembler
              .iter_data()
              .map(|(left, right)| (ack + left, ack + right))
              .next()
              .map(|(left, right)| {
                (
                  ::core::primitive::i32::cast_unsigned(left.0),
                  ::core::primitive::i32::cast_unsigned(right.0),
                )
              });
          }
          ::core::option::Option::None => {}
        }
      }
      ::core::option::Option::None => {}
    }

    ip_reply_repr.set_payload_len(reply_repr.buffer_len());
    (ip_reply_repr, reply_repr)
  }

  fn challenge_ack_reply(
    &mut self,
    cx: &mut Context,
    ip_repr: &InternetRepresentation,
    repr: &TransmissionControlProtocolRepresentation,
  ) -> Option<(
    InternetRepresentation,
    TransmissionControlProtocolRepresentation<'static>,
  )> {
    match { ::core::primitive::bool::then_some(cx.now() < self.challenge_ack_timer, ()) } {
      ::core::option::Option::Some(()) => {
        return None;
      }
      ::core::option::Option::None => {}
    }

    self.challenge_ack_timer = cx.now() + Duration::from_secs(1);

    Some(self.ack_reply(ip_repr, repr))
  }

  pub(crate) fn accepts(
    &self,
    _cx: &mut Context,
    ip_repr: &InternetRepresentation,
    repr: &TransmissionControlProtocolRepresentation,
  ) -> bool {
    match { ::core::primitive::bool::then_some(self.state == State::Closed, ()) } {
      ::core::option::Option::Some(()) => {
        return false;
      }
      ::core::option::Option::None => {}
    }

    match {
      ::core::primitive::bool::then_some(
        self.state == State::Listen
          && (repr.ack_number.is_some()
            || repr.control == TransmissionControlProtocolControl::Rst),
        (),
      )
    } {
      ::core::option::Option::Some(()) => {
        return false;
      }
      ::core::option::Option::None => {}
    }

    if let Some(tuple) = &self.tuple {
      ip_repr.dst_addr() == tuple.local.addr
        && repr.dst_port == tuple.local.port
        && ip_repr.src_addr() == tuple.remote.addr
        && repr.src_port == tuple.remote.port
    } else {
      let destination_matches = match self.listen_endpoint.addr {
        Some(addr) => ip_repr.dst_addr() == addr,
        None => true,
      };
      destination_matches && repr.dst_port != 0 && repr.dst_port == self.listen_endpoint.port
    }
  }

  pub(crate) fn process(
    &mut self,
    cx: &mut Context,
    ip_repr: &InternetRepresentation,
    repr: &TransmissionControlProtocolRepresentation,
  ) -> Option<(
    InternetRepresentation,
    TransmissionControlProtocolRepresentation<'static>,
  )> {
    debug_assert!(self.accepts(cx, ip_repr, repr));

    let (sent_syn, sent_fin) = match self.state {
      State::SynSent | State::SynReceived => (true, false),

      State::FinWait1 | State::LastAck | State::Closing => (false, true),

      State::Closed
      | State::Listen
      | State::Established
      | State::FinWait2
      | State::CloseWait
      | State::TimeWait => (false, false),
    };
    let control_len = ::core::primitive::usize::wrapping_add(
      <usize as ::core::convert::From<::core::primitive::bool>>::from(sent_syn),
      <usize as ::core::convert::From<::core::primitive::bool>>::from(sent_fin),
    );

    match (self.state, repr.control, repr.ack_number) {
      (State::SynSent, TransmissionControlProtocolControl::Rst, None) => {
        net_debug!("unacceptable RST (expecting RST|ACK) in response to initial SYN");
        return None;
      }
      (State::SynSent, TransmissionControlProtocolControl::Rst, Some(ack_number)) => {
        match { ::core::primitive::bool::then_some(ack_number != self.local_seq_no + 1, ()) } {
          ::core::option::Option::Some(()) => {
            net_debug!("unacceptable RST|ACK in response to initial SYN");
            return None;
          }
          ::core::option::Option::None => {}
        }
      }

      (_, TransmissionControlProtocolControl::Rst, _) => (),

      (State::Listen, _, None) => (),

      (State::Listen, _, Some(_)) => unreachable!(),

      (State::SynSent, TransmissionControlProtocolControl::Syn, Some(ack_number)) => {
        match { ::core::primitive::bool::then_some(ack_number != self.local_seq_no + 1, ()) } {
          ::core::option::Option::Some(()) => {
            net_debug!("unacceptable SYN|ACK in response to initial SYN");
            return Some(Self::rst_reply(ip_repr, repr));
          }
          ::core::option::Option::None => {}
        }
      }

      (State::SynSent, TransmissionControlProtocolControl::Syn, None) => (),

      (State::SynSent, TransmissionControlProtocolControl::None, Some(ack_number)) => {
        match { ::core::primitive::bool::then_some(ack_number == self.local_seq_no + 1, ()) } {
          ::core::option::Option::Some(()) => {
            net_debug!(
              "expecting a SYN|ACK, received an ACK with the right ack_number, ignoring."
            );
            return None;
          }
          ::core::option::Option::None => {}
        }

        net_debug!(
          "expecting a SYN|ACK, received an ACK with the wrong ack_number, sending RST."
        );
        return Some(Self::rst_reply(ip_repr, repr));
      }

      (State::SynSent, _, _) => {
        net_debug!("expecting a SYN|ACK");
        return None;
      }

      (_, _, None) => {
        net_debug!("expecting an ACK");
        return None;
      }

      (State::SynReceived, _, Some(ack_number)) => {
        match { ::core::primitive::bool::then_some(ack_number != self.local_seq_no + 1, ()) } {
          ::core::option::Option::Some(()) => {
            net_debug!("unacceptable ACK in response to SYN|ACK");
            return Some(Self::rst_reply(ip_repr, repr));
          }
          ::core::option::Option::None => {}
        }
      }

      (_, _, Some(ack_number)) => {
        let unacknowledged = self.tx_buffer.len() + control_len;

        let mut ack_min = self.local_seq_no;
        let ack_max = self.local_seq_no + unacknowledged;

        match ::core::primitive::bool::then_some(sent_syn, ()) {
          ::core::option::Option::Some(()) => {
            ack_min += 1;
          }
          ::core::option::Option::None => {}
        }

        match { ::core::primitive::bool::then_some(ack_number < ack_min, ()) } {
          ::core::option::Option::Some(()) => {
            net_debug!(
              "duplicate ACK ({} not in {}...{})",
              ack_number,
              ack_min,
              ack_max
            );
            return None;
          }
          ::core::option::Option::None => {}
        }

        match { ::core::primitive::bool::then_some(ack_number > ack_max, ()) } {
          ::core::option::Option::Some(()) => {
            net_debug!(
              "unacceptable ACK ({} not in {}...{})",
              ack_number,
              ack_min,
              ack_max
            );
            return self.challenge_ack_reply(cx, ip_repr, repr);
          }
          ::core::option::Option::None => {}
        }
      }
    }

    let window_start = self.remote_seq_no + self.rx_buffer.len();
    let window_end = if let Some(last_ack) = self.remote_last_ack {
      last_ack
        + (<usize as ::core::convert::From<::core::primitive::u16>>::from(self.remote_last_win)
          << self.remote_win_shift)
    } else {
      window_start
    };
    let segment_start = repr.seq_number;
    let segment_end = repr.seq_number + repr.payload.len();

    let (payload, payload_offset) = match self.state {
      State::Listen | State::SynSent => (&[][..], 0),
      State::Closed
      | State::SynReceived
      | State::Established
      | State::FinWait1
      | State::FinWait2
      | State::CloseWait
      | State::Closing
      | State::LastAck
      | State::TimeWait => {
        let segment_in_window = match (segment_start == segment_end, window_start == window_end) {
          (true, _) if segment_end == window_start - 1 => {
            net_debug!("received a keep-alive or window probe packet, will send an ACK");
            false
          }
          (true, true) => {
            match { ::core::primitive::bool::then_some(window_start == segment_start, ()) } {
              ::core::option::Option::Some(()) => true,
              ::core::option::Option::None => {
                net_debug!(
                  "zero-length segment not inside zero-length window, will send an ACK."
                );
                false
              }
            }
          }
          (true, false) => {
            match {
              ::core::primitive::bool::then_some(
                window_start <= segment_start && segment_start < window_end,
                (),
              )
            } {
              ::core::option::Option::Some(()) => true,
              ::core::option::Option::None => {
                net_debug!("zero-length segment not inside window, will send an ACK.");
                false
              }
            }
          }
          (false, true) => {
            net_debug!("non-zero-length segment with zero receive window, will only send an ACK");
            false
          }
          (false, false) => {
            match {
              ::core::primitive::bool::then_some(
                (window_start <= segment_start && segment_start < window_end)
                  || (window_start < segment_end && segment_end <= window_end),
                (),
              )
            } {
              ::core::option::Option::Some(()) => true,
              ::core::option::Option::None => {
                net_debug!(
                  "segment not in receive window ({}..{} not intersecting {}..{}), will send challenge ACK",
                  segment_start,
                  segment_end,
                  window_start,
                  window_end
                );
                false
              }
            }
          }
        };

        match ::core::primitive::bool::then_some(segment_in_window, ()) {
          ::core::option::Option::Some(()) => {
            let overlap_start = window_start.max(segment_start);
            let overlap_end = window_end.min(segment_end);

            debug_assert!(overlap_start <= overlap_end);

            self.local_rx_last_seq = Some(repr.seq_number);

            (
              &repr.payload[overlap_start - segment_start..overlap_end - segment_start],
              overlap_start - window_start,
            )
          }
          ::core::option::Option::None => {
            match {
              ::core::primitive::bool::then_some(
                repr.control == TransmissionControlProtocolControl::Rst,
                (),
              )
            } {
              ::core::option::Option::Some(()) => {
                net_debug!("dropping out-of-window RST");
                return None;
              }
              ::core::option::Option::None => {}
            }

            match { ::core::primitive::bool::then_some(self.state == State::TimeWait, ()) } {
              ::core::option::Option::Some(()) => {
                self.timer.set_for_close(cx.now());
              }
              ::core::option::Option::None => {}
            }

            match {
              ::core::primitive::bool::then_some(
                !repr.payload.is_empty()
                  && matches!(
                    repr.control,
                    TransmissionControlProtocolControl::None
                      | TransmissionControlProtocolControl::Psh
                      | TransmissionControlProtocolControl::Fin
                  ),
                (),
              )
            } {
              ::core::option::Option::Some(()) => {
                return Some(self.ack_reply(ip_repr, repr));
              }
              ::core::option::Option::None => {}
            }

            return self.challenge_ack_reply(cx, ip_repr, repr);
          }
        }
      }
    };

    let mut ack_len = 0;
    let mut ack_of_fin = false;
    let mut ack_all = false;

    if repr.control != TransmissionControlProtocolControl::Rst
      && let Some(ack_number) = repr.ack_number
    {
      let tx_buffer_start_seq = self.local_seq_no
        + <usize as ::core::convert::From<::core::primitive::bool>>::from(sent_syn);

      match { ::core::primitive::bool::then_some(ack_number >= tx_buffer_start_seq, ()) } {
        ::core::option::Option::Some(()) => {
          ack_len = ack_number - tx_buffer_start_seq;

          match {
            ::core::primitive::bool::then_some(
              sent_fin && self.tx_buffer.len() + 1 == ack_len,
              (),
            )
          } {
            ::core::option::Option::Some(()) => {
              ack_len -= 1;
              tcp_trace!("received ACK of FIN");
              ack_of_fin = true;
            }
            ::core::option::Option::None => {}
          }

          ack_all = self.remote_last_seq <= ack_number;
        }
        ::core::option::Option::None => {}
      }
    }

    let mut control = repr.control;
    control = control.quash_psh();

    match {
      ::core::primitive::bool::then_some(
        control == TransmissionControlProtocolControl::Fin && window_start < segment_start,
        (),
      )
    } {
      ::core::option::Option::Some(()) => {
        tcp_trace!(
          "ignoring FIN because we don't have full data yet. window_start={} segment_start={}",
          window_start,
          segment_start
        );
        control = TransmissionControlProtocolControl::None;
      }
      ::core::option::Option::None => {}
    }

    match (self.state, control) {
      (State::Listen, TransmissionControlProtocolControl::Rst) => return None,

      (State::SynReceived, TransmissionControlProtocolControl::Rst)
        if self.listen_endpoint.port != 0 =>
      {
        tcp_trace!("received RST");
        self.tuple = None;
        self.set_state(State::Listen);
        return None;
      }

      (_, TransmissionControlProtocolControl::Rst) => {
        tcp_trace!("received RST");
        self.set_state(State::Closed);
        self.tuple = None;
        return None;
      }

      (State::Listen, TransmissionControlProtocolControl::Syn) => {
        tcp_trace!("received SYN");

        if let Some(max_seg_size) = repr.max_seg_size {
          match max_seg_size {
            0 => {}
            _ => {
              self.remote_mss =
                <usize as ::core::convert::From<::core::primitive::u16>>::from(max_seg_size)
                  .max(MIN_REMOTE_MSS);
              self
                .congestion_controller
                .inner_mut()
                .set_mss(self.remote_mss);
            }
          }
        }

        self.tuple = Some(Tuple {
          local: InternetEndpoint::new(ip_repr.dst_addr(), repr.dst_port),
          remote: InternetEndpoint::new(ip_repr.src_addr(), repr.src_port),
        });
        self.local_seq_no = Self::random_seq_no(cx);
        self.remote_seq_no = repr.seq_number + 1;
        self.remote_last_seq = self.local_seq_no;
        self.remote_has_sack = repr.sack_permitted;
        self.remote_win_scale = repr.window_scale;

        match { ::core::primitive::bool::then_some(self.remote_win_scale.is_none(), ()) } {
          ::core::option::Option::Some(()) => {
            self.remote_win_shift = 0;
          }
          ::core::option::Option::None => {}
        }

        match { ::core::primitive::bool::then_some(repr.timestamp.is_none(), ()) } {
          ::core::option::Option::Some(()) => {
            self.tsval_generator = None;
          }
          ::core::option::Option::None => {}
        }

        self.set_state(State::SynReceived);
        self.timer.set_for_idle(cx.now(), self.keep_alive);
      }

      (State::SynReceived, TransmissionControlProtocolControl::None) => {
        self.set_state(State::Established);
      }

      (State::SynReceived, TransmissionControlProtocolControl::Fin) => {
        self.remote_seq_no += 1;
        self.rx_fin_received = true;
        self.set_state(State::CloseWait);
      }

      (State::SynSent, TransmissionControlProtocolControl::Syn) => {
        match { ::core::primitive::bool::then_some(repr.ack_number.is_some(), ()) } {
          ::core::option::Option::Some(()) => {
            tcp_trace!("received SYN|ACK");
          }
          ::core::option::Option::None => {
            tcp_trace!("received SYN");
          }
        }

        if let Some(max_seg_size) = repr.max_seg_size {
          match max_seg_size {
            0 => {}
            _ => {
              self.remote_mss =
                <usize as ::core::convert::From<::core::primitive::u16>>::from(max_seg_size)
                  .max(MIN_REMOTE_MSS);
              self
                .congestion_controller
                .inner_mut()
                .set_mss(self.remote_mss);
            }
          }
        }

        self.remote_seq_no = repr.seq_number + 1;
        self.remote_last_seq = self.local_seq_no + 1;
        self.remote_last_ack = Some(repr.seq_number);
        self.remote_has_sack = repr.sack_permitted;
        self.remote_win_scale = repr.window_scale;

        match { ::core::primitive::bool::then_some(self.remote_win_scale.is_none(), ()) } {
          ::core::option::Option::Some(()) => {
            self.remote_win_shift = 0;
          }
          ::core::option::Option::None => {}
        }

        match { ::core::primitive::bool::then_some(repr.timestamp.is_none(), ()) } {
          ::core::option::Option::Some(()) => {
            self.tsval_generator = None;
          }
          ::core::option::Option::None => {}
        }

        match { ::core::primitive::bool::then_some(repr.ack_number.is_some(), ()) } {
          ::core::option::Option::Some(()) => {
            self.set_state(State::Established);
          }
          ::core::option::Option::None => {
            self.set_state(State::SynReceived);
          }
        }
      }

      (State::Established, TransmissionControlProtocolControl::None) => {}

      (State::Established, TransmissionControlProtocolControl::Fin) => {
        self.remote_seq_no += 1;
        self.rx_fin_received = true;
        self.set_state(State::CloseWait);
      }

      (State::FinWait1, TransmissionControlProtocolControl::None) => {
        match ::core::primitive::bool::then_some(ack_of_fin, ()) {
          ::core::option::Option::Some(()) => {
            self.set_state(State::FinWait2);
          }
          ::core::option::Option::None => {}
        }
      }

      (State::FinWait1, TransmissionControlProtocolControl::Fin) => {
        self.remote_seq_no += 1;
        self.rx_fin_received = true;

        match ::core::primitive::bool::then_some(ack_of_fin, ()) {
          ::core::option::Option::Some(()) => {
            self.set_state(State::TimeWait);
            self.timer.set_for_close(cx.now());
          }
          ::core::option::Option::None => {
            self.set_state(State::Closing);
          }
        }
      }

      (State::FinWait2, TransmissionControlProtocolControl::None) => {}

      (State::FinWait2, TransmissionControlProtocolControl::Fin) => {
        self.remote_seq_no += 1;
        self.rx_fin_received = true;
        self.set_state(State::TimeWait);
        self.timer.set_for_close(cx.now());
      }

      (State::Closing, TransmissionControlProtocolControl::None) => {
        match ::core::primitive::bool::then_some(ack_of_fin, ()) {
          ::core::option::Option::Some(()) => {
            self.set_state(State::TimeWait);
            self.timer.set_for_close(cx.now());
          }
          ::core::option::Option::None => {}
        }
      }

      (State::CloseWait, TransmissionControlProtocolControl::None) => {}

      (State::LastAck, TransmissionControlProtocolControl::None) => {
        match ::core::primitive::bool::then_some(ack_of_fin, ()) {
          ::core::option::Option::Some(()) => {
            self.set_state(State::Closed);
            self.tuple = None;
          }
          ::core::option::Option::None => match ack_len {
            0 => {
              return self.challenge_ack_reply(cx, ip_repr, repr);
            }
            _ => {}
          },
        }
      }

      _ => {
        net_debug!("unexpected packet {}", repr);
        return None;
      }
    }

    self.remote_last_ts = Some(cx.now());

    let scale = match repr.control {
      TransmissionControlProtocolControl::Syn => 0,
      TransmissionControlProtocolControl::None
      | TransmissionControlProtocolControl::Psh
      | TransmissionControlProtocolControl::Fin
      | TransmissionControlProtocolControl::Rst => match self.remote_win_scale {
        ::core::option::Option::Some(option_value) => option_value,
        ::core::option::Option::None => 0,
      },
    };
    let new_remote_win_len =
      <usize as ::core::convert::From<::core::primitive::u16>>::from(repr.window_len)
        << <usize as ::core::convert::From<::core::primitive::u8>>::from(scale);
    let is_window_update = new_remote_win_len != self.remote_win_len;
    self.remote_win_len = new_remote_win_len;

    self
      .congestion_controller
      .inner_mut()
      .set_remote_window(new_remote_win_len);

    match {
      let _explicit_ordering = ::core::cmp::Ord::cmp(
        &::core::convert::identity(ack_len),
        &::core::convert::identity(0),
      );
      _explicit_ordering
    } {
      ::core::cmp::Ordering::Greater => {
        debug_assert!(self.tx_buffer.len() >= ack_len);
        tcp_trace!(
          "tx buffer: dequeueing {} octets (now {})",
          ack_len,
          self.tx_buffer.len() - ack_len
        );
        self.tx_buffer.dequeue_allocated(ack_len);
      }
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal => {}
    }

    if let Some(ack_number) = repr.ack_number {
      match self.local_rx_last_ack {
        Some(last_rx_ack)
          if repr.payload.is_empty()
            && last_rx_ack == ack_number
            && ack_number < self.remote_last_seq
            && !is_window_update =>
        {
          self.local_rx_dup_acks = self.local_rx_dup_acks.saturating_add(1);

          net_debug!(
            "received duplicate ACK for seq {} (duplicate nr {}{})",
            ack_number,
            self.local_rx_dup_acks,
            if self.local_rx_dup_acks == u8::MAX {
              "+"
            } else {
              ""
            }
          );

          match { ::core::primitive::bool::then_some(self.local_rx_dup_acks == 3, ()) } {
            ::core::option::Option::Some(()) => {
              self.timer.set_for_fast_retransmit();
              net_debug!("started fast retransmit");
            }
            ::core::option::Option::None => {}
          }

          let in_flight = self.flight_size();
          self
            .congestion_controller
            .inner_mut()
            .on_dup_ack(cx.now(), self.remote_mss, in_flight);
        }

        ::core::option::Option::None | ::core::option::Option::Some(_) => {
          match { ::core::primitive::bool::then_some(self.local_rx_dup_acks > 0, ()) } {
            ::core::option::Option::Some(()) => {
              self.local_rx_dup_acks = 0;
              net_debug!("reset duplicate ACK count");
            }
            ::core::option::Option::None => {}
          }

          self.local_rx_last_ack = Some(ack_number);

          self.rtte.on_ack(cx.now(), ack_number);
          let new_flight_size = self.flight_size().saturating_sub(ack_len);
          self.congestion_controller.inner_mut().on_ack(
            cx.now(),
            ack_len,
            new_flight_size,
            &self.rtte,
          );
        }
      };

      self.local_seq_no = ack_number;

      match { ::core::primitive::bool::then_some(self.remote_last_seq < self.local_seq_no, ()) } {
        ::core::option::Option::Some(()) => self.remote_last_seq = self.local_seq_no,
        ::core::option::Option::None => {}
      }
    }

    if let Some(timestamp) = repr.timestamp {
      self.last_remote_tsval = timestamp.tsval;
    }

    match self.timer {
      Timer::Retransmit { .. } | Timer::FastRetransmit => {
        match ::core::primitive::bool::then_some(ack_all, ()) {
          ::core::option::Option::Some(()) => {
            self.timer.set_for_idle(cx.now(), self.keep_alive);
          }
          ::core::option::Option::None => match {
            let _explicit_ordering = ::core::cmp::Ord::cmp(
              &::core::convert::identity(ack_len),
              &::core::convert::identity(0),
            );
            _explicit_ordering
          } {
            ::core::cmp::Ordering::Greater => {
              let rto = self.rtte.retransmission_timeout();
              self.timer.set_for_retransmit(cx.now(), rto);
            }
            ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal => {}
          },
        }
      }
      Timer::Idle { .. } => {
        self.timer.set_for_idle(cx.now(), self.keep_alive);
      }
      Timer::ZeroWindowProbe { .. } | Timer::Close { .. } => {}
    }

    match {
      ::core::primitive::bool::then_some(
        self.remote_win_len == 0
          && !self.tx_buffer.is_empty()
          && (self.timer.is_idle() || ack_len > 0),
        (),
      )
    } {
      ::core::option::Option::Some(()) => {
        let delay = self.rtte.retransmission_timeout();
        tcp_trace!("starting zero-window-probe timer for t+{}", delay);
        self.timer.set_for_zero_window_probe(cx.now(), delay);
      }
      ::core::option::Option::None => {}
    }

    match {
      ::core::primitive::bool::then_some(
        self.remote_win_len != 0 && self.timer.is_zero_window_probe(),
        (),
      )
    } {
      ::core::option::Option::Some(()) => {
        tcp_trace!("stopping zero-window-probe timer");
        self.timer.set_for_idle(cx.now(), self.keep_alive);
      }
      ::core::option::Option::None => {}
    }

    let payload_len = payload.len();

    match payload_len {
      0 => {
        return None;
      }
      _ => {}
    }

    let assembler_was_empty = self.assembler.is_empty();

    let Ok(contig_len) = self
      .assembler
      .add_then_remove_front(payload_offset, payload_len)
    else {
      net_debug!(
        "assembler: too many holes to add {} octets at offset {}",
        payload_len,
        payload_offset
      );
      return None;
    };

    tcp_trace!(
      "rx buffer: receiving {} octets at offset {}",
      payload_len,
      payload_offset
    );
    let len_written = self.rx_buffer.write_unallocated(payload_offset, payload);
    debug_assert!(len_written == payload_len);

    match contig_len {
      0 => {}
      _ => {
        tcp_trace!(
          "rx buffer: enqueueing {} octets (now {})",
          contig_len,
          self.rx_buffer.len() + contig_len
        );
        self.rx_buffer.enqueue_unallocated(contig_len);
      }
    }

    match { ::core::primitive::bool::then_some(!self.assembler.is_empty(), ()) } {
      ::core::option::Option::Some(()) => {
        tcp_trace!("assembler: {}", self.assembler);
      }
      ::core::option::Option::None => {}
    }

    if let Some(acknowledgment_delay) = self.acknowledgment_delay
      && self.ack_to_transmit()
    {
      self.ack_delay_timer = match self.ack_delay_timer {
        AckDelayTimer::Idle => {
          tcp_trace!("starting delayed ack timer");
          AckDelayTimer::Waiting(cx.now() + acknowledgment_delay)
        }
        AckDelayTimer::Waiting(_) if self.immediate_ack_to_transmit() => {
          tcp_trace!("delayed ack timer already started, forcing expiry");
          AckDelayTimer::Immediate
        }
        timer @ AckDelayTimer::Waiting(_) => {
          tcp_trace!("waiting until delayed ack timer expires");
          timer
        }
        AckDelayTimer::Immediate => {
          tcp_trace!("delayed ack timer already force-expired");
          AckDelayTimer::Immediate
        }
      };
    }

    match {
      ::core::primitive::bool::then_some(!self.assembler.is_empty() || !assembler_was_empty, ())
    } {
      ::core::option::Option::Some(()) => {
        tcp_trace!("ACKing incoming segment");
        Some(self.ack_reply(ip_repr, repr))
      }
      ::core::option::Option::None => None,
    }
  }

  #[must_use]
  fn timed_out(&self, timestamp: Instant) -> bool {
    match (self.remote_last_ts, self.timeout) {
      (Some(remote_last_ts), Some(timeout)) => timestamp >= remote_last_ts + timeout,
      (_, _) => false,
    }
  }

  fn seq_to_transmit(&self, cx: &mut Context) -> bool {
    match {
      ::core::primitive::bool::then_some(
        self.pending_fast_retransmit && !self.tx_buffer.is_empty(),
        (),
      )
    } {
      ::core::option::Option::Some(()) => {
        return true;
      }
      ::core::option::Option::None => {}
    }

    let ip_header_len = match self.tuple.unwrap().local.addr {
      InternetAddress::InternetProtocolVersion4(_) => crate::wire::IPV4_HEADER_LEN,
      InternetAddress::InternetProtocolVersion6(_) => crate::wire::IPV6_HEADER_LEN,
    };

    let options_len =
      match { ::core::primitive::bool::then_some(self.tsval_generator.is_some(), ()) } {
        ::core::option::Option::Some(()) => 12,
        ::core::option::Option::None => 0,
      };

    let local_mss = cx.internet_packet_size_limit() - ip_header_len - TCP_HEADER_LEN;
    let effective_mss = local_mss.min(self.remote_mss).saturating_sub(options_len);

    let data_in_flight = self.remote_last_seq != self.local_seq_no;

    match {
      ::core::primitive::bool::then_some(
        matches!(self.state, State::SynSent | State::SynReceived) && !data_in_flight,
        (),
      )
    } {
      ::core::option::Option::Some(()) => {
        return true;
      }
      ::core::option::Option::None => {}
    }

    let max_send_seq =
      self.local_seq_no + core::cmp::min(self.remote_win_len, self.tx_buffer.len());

    let capped_send_seq =
      match { ::core::primitive::bool::then_some(max_send_seq >= self.remote_last_seq, ()) } {
        ::core::option::Option::Some(()) => max_send_seq - self.remote_last_seq,
        ::core::option::Option::None => 0,
      };

    let max_send = capped_send_seq.min(self.cwnd_remaining());

    let mut can_send = max_send != 0;

    let can_send_full = max_send >= effective_mss;

    let want_fin = match self.state {
      State::FinWait1 => true,
      State::Closing => true,
      State::LastAck => true,
      State::Closed
      | State::Listen
      | State::SynSent
      | State::SynReceived
      | State::Established
      | State::FinWait2
      | State::CloseWait
      | State::TimeWait => false,
    };

    match {
      ::core::primitive::bool::then_some(
        self.nagle && data_in_flight && !can_send_full && !want_fin,
        (),
      )
    } {
      ::core::option::Option::Some(()) => {
        can_send = false;
      }
      ::core::option::Option::None => {}
    }

    let can_fin = want_fin && self.remote_last_seq == self.local_seq_no + self.tx_buffer.len();

    can_send || can_fin
  }

  #[must_use]
  fn delayed_ack_expired(&self, timestamp: Instant) -> bool {
    match self.ack_delay_timer {
      AckDelayTimer::Idle => true,
      AckDelayTimer::Waiting(t) => t <= timestamp,
      AckDelayTimer::Immediate => true,
    }
  }

  #[must_use]
  fn ack_to_transmit(&self) -> bool {
    if let Some(remote_last_ack) = self.remote_last_ack {
      remote_last_ack < self.remote_seq_no + self.rx_buffer.len()
    } else {
      false
    }
  }

  /// Return whether to send ACK immediately due to the amount of unacknowledged data.
  ///
  /// RFC 9293 states "An ACK SHOULD be generated for at least every second full-sized segment or
  /// 2*RMSS bytes of new data (where RMSS is the MSS specified by the TCP endpoint receiving the
  /// segments to be acknowledged, or the default value if not specified) (SHLD-19)."
  ///
  /// Note that the RFC above only says "at least 2*RMSS bytes", which is not a hard requirement.
  /// In practice, we follow the Linux kernel's empirical value of sending an ACK for every RMSS
  /// byte of new data. For details, see
  /// <https://elixir.bootlin.com/linux/v6.11.4/source/net/internet_protocol_version_4/tcp_input.c#L5747>.
  #[must_use]
  fn immediate_ack_to_transmit(&self) -> bool {
    if let Some(remote_last_ack) = self.remote_last_ack {
      remote_last_ack + self.remote_mss < self.remote_seq_no + self.rx_buffer.len()
    } else {
      false
    }
  }

  /// Return whether we should send ACK immediately due to significant window updates.
  ///
  /// ACKs with significant window updates should be sent immediately to let the sender know that
  /// more data can be sent. According to the Linux kernel implementation, "significant" means
  /// doubling the receive window. The Linux kernel implementation can be found at
  /// <https://elixir.bootlin.com/linux/v6.9.9/source/net/internet_protocol_version_4/transmission_control_protocol.c#L1472>.
  #[must_use]
  fn window_to_update(&self) -> bool {
    match self.state {
      State::SynSent
      | State::SynReceived
      | State::Established
      | State::FinWait1
      | State::FinWait2 => {
        let new_win = self.scaled_window();

        if let Some(last_win) = self.last_scaled_window() {
          new_win > 0 && ::core::primitive::u16::wrapping_div(new_win, 2) >= last_win
        } else {
          false
        }
      }
      State::Closed
      | State::Listen
      | State::CloseWait
      | State::Closing
      | State::LastAck
      | State::TimeWait => false,
    }
  }

  pub(crate) fn dispatch<F, E>(&mut self, cx: &mut Context, emit: F) -> Result<(), E>
  where
    F: FnOnce(
      &mut Context,
      DevicePacketMetadata,
      (
        InternetRepresentation,
        TransmissionControlProtocolRepresentation,
      ),
    ) -> Result<(), E>,
  {
    match { ::core::primitive::bool::then_some(self.tuple.is_none(), ()) } {
      ::core::option::Option::Some(()) => {
        return Ok(());
      }
      ::core::option::Option::None => {}
    }

    let tuple = self.tuple.unwrap();

    match { ::core::primitive::bool::then_some(!cx.has_internet_address(tuple.local.addr), ()) } {
      ::core::option::Option::Some(()) => {
        net_debug!("source IP address no longer available, closing socket");
        self.reset();
        return Ok(());
      }
      ::core::option::Option::None => {}
    }

    match { ::core::primitive::bool::then_some(self.remote_last_ts.is_none(), ()) } {
      ::core::option::Option::Some(()) => {
        self.remote_last_ts = Some(cx.now());
      }
      ::core::option::Option::None => {}
    }

    self
      .congestion_controller
      .inner_mut()
      .pre_transmit(cx.now());

    match { ::core::primitive::bool::then_some(self.timed_out(cx.now()), ()) } {
      ::core::option::Option::Some(()) => {
        net_debug!("timeout exceeded");
        self.set_state(State::Closed);
      }
      ::core::option::Option::None => {
        match { ::core::primitive::bool::then_some(self.timer.should_retransmit(cx.now()), ()) } {
          ::core::option::Option::Some(()) => {
            if let Timer::Retransmit { .. } = self.timer {
              net_debug!("retransmitting after rto");

              let in_flight = self.flight_size();
              self
                .congestion_controller
                .inner_mut()
                .on_rto(cx.now(), in_flight);

              self.remote_last_seq = self.local_seq_no;

              self.rtte.on_rto();
            } else {
              net_debug!("retransmitting for fast-retransmit");

              let in_flight = self.flight_size();
              self
                .congestion_controller
                .inner_mut()
                .on_loss(cx.now(), in_flight);

              self.pending_fast_retransmit = true;
            }

            self.timer.set_for_idle(cx.now(), self.keep_alive);

            self.rtte.on_retransmit();
          }
          ::core::option::Option::None => {}
        }
      }
    }

    match {
      ::core::primitive::bool::then_some(
        matches!(self.state, State::SynReceived) && self.synack_paused,
        (),
      )
    } {
      ::core::option::Option::Some(()) => {
        return Ok(());
      }
      ::core::option::Option::None => {}
    }

    match { ::core::primitive::bool::then_some(self.seq_to_transmit(cx), ()) } {
      ::core::option::Option::Some(()) => {
        tcp_trace!("outgoing segment will send data or flags");
      }
      ::core::option::Option::None => match {
        ::core::primitive::bool::then_some(
          self.ack_to_transmit() && self.delayed_ack_expired(cx.now()),
          (),
        )
      } {
        ::core::option::Option::Some(()) => {
          tcp_trace!("outgoing segment will acknowledge");
        }
        ::core::option::Option::None => {
          match { ::core::primitive::bool::then_some(self.window_to_update(), ()) } {
            ::core::option::Option::Some(()) => {
              tcp_trace!("outgoing segment will update window");
            }
            ::core::option::Option::None => {
              match { ::core::primitive::bool::then_some(self.state == State::Closed, ()) } {
                ::core::option::Option::Some(()) => {
                  tcp_trace!("outgoing segment will abort connection");
                }
                ::core::option::Option::None => match {
                  ::core::primitive::bool::then_some(self.timer.should_keep_alive(cx.now()), ())
                } {
                  ::core::option::Option::Some(()) => {
                    tcp_trace!("keep-alive timer expired");
                  }
                  ::core::option::Option::None => match {
                    ::core::primitive::bool::then_some(
                      self.timer.should_zero_window_probe(cx.now()),
                      (),
                    )
                  } {
                    ::core::option::Option::Some(()) => {
                      tcp_trace!("sending zero-window probe");
                    }
                    ::core::option::Option::None => match {
                      ::core::primitive::bool::then_some(self.timer.should_close(cx.now()), ())
                    } {
                      ::core::option::Option::Some(()) => {
                        tcp_trace!("TIME-WAIT timer expired");
                        self.reset();
                        return Ok(());
                      }
                      ::core::option::Option::None => {
                        return Ok(());
                      }
                    },
                  },
                },
              }
            }
          }
        }
      },
    }

    let mut ip_repr = InternetRepresentation::new(
      tuple.local.addr,
      tuple.remote.addr,
      InternetProtocol::TransmissionControlProtocol,
      0,
      match self.hop_limit {
        ::core::option::Option::Some(option_value) => option_value,
        ::core::option::Option::None => 64,
      },
    );

    let mut repr = TransmissionControlProtocolRepresentation {
      src_port: tuple.local.port,
      dst_port: tuple.remote.port,
      control: TransmissionControlProtocolControl::None,
      seq_number: self.remote_last_seq,
      ack_number: Some(self.remote_seq_no + self.rx_buffer.len()),
      window_len: self.scaled_window(),
      window_scale: None,
      max_seg_size: None,
      sack_permitted: false,
      sack_ranges: [None, None, None],
      timestamp: TransmissionControlProtocolTimestampRepresentation::generate_reply_with_tsval(
        self.tsval_generator,
        self.last_remote_tsval,
      ),
      payload: &[],
    };

    let mut is_zero_window_probe = false;

    let packet_meta = DevicePacketMetadata::default();

    match self.state {
      State::Closed => {
        repr.control = TransmissionControlProtocolControl::Rst;
      }

      State::Listen => return Ok(()),

      State::SynSent | State::SynReceived => {
        repr.control = TransmissionControlProtocolControl::Syn;
        repr.seq_number = self.local_seq_no;

        repr.window_len = u16::try_from(self.rx_buffer.window()).unwrap_or(u16::MAX);

        match { ::core::primitive::bool::then_some(self.state == State::SynSent, ()) } {
          ::core::option::Option::Some(()) => {
            repr.ack_number = None;
            repr.window_scale = Some(self.remote_win_shift);
            repr.sack_permitted = true;
          }
          ::core::option::Option::None => {
            repr.sack_permitted = self.remote_has_sack;
            repr.window_scale = self.remote_win_scale.map(|_| self.remote_win_shift);
          }
        }
      }

      State::Established
      | State::FinWait1
      | State::Closing
      | State::CloseWait
      | State::LastAck => {
        let options_len = repr.header_len() - TCP_HEADER_LEN;
        let local_mss = cx.internet_packet_size_limit() - ip_repr.header_len() - TCP_HEADER_LEN;
        let effective_mss = local_mss.min(self.remote_mss).saturating_sub(options_len);

        let offset =
          match { ::core::primitive::bool::then_some(self.pending_fast_retransmit, ()) } {
            ::core::option::Option::Some(()) => {
              let size = effective_mss.min(self.tx_buffer.len());
              repr.seq_number = self.local_seq_no;
              repr.payload = self.tx_buffer.get_allocated(0, size);

              self.pending_fast_retransmit = false;

              0
            }
            ::core::option::Option::None => {
              let win_right_edge = self.local_seq_no + self.remote_win_len;

              let mut win_limit = match {
                ::core::primitive::bool::then_some(win_right_edge >= self.remote_last_seq, ())
              } {
                ::core::option::Option::Some(()) => win_right_edge - self.remote_last_seq,
                ::core::option::Option::None => 0,
              };

              match {
                ::core::primitive::bool::then_some(
                  win_limit == 0 && self.timer.should_zero_window_probe(cx.now()),
                  (),
                )
              } {
                ::core::option::Option::Some(()) => {
                  win_limit = 1;
                  is_zero_window_probe = true;
                }
                ::core::option::Option::None => {}
              }

              let device_limit = effective_mss;

              let size = match ::core::primitive::bool::then_some(is_zero_window_probe, ()) {
                ::core::option::Option::Some(()) => win_limit.min(device_limit),
                ::core::option::Option::None => {
                  win_limit.min(device_limit).min(self.cwnd_remaining())
                }
              };

              let offset = self.flight_size();
              repr.payload = self.tx_buffer.get_allocated(offset, size);

              offset
            }
          };

        match {
          ::core::primitive::bool::then_some(
            offset + repr.payload.len() == self.tx_buffer.len(),
            (),
          )
        } {
          ::core::option::Option::Some(()) => match self.state {
            State::FinWait1 | State::LastAck | State::Closing => {
              repr.control = TransmissionControlProtocolControl::Fin
            }
            State::Established | State::CloseWait if !repr.payload.is_empty() => {
              repr.control = TransmissionControlProtocolControl::Psh
            }
            State::Closed
            | State::Listen
            | State::SynSent
            | State::SynReceived
            | State::Established
            | State::FinWait2
            | State::CloseWait
            | State::TimeWait => (),
          },
          ::core::option::Option::None => {}
        }
      }

      State::FinWait2 | State::TimeWait => {}
    }

    let is_keep_alive;

    match {
      ::core::primitive::bool::then_some(
        self.timer.should_keep_alive(cx.now()) && repr.is_empty(),
        (),
      )
    } {
      ::core::option::Option::Some(()) => {
        repr.seq_number = repr.seq_number - 1;
        repr.payload = b"\x00";
        is_keep_alive = true;
      }
      ::core::option::Option::None => {
        is_keep_alive = false;
      }
    }

    match ::core::primitive::bool::then_some(is_keep_alive, ()) {
      ::core::option::Option::Some(()) => {
        tcp_trace!("sending a keep-alive");
      }
      ::core::option::Option::None => {
        match { ::core::primitive::bool::then_some(!repr.payload.is_empty(), ()) } {
          ::core::option::Option::Some(()) => {
            tcp_trace!(
              "tx buffer: sending {} octets at offset {}",
              repr.payload.len(),
              self.flight_size()
            );
          }
          ::core::option::Option::None => {}
        }
      }
    }

    match {
      ::core::primitive::bool::then_some(
        repr.control != TransmissionControlProtocolControl::None || repr.payload.is_empty(),
        (),
      )
    } {
      ::core::option::Option::Some(()) => {
        let flags = match (repr.control, repr.ack_number) {
          (TransmissionControlProtocolControl::Syn, None) => "SYN",
          (TransmissionControlProtocolControl::Syn, Some(_)) => "SYN|ACK",
          (TransmissionControlProtocolControl::Fin, Some(_)) => "FIN|ACK",
          (TransmissionControlProtocolControl::Rst, Some(_)) => "RST|ACK",
          (TransmissionControlProtocolControl::Psh, Some(_)) => "PSH|ACK",
          (TransmissionControlProtocolControl::None, Some(_)) => "ACK",
          _ => "<unreachable>",
        };
        tcp_trace!("sending {}", flags);
      }
      ::core::option::Option::None => {}
    }

    match {
      ::core::primitive::bool::then_some(
        repr.control == TransmissionControlProtocolControl::Syn,
        (),
      )
    } {
      ::core::option::Option::Some(()) => {
        let max_segment_size =
          cx.internet_packet_size_limit() - ip_repr.header_len() - TCP_HEADER_LEN;
        repr.max_seg_size = Some(max_segment_size as u16);
      }
      ::core::option::Option::None => {}
    }

    ip_repr.set_payload_len(repr.buffer_len());
    emit(cx, packet_meta, (ip_repr, repr))?;

    self.timer.rewind_keep_alive(cx.now(), self.keep_alive);

    match self.ack_delay_timer {
      AckDelayTimer::Idle => {}
      AckDelayTimer::Waiting(_) => {
        tcp_trace!("stop delayed ack timer")
      }
      AckDelayTimer::Immediate => {
        tcp_trace!("stop delayed ack timer (was force-expired)")
      }
    }

    self.ack_delay_timer = AckDelayTimer::Idle;

    match ::core::primitive::bool::then_some(is_zero_window_probe, ()) {
      ::core::option::Option::Some(()) => {
        self.timer.rewind_zero_window_probe(cx.now());
        return Ok(());
      }
      ::core::option::Option::None => {}
    }

    match ::core::primitive::bool::then_some(is_keep_alive, ()) {
      ::core::option::Option::Some(()) => {
        return Ok(());
      }
      ::core::option::Option::None => {}
    }

    self.remote_last_seq = self
      .remote_last_seq
      .max(repr.seq_number + repr.segment_len());
    self.remote_last_ack = repr.ack_number;
    self.remote_last_win = repr.window_len;

    match { ::core::primitive::bool::then_some(repr.segment_len() > 0, ()) } {
      ::core::option::Option::Some(()) => {
        self
          .rtte
          .on_send(cx.now(), repr.seq_number + repr.segment_len());
        self
          .congestion_controller
          .inner_mut()
          .post_transmit(cx.now(), repr.segment_len());
      }
      ::core::option::Option::None => {}
    }

    match {
      ::core::primitive::bool::then_some(
        repr.segment_len() > 0 && !self.timer.is_retransmit(),
        (),
      )
    } {
      ::core::option::Option::Some(()) => {
        let rto = self.rtte.retransmission_timeout();
        self.timer.set_for_retransmit(cx.now(), rto);
      }
      ::core::option::Option::None => {}
    }

    match { ::core::primitive::bool::then_some(self.state == State::Closed, ()) } {
      ::core::option::Option::Some(()) => {
        self.tuple = None;
      }
      ::core::option::Option::None => {}
    }

    Ok(())
  }

  #[allow(clippy::if_same_then_else)]
  pub(crate) fn poll_at(&self, cx: &mut Context) -> PollAt {
    match { ::core::primitive::bool::then_some(self.tuple.is_none(), ()) } {
      ::core::option::Option::Some(()) => PollAt::Ingress,
      ::core::option::Option::None => match {
        ::core::primitive::bool::then_some(self.remote_last_ts.is_none(), ())
      } {
        ::core::option::Option::Some(()) => PollAt::Now,
        ::core::option::Option::None => match {
          ::core::primitive::bool::then_some(self.state == State::Closed, ())
        } {
          ::core::option::Option::Some(()) => PollAt::Now,
          ::core::option::Option::None => match {
            ::core::primitive::bool::then_some(self.seq_to_transmit(cx), ())
          } {
            ::core::option::Option::Some(()) => PollAt::Now,
            ::core::option::Option::None => match {
              ::core::primitive::bool::then_some(self.window_to_update(), ())
            } {
              ::core::option::Option::Some(()) => PollAt::Now,
              ::core::option::Option::None => {
                let want_ack = self.ack_to_transmit();

                let delayed_ack_poll_at = match (want_ack, self.ack_delay_timer) {
                  (false, _) => PollAt::Ingress,
                  (true, AckDelayTimer::Idle) => PollAt::Now,
                  (true, AckDelayTimer::Waiting(t)) => PollAt::Time(t),
                  (true, AckDelayTimer::Immediate) => PollAt::Now,
                };

                let timeout_poll_at = match (self.remote_last_ts, self.timeout) {
                  (Some(remote_last_ts), Some(timeout)) => PollAt::Time(remote_last_ts + timeout),

                  (_, _) => PollAt::Ingress,
                };

                *[self.timer.poll_at(), timeout_poll_at, delayed_ack_poll_at]
                  .iter()
                  .min()
                  .unwrap_or(&PollAt::Ingress)
              }
            },
          },
        },
      },
    }
  }
}

impl<'a> fmt::Write for Socket<'a> {
  fn write_str(&mut self, slice: &str) -> fmt::Result {
    let slice_2 = slice.as_bytes();

    match {
      ::core::primitive::bool::then_some(self.send_slice(slice_2) == Ok(slice_2.len()), ())
    } {
      ::core::option::Option::Some(()) => Ok(()),
      ::core::option::Option::None => Err(fmt::Error),
    }
  }
}

#[cfg(test)]
mod test {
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

  use crate::wire::InternetProtocolVersion4Address as SelectedAddress;
  use crate::wire::InternetProtocolVersion4Representation as IpvXRepresentation;
  use InternetRepresentation::InternetProtocolVersion4 as InternetRepresentationIpvX;

  const LOCAL_ADDR: SelectedAddress = SelectedAddress::new(192, 168, 1, 1);
  const REMOTE_ADDR: SelectedAddress = SelectedAddress::new(192, 168, 1, 2);
  const OTHER_ADDR: SelectedAddress = SelectedAddress::new(192, 168, 1, 3);

  const BASE_MSS: u16 = 1460;

  const LOCAL_END: InternetEndpoint = InternetEndpoint {
    addr: InternetAddress::InternetProtocolVersion4(LOCAL_ADDR),
    port: LOCAL_PORT,
  };
  const REMOTE_END: InternetEndpoint = InternetEndpoint {
    addr: InternetAddress::InternetProtocolVersion4(REMOTE_ADDR),
    port: REMOTE_PORT,
  };

  const SEND_IP_TEMPL: InternetRepresentation = InternetRepresentationIpvX(IpvXRepresentation {
    src_addr: LOCAL_ADDR,
    dst_addr: REMOTE_ADDR,
    next_header: InternetProtocol::TransmissionControlProtocol,
    payload_len: 20,
    hop_limit: 64,
  });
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
  const _RECV_IP_TEMPL: InternetRepresentation = InternetRepresentationIpvX(IpvXRepresentation {
    src_addr: LOCAL_ADDR,
    dst_addr: REMOTE_ADDR,
    next_header: InternetProtocol::TransmissionControlProtocol,
    payload_len: 20,
    hop_limit: 64,
  });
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
  ) -> Option<TransmissionControlProtocolRepresentation<'static>> {
    socket.cx.set_now(timestamp);

    let ip_repr = InternetRepresentationIpvX(IpvXRepresentation {
      src_addr: REMOTE_ADDR,
      dst_addr: LOCAL_ADDR,
      next_header: InternetProtocol::TransmissionControlProtocol,
      payload_len: repr.buffer_len(),
      hop_limit: 64,
    });
    net_trace!("send: {}", repr);

    assert!(socket.socket.accepts(&mut socket.cx, &ip_repr, repr));

    match socket.socket.process(&mut socket.cx, &ip_repr, repr) {
      Some((_ip_repr, repr)) => {
        net_trace!("receive: {}", repr);
        Some(repr)
      }
      None => None,
    }
  }

  #[track_caller]
  fn receive<F>(socket: &mut TestSocket, timestamp: Instant, mut f: F)
  where
    F: FnMut(Result<TransmissionControlProtocolRepresentation, ()>),
  {
    socket.cx.set_now(timestamp);

    let mut sent = 0;
    let result = socket
      .socket
      .dispatch(&mut socket.cx, |_, _, (ip_repr, tcp_repr)| {
        assert_eq!(
          ip_repr.next_header(),
          InternetProtocol::TransmissionControlProtocol
        );
        assert_eq!(ip_repr.src_addr(), LOCAL_ADDR.into());
        assert_eq!(ip_repr.dst_addr(), REMOTE_ADDR.into());
        assert_eq!(ip_repr.payload_len(), tcp_repr.buffer_len());

        net_trace!("receive: {}", tcp_repr);
        sent += 1;
        Ok(f(Ok(tcp_repr)))
      });

    match result {
      Ok(()) => assert_eq!(sent, 1, "Exactly one packet should be sent"),
      Err(e) => f(Err(e)),
    }
  }

  #[track_caller]
  fn recv_nothing(socket: &mut TestSocket, timestamp: Instant) {
    socket.cx.set_now(timestamp);

    let mut fail = false;
    let result: Result<(), ()> = socket.socket.dispatch(&mut socket.cx, |_, _, _| {
      fail = true;
      Ok(())
    });

    match ::core::primitive::bool::then_some(fail, ()) {
      ::core::option::Option::Some(()) => {
        panic!("Should not send a packet")
      }
      ::core::option::Option::None => {}
    }

    assert_eq!(result, Ok(()))
  }

  #[collapse_debuginfo(yes)]
  macro_rules! send {
        ($socket:ident, $repr:expr) =>
            (send!($socket, time 0, $repr));
        ($socket:ident, $repr:expr, $result:expr) =>
            (send!($socket, time 0, $repr, $result));
        ($socket:ident, time $time:expr, $repr:expr) =>
            (send!($socket, time $time, $repr, None));
        ($socket:ident, time $time:expr, $repr:expr, $result:expr) =>
            (assert_eq!(send(&mut $socket, Instant::from_millis($time), &$repr), $result));
    }

  #[collapse_debuginfo(yes)]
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
            (receive(&mut $socket, Instant::from_millis($time), |result| {

                let result = result.map(|mut repr| {
                    repr.control = repr.control.quash_psh();
                    repr
                });
                assert_eq!(result, $result)
            }));
        ($socket:ident, time $time:expr, $result:expr, exact) =>
            (receive(&mut $socket, Instant::from_millis($time), |repr| assert_eq!(repr, $result)));
    }

  #[collapse_debuginfo(yes)]
  macro_rules! recv_nothing {
        ($socket:ident) => (recv_nothing!($socket, time 0));
        ($socket:ident, time $time:expr) => (recv_nothing(&mut $socket, Instant::from_millis($time)));
    }

  #[collapse_debuginfo(yes)]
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

  #[must_use]
  fn socket() -> TestSocket {
    socket_with_buffer_sizes(64, 64)
  }

  #[must_use]
  fn socket_with_buffer_sizes(tx_len: usize, rx_len: usize) -> TestSocket {
    let (interface, _, _) = crate::tests::setup(crate::device::Medium::Internet);

    let rx_buffer = SocketBuffer::new(vec![0; rx_len]);
    let tx_buffer = SocketBuffer::new(vec![0; tx_len]);
    let mut socket = Socket::new(rx_buffer, tx_buffer);
    socket.set_acknowledgment_delay(None);
    TestSocket {
      socket,
      cx: interface.inner,
    }
  }

  #[must_use]
  fn socket_syn_received_with_buffer_sizes(tx_len: usize, rx_len: usize) -> TestSocket {
    let mut s = socket_with_buffer_sizes(tx_len, rx_len);
    s.state = State::SynReceived;
    s.tuple = Some(TUPLE);
    s.local_seq_no = LOCAL_SEQ;
    s.remote_seq_no = REMOTE_SEQ + 1;
    s.remote_last_seq = LOCAL_SEQ;
    s.remote_win_len = 256;
    s
  }

  #[must_use]
  fn socket_syn_received() -> TestSocket {
    socket_syn_received_with_buffer_sizes(64, 64)
  }

  #[must_use]
  fn socket_syn_sent_with_buffer_sizes(tx_len: usize, rx_len: usize) -> TestSocket {
    let mut s = socket_with_buffer_sizes(tx_len, rx_len);
    s.state = State::SynSent;
    s.tuple = Some(TUPLE);
    s.local_seq_no = LOCAL_SEQ;
    s.remote_last_seq = LOCAL_SEQ;
    s
  }

  #[must_use]
  fn socket_syn_sent() -> TestSocket {
    socket_syn_sent_with_buffer_sizes(64, 64)
  }

  #[must_use]
  fn socket_established_with_buffer_sizes(tx_len: usize, rx_len: usize) -> TestSocket {
    let mut s = socket_syn_received_with_buffer_sizes(tx_len, rx_len);
    s.state = State::Established;
    s.local_seq_no = LOCAL_SEQ + 1;
    s.remote_last_seq = LOCAL_SEQ + 1;
    s.remote_last_ack = Some(REMOTE_SEQ + 1);
    s.remote_last_win = s.scaled_window();
    s
  }

  #[must_use]
  fn socket_established() -> TestSocket {
    socket_established_with_buffer_sizes(64, 64)
  }

  #[must_use]
  fn socket_fin_wait_1() -> TestSocket {
    let mut s = socket_established();
    s.state = State::FinWait1;
    s
  }

  #[must_use]
  fn socket_fin_wait_2() -> TestSocket {
    let mut s = socket_fin_wait_1();
    s.state = State::FinWait2;
    s.local_seq_no = LOCAL_SEQ + 1 + 1;
    s.remote_last_seq = LOCAL_SEQ + 1 + 1;
    s
  }

  #[must_use]
  fn socket_closing() -> TestSocket {
    let mut s = socket_fin_wait_1();
    s.state = State::Closing;
    s.remote_last_seq = LOCAL_SEQ + 1 + 1;
    s.remote_seq_no = REMOTE_SEQ + 1 + 1;
    s.timer = Timer::Retransmit {
      expires_at: Instant::from_millis_const(1000),
    };
    s
  }

  #[must_use]
  fn socket_time_wait(from_closing: bool) -> TestSocket {
    let mut s = socket_fin_wait_2();
    s.state = State::TimeWait;
    s.remote_seq_no = REMOTE_SEQ + 1 + 1;

    match ::core::primitive::bool::then_some(from_closing, ()) {
      ::core::option::Option::Some(()) => {
        s.remote_last_ack = Some(REMOTE_SEQ + 1 + 1);
      }
      ::core::option::Option::None => {}
    }

    s.timer = Timer::Close {
      expires_at: Instant::from_secs(1) + CLOSE_DELAY,
    };
    s
  }

  #[must_use]
  fn socket_close_wait() -> TestSocket {
    let mut s = socket_established();
    s.state = State::CloseWait;
    s.remote_seq_no = REMOTE_SEQ + 1 + 1;
    s.remote_last_ack = Some(REMOTE_SEQ + 1 + 1);
    s
  }

  #[must_use]
  fn socket_last_ack() -> TestSocket {
    let mut s = socket_close_wait();
    s.state = State::LastAck;
    s
  }

  #[must_use]
  fn socket_recved() -> TestSocket {
    let mut s = socket_established();
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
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
    s
  }

  #[test]
  fn test_closed_reject() {
    let mut s = socket();
    assert_eq!(s.state, State::Closed);

    let tcp_repr = TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Syn,
      ..SEND_TEMPL
    };
    assert!(!s.socket.accepts(&mut s.cx, &SEND_IP_TEMPL, &tcp_repr));
  }

  #[test]
  fn test_closed_reject_after_listen() {
    let mut s = socket();
    s.listen(LOCAL_END).unwrap();
    s.close();

    let tcp_repr = TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Syn,
      ..SEND_TEMPL
    };
    assert!(!s.socket.accepts(&mut s.cx, &SEND_IP_TEMPL, &tcp_repr));
  }

  #[test]
  fn test_closed_close() {
    let mut s = socket();
    s.close();
    assert_eq!(s.state, State::Closed);
  }

  #[must_use]
  fn socket_listen() -> TestSocket {
    let mut s = socket();
    s.state = State::Listen;
    s.listen_endpoint = LISTEN_END;
    s
  }

  #[test]
  fn test_listen_sack_option() {
    let mut s = socket_listen();
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Syn,
        seq_number: REMOTE_SEQ,
        ack_number: None,
        sack_permitted: false,
        ..SEND_TEMPL
      }
    );
    assert!(!s.remote_has_sack);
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

    let mut s = socket_listen();
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Syn,
        seq_number: REMOTE_SEQ,
        ack_number: None,
        sack_permitted: true,
        ..SEND_TEMPL
      }
    );
    assert!(s.remote_has_sack);
    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Syn,
        seq_number: LOCAL_SEQ,
        ack_number: Some(REMOTE_SEQ + 1),
        max_seg_size: Some(BASE_MSS),
        sack_permitted: true,
        ..RECV_TEMPL
      }]
    );
  }

  #[test]
  fn test_listen_syn_win_scale_buffers() {
    for (buffer_size, shift_amt) in &[
      (64, 0),
      (128, 0),
      (1024, 0),
      (65535, 0),
      (65536, 1),
      (65537, 1),
      (131071, 1),
      (131072, 2),
      (524287, 3),
      (524288, 4),
      (655350, 4),
      (1048576, 5),
    ] {
      let mut s = socket_with_buffer_sizes(64, *buffer_size);
      s.state = State::Listen;
      s.listen_endpoint = LISTEN_END;
      assert_eq!(s.remote_win_shift, *shift_amt);
      send!(
        s,
        TransmissionControlProtocolRepresentation {
          control: TransmissionControlProtocolControl::Syn,
          seq_number: REMOTE_SEQ,
          ack_number: None,
          window_scale: Some(0),
          ..SEND_TEMPL
        }
      );
      assert_eq!(s.remote_win_shift, *shift_amt);
      receive!(
        s,
        [TransmissionControlProtocolRepresentation {
          control: TransmissionControlProtocolControl::Syn,
          seq_number: LOCAL_SEQ,
          ack_number: Some(REMOTE_SEQ + 1),
          max_seg_size: Some(BASE_MSS),
          window_scale: Some(*shift_amt),
          window_len: u16::try_from(*buffer_size).unwrap_or(u16::MAX),
          ..RECV_TEMPL
        }]
      );
    }
  }

  #[test]
  fn test_listen_syn_tiny_mss_is_clamped() {
    let mut s = socket_listen();
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Syn,
        seq_number: REMOTE_SEQ,
        ack_number: None,
        max_seg_size: Some(10),
        ..SEND_TEMPL
      }
    );
    assert_eq!(s.state, State::SynReceived);
    assert_eq!(s.remote_mss, MIN_REMOTE_MSS);
  }

  #[test]
  fn test_listen_syn_zero_mss_is_ignored() {
    let mut s = socket_listen();
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Syn,
        seq_number: REMOTE_SEQ,
        ack_number: None,
        max_seg_size: Some(0),
        ..SEND_TEMPL
      }
    );
    assert_eq!(s.state, State::SynReceived);
    assert_eq!(s.remote_mss, DEFAULT_MSS);
  }

  #[test]
  fn test_listen_sanity() {
    let mut s = socket();
    s.listen(LOCAL_PORT).unwrap();
    sanity!(s, socket_listen());
  }

  #[test]
  fn test_listen_validation() {
    let mut s = socket();
    assert_eq!(s.listen(0), Err(ListenError::Unaddressable));
  }

  #[test]
  fn test_listen_twice() {
    let mut s = socket();
    assert_eq!(s.listen(80), Ok(()));

    assert_eq!(s.listen(80), Ok(()));
    s.set_state(State::SynReceived);
    assert_eq!(s.listen(80), Err(ListenError::InvalidState));
  }

  #[test]
  fn test_listen_syn() {
    let mut s = socket_listen();
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Syn,
        seq_number: REMOTE_SEQ,
        ack_number: None,
        ..SEND_TEMPL
      }
    );
    sanity!(s, socket_syn_received());
  }

  #[test]
  fn test_listen_syn_reject_ack() {
    let mut s = socket_listen();

    let tcp_repr = TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Syn,
      seq_number: REMOTE_SEQ,
      ack_number: Some(LOCAL_SEQ),
      ..SEND_TEMPL
    };
    assert!(!s.socket.accepts(&mut s.cx, &SEND_IP_TEMPL, &tcp_repr));

    assert_eq!(s.state, State::Listen);
  }

  #[test]
  fn test_listen_rst() {
    let mut s = socket_listen();
    let tcp_repr = TransmissionControlProtocolRepresentation {
      control: TransmissionControlProtocolControl::Rst,
      seq_number: REMOTE_SEQ,
      ack_number: None,
      ..SEND_TEMPL
    };
    assert!(!s.socket.accepts(&mut s.cx, &SEND_IP_TEMPL, &tcp_repr));
    assert_eq!(s.state, State::Listen);
  }

  #[test]
  fn test_listen_close() {
    let mut s = socket_listen();
    s.close();
    assert_eq!(s.state, State::Closed);
  }

  #[test]
  fn test_syn_received_ack() {
    let mut s = socket_syn_received();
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
    assert_eq!(s.state, State::Established);
    sanity!(s, socket_established());
  }

  #[test]
  fn test_syn_paused_ack() {
    let mut s = socket_syn_received();

    s.pause_syn_acknowledgment(true);
    recv_nothing!(s);
    assert_eq!(s.state, State::SynReceived);

    s.pause_syn_acknowledgment(false);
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
    assert_eq!(s.state, State::Established);
  }

  #[test]
  fn test_syn_received_ack_too_low() {
    let mut s = socket_syn_received();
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
        ack_number: Some(LOCAL_SEQ),
        ..SEND_TEMPL
      },
      Some(TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Rst,
        seq_number: LOCAL_SEQ,
        ack_number: None,
        window_len: 0,
        ..RECV_TEMPL
      })
    );
    assert_eq!(s.state, State::SynReceived);
  }

  #[test]
  fn test_syn_received_ack_too_high() {
    let mut s = socket_syn_received();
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
        ack_number: Some(LOCAL_SEQ + 2),
        ..SEND_TEMPL
      },
      Some(TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Rst,
        seq_number: LOCAL_SEQ + 2,
        ack_number: None,
        window_len: 0,
        ..RECV_TEMPL
      })
    );
    assert_eq!(s.state, State::SynReceived);
  }

  #[test]
  fn test_syn_received_fin() {
    let mut s = socket_syn_received();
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
        control: TransmissionControlProtocolControl::Fin,
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
        ..SEND_TEMPL
      }
    );
    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1 + 6 + 1),
        window_len: 58,
        ..RECV_TEMPL
      }]
    );
    assert_eq!(s.state, State::CloseWait);

    let mut s2 = socket_close_wait();
    s2.remote_last_ack = Some(REMOTE_SEQ + 1 + 6 + 1);
    s2.remote_last_win = 58;
    sanity!(s, s2);
  }

  #[test]
  fn test_syn_received_rst() {
    let mut s = socket_syn_received();
    s.listen_endpoint = LISTEN_END;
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
        control: TransmissionControlProtocolControl::Rst,
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ),
        ..SEND_TEMPL
      }
    );
    assert_eq!(s.state, State::Listen);
    assert_eq!(s.listen_endpoint, LISTEN_END);
    assert_eq!(s.tuple, None);
  }

  #[test]
  fn test_syn_received_no_window_scaling() {
    let mut s = socket_listen();
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Syn,
        seq_number: REMOTE_SEQ,
        ack_number: None,
        ..SEND_TEMPL
      }
    );
    assert_eq!(s.state(), State::SynReceived);
    assert_eq!(s.tuple, Some(TUPLE));
    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Syn,
        seq_number: LOCAL_SEQ,
        ack_number: Some(REMOTE_SEQ + 1),
        max_seg_size: Some(BASE_MSS),
        window_scale: None,
        ..RECV_TEMPL
      }]
    );
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ + 1),
        window_scale: None,
        ..SEND_TEMPL
      }
    );
    assert_eq!(s.remote_win_shift, 0);
    assert_eq!(s.remote_win_scale, None);
  }

  #[test]
  fn test_syn_received_window_scaling() {
    for scale in 0..14 {
      let mut s = socket_listen();
      send!(
        s,
        TransmissionControlProtocolRepresentation {
          control: TransmissionControlProtocolControl::Syn,
          seq_number: REMOTE_SEQ,
          ack_number: None,
          window_scale: Some(scale),
          ..SEND_TEMPL
        }
      );
      assert_eq!(s.state(), State::SynReceived);
      assert_eq!(s.tuple, Some(TUPLE));
      receive!(
        s,
        [TransmissionControlProtocolRepresentation {
          control: TransmissionControlProtocolControl::Syn,
          seq_number: LOCAL_SEQ,
          ack_number: Some(REMOTE_SEQ + 1),
          max_seg_size: Some(BASE_MSS),
          window_scale: Some(0),
          ..RECV_TEMPL
        }]
      );
      send!(
        s,
        TransmissionControlProtocolRepresentation {
          seq_number: REMOTE_SEQ + 1,
          ack_number: Some(LOCAL_SEQ + 1),
          window_scale: None,
          ..SEND_TEMPL
        }
      );
      assert_eq!(s.remote_win_scale, Some(scale));
    }
  }

  #[test]
  fn test_syn_received_close() {
    let mut s = socket_syn_received();
    s.close();
    assert_eq!(s.state, State::FinWait1);
  }

  #[test]
  fn test_connect_validation() {
    let mut s = socket();
    assert_eq!(
      s.socket
        .connect(&mut s.cx, REMOTE_END, (SelectedAddress::UNSPECIFIED, 0)),
      Err(ConnectError::Unaddressable)
    );
    assert_eq!(
      s.socket
        .connect(&mut s.cx, REMOTE_END, (SelectedAddress::UNSPECIFIED, 1024)),
      Err(ConnectError::Unaddressable)
    );
    assert_eq!(
      s.socket
        .connect(&mut s.cx, (SelectedAddress::UNSPECIFIED, 0), LOCAL_END),
      Err(ConnectError::Unaddressable)
    );
    s.socket
      .connect(&mut s.cx, REMOTE_END, LOCAL_END)
      .expect("Connect failed with valid parameters");
    assert_eq!(s.tuple, Some(TUPLE));
  }

  #[test]
  fn test_connect() {
    let mut s = socket();
    s.local_seq_no = LOCAL_SEQ;
    s.socket
      .connect(&mut s.cx, REMOTE_END, LOCAL_END.port)
      .unwrap();
    assert_eq!(s.tuple, Some(TUPLE));
    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Syn,
        seq_number: LOCAL_SEQ,
        ack_number: None,
        max_seg_size: Some(BASE_MSS),
        window_scale: Some(0),
        sack_permitted: true,
        ..RECV_TEMPL
      }]
    );
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Syn,
        seq_number: REMOTE_SEQ,
        ack_number: Some(LOCAL_SEQ + 1),
        max_seg_size: Some(BASE_MSS - 80),
        window_scale: Some(0),
        ..SEND_TEMPL
      }
    );
    assert_eq!(s.tuple, Some(TUPLE));
  }

  #[test]
  fn test_connect_synack_tiny_mss_is_clamped() {
    let mut s = socket();
    s.local_seq_no = LOCAL_SEQ;
    s.socket
      .connect(&mut s.cx, REMOTE_END, LOCAL_END.port)
      .unwrap();
    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Syn,
        seq_number: LOCAL_SEQ,
        ack_number: None,
        max_seg_size: Some(BASE_MSS),
        window_scale: Some(0),
        sack_permitted: true,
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
        ..SEND_TEMPL
      }
    );
    assert_eq!(s.state, State::Established);
    assert_eq!(s.remote_mss, MIN_REMOTE_MSS);
  }

  #[test]
  fn test_connect_synack_zero_mss_is_ignored() {
    let mut s = socket();
    s.local_seq_no = LOCAL_SEQ;
    s.socket
      .connect(&mut s.cx, REMOTE_END, LOCAL_END.port)
      .unwrap();
    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Syn,
        seq_number: LOCAL_SEQ,
        ack_number: None,
        max_seg_size: Some(BASE_MSS),
        window_scale: Some(0),
        sack_permitted: true,
        ..RECV_TEMPL
      }]
    );
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Syn,
        seq_number: REMOTE_SEQ,
        ack_number: Some(LOCAL_SEQ + 1),
        max_seg_size: Some(0),
        window_scale: Some(0),
        ..SEND_TEMPL
      }
    );
    assert_eq!(s.state, State::Established);
    assert_eq!(s.remote_mss, DEFAULT_MSS);
  }

  #[test]
  fn test_connect_unspecified_local() {
    let mut s = socket();
    assert_eq!(s.socket.connect(&mut s.cx, REMOTE_END, 80), Ok(()));
  }

  #[test]
  fn test_connect_specified_local() {
    let mut s = socket();
    assert_eq!(
      s.socket.connect(&mut s.cx, REMOTE_END, (REMOTE_ADDR, 80)),
      Ok(())
    );
  }

  #[test]
  fn test_connect_twice() {
    let mut s = socket();
    assert_eq!(s.socket.connect(&mut s.cx, REMOTE_END, 80), Ok(()));
    assert_eq!(
      s.socket.connect(&mut s.cx, REMOTE_END, 80),
      Err(ConnectError::InvalidState)
    );
  }

  #[test]
  fn test_syn_sent_sanity() {
    let mut s = socket();
    s.local_seq_no = LOCAL_SEQ;
    s.socket.connect(&mut s.cx, REMOTE_END, LOCAL_END).unwrap();
    sanity!(s, socket_syn_sent());
  }

  #[test]
  fn test_syn_sent_syn_ack() {
    let mut s = socket_syn_sent();
    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Syn,
        seq_number: LOCAL_SEQ,
        ack_number: None,
        max_seg_size: Some(BASE_MSS),
        window_scale: Some(0),
        sack_permitted: true,
        ..RECV_TEMPL
      }]
    );
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Syn,
        seq_number: REMOTE_SEQ,
        ack_number: Some(LOCAL_SEQ + 1),
        max_seg_size: Some(BASE_MSS - 80),
        window_scale: Some(0),
        ..SEND_TEMPL
      }
    );
    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1),
        ..RECV_TEMPL
      }]
    );
    recv_nothing!(s, time 1000);
    assert_eq!(s.state, State::Established);
    sanity!(s, socket_established());
  }

  #[test]
  fn test_syn_sent_syn_received_ack() {
    let mut s = socket_syn_sent();
    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Syn,
        seq_number: LOCAL_SEQ,
        ack_number: None,
        max_seg_size: Some(BASE_MSS),
        window_scale: Some(0),
        sack_permitted: true,
        ..RECV_TEMPL
      }]
    );

    send!(
      s,
      TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Syn,
        seq_number: REMOTE_SEQ,
        ack_number: None,
        max_seg_size: Some(BASE_MSS - 80),
        window_scale: Some(0),
        ..SEND_TEMPL
      }
    );
    assert_eq!(s.state, State::SynReceived);

    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Syn,
        seq_number: LOCAL_SEQ,
        ack_number: Some(REMOTE_SEQ + 1),
        max_seg_size: Some(BASE_MSS),
        window_scale: Some(0),
        ..RECV_TEMPL
      }]
    );
    recv_nothing!(s);

    receive!(
        s,
        time 1001,
        Ok(TransmissionControlProtocolRepresentation {
            control: TransmissionControlProtocolControl::Syn,
            seq_number: LOCAL_SEQ,
            ack_number: Some(REMOTE_SEQ + 1),
            max_seg_size: Some(BASE_MSS),
            window_scale: Some(0),
            ..RECV_TEMPL
        })
    );

    send!(
      s,
      TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::None,
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ + 1),
        ..SEND_TEMPL
      }
    );
    assert_eq!(s.state, State::Established);
    sanity!(s, socket_established());
  }

  #[test]
  fn test_syn_sent_syn_ack_not_incremented() {
    let mut s = socket_syn_sent();
    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Syn,
        seq_number: LOCAL_SEQ,
        ack_number: None,
        max_seg_size: Some(BASE_MSS),
        window_scale: Some(0),
        sack_permitted: true,
        ..RECV_TEMPL
      }]
    );
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Syn,
        seq_number: REMOTE_SEQ,
        ack_number: Some(LOCAL_SEQ),
        max_seg_size: Some(BASE_MSS - 80),
        window_scale: Some(0),
        ..SEND_TEMPL
      },
      Some(TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Rst,
        seq_number: LOCAL_SEQ,
        ack_number: None,
        window_len: 0,
        ..RECV_TEMPL
      })
    );
    assert_eq!(s.state, State::SynSent);
  }

  #[test]
  fn test_syn_sent_syn_received_rst() {
    let mut s = socket_syn_sent();
    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Syn,
        seq_number: LOCAL_SEQ,
        ack_number: None,
        max_seg_size: Some(BASE_MSS),
        window_scale: Some(0),
        sack_permitted: true,
        ..RECV_TEMPL
      }]
    );

    send!(
      s,
      TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Syn,
        seq_number: REMOTE_SEQ,
        ack_number: None,
        max_seg_size: Some(BASE_MSS - 80),
        window_scale: Some(0),
        ..SEND_TEMPL
      }
    );
    assert_eq!(s.state, State::SynReceived);

    send!(
      s,
      TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Rst,
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ),
        ..SEND_TEMPL
      }
    );
    assert_eq!(s.state, State::Closed);
  }

  #[test]
  fn test_syn_sent_rst() {
    let mut s = socket_syn_sent();
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Rst,
        seq_number: REMOTE_SEQ,
        ack_number: Some(LOCAL_SEQ + 1),
        ..SEND_TEMPL
      }
    );
    assert_eq!(s.state, State::Closed);
  }

  #[test]
  fn test_syn_sent_rst_no_ack() {
    let mut s = socket_syn_sent();
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Rst,
        seq_number: REMOTE_SEQ,
        ack_number: None,
        ..SEND_TEMPL
      }
    );
    assert_eq!(s.state, State::SynSent);
  }

  #[test]
  fn test_syn_sent_rst_bad_ack() {
    let mut s = socket_syn_sent();
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Rst,
        seq_number: REMOTE_SEQ,
        ack_number: Some(TransmissionControlProtocolSeqNumber(1234)),
        ..SEND_TEMPL
      }
    );
    assert_eq!(s.state, State::SynSent);
  }

  #[test]
  fn test_syn_sent_bad_ack() {
    let mut s = socket_syn_sent();
    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Syn,
        seq_number: LOCAL_SEQ,
        ack_number: None,
        max_seg_size: Some(BASE_MSS),
        window_scale: Some(0),
        sack_permitted: true,
        ..RECV_TEMPL
      }]
    );
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::None,
        seq_number: REMOTE_SEQ,
        ack_number: Some(LOCAL_SEQ + 1),
        ..SEND_TEMPL
      }
    );

    receive!(s, []);
    assert_eq!(s.state, State::SynSent);
  }

  #[test]
  fn test_syn_sent_bad_ack_seq_1() {
    let mut s = socket_syn_sent();
    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Syn,
        seq_number: LOCAL_SEQ,
        ack_number: None,
        max_seg_size: Some(BASE_MSS),
        window_scale: Some(0),
        sack_permitted: true,
        ..RECV_TEMPL
      }]
    );
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::None,
        seq_number: REMOTE_SEQ,
        ack_number: Some(LOCAL_SEQ),
        ..SEND_TEMPL
      },
      Some(TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Rst,
        seq_number: LOCAL_SEQ,
        ack_number: None,
        window_len: 0,
        ..RECV_TEMPL
      })
    );

    assert_eq!(s.state, State::SynSent);
  }

  #[test]
  fn test_syn_sent_bad_ack_seq_2() {
    let mut s = socket_syn_sent();
    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Syn,
        seq_number: LOCAL_SEQ,
        ack_number: None,
        max_seg_size: Some(BASE_MSS),
        window_scale: Some(0),
        sack_permitted: true,
        ..RECV_TEMPL
      }]
    );
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::None,
        seq_number: REMOTE_SEQ,
        ack_number: Some(LOCAL_SEQ + 123456),
        ..SEND_TEMPL
      },
      Some(TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Rst,
        seq_number: LOCAL_SEQ + 123456,
        ack_number: None,
        window_len: 0,
        ..RECV_TEMPL
      })
    );

    assert_eq!(s.state, State::SynSent);
  }

  #[test]
  fn test_syn_sent_close() {
    let mut s = socket();
    s.close();
    assert_eq!(s.state, State::Closed);
  }

  #[test]
  fn test_syn_sent_sack_option() {
    let mut s = socket_syn_sent();
    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Syn,
        seq_number: LOCAL_SEQ,
        ack_number: None,
        max_seg_size: Some(BASE_MSS),
        window_scale: Some(0),
        sack_permitted: true,
        ..RECV_TEMPL
      }]
    );
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Syn,
        seq_number: REMOTE_SEQ,
        ack_number: Some(LOCAL_SEQ + 1),
        max_seg_size: Some(BASE_MSS - 80),
        window_scale: Some(0),
        sack_permitted: true,
        ..SEND_TEMPL
      }
    );
    assert!(s.remote_has_sack);

    let mut s = socket_syn_sent();
    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Syn,
        seq_number: LOCAL_SEQ,
        ack_number: None,
        max_seg_size: Some(BASE_MSS),
        window_scale: Some(0),
        sack_permitted: true,
        ..RECV_TEMPL
      }]
    );
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Syn,
        seq_number: REMOTE_SEQ,
        ack_number: Some(LOCAL_SEQ + 1),
        max_seg_size: Some(BASE_MSS - 80),
        window_scale: Some(0),
        sack_permitted: false,
        ..SEND_TEMPL
      }
    );
    assert!(!s.remote_has_sack);
  }

  #[test]
  fn test_syn_sent_win_scale_buffers() {
    for (buffer_size, shift_amt) in &[
      (64, 0),
      (128, 0),
      (1024, 0),
      (65535, 0),
      (65536, 1),
      (65537, 1),
      (131071, 1),
      (131072, 2),
      (524287, 3),
      (524288, 4),
      (655350, 4),
      (1048576, 5),
    ] {
      let mut s = socket_with_buffer_sizes(64, *buffer_size);
      s.local_seq_no = LOCAL_SEQ;
      assert_eq!(s.remote_win_shift, *shift_amt);
      s.socket.connect(&mut s.cx, REMOTE_END, LOCAL_END).unwrap();
      receive!(
        s,
        [TransmissionControlProtocolRepresentation {
          control: TransmissionControlProtocolControl::Syn,
          seq_number: LOCAL_SEQ,
          ack_number: None,
          max_seg_size: Some(BASE_MSS),
          window_scale: Some(*shift_amt),
          window_len: u16::try_from(*buffer_size).unwrap_or(u16::MAX),
          sack_permitted: true,
          ..RECV_TEMPL
        }]
      );
    }
  }

  #[test]
  fn test_syn_sent_syn_ack_no_window_scaling() {
    let mut s = socket_syn_sent_with_buffer_sizes(1048576, 1048576);
    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Syn,
        seq_number: LOCAL_SEQ,
        ack_number: None,
        max_seg_size: Some(BASE_MSS),

        window_len: 65535,
        window_scale: Some(5),
        sack_permitted: true,
        ..RECV_TEMPL
      }]
    );
    assert_eq!(s.remote_win_shift, 5);
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Syn,
        seq_number: REMOTE_SEQ,
        ack_number: Some(LOCAL_SEQ + 1),
        max_seg_size: Some(BASE_MSS - 80),
        window_scale: None,
        window_len: 42,
        ..SEND_TEMPL
      }
    );
    assert_eq!(s.state, State::Established);
    assert_eq!(s.remote_win_shift, 0);
    assert_eq!(s.remote_win_scale, None);
    assert_eq!(s.remote_win_len, 42);
  }

  #[test]
  fn test_syn_sent_syn_ack_window_scaling() {
    let mut s = socket_syn_sent();
    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Syn,
        seq_number: LOCAL_SEQ,
        ack_number: None,
        max_seg_size: Some(BASE_MSS),
        window_scale: Some(0),
        sack_permitted: true,
        ..RECV_TEMPL
      }]
    );
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Syn,
        seq_number: REMOTE_SEQ,
        ack_number: Some(LOCAL_SEQ + 1),
        max_seg_size: Some(BASE_MSS - 80),
        window_scale: Some(7),
        window_len: 42,
        ..SEND_TEMPL
      }
    );
    assert_eq!(s.state, State::Established);
    assert_eq!(s.remote_win_scale, Some(7));

    assert_eq!(s.remote_win_len, 42);
  }

  #[test]
  fn test_established_recv() {
    let mut s = socket_established();
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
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
    assert_eq!(
      s.rx_buffer.dequeue_many(6),
      ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef"))
    );
  }

  #[test]
  fn test_peek_slice() {
    const BUF_SIZE: usize = 10;

    let send_buf = b"0123456";

    let mut s = socket_established_with_buffer_sizes(BUF_SIZE, BUF_SIZE);

    send!(
      s,
      TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ + 1),
        payload: {
          let _explicit_part = &*send_buf;
          let _explicit_slice: &[_] = _explicit_part;
          _explicit_slice
        },
        ..SEND_TEMPL
      }
    );

    let mut peeked_buf = [0u8; BUF_SIZE];
    let actually_peeked = s
      .peek_slice({
        let _explicit_part = &mut peeked_buf;
        let _explicit_slice: &mut [_] = _explicit_part;
        _explicit_slice
      })
      .unwrap();
    let mut recv_buf = [0u8; BUF_SIZE];
    let actually_recvd = s
      .receive_slice({
        let _explicit_part = &mut recv_buf;
        let _explicit_slice: &mut [_] = _explicit_part;
        _explicit_slice
      })
      .unwrap();
    assert_eq!(
      &mut peeked_buf[..actually_peeked],
      &mut recv_buf[..actually_recvd]
    );
  }

  #[test]
  fn test_peek_slice_buffer_wrap() {
    const BUF_SIZE: usize = 10;

    let send_buf = b"0123456789";

    let mut s = socket_established_with_buffer_sizes(BUF_SIZE, BUF_SIZE);

    let _ = s.rx_buffer.enqueue_slice(&send_buf[..8]);
    let _ = s.rx_buffer.dequeue_many(6);
    let _ = s.rx_buffer.enqueue_slice(&send_buf[..5]);

    let mut peeked_buf = [0u8; BUF_SIZE];
    let actually_peeked = s
      .peek_slice({
        let _explicit_part = &mut peeked_buf;
        let _explicit_slice: &mut [_] = _explicit_part;
        _explicit_slice
      })
      .unwrap();
    let mut recv_buf = [0u8; BUF_SIZE];
    let actually_recvd = s
      .receive_slice({
        let _explicit_part = &mut recv_buf;
        let _explicit_slice: &mut [_] = _explicit_part;
        _explicit_slice
      })
      .unwrap();
    assert_eq!(
      &mut peeked_buf[..actually_peeked],
      &mut recv_buf[..actually_recvd]
    );
  }

  #[must_use]
  fn setup_rfc2018_cases() -> (TestSocket, Vec<u8>) {
    let mut s = socket_established_with_buffer_sizes(4000, 4000);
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
      s.receive(|data| {
        assert_eq!(data.len(), 500);
        assert_eq!(data, segment.as_slice());
        (500, ())
      })
      .unwrap();
    }

    assert_eq!(s.remote_last_win, 3500);
    (s, segment)
  }

  #[test]
  fn test_established_rfc2018_cases() {
    let (mut s, segment) = setup_rfc2018_cases();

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
              ::core::primitive::i32::cast_unsigned(REMOTE_SEQ.0) + 1 + 5500,
              ::core::primitive::i32::cast_unsigned(REMOTE_SEQ.0) + 1 + 5500 + offset as u32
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
    let mut s = socket_established();
    s.remote_has_sack = true;
    s.remote_seq_no = TransmissionControlProtocolSeqNumber(-4);
    s.remote_last_ack = Some(TransmissionControlProtocolSeqNumber(-4));

    send!(
      s,
      TransmissionControlProtocolRepresentation {
        seq_number: TransmissionControlProtocolSeqNumber(::core::primitive::i32::wrapping_add(
          -4, 10
        )),
        ack_number: Some(LOCAL_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"AAAAAAAAAA")),
        ..SEND_TEMPL
      },
      Some(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(TransmissionControlProtocolSeqNumber(-4)),
        window_len: 64,
        sack_ranges: [
          Some((
            ::core::primitive::i32::cast_unsigned(::core::primitive::i32::wrapping_add(
              -4_i32, 10
            )),
            ::core::primitive::i32::cast_unsigned(::core::primitive::i32::wrapping_add(
              -4_i32, 20
            )),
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
    let mut s = socket_established();

    assert_eq!(s.rx_buffer.len(), 0);
    s.rx_buffer = SocketBuffer::new(vec![0; 262143]);
    s.assembler = Assembler::new();
    s.remote_win_scale = Some(0);
    s.remote_last_win = 65535;
    s.remote_win_shift = 2;

    let mut segment: Vec<u8> = Vec::with_capacity(1400);

    for _ in 0..100 {
      segment.extend_from_slice(b"abcdefghijklmn")
    }

    assert_eq!(segment.len(), 1400);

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
  fn test_established_send() {
    let mut s = socket_established();

    s.send_slice(b"abcdef").unwrap();
    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
        ..RECV_TEMPL
      }]
    );
    assert_eq!(s.tx_buffer.len(), 6);
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ + 1 + 6),
        ..SEND_TEMPL
      }
    );
    assert_eq!(s.tx_buffer.len(), 0);

    s.send_slice(b"foobar").unwrap();
    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1 + 6,
        ack_number: Some(REMOTE_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"foobar")),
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
    assert_eq!(s.tx_buffer.len(), 0);
  }

  #[test]
  fn test_established_send_no_ack_send() {
    let mut s = socket_established();
    s.set_nagle_enabled(false);
    s.send_slice(b"abcdef").unwrap();
    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
        ..RECV_TEMPL
      }]
    );
    s.send_slice(b"foobar").unwrap();
    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1 + 6,
        ack_number: Some(REMOTE_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"foobar")),
        ..RECV_TEMPL
      }]
    );
  }

  #[test]
  fn test_established_send_buf_gt_win() {
    let mut data = [0; 32];

    for (i, elem) in data.iter_mut().enumerate() {
      *elem = i as u8
    }

    let mut s = socket_established();
    s.remote_win_len = 16;
    s.send_slice({
      let _explicit_part = &data;
      let _explicit_slice: &[_] = _explicit_part;
      _explicit_slice
    })
    .unwrap();
    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1),
        payload: &data[0..16],
        ..RECV_TEMPL
      }]
    );
  }

  #[test]
  fn test_established_send_window_shrink() {
    let mut s = socket_established();

    s.send_slice(b"abcdef").unwrap();
    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
        ..RECV_TEMPL
      }]
    );
    assert_eq!(s.tx_buffer.len(), 6);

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
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"xyzxyz")),
        ..SEND_TEMPL
      }
    );
    assert_eq!(s.tx_buffer.len(), 6);

    println!(
      "local_seq_no={} remote_win_len={} remote_last_seq={}",
      s.local_seq_no, s.remote_win_len, s.remote_last_seq
    );

    s.send_slice(b"foobar").unwrap();
    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1 + 6,
        ack_number: Some(REMOTE_SEQ + 1 + 6),
        window_len: ::core::primitive::u16::wrapping_sub(64, 6),
        ..RECV_TEMPL
      }]
    );
  }

  #[test]
  fn test_established_receive_partially_outside_window() {
    let mut s = socket_established();

    send!(
      s,
      TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abc")),
        ..SEND_TEMPL
      }
    );

    s.receive(|data| {
      assert_eq!(data, b"abc");
      (3, ())
    })
    .unwrap();

    send!(
      s,
      TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
        ..SEND_TEMPL
      }
    );

    s.receive(|data| {
      assert_eq!(data, b"def");
      (3, ())
    })
    .unwrap();
  }

  #[test]
  fn test_established_receive_partially_outside_window_fin() {
    let mut s = socket_established();

    send!(
      s,
      TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abc")),
        ..SEND_TEMPL
      }
    );

    s.receive(|data| {
      assert_eq!(data, b"abc");
      (3, ())
    })
    .unwrap();

    send!(
      s,
      TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ + 1),
        control: TransmissionControlProtocolControl::Fin,
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
        ..SEND_TEMPL
      }
    );

    s.receive(|data| {
      assert_eq!(data, b"def");
      (3, ())
    })
    .unwrap();

    assert_eq!(s.state, State::CloseWait);
  }

  #[test]
  fn test_established_send_wrap() {
    let mut s = socket_established();
    let local_seq_start =
      TransmissionControlProtocolSeqNumber(::core::primitive::i32::wrapping_sub(i32::MAX, 1));
    s.local_seq_no = local_seq_start + 1;
    s.remote_last_seq = local_seq_start + 1;
    s.send_slice(b"abc").unwrap();
    receive!(s, time 1000, Ok(TransmissionControlProtocolRepresentation {
        seq_number: local_seq_start + 1,
        ack_number: Some(REMOTE_SEQ + 1),
        payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"abc")),
        ..RECV_TEMPL
    }));
  }

  #[test]
  fn test_established_no_ack() {
    let mut s = socket_established();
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
    let mut s = socket_established();

    send!(
      s,
      TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(TransmissionControlProtocolSeqNumber(LOCAL_SEQ.0 - 1)),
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
    let mut s = socket_established();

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
  fn test_old_data_ack_not_rate_limited() {
    let mut s = socket_established();
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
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
    })
    .unwrap();

    send!(
        s,
        time 100,
        TransmissionControlProtocolRepresentation {
            seq_number: REMOTE_SEQ + 1,
            ack_number: Some(LOCAL_SEQ + 1),
            payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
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
            payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
            ..SEND_TEMPL
        },
        Some(TransmissionControlProtocolRepresentation {
            seq_number: LOCAL_SEQ + 1,
            ack_number: Some(REMOTE_SEQ + 1 + 6),
            ..RECV_TEMPL
        })
    );
  }

  #[test]
  fn test_bad_seq_rst_dropped_silently() {
    let mut s = socket_established();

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
            payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
            ..SEND_TEMPL
        }
    );
    assert_eq!(s.state, State::Established);
  }

  #[test]
  fn test_bad_seq_syn_with_data_rate_limited() {
    let mut s = socket_established();

    send!(
      s,
      TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Syn,
        seq_number: REMOTE_SEQ + 1 + 256,
        ack_number: Some(LOCAL_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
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
            payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
            ..SEND_TEMPL
        }
    );
    assert_eq!(s.state, State::Established);
  }

  #[test]
  fn test_established_options_reduce_payload_when_local_mss_limited() {
    const EFFECTIVE_MSS: usize = 64;

    let mut s = socket_established();
    s.set_timestamp_generator(Some(|| 1));
    s.remote_mss = EFFECTIVE_MSS;

    s.send_slice(&[0; EFFECTIVE_MSS]).unwrap();
    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1),
        payload: &[0; EFFECTIVE_MSS - 12],
        timestamp: Some(TransmissionControlProtocolTimestampRepresentation::new(
          1, 0
        )),
        ..RECV_TEMPL
      }]
    );
  }

  #[test]
  fn test_established_options_reduce_payload_when_remote_mss_limited() {
    const EFFECTIVE_MSS: usize = BASE_MSS as usize;

    let mut s = socket_established_with_buffer_sizes(EFFECTIVE_MSS, 64);
    s.set_timestamp_generator(Some(|| 1));
    s.remote_mss = 9999;
    s.remote_win_len = 9999;

    s.send_slice(&[0; EFFECTIVE_MSS]).unwrap();
    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1),
        payload: &[0; EFFECTIVE_MSS - 12],
        timestamp: Some(TransmissionControlProtocolTimestampRepresentation::new(
          1, 0
        )),
        ..RECV_TEMPL
      }]
    );
  }

  #[test]
  fn test_established_tiny_mss_with_options_makes_progress() {
    let mut s = socket();
    s.set_timestamp_generator(Some(|| 1));
    s.local_seq_no = LOCAL_SEQ;
    s.socket
      .connect(&mut s.cx, REMOTE_END, LOCAL_END.port)
      .unwrap();
    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Syn,
        seq_number: LOCAL_SEQ,
        ack_number: None,
        max_seg_size: Some(BASE_MSS),
        window_scale: Some(0),
        sack_permitted: true,
        timestamp: Some(TransmissionControlProtocolTimestampRepresentation::new(
          1, 0
        )),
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
        timestamp: Some(TransmissionControlProtocolTimestampRepresentation::new(
          500, 1
        )),
        ..SEND_TEMPL
      }
    );
    assert_eq!(s.state, State::Established);
    assert_eq!(s.remote_mss, MIN_REMOTE_MSS);

    s.send_slice(&[0; 64]).unwrap();
    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1),
        payload: &[0; MIN_REMOTE_MSS - 12],
        timestamp: Some(TransmissionControlProtocolTimestampRepresentation::new(
          1, 500
        )),
        ..RECV_TEMPL
      }]
    );
  }

  #[test]
  fn test_established_fin() {
    let mut s = socket_established();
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
    sanity!(s, socket_close_wait());
  }

  #[test]
  fn test_established_fin_after_missing() {
    let mut s = socket_established();
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Fin,
        seq_number: REMOTE_SEQ + 1 + 6,
        ack_number: Some(LOCAL_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"123456")),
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
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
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
  fn test_established_send_fin() {
    let mut s = socket_established();
    s.send_slice(b"abcdef").unwrap();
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
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
        ..RECV_TEMPL
      }]
    );
  }

  #[test]
  fn test_established_rst() {
    let mut s = socket_established();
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
    let mut s = socket_established();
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
    let mut s = socket_established();
    s.close();
    assert_eq!(s.state, State::FinWait1);
    sanity!(s, socket_fin_wait_1());
  }

  #[test]
  fn test_established_abort() {
    let mut s = socket_established();
    s.abort();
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
    let mut s = socket_established();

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
    let mut s = socket_established();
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
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"a")),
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
    let mut s = socket_fin_wait_1();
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
    sanity!(s, socket_fin_wait_2());
  }

  #[test]
  fn test_fin_wait_1_fin_fin() {
    let mut s = socket_fin_wait_1();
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
    sanity!(s, socket_closing());
  }

  #[test]
  fn test_fin_wait_1_fin_with_data_queued() {
    let mut s = socket_established();
    s.remote_win_len = 6;
    s.send_slice(b"abcdef123456").unwrap();
    s.close();
    receive!(
      s,
      Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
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
  }

  #[test]
  fn test_fin_wait_1_recv() {
    let mut s = socket_fin_wait_1();
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abc")),
        ..SEND_TEMPL
      }
    );
    assert_eq!(s.state, State::FinWait1);
    s.receive(|data| {
      assert_eq!(data, b"abc");
      (3, ())
    })
    .unwrap();
  }

  #[test]
  fn test_fin_wait_1_close() {
    let mut s = socket_fin_wait_1();
    s.close();
    assert_eq!(s.state, State::FinWait1);
  }

  #[test]
  fn test_fin_wait_2_fin() {
    let mut s = socket_fin_wait_2();
    send!(s, time 1_000, TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Fin,
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ + 1 + 1),
        ..SEND_TEMPL
    });
    assert_eq!(s.state, State::TimeWait);
    sanity!(s, socket_time_wait(false));
  }

  #[test]
  fn test_fin_wait_2_recv() {
    let mut s = socket_fin_wait_2();
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ + 1 + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abc")),
        ..SEND_TEMPL
      }
    );
    assert_eq!(s.state, State::FinWait2);
    s.receive(|data| {
      assert_eq!(data, b"abc");
      (3, ())
    })
    .unwrap();
    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1 + 1,
        ack_number: Some(REMOTE_SEQ + 1 + 3),
        ..RECV_TEMPL
      }]
    );
  }

  #[test]
  fn test_fin_wait_2_close() {
    let mut s = socket_fin_wait_2();
    s.close();
    assert_eq!(s.state, State::FinWait2);
  }

  #[test]
  fn test_closing_ack_fin() {
    let mut s = socket_closing();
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
    sanity!(s, socket_time_wait(true));
  }

  #[test]
  fn test_closing_close() {
    let mut s = socket_closing();
    s.close();
    assert_eq!(s.state, State::Closing);
  }

  #[test]
  fn test_time_wait_from_fin_wait_2_ack() {
    let mut s = socket_time_wait(false);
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
    let mut s = socket_time_wait(true);
    receive!(s, []);
  }

  #[test]
  fn test_time_wait_close() {
    let mut s = socket_time_wait(false);
    s.close();
    assert_eq!(s.state, State::TimeWait);
  }

  #[test]
  fn test_time_wait_retransmit() {
    let mut s = socket_time_wait(false);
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
    assert_eq!(
      s.timer,
      Timer::Close {
        expires_at: Instant::from_secs(5) + CLOSE_DELAY
      }
    );
  }

  #[test]
  fn test_time_wait_timeout() {
    let mut s = socket_time_wait(false);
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
  fn test_close_wait_ack() {
    let mut s = socket_close_wait();
    s.send_slice(b"abcdef").unwrap();
    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1 + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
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
  }

  #[test]
  fn test_close_wait_close() {
    let mut s = socket_close_wait();
    s.close();
    assert_eq!(s.state, State::LastAck);
    sanity!(s, socket_last_ack());
  }

  #[test]
  fn test_last_ack_fin_ack() {
    let mut s = socket_last_ack();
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
    let mut s = socket_last_ack();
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
    let mut s = socket_last_ack();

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

    let challenge = send(
      &mut s,
      Instant::from_millis(0),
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
    let mut s = socket_last_ack();

    let _ = s.tx_buffer.enqueue_slice(b"x");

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
    let mut s = socket_last_ack();
    s.close();
    assert_eq!(s.state, State::LastAck);
  }

  #[test]
  fn test_listen() {
    let mut s = socket();
    s.listen(LISTEN_END).unwrap();
    assert_eq!(s.state, State::Listen);
  }

  #[test]
  fn test_three_way_handshake() {
    let mut s = socket_listen();
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Syn,
        seq_number: REMOTE_SEQ,
        ack_number: None,
        ..SEND_TEMPL
      }
    );
    assert_eq!(s.state(), State::SynReceived);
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
    assert_eq!(s.state(), State::Established);
    assert_eq!(s.local_seq_no, LOCAL_SEQ + 1);
    assert_eq!(s.remote_seq_no, REMOTE_SEQ + 1);
  }

  #[test]
  fn test_remote_close() {
    let mut s = socket_established();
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
    s.close();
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
    let mut s = socket_established();
    s.close();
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
    let mut s = socket_established();
    s.close();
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
    let mut s = socket_established();
    s.close();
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
    let mut s = socket_established();
    s.close();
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
  fn test_simultaneous_close_raced_with_data() {
    let mut s = socket_established();
    s.send_slice(b"abcdef").unwrap();
    s.close();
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
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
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
  }

  #[test]
  fn test_fin_with_data() {
    let mut s = socket_established();
    s.send_slice(b"abcdef").unwrap();
    s.close();

    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Fin,
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
        ..RECV_TEMPL
      }]
    )
  }

  #[test]
  fn test_mutual_close_with_data_1() {
    let mut s = socket_established();
    s.send_slice(b"abcdef").unwrap();
    s.close();
    assert_eq!(s.state, State::FinWait1);
    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Fin,
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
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
  }

  #[test]
  fn test_mutual_close_with_data_2() {
    let mut s = socket_established();
    s.send_slice(b"abcdef").unwrap();
    s.close();
    assert_eq!(s.state, State::FinWait1);
    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Fin,
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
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
  }

  #[test]
  fn test_duplicate_seq_ack() {
    let mut s = socket_recved();

    send!(
      s,
      TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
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
  fn test_data_retransmit() {
    let mut s = socket_established();
    s.send_slice(b"abcdef").unwrap();
    receive!(s, time 1000, Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1),
        payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
        ..RECV_TEMPL
    }));
    recv_nothing!(s, time 1050);
    receive!(s, time 2000, Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1),
        payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
        ..RECV_TEMPL
    }));
  }

  #[test]
  fn test_congestion_window_limits_data_in_flight() {
    let mut s = socket_established_with_buffer_sizes(8192, 64);
    s.set_congestion_control(CongestionControl::Reno);
    s.remote_win_len = 65535;
    s.remote_mss = 1024;

    let data = [b'x'; 8192];
    s.send_slice({
      let _explicit_part = &data;
      let _explicit_slice: &[_] = _explicit_part;
      _explicit_slice
    })
    .unwrap();

    receive!(s, time 0, Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1),
        payload: &data[..1024],
        ..RECV_TEMPL
    }));
    receive!(s, time 0, Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1 + 1024,
        ack_number: Some(REMOTE_SEQ + 1),
        payload: &data[..1024],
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
        payload: &data[..1024],
        ..RECV_TEMPL
    }));
  }

  #[test]
  fn test_congestion_window_doesnt_limit_fast_retransmit() {
    let mut s = socket_established_with_buffer_sizes(8192, 64);
    s.set_congestion_control(CongestionControl::Reno);
    s.remote_win_len = 65535;
    s.remote_mss = 1024;

    send!(s, time 0, TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ + 1),
        window_len: 65535,
        ..SEND_TEMPL
    });

    let data = [b'x'; 8192];
    s.send_slice({
      let _explicit_part = &data;
      let _explicit_slice: &[_] = _explicit_part;
      _explicit_slice
    })
    .unwrap();

    receive!(s, time 0, Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1),
        payload: &data[..1024],
        ..RECV_TEMPL
    }));

    receive!(s, time 0, Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1 + 1024,
        ack_number: Some(REMOTE_SEQ + 1),
        payload: &data[..1024],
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
        payload: &data[..1024],
        ..RECV_TEMPL
    }));
  }

  #[test]
  fn test_data_retransmit_bursts() {
    let mut s = socket_established();
    s.remote_mss = 6;
    s.send_slice(b"abcdef012345").unwrap();

    receive!(s, time 0, Ok(TransmissionControlProtocolRepresentation {
            control:    TransmissionControlProtocolControl::None,
            seq_number: LOCAL_SEQ + 1,
            ack_number: Some(REMOTE_SEQ + 1),
            payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
            ..RECV_TEMPL
        }), exact);
    receive!(s, time 0, Ok(TransmissionControlProtocolRepresentation {
            control:    TransmissionControlProtocolControl::Psh,
            seq_number: LOCAL_SEQ + 1 + 6,
            ack_number: Some(REMOTE_SEQ + 1),
            payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"012345")),
            ..RECV_TEMPL
        }), exact);
    recv_nothing!(s, time 0);

    recv_nothing!(s, time 50);

    receive!(s, time 1000, Ok(TransmissionControlProtocolRepresentation {
            control:    TransmissionControlProtocolControl::None,
            seq_number: LOCAL_SEQ + 1,
            ack_number: Some(REMOTE_SEQ + 1),
            payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
            ..RECV_TEMPL
        }), exact);
    receive!(s, time 1500, Ok(TransmissionControlProtocolRepresentation {
            control:    TransmissionControlProtocolControl::Psh,
            seq_number: LOCAL_SEQ + 1 + 6,
            ack_number: Some(REMOTE_SEQ + 1),
            payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"012345")),
            ..RECV_TEMPL
        }), exact);
    recv_nothing!(s, time 1550);
  }

  #[test]
  fn test_data_retransmit_bursts_half_ack() {
    let mut s = socket_established();
    s.remote_mss = 6;
    s.send_slice(b"abcdef012345").unwrap();

    receive!(s, time 0, Ok(TransmissionControlProtocolRepresentation {
            control:    TransmissionControlProtocolControl::None,
            seq_number: LOCAL_SEQ + 1,
            ack_number: Some(REMOTE_SEQ + 1),
            payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
            ..RECV_TEMPL
        }), exact);
    receive!(s, time 0, Ok(TransmissionControlProtocolRepresentation {
            control:    TransmissionControlProtocolControl::Psh,
            seq_number: LOCAL_SEQ + 1 + 6,
            ack_number: Some(REMOTE_SEQ + 1),
            payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"012345")),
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
            payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"012345")),
            ..RECV_TEMPL
        }), exact);

    recv_nothing!(s, time 1550);
  }

  #[test]
  fn test_retransmit_timer_restart_on_partial_ack() {
    let mut s = socket_established();
    s.remote_mss = 6;
    s.send_slice(b"abcdef012345").unwrap();

    receive!(s, time 0, Ok(TransmissionControlProtocolRepresentation {
            control:    TransmissionControlProtocolControl::None,
            seq_number: LOCAL_SEQ + 1,
            ack_number: Some(REMOTE_SEQ + 1),
            payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
            ..RECV_TEMPL
        }), exact);
    receive!(s, time 0, Ok(TransmissionControlProtocolRepresentation {
            control:    TransmissionControlProtocolControl::Psh,
            seq_number: LOCAL_SEQ + 1 + 6,
            ack_number: Some(REMOTE_SEQ + 1),
            payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"012345")),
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
            payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"012345")),
            ..RECV_TEMPL
        }), exact);
  }

  #[test]
  fn test_data_retransmit_bursts_half_ack_close() {
    let mut s = socket_established();
    s.remote_mss = 6;
    s.send_slice(b"abcdef012345").unwrap();
    s.close();

    receive!(s, time 0, Ok(TransmissionControlProtocolRepresentation {
            control:    TransmissionControlProtocolControl::None,
            seq_number: LOCAL_SEQ + 1,
            ack_number: Some(REMOTE_SEQ + 1),
            payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
            ..RECV_TEMPL
        }), exact);
    receive!(s, time 0, Ok(TransmissionControlProtocolRepresentation {
            control:    TransmissionControlProtocolControl::Fin,
            seq_number: LOCAL_SEQ + 1 + 6,
            ack_number: Some(REMOTE_SEQ + 1),
            payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"012345")),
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
            payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"012345")),
            ..RECV_TEMPL
        }), exact);

    recv_nothing!(s, time 1550);
  }

  #[test]
  fn test_send_data_after_syn_ack_retransmit() {
    let mut s = socket_syn_received();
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
    assert_eq!(s.state(), State::Established);
    s.send_slice(b"abcdef").unwrap();

    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
        ..RECV_TEMPL
      }]
    )
  }

  #[test]
  fn test_established_retransmit_for_dup_ack() {
    let mut s = socket_established();

    s.send_slice(b"abc").unwrap();
    receive!(s, time 1000, Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1),
        payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"abc")),
        ..RECV_TEMPL
    }));

    assert_eq!(s.tx_buffer.len(), 3);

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
        payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"abc")),
        ..RECV_TEMPL
    }));
  }

  #[test]
  fn test_established_retransmit_reset_after_ack() {
    let mut s = socket_established();
    s.remote_win_len = 6;
    s.send_slice(b"abcdef").unwrap();
    s.send_slice(b"123456").unwrap();
    s.send_slice(b"ABCDEF").unwrap();
    receive!(s, time 1000, Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1),
        payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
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
        payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"123456")),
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
        payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"ABCDEF")),
        ..RECV_TEMPL
    }));
  }

  #[test]
  fn test_established_queue_during_retransmission() {
    let mut s = socket_established();
    s.remote_mss = 6;
    s.send_slice(b"abcdef123456ABCDEF").unwrap();
    receive!(s, time 1000, Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1),
        payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
        ..RECV_TEMPL
    }));
    receive!(s, time 1005, Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1 + 6,
        ack_number: Some(REMOTE_SEQ + 1),
        payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"123456")),
        ..RECV_TEMPL
    }));
    receive!(s, time 1010, Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1 + 6 + 6,
        ack_number: Some(REMOTE_SEQ + 1),
        payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"ABCDEF")),
        ..RECV_TEMPL
    }));
    receive!(s, time 3000, Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1),
        payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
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
        payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"ABCDEF")),
        ..RECV_TEMPL
    }));
  }

  #[test]
  fn test_close_wait_retransmit_reset_after_ack() {
    let mut s = socket_close_wait();
    s.remote_win_len = 6;
    s.send_slice(b"abcdef").unwrap();
    s.send_slice(b"123456").unwrap();
    s.send_slice(b"ABCDEF").unwrap();
    receive!(s, time 1000, Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1 + 1),
        payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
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
        payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"123456")),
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
        payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"ABCDEF")),
        ..RECV_TEMPL
    }));
  }

  #[test]
  fn test_fin_wait_1_retransmit_reset_after_ack() {
    let mut s = socket_established();
    s.remote_win_len = 6;
    s.send_slice(b"abcdef").unwrap();
    s.send_slice(b"123456").unwrap();
    s.send_slice(b"ABCDEF").unwrap();
    s.close();
    receive!(s, time 1000, Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1),
        payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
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
        payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"123456")),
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
        payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"ABCDEF")),
        ..RECV_TEMPL
    }));
  }

  #[test]
  fn test_fast_retransmit_after_triple_duplicate_ack() {
    let mut s = socket_established();
    s.remote_mss = 3;

    send!(s, time 0, TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ + 1),
        ..SEND_TEMPL
    });

    s.send_slice(b"aaaBBBcccDDDeeeFFF").unwrap();

    receive!(s, time 1000, Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1),
        payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"aaa")),
        ..RECV_TEMPL
    }));

    receive!(s, time 1005, Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1 + 3,
        ack_number: Some(REMOTE_SEQ + 1),
        payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"BBB")),
        ..RECV_TEMPL
    }));
    receive!(s, time 1010, Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1 + ::core::primitive::usize::wrapping_mul(3, 2),
        ack_number: Some(REMOTE_SEQ + 1),
        payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"ccc")),
        ..RECV_TEMPL
    }));
    receive!(s, time 1015, Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1 + ::core::primitive::usize::wrapping_mul(3, 3),
        ack_number: Some(REMOTE_SEQ + 1),
        payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"DDD")),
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
        ack_number: Some(LOCAL_SEQ + 1),
        ..SEND_TEMPL
    });

    receive!(s, time 1100, Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1),
        payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"aaa")),
        ..RECV_TEMPL
    }));

    receive!(s, time 1105, Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1 + ::core::primitive::usize::wrapping_mul(3, 4),
        ack_number: Some(REMOTE_SEQ + 1),
        payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"eee")),
        ..RECV_TEMPL
    }));
    receive!(s, time 1110, Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1 + ::core::primitive::usize::wrapping_mul(3, 5),
        ack_number: Some(REMOTE_SEQ + 1),
        payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"FFF")),
        ..RECV_TEMPL
    }));

    send!(s, time 1120, TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ + 1 + ::core::primitive::usize::wrapping_mul(3, 5)),
        ..SEND_TEMPL
    });
  }

  #[test]
  fn test_fast_retransmit_duplicate_detection_with_data() {
    let mut s = socket_established();

    s.send_slice(b"abc").unwrap();
    receive!(s, time 1000, Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1),
        payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"abc")),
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
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"xxxxxx")),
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
  }

  #[test]
  fn test_fast_retransmit_duplicate_detection_with_window_update() {
    let mut s = socket_established();

    s.send_slice(b"abc").unwrap();
    receive!(s, time 1000, Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1),
        payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"abc")),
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
  }

  #[test]
  fn test_fast_retransmit_duplicate_detection() {
    let mut s = socket_established();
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

    s.send_slice(b"xxxxxxyyyyyywwwwwwzzzzzz").unwrap();

    receive!(s, time 1000, Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1),
        payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"xxxxxx")),
        ..RECV_TEMPL
    }));
    receive!(s, time 1005, Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1 + 6,
        ack_number: Some(REMOTE_SEQ + 1),
        payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"yyyyyy")),
        ..RECV_TEMPL
    }));
    receive!(s, time 1010, Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1 + ::core::primitive::usize::wrapping_mul(6, 2),
        ack_number: Some(REMOTE_SEQ + 1),
        payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"wwwwww")),
        ..RECV_TEMPL
    }));
    receive!(s, time 1015, Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1 + ::core::primitive::usize::wrapping_mul(6, 3),
        ack_number: Some(REMOTE_SEQ + 1),
        payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"zzzzzz")),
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
        ack_number: Some(LOCAL_SEQ + 1 + ::core::primitive::usize::wrapping_mul(6, 3)),
        ..SEND_TEMPL
    });

    assert_eq!(
      s.local_rx_dup_acks, 0,
      "duplicate ACK counter is not reset when receiving ACK which updates send window"
    );

    send!(s, time 1120, TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ + 1 + ::core::primitive::usize::wrapping_mul(6, 4)),
        ..SEND_TEMPL
    });
  }

  #[test]
  fn test_fast_retransmit_dup_acks_counter() {
    let mut s = socket_established();

    s.send_slice(b"abc").unwrap();
    receive!(s, time 0, Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1),
        payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"abc")),
        ..RECV_TEMPL
    }));

    send!(s, time 0, TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ + 1),
        ..SEND_TEMPL
    });

    s.local_rx_dup_acks = ::core::primitive::u8::wrapping_sub(u8::MAX, 1);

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
  }

  #[test]
  fn test_fast_retransmit_zero_window() {
    let mut s = socket_established();

    send!(s, time 1000, TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ + 1),
        ..SEND_TEMPL
    });

    s.send_slice(b"abc").unwrap();

    receive!(s, time 0, Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1),
        payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"abc")),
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
  }

  #[test]
  fn test_retransmit_exponential_backoff() {
    let mut s = socket_established();
    s.send_slice(b"abcdef").unwrap();
    receive!(s, time 0, Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1),
        payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
        ..RECV_TEMPL
    }));

    let expected_retransmission_instant =
      ::core::primitive::u64::cast_signed(s.rtte.retransmission_timeout().total_millis());
    recv_nothing!(s, time expected_retransmission_instant - 1);
    receive!(s, time expected_retransmission_instant, Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1),
        payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
        ..RECV_TEMPL
    }));

    let expected_retransmission_instant = 3 * expected_retransmission_instant;

    recv_nothing!(s, time expected_retransmission_instant - 1);
    receive!(s, time expected_retransmission_instant, Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1),
        payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
        ..RECV_TEMPL
    }));
  }

  #[test]
  fn test_data_retransmit_ack_more_than_expected() {
    let mut s = socket_established();
    s.remote_mss = 6;
    s.send_slice(b"aaaaaabbbbbbcccccc").unwrap();

    receive!(s, time 0, Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1),
        payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"aaaaaa")),
        ..RECV_TEMPL
    }));
    receive!(s, time 0, Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1 + 6,
        ack_number: Some(REMOTE_SEQ + 1),
        payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"bbbbbb")),
        ..RECV_TEMPL
    }));
    receive!(s, time 0, Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1 + 12,
        ack_number: Some(REMOTE_SEQ + 1),
        payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"cccccc")),
        ..RECV_TEMPL
    }));
    recv_nothing!(s, time 0);

    recv_nothing!(s, time 50);

    assert!(s.timer.is_retransmit());
    receive!(s, time 1000, Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1),
        payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"aaaaaa")),
        ..RECV_TEMPL
    }));
    receive!(s, time 1000, Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1 + 6,
        ack_number: Some(REMOTE_SEQ + 1),
        payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"bbbbbb")),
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

    assert!(s.timer.is_retransmit());

    send!(
        s,
        time 3000,
        TransmissionControlProtocolRepresentation {
            seq_number: REMOTE_SEQ + 1,
            ack_number: Some(LOCAL_SEQ + 1 + 18),
            ..SEND_TEMPL
        }
    );

    assert!(!s.timer.is_retransmit());

    assert!(s.tx_buffer.is_empty());
    recv_nothing!(s, time 5000);
  }

  #[test]
  fn test_retransmit_fin() {
    let mut s = socket_established();
    s.close();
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
    let mut s = socket_fin_wait_1();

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

  #[test]
  fn test_maximum_segment_size() {
    let mut s = socket_listen();
    s.tx_buffer = SocketBuffer::new(vec![0; 32767]);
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
    s.send_slice(&[0; 1200][..]).unwrap();
    receive!(
      s,
      Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1),
        payload: &[0; 1000][..],
        ..RECV_TEMPL
      })
    );
  }

  #[test]
  fn test_recv_out_of_recv_win() {
    let mut s = socket_established();
    s.set_acknowledgment_delay(Some(ACK_DELAY_DEFAULT));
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

    s.receive_slice(&mut [0; 1]).unwrap();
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
  }

  #[test]
  fn test_close_wait_no_window_update() {
    let mut s = socket_established();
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
    let mut s = socket_fin_wait_2();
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
  fn test_psh_transmit() {
    let mut s = socket_established();
    s.remote_mss = 6;
    s.send_slice(b"abcdef").unwrap();
    s.send_slice(b"123456").unwrap();
    receive!(s, time 0, Ok(TransmissionControlProtocolRepresentation {
            control:    TransmissionControlProtocolControl::None,
            seq_number: LOCAL_SEQ + 1,
            ack_number: Some(REMOTE_SEQ + 1),
            payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
            ..RECV_TEMPL
        }), exact);
    receive!(s, time 0, Ok(TransmissionControlProtocolRepresentation {
            control:    TransmissionControlProtocolControl::Psh,
            seq_number: LOCAL_SEQ + 1 + 6,
            ack_number: Some(REMOTE_SEQ + 1),
            payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"123456")),
            ..RECV_TEMPL
        }), exact);
  }

  #[test]
  fn test_psh_receive() {
    let mut s = socket_established();
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Psh,
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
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
    let mut s = socket_established();
    s.rx_buffer = SocketBuffer::new(vec![0; 6]);
    s.assembler = Assembler::new();
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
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
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"123456")),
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
    let mut s = socket_established();
    s.rx_buffer = SocketBuffer::new(vec![0; 6]);
    s.assembler = Assembler::new();
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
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
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"123456")),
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
            payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"123456")),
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
    let mut s = socket_established();
    s.rx_buffer = SocketBuffer::new(vec![0; 6]);
    s.assembler = Assembler::new();
    s.acknowledgment_delay = None;

    send!(
      s,
      TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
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
  fn test_zero_window_ack_on_window_growth() {
    let mut s = socket_established();
    s.rx_buffer = SocketBuffer::new(vec![0; 6]);
    s.assembler = Assembler::new();
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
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
      assert_eq!(&buffer[..3], b"abc");
      (3, ())
    })
    .unwrap();
    receive!(s, time 0, Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1 + 6),
        window_len: 3,
        ..RECV_TEMPL
    }));
    recv_nothing!(s, time 0);
    s.receive(|buffer| {
      assert_eq!(buffer, b"def");
      (buffer.len(), ())
    })
    .unwrap();
    receive!(s, time 0, Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1 + 6),
        window_len: 6,
        ..RECV_TEMPL
    }));
  }

  #[test]
  fn test_window_update_with_delay_ack() {
    let mut s = socket_established_with_buffer_sizes(6, 6);
    s.acknowledgment_delay = Some(Duration::from_millis(10));

    send!(
      s,
      TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
        ..SEND_TEMPL
      }
    );

    recv_nothing!(s, time 5);

    s.receive(|buffer| {
      assert_eq!(&buffer[..2], b"ab");
      (2, ())
    })
    .unwrap();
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
      assert_eq!(&buffer[..1], b"c");
      (1, ())
    })
    .unwrap();
    recv_nothing!(s, time 5);

    s.receive(|buffer| {
      assert_eq!(&buffer[..1], b"d");
      (1, ())
    })
    .unwrap();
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
  }

  #[test]
  fn test_fill_peer_window() {
    let mut s = socket_established();
    s.remote_mss = 6;
    s.send_slice(b"abcdef123456!@#$%^").unwrap();
    receive!(
      s,
      [
        TransmissionControlProtocolRepresentation {
          seq_number: LOCAL_SEQ + 1,
          ack_number: Some(REMOTE_SEQ + 1),
          payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
          ..RECV_TEMPL
        },
        TransmissionControlProtocolRepresentation {
          seq_number: LOCAL_SEQ + 1 + 6,
          ack_number: Some(REMOTE_SEQ + 1),
          payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"123456")),
          ..RECV_TEMPL
        },
        TransmissionControlProtocolRepresentation {
          seq_number: LOCAL_SEQ + 1 + 6 + 6,
          ack_number: Some(REMOTE_SEQ + 1),
          payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"!@#$%^")),
          ..RECV_TEMPL
        }
      ]
    );
  }

  #[test]
  fn test_announce_window_after_read() {
    let mut s = socket_established();
    s.rx_buffer = SocketBuffer::new(vec![0; 6]);
    s.assembler = Assembler::new();
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abc")),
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

    assert_eq!(s.remote_last_win, s.rx_buffer.window() as u16);
    s.receive(|buffer| (buffer.len(), ())).unwrap();
    assert!(s.window_to_update());
    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1 + 3),
        window_len: 6,
        ..RECV_TEMPL
      }]
    );
    assert_eq!(s.remote_last_win, s.rx_buffer.window() as u16);

    send!(
      s,
      TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1 + 6,
        ack_number: Some(LOCAL_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"def")),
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
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abc")),
        ..SEND_TEMPL
      },
      Some(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1 + 9),
        window_len: 0,
        ..RECV_TEMPL
      })
    );
    assert_eq!(s.remote_last_win, s.rx_buffer.window() as u16);
    s.receive(|buffer| (buffer.len(), ())).unwrap();
    assert!(s.window_to_update());
  }

  #[test]
  fn test_zero_window_probe_enter_on_win_update() {
    let mut s = socket_established();

    assert!(!s.timer.is_zero_window_probe());

    s.send_slice(b"abcdef123456!@#$%^").unwrap();

    assert!(!s.timer.is_zero_window_probe());

    send!(
      s,
      TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ + 1),
        window_len: 0,
        ..SEND_TEMPL
      }
    );

    assert!(s.timer.is_zero_window_probe());
  }

  #[test]
  fn test_zero_window_probe_enter_on_send() {
    let mut s = socket_established();

    send!(
      s,
      TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ + 1),
        window_len: 0,
        ..SEND_TEMPL
      }
    );

    assert!(!s.timer.is_zero_window_probe());

    s.send_slice(b"abcdef123456!@#$%^").unwrap();

    assert!(s.timer.is_zero_window_probe());
  }

  #[test]
  fn test_zero_window_probe_exit() {
    let mut s = socket_established();

    s.send_slice(b"abcdef123456!@#$%^").unwrap();

    assert!(!s.timer.is_zero_window_probe());

    send!(
      s,
      TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ + 1),
        window_len: 0,
        ..SEND_TEMPL
      }
    );

    assert!(s.timer.is_zero_window_probe());

    send!(
      s,
      TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ + 1),
        window_len: 6,
        ..SEND_TEMPL
      }
    );

    assert!(!s.timer.is_zero_window_probe());
  }

  #[test]
  fn test_zero_window_probe_exit_ack() {
    let mut s = socket_established();

    s.send_slice(b"abcdef123456!@#$%^").unwrap();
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
            payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"a")),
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
            payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"bcdef1")),
            ..RECV_TEMPL
        }]
    );
  }

  #[test]
  fn test_zero_window_probe_not_capped_by_cwnd() {
    let mut s = socket_established_with_buffer_sizes(8192, 64);
    s.set_congestion_control(CongestionControl::Reno);
    s.remote_win_len = 65535;
    s.remote_mss = 1024;

    let data = [b'x'; 4096];
    s.send_slice({
      let _explicit_part = &data;
      let _explicit_slice: &[_] = _explicit_part;
      _explicit_slice
    })
    .unwrap();

    receive!(s, time 0, Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1),
        payload: &data[..1024],
        ..RECV_TEMPL
    }));
    receive!(s, time 0, Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1 + 1024,
        ack_number: Some(REMOTE_SEQ + 1),
        payload: &data[..1024],
        ..RECV_TEMPL
    }));
    recv_nothing!(s, time 0);

    send!(s, time 10, TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ + 1),
        window_len: 0,
        ..SEND_TEMPL
    });

    s.timer
      .set_for_zero_window_probe(Instant::from_millis(10), Duration::from_millis(100));

    receive!(s, time 110, Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1 + 2048,
        ack_number: Some(REMOTE_SEQ + 1),
        payload: &data[..1],
        ..RECV_TEMPL
    }));
  }

  #[test]
  fn test_zero_window_probe_backoff_nack_reply() {
    let mut s = socket_established();
    s.send_slice(b"abcdef123456!@#$%^").unwrap();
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
            payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"a")),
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
            payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"a")),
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
            payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"a")),
            ..RECV_TEMPL
        }]
    );
  }

  #[test]
  fn test_zero_window_probe_backoff_no_reply() {
    let mut s = socket_established();
    s.send_slice(b"abcdef123456!@#$%^").unwrap();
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
            payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"a")),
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
            payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"a")),
            ..RECV_TEMPL
        }]
    );
  }

  #[test]
  fn test_zero_window_probe_shift() {
    let mut s = socket_established();

    s.send_slice(b"abcdef123456!@#$%^").unwrap();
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
            payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"a")),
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
            payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"a")),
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
            payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"b")),
            ..RECV_TEMPL
        }]
    );
  }

  #[test]
  fn test_listen_timeout() {
    let mut s = socket_listen();
    s.set_timeout(Some(Duration::from_millis(100)));
    assert_eq!(s.socket.poll_at(&mut s.cx), PollAt::Ingress);
  }

  #[test]
  fn test_connect_timeout() {
    let mut s = socket();
    s.local_seq_no = LOCAL_SEQ;
    s.socket
      .connect(&mut s.cx, REMOTE_END, LOCAL_END.port)
      .unwrap();
    s.set_timeout(Some(Duration::from_millis(100)));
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
    assert_eq!(
      s.socket.poll_at(&mut s.cx),
      PollAt::Time(Instant::from_millis(250))
    );
    receive!(s, time 250, Ok(TransmissionControlProtocolRepresentation {
        control:    TransmissionControlProtocolControl::Rst,
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(TransmissionControlProtocolSeqNumber(0)),
        window_scale: None,
        ..RECV_TEMPL
    }));
    assert_eq!(s.state, State::Closed);
  }

  #[test]
  fn test_established_timeout() {
    let mut s = socket_established();
    s.set_timeout(Some(Duration::from_millis(2000)));
    recv_nothing!(s, time 250);
    assert_eq!(
      s.socket.poll_at(&mut s.cx),
      PollAt::Time(Instant::from_millis(2250))
    );
    s.send_slice(b"abcdef").unwrap();
    assert_eq!(s.socket.poll_at(&mut s.cx), PollAt::Now);
    receive!(s, time 255, Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1),
        payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
        ..RECV_TEMPL
    }));
    assert_eq!(
      s.socket.poll_at(&mut s.cx),
      PollAt::Time(Instant::from_millis(1255))
    );
    receive!(s, time 1255, Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1),
        payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
        ..RECV_TEMPL
    }));
    assert_eq!(
      s.socket.poll_at(&mut s.cx),
      PollAt::Time(Instant::from_millis(2255))
    );
    receive!(s, time 2255, Ok(TransmissionControlProtocolRepresentation {
        control:    TransmissionControlProtocolControl::Rst,
        seq_number: LOCAL_SEQ + 1 + 6,
        ack_number: Some(REMOTE_SEQ + 1),
        ..RECV_TEMPL
    }));
    assert_eq!(s.state, State::Closed);
  }

  #[test]
  fn test_established_keep_alive_timeout() {
    let mut s = socket_established();
    s.set_keep_alive(Some(Duration::from_millis(50)));
    s.set_timeout(Some(Duration::from_millis(100)));
    receive!(s, time 100, Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ,
        ack_number: Some(REMOTE_SEQ + 1),
        payload:    &[0],
        ..RECV_TEMPL
    }));
    recv_nothing!(s, time 100);
    assert_eq!(
      s.socket.poll_at(&mut s.cx),
      PollAt::Time(Instant::from_millis(150))
    );
    send!(s, time 105, TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ + 1),
        ..SEND_TEMPL
    });
    assert_eq!(
      s.socket.poll_at(&mut s.cx),
      PollAt::Time(Instant::from_millis(155))
    );
    receive!(s, time 155, Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ,
        ack_number: Some(REMOTE_SEQ + 1),
        payload:    &[0],
        ..RECV_TEMPL
    }));
    recv_nothing!(s, time 155);
    assert_eq!(
      s.socket.poll_at(&mut s.cx),
      PollAt::Time(Instant::from_millis(205))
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
    let mut s = socket_fin_wait_1();
    s.set_timeout(Some(Duration::from_millis(1000)));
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
    let mut s = socket_last_ack();
    s.set_timeout(Some(Duration::from_millis(1000)));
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
    let mut s = socket_established();
    s.set_timeout(Some(Duration::from_millis(200)));
    s.remote_last_ts = Some(Instant::from_millis(100));
    s.abort();
    assert_eq!(s.socket.poll_at(&mut s.cx), PollAt::Now);
    receive!(s, time 100, Ok(TransmissionControlProtocolRepresentation {
        control:    TransmissionControlProtocolControl::Rst,
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1),
        ..RECV_TEMPL
    }));
    assert_eq!(s.socket.poll_at(&mut s.cx), PollAt::Ingress);
  }

  #[test]
  fn test_responds_to_keep_alive() {
    let mut s = socket_established();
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
    let mut s = socket_established();
    s.set_keep_alive(Some(Duration::from_millis(100)));

    assert_eq!(s.socket.poll_at(&mut s.cx), PollAt::Now);
    receive!(s, time 0, Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ,
        ack_number: Some(REMOTE_SEQ + 1),
        payload:    &[0],
        ..RECV_TEMPL
    }));

    assert_eq!(
      s.socket.poll_at(&mut s.cx),
      PollAt::Time(Instant::from_millis(100))
    );
    recv_nothing!(s, time 95);
    receive!(s, time 100, Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ,
        ack_number: Some(REMOTE_SEQ + 1),
        payload:    &[0],
        ..RECV_TEMPL
    }));

    assert_eq!(
      s.socket.poll_at(&mut s.cx),
      PollAt::Time(Instant::from_millis(200))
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
      s.socket.poll_at(&mut s.cx),
      PollAt::Time(Instant::from_millis(350))
    );
    recv_nothing!(s, time 345);
    receive!(s, time 350, Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ,
        ack_number: Some(REMOTE_SEQ + 1),
        payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"\x00")),
        ..RECV_TEMPL
    }));
  }

  #[test]
  fn test_set_hop_limit() {
    let mut s = socket_syn_received();

    s.set_hop_limit(Some(0x2a));
    assert_eq!(
      s.socket.dispatch(&mut s.cx, |_, _, (ip_repr, _)| {
        assert_eq!(ip_repr.hop_limit(), 0x2a);
        Ok::<_, ()>(())
      }),
      Ok(())
    );

    s.reset();
    assert_eq!(s.hop_limit(), Some(0x2a));
  }

  #[test]
  #[should_panic(expected = "the time-to-live value of a packet must not be zero")]
  fn test_set_hop_limit_zero() {
    let mut s = socket_syn_received();
    s.set_hop_limit(Some(0));
  }

  #[test]
  fn test_out_of_order() {
    let mut s = socket_established();
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1 + 3,
        ack_number: Some(LOCAL_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"def")),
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
      (buffer.len(), ())
    })
    .unwrap();
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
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
      (buffer.len(), ())
    })
    .unwrap();
  }

  #[test]
  fn test_buffer_wraparound_rx() {
    let mut s = socket_established();
    s.rx_buffer = SocketBuffer::new(vec![0; 6]);
    s.assembler = Assembler::new();
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abc")),
        ..SEND_TEMPL
      }
    );
    s.receive(|buffer| {
      assert_eq!(buffer, b"abc");
      (buffer.len(), ())
    })
    .unwrap();
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1 + 3,
        ack_number: Some(LOCAL_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"defghi")),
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
    assert_eq!(data, ::core::convert::AsRef::<[_]>::as_ref(&*(b"defghi")));
  }

  #[test]
  fn test_buffer_wraparound_tx() {
    let mut s = socket_established();
    s.set_nagle_enabled(false);

    s.tx_buffer = SocketBuffer::new(vec![b'.'; 9]);
    assert_eq!(s.send_slice(b"xxxyyy"), Ok(6));
    assert_eq!(
      s.tx_buffer.dequeue_many(3),
      ::core::convert::AsRef::<[_]>::as_ref(&*(b"xxx"))
    );
    assert_eq!(s.tx_buffer.len(), 3);

    assert_eq!(s.send_slice(b"abcdef"), Ok(6));
    receive!(
      s,
      Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"yyyabc")),
        ..RECV_TEMPL
      })
    );
    receive!(
      s,
      Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1 + 6,
        ack_number: Some(REMOTE_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"def")),
        ..RECV_TEMPL
      })
    );
  }

  #[test]
  fn test_rx_close_fin() {
    let mut s = socket_established();
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Fin,
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abc")),
        ..SEND_TEMPL
      }
    );
    s.receive(|data| {
      assert_eq!(data, b"abc");
      (3, ())
    })
    .unwrap();
    assert_eq!(s.receive(|_| (0, ())), Err(ReceiveError::Finished));
  }

  #[test]
  fn test_rx_close_fin_in_fin_wait_1() {
    let mut s = socket_fin_wait_1();
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Fin,
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abc")),
        ..SEND_TEMPL
      }
    );
    assert_eq!(s.state, State::Closing);
    s.receive(|data| {
      assert_eq!(data, b"abc");
      (3, ())
    })
    .unwrap();
    assert_eq!(s.receive(|_| (0, ())), Err(ReceiveError::Finished));
  }

  #[test]
  fn test_rx_close_fin_in_fin_wait_2() {
    let mut s = socket_fin_wait_2();
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Fin,
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ + 1 + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abc")),
        ..SEND_TEMPL
      }
    );
    assert_eq!(s.state, State::TimeWait);
    s.receive(|data| {
      assert_eq!(data, b"abc");
      (3, ())
    })
    .unwrap();
    assert_eq!(s.receive(|_| (0, ())), Err(ReceiveError::Finished));
  }

  #[test]
  fn test_rx_close_fin_with_hole() {
    let mut s = socket_established();
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abc")),
        ..SEND_TEMPL
      }
    );
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Fin,
        seq_number: REMOTE_SEQ + 1 + 6,
        ack_number: Some(LOCAL_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"ghi")),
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
    })
    .unwrap();
    s.receive(|data| {
      assert_eq!(data, b"");
      (0, ())
    })
    .unwrap();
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
  }

  #[test]
  fn test_rx_close_rst() {
    let mut s = socket_established();
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abc")),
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
    })
    .unwrap();
    assert_eq!(s.receive(|_| (0, ())), Err(ReceiveError::InvalidState));
  }

  #[test]
  fn test_rx_close_rst_with_hole() {
    let mut s = socket_established();
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abc")),
        ..SEND_TEMPL
      }
    );
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1 + 6,
        ack_number: Some(LOCAL_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"ghi")),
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
    })
    .unwrap();
    assert_eq!(s.receive(|_| (0, ())), Err(ReceiveError::InvalidState));
  }

  #[test]
  fn test_delayed_ack() {
    let mut s = socket_established();
    s.set_acknowledgment_delay(Some(ACK_DELAY_DEFAULT));
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abc")),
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
  fn test_delayed_ack_win() {
    let mut s = socket_established();
    s.set_acknowledgment_delay(Some(ACK_DELAY_DEFAULT));
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abc")),
        ..SEND_TEMPL
      }
    );

    s.receive(|data| {
      assert_eq!(data, b"abc");
      (3, ())
    })
    .unwrap();

    recv_nothing!(s);

    receive!(s, time 11, Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1 + 3),
        ..RECV_TEMPL
    }));
  }

  #[test]
  fn test_delayed_ack_reply() {
    let mut s = socket_established();
    s.set_acknowledgment_delay(Some(ACK_DELAY_DEFAULT));
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abc")),
        ..SEND_TEMPL
      }
    );

    s.receive(|data| {
      assert_eq!(data, b"abc");
      (3, ())
    })
    .unwrap();

    s.send_slice(::core::convert::AsRef::<[_]>::as_ref(&*(b"xyz")))
      .unwrap();

    receive!(
      s,
      Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1 + 3),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"xyz")),
        ..RECV_TEMPL
      })
    );
  }

  #[test]
  fn test_delayed_ack_every_rmss() {
    let mut s = socket_established_with_buffer_sizes(DEFAULT_MSS * 2, DEFAULT_MSS * 2);
    s.set_acknowledgment_delay(Some(ACK_DELAY_DEFAULT));
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ + 1),
        payload: &[0; DEFAULT_MSS - 1],
        ..SEND_TEMPL
      }
    );

    recv_nothing!(s);

    send!(
      s,
      TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1 + (DEFAULT_MSS - 1),
        ack_number: Some(LOCAL_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"a")),
        ..SEND_TEMPL
      }
    );

    recv_nothing!(s);

    send!(
      s,
      TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1 + DEFAULT_MSS,
        ack_number: Some(LOCAL_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"a")),
        ..SEND_TEMPL
      }
    );

    receive!(
      s,
      Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1 + (DEFAULT_MSS + 1)),
        window_len: (DEFAULT_MSS - 1) as u16,
        ..RECV_TEMPL
      })
    );
  }

  #[test]
  fn test_delayed_ack_every_rmss_or_more() {
    let mut s = socket_established_with_buffer_sizes(DEFAULT_MSS * 2, DEFAULT_MSS * 2);
    s.set_acknowledgment_delay(Some(ACK_DELAY_DEFAULT));
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ + 1),
        payload: &[0; DEFAULT_MSS],
        ..SEND_TEMPL
      }
    );

    recv_nothing!(s);

    send!(
      s,
      TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1 + DEFAULT_MSS,
        ack_number: Some(LOCAL_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"a")),
        ..SEND_TEMPL
      }
    );

    send!(
      s,
      TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1 + (DEFAULT_MSS + 1),
        ack_number: Some(LOCAL_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"b")),
        ..SEND_TEMPL
      }
    );

    receive!(
      s,
      Ok(TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1 + (DEFAULT_MSS + 2)),
        window_len: (DEFAULT_MSS - 2) as u16,
        ..RECV_TEMPL
      })
    );
  }

  #[test]
  fn test_nagle() {
    let mut s = socket_established();
    s.remote_mss = 6;

    s.send_slice(b"abcdef").unwrap();
    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
        ..RECV_TEMPL
      }]
    );

    s.send_slice(b"foobar").unwrap();
    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1 + 6,
        ack_number: Some(REMOTE_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"foobar")),
        ..RECV_TEMPL
      }]
    );

    s.send_slice(b"aaabbbccc").unwrap();

    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1 + 6 + 6,
        ack_number: Some(REMOTE_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"aaabbb")),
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
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"ccc")),
        ..RECV_TEMPL
      }]
    );
  }

  #[test]
  fn test_nagle_works_with_reduced_payload_from_options() {
    const EFFECTIVE_MSS: usize = 64;

    let mut s = socket_established_with_buffer_sizes(256, 64);
    s.set_nagle_enabled(true);
    s.set_timestamp_generator(Some(|| 1));
    s.remote_mss = EFFECTIVE_MSS;

    s.send_slice(b"abcdef").unwrap();
    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
        timestamp: Some(TransmissionControlProtocolTimestampRepresentation::new(
          1, 0
        )),
        ..RECV_TEMPL
      }]
    );

    s.send_slice(&[0; EFFECTIVE_MSS - 12]).unwrap();
    receive!(
        s,
        time 0,
        [TransmissionControlProtocolRepresentation {
            seq_number: LOCAL_SEQ + 1 + 6,
            ack_number: Some(REMOTE_SEQ + 1),
            payload: &[0; EFFECTIVE_MSS - 12],
            timestamp: Some(TransmissionControlProtocolTimestampRepresentation::new(1, 0)),
            ..RECV_TEMPL
        }]
    );
  }

  #[test]
  fn test_final_packet_in_stream_doesnt_wait_for_nagle() {
    let mut s = socket_established();
    s.remote_mss = 6;
    s.send_slice(b"abcdef0").unwrap();
    s.socket.close();

    receive!(s, time 0, Ok(TransmissionControlProtocolRepresentation {
            control:    TransmissionControlProtocolControl::None,
            seq_number: LOCAL_SEQ + 1,
            ack_number: Some(REMOTE_SEQ + 1),
            payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
            ..RECV_TEMPL
        }), exact);
    receive!(s, time 0, Ok(TransmissionControlProtocolRepresentation {
            control:    TransmissionControlProtocolControl::Fin,
            seq_number: LOCAL_SEQ + 1 + 6,
            ack_number: Some(REMOTE_SEQ + 1),
            payload:    ::core::convert::AsRef::<[_]>::as_ref(&*(b"0")),
            ..RECV_TEMPL
        }), exact);
  }

  #[test]
  fn test_doesnt_accept_wrong_port() {
    let mut s = socket_established();
    s.rx_buffer = SocketBuffer::new(vec![0; 6]);
    s.assembler = Assembler::new();

    let tcp_repr = TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      dst_port: LOCAL_PORT + 1,
      ..SEND_TEMPL
    };
    assert!(!s.socket.accepts(&mut s.cx, &SEND_IP_TEMPL, &tcp_repr));

    let tcp_repr = TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      src_port: REMOTE_PORT + 1,
      ..SEND_TEMPL
    };
    assert!(!s.socket.accepts(&mut s.cx, &SEND_IP_TEMPL, &tcp_repr));
  }

  #[test]
  fn test_doesnt_accept_wrong_ip() {
    let mut s = socket_established();

    let tcp_repr = TransmissionControlProtocolRepresentation {
      seq_number: REMOTE_SEQ + 1,
      ack_number: Some(LOCAL_SEQ + 1),
      payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
      ..SEND_TEMPL
    };

    let ip_repr = InternetRepresentationIpvX(IpvXRepresentation {
      src_addr: REMOTE_ADDR,
      dst_addr: LOCAL_ADDR,
      next_header: InternetProtocol::TransmissionControlProtocol,
      payload_len: tcp_repr.buffer_len(),
      hop_limit: 64,
    });
    assert!(s.socket.accepts(&mut s.cx, &ip_repr, &tcp_repr));

    let ip_repr_wrong_src = InternetRepresentationIpvX(IpvXRepresentation {
      src_addr: OTHER_ADDR,
      dst_addr: LOCAL_ADDR,
      next_header: InternetProtocol::TransmissionControlProtocol,
      payload_len: tcp_repr.buffer_len(),
      hop_limit: 64,
    });
    assert!(!s.socket.accepts(&mut s.cx, &ip_repr_wrong_src, &tcp_repr));

    let ip_repr_wrong_dst = InternetRepresentationIpvX(IpvXRepresentation {
      src_addr: REMOTE_ADDR,
      dst_addr: OTHER_ADDR,
      next_header: InternetProtocol::TransmissionControlProtocol,
      payload_len: tcp_repr.buffer_len(),
      hop_limit: 64,
    });
    assert!(!s.socket.accepts(&mut s.cx, &ip_repr_wrong_dst, &tcp_repr));
  }

  #[test]
  fn test_timer_retransmit() {
    const RTO: Duration = Duration::from_millis(100);
    let mut r = Timer::new();
    assert!(!r.should_retransmit(Instant::from_secs(1)));
    r.set_for_retransmit(Instant::from_millis(1000), RTO);
    assert!(!r.should_retransmit(Instant::from_millis(1000)));
    assert!(!r.should_retransmit(Instant::from_millis(1050)));
    assert!(r.should_retransmit(Instant::from_millis(1101)));
    r.set_for_retransmit(Instant::from_millis(1101), RTO);
    assert!(!r.should_retransmit(Instant::from_millis(1101)));
    assert!(!r.should_retransmit(Instant::from_millis(1150)));
    assert!(!r.should_retransmit(Instant::from_millis(1200)));
    assert!(r.should_retransmit(Instant::from_millis(1301)));
    r.set_for_idle(Instant::from_millis(1301), None);
    assert!(!r.should_retransmit(Instant::from_millis(1350)));
  }

  #[test]
  fn test_rtt_estimator() {
    let mut r = RoundTripTimeEstimator::default();

    let rtos = &[
      6000, 5000, 4252, 3692, 3272, 2956, 2720, 2540, 2408, 2308, 2232, 2176, 2132, 2100, 2076,
      2060, 2048, 2036, 2028, 2024, 2020, 2016, 2012, 2012,
    ];

    for &rto in rtos {
      r.sample(2000);
      assert_eq!(r.retransmission_timeout(), Duration::from_millis(rto));
    }
  }

  #[test]
  fn test_set_get_congestion_control() {
    let mut s = socket_established();

    {
      s.set_congestion_control(CongestionControl::Reno);
      assert_eq!(s.congestion_control(), CongestionControl::Reno);
    }

    s.set_congestion_control(CongestionControl::None);
    assert_eq!(s.congestion_control(), CongestionControl::None);
  }

  #[test]
  fn test_tsval_established_connection() {
    let mut s = socket_established();
    s.set_timestamp_generator(Some(|| 1));

    assert!(s.timestamp_enabled());

    s.send_slice(b"abcdef").unwrap();
    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
        timestamp: Some(TransmissionControlProtocolTimestampRepresentation::new(
          1, 0
        )),
        ..RECV_TEMPL
      }]
    );
    assert_eq!(s.tx_buffer.len(), 6);
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        seq_number: REMOTE_SEQ + 1,
        ack_number: Some(LOCAL_SEQ + 1 + 6),
        timestamp: Some(TransmissionControlProtocolTimestampRepresentation::new(
          500, 1
        )),
        ..SEND_TEMPL
      }
    );
    assert_eq!(s.tx_buffer.len(), 0);

    s.send_slice(b"foobar").unwrap();
    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1 + 6,
        ack_number: Some(REMOTE_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"foobar")),
        timestamp: Some(TransmissionControlProtocolTimestampRepresentation::new(
          1, 500
        )),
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
    assert_eq!(s.tx_buffer.len(), 0);
  }

  #[test]
  fn test_tsval_disabled_in_remote_client() {
    let mut s = socket_listen();
    s.set_timestamp_generator(Some(|| 1));
    assert!(s.timestamp_enabled());
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Syn,
        seq_number: REMOTE_SEQ,
        ack_number: None,
        ..SEND_TEMPL
      }
    );
    assert_eq!(s.state(), State::SynReceived);
    assert_eq!(s.tuple, Some(TUPLE));
    assert!(!s.timestamp_enabled());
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
    assert_eq!(s.state(), State::Established);
    assert_eq!(s.local_seq_no, LOCAL_SEQ + 1);
    assert_eq!(s.remote_seq_no, REMOTE_SEQ + 1);
  }

  #[test]
  fn test_tsval_disabled_in_local_server() {
    let mut s = socket_listen();

    assert!(!s.timestamp_enabled());
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Syn,
        seq_number: REMOTE_SEQ,
        ack_number: None,
        timestamp: Some(TransmissionControlProtocolTimestampRepresentation::new(
          500, 0
        )),
        ..SEND_TEMPL
      }
    );
    assert_eq!(s.state(), State::SynReceived);
    assert_eq!(s.tuple, Some(TUPLE));
    assert!(!s.timestamp_enabled());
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
    assert_eq!(s.state(), State::Established);
    assert_eq!(s.local_seq_no, LOCAL_SEQ + 1);
    assert_eq!(s.remote_seq_no, REMOTE_SEQ + 1);
  }

  #[test]
  fn test_tsval_disabled_in_remote_server() {
    let mut s = socket();
    s.set_timestamp_generator(Some(|| 1));
    assert!(s.timestamp_enabled());
    s.local_seq_no = LOCAL_SEQ;
    s.socket
      .connect(&mut s.cx, REMOTE_END, LOCAL_END.port)
      .unwrap();
    assert_eq!(s.tuple, Some(TUPLE));
    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Syn,
        seq_number: LOCAL_SEQ,
        ack_number: None,
        max_seg_size: Some(BASE_MSS),
        window_scale: Some(0),
        sack_permitted: true,
        timestamp: Some(TransmissionControlProtocolTimestampRepresentation::new(
          1, 0
        )),
        ..RECV_TEMPL
      }]
    );
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Syn,
        seq_number: REMOTE_SEQ,
        ack_number: Some(LOCAL_SEQ + 1),
        max_seg_size: Some(BASE_MSS - 80),
        window_scale: Some(0),
        timestamp: None,
        ..SEND_TEMPL
      }
    );
    assert!(!s.timestamp_enabled());
    s.send_slice(b"abcdef").unwrap();
    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
        timestamp: None,
        ..RECV_TEMPL
      }]
    );
  }

  #[test]
  fn test_tsval_disabled_in_local_client() {
    let mut s = socket();

    assert!(!s.timestamp_enabled());
    s.local_seq_no = LOCAL_SEQ;
    s.socket
      .connect(&mut s.cx, REMOTE_END, LOCAL_END.port)
      .unwrap();
    assert_eq!(s.tuple, Some(TUPLE));
    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Syn,
        seq_number: LOCAL_SEQ,
        ack_number: None,
        max_seg_size: Some(BASE_MSS),
        window_scale: Some(0),
        sack_permitted: true,
        ..RECV_TEMPL
      }]
    );
    send!(
      s,
      TransmissionControlProtocolRepresentation {
        control: TransmissionControlProtocolControl::Syn,
        seq_number: REMOTE_SEQ,
        ack_number: Some(LOCAL_SEQ + 1),
        max_seg_size: Some(BASE_MSS - 80),
        window_scale: Some(0),
        timestamp: Some(TransmissionControlProtocolTimestampRepresentation::new(
          500, 0
        )),
        ..SEND_TEMPL
      }
    );
    assert!(!s.timestamp_enabled());
    s.send_slice(b"abcdef").unwrap();
    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abcdef")),
        timestamp: None,
        ..RECV_TEMPL
      }]
    );
  }

  #[test]
  fn test_established_close_on_src_ip_change() {
    let mut s = socket_established();

    s.send_slice(b"abc").unwrap();
    receive!(
      s,
      [TransmissionControlProtocolRepresentation {
        seq_number: LOCAL_SEQ + 1,
        ack_number: Some(REMOTE_SEQ + 1),
        payload: ::core::convert::AsRef::<[_]>::as_ref(&*(b"abc")),
        ..RECV_TEMPL
      }]
    );

    let mut new_addrs = console_core_fixed_capacity_vectors::FixedVec::<
      InternetSubnet,
      INTERFACE_ADDRESS_CAPACITY,
    >::new();
    new_addrs
      .try_push(InternetSubnet::new(OTHER_ADDR.into(), 24))
      .unwrap();
    s.cx.set_ip_addrs(new_addrs);

    s.send_slice(b"def").unwrap();
    recv_nothing!(s);
    assert_eq!(s.state, State::Closed);
  }
}
