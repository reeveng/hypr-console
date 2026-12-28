use crate::storage::BufferRegion;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use core::fmt;
use core::fmt::Display;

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

mod receive;
mod transmit;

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

pub type SocketBuffer<'a> = RingBuffer<'a, u8>;

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum State {
  Closed,
  PassiveOpen,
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
      State::PassiveOpen => write!(f, "LISTEN"),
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

const RTTE_INITIAL_RTO: u32 = 1000;

const RTTE_MIN_MARGIN: u32 = 5;

const RTTE_K: u32 = 4;

const RTTE_MIN_RTO: u32 = 1000;

const RTTE_MAX_RTO: u32 = 60_000;

#[derive(Debug, Clone, Copy)]
struct Measurement {
  smoothed: u32,
  variation: u32,
}

#[derive(Debug, Clone, Copy)]
struct RoundTripTimeEstimator {
  measurement: Option<Measurement>,
  rto: u32,
  timestamp: Option<(Instant, TransmissionControlProtocolSeqNumber)>,
  max_seq_sent: Option<TransmissionControlProtocolSeqNumber>,
  rto_count: u8,
}

impl Default for RoundTripTimeEstimator {
  fn default() -> Self {
    Self {
      measurement: None,
      rto: RTTE_INITIAL_RTO,
      timestamp: None,
      max_seq_sent: None,
      rto_count: 0,
    }
  }
}

impl RoundTripTimeEstimator {
  fn retransmission_timeout(&self) -> core::result::Result<Duration, console_core_never::Never> {
    let Ok(duration) = Duration::from_millis(<u64 as ::core::convert::From<u32>>::from(self.rto));

    Ok(duration)
  }

  fn sample(&mut self, new_rtt: u32) -> core::result::Result<(), console_core_never::Never> {
    {
      let estimate = match self.measurement {
        Some(previous) => {
          let difference = previous.smoothed.abs_diff(new_rtt);
          Measurement {
            smoothed: previous
              .smoothed
              .within_limits_multiply(7)
              .within_limits_add(new_rtt)
              .div_ceil(8),
            variation: previous
              .variation
              .within_limits_multiply(3)
              .within_limits_add(difference)
              .div_ceil(4),
          }
        }
        None => Measurement {
          smoothed: new_rtt,
          variation: new_rtt.wrapping_div(2),
        },
      };
      self.measurement = Some(estimate);
      let margin = RTTE_MIN_MARGIN.max(estimate.variation.within_limits_multiply(RTTE_K));
      self.rto = estimate
        .smoothed
        .within_limits_add(margin)
        .clamp(RTTE_MIN_RTO, RTTE_MAX_RTO);
      self.rto_count = 0;

      net_trace!(
        "rtte: sample={:?} srtt={:?} rttvar={:?} rto={:?}",
        new_rtt,
        estimate.smoothed,
        estimate.variation,
        self.rto
      );
    };

    Ok(())
  }

  fn on_send(
    &mut self,
    timestamp: Instant,
    seq: TransmissionControlProtocolSeqNumber,
  ) -> core::result::Result<(), console_core_never::Never> {
    match crate::explicit_answers::Flag::from(
      match self.max_seq_sent.map(|max_seq_sent| seq > max_seq_sent) {
        Some(option_value) => option_value,
        None => true,
      },
    ) {
      crate::explicit_answers::Flag::Set => {
        let Ok(()) = self.on_send_max_seq_sent(timestamp, seq);
      }
      crate::explicit_answers::Flag::Clear => {}
    };

    Ok(())
  }

  fn on_send_max_seq_sent(
    &mut self,
    timestamp: Instant,
    seq: TransmissionControlProtocolSeqNumber,
  ) -> Result<(), console_core_never::Never> {
    self.max_seq_sent = Some(seq);

    match self.timestamp.as_ref() {
      None => {
        self.timestamp = Some((timestamp, seq));
        net_trace!("rtte: sampling at seq={:?}", seq);
      }
      Some(_present) => {}
    }

    Ok(())
  }

  fn on_ack(
    &mut self,
    timestamp: Instant,
    seq: TransmissionControlProtocolSeqNumber,
  ) -> core::result::Result<(), console_core_never::Never> {
    match self.timestamp {
      Some((sent_timestamp, sent_seq)) => {
        match crate::explicit_answers::Flag::from(seq >= sent_seq) {
          crate::explicit_answers::Flag::Set => {
            let Ok(total_millis) = (timestamp - sent_timestamp).total_millis();
            let Ok(sample) = console_core_number_conversion::fitted::<_, u32>(total_millis);
            let Ok(()) = self.sample(sample);
            self.timestamp = None;
          }
          crate::explicit_answers::Flag::Clear => {}
        }
      }
      None => {}
    };

    Ok(())
  }

  fn on_rto(&mut self) -> core::result::Result<(), console_core_never::Never> {
    {
      self.rto = u32::wrapping_mul(self.rto, 2).min(RTTE_MAX_RTO);
      net_trace!("rtte: doubling rto to {:?}", self.rto);

      self.rto_count = u8::wrapping_add(self.rto_count, 1);

      match self.rto_count.cmp(&3) {
        core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => {
          self.rto_count = 0;
          self.measurement = None;
          net_trace!("rtte: too many retransmissions, clearing srtt, rttvar.");
        }
        core::cmp::Ordering::Less => {}
      }
    };

    Ok(())
  }

  fn on_retransmit(&mut self) -> core::result::Result<(), console_core_never::Never> {
    {
      match self.timestamp.as_ref() {
        Some(_present) => {
          net_trace!("rtte: abort sampling due to retransmit");
        }
        None => {}
      }

      self.timestamp = None;
    };

    Ok(())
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

const ACK_DELAY_DEFAULT: Duration = {
  let Ok(explicit_value) = Duration::from_millis(10);
  explicit_value
};
const CLOSE_DELAY: Duration = {
  let Ok(explicit_value) = Duration::from_millis(10_000);
  explicit_value
};

impl Timer {
  fn new() -> core::result::Result<Timer, console_core_never::Never> {
    Ok(Timer::Idle {
      keep_alive_at: None,
    })
  }

  fn should_keep_alive(
    &self,
    timestamp: Instant,
  ) -> core::result::Result<crate::explicit_answers::KeepAlive, console_core_never::Never> {
    Ok(crate::explicit_answers::KeepAlive::from({
      match *self {
        Timer::Idle {
          keep_alive_at: Some(keep_alive_at),
        } => timestamp >= keep_alive_at,
        Timer::Idle {
          keep_alive_at: None,
        }
        | Timer::Retransmit { .. }
        | Timer::FastRetransmit
        | Timer::ZeroWindowProbe { .. }
        | Timer::Close { .. } => false,
      }
    }))
  }

  fn should_retransmit(
    &self,
    timestamp: Instant,
  ) -> core::result::Result<crate::explicit_answers::Retransmit, console_core_never::Never> {
    Ok(crate::explicit_answers::Retransmit::from({
      match *self {
        Timer::Retransmit { expires_at } => timestamp >= expires_at,
        Timer::FastRetransmit => true,
        Timer::Idle { .. } | Timer::ZeroWindowProbe { .. } | Timer::Close { .. } => false,
      }
    }))
  }

  fn should_close(
    &self,
    timestamp: Instant,
  ) -> core::result::Result<crate::explicit_answers::CloseTimer, console_core_never::Never> {
    Ok(crate::explicit_answers::CloseTimer::from({
      match *self {
        Timer::Close { expires_at } => timestamp >= expires_at,
        Timer::Idle { .. }
        | Timer::Retransmit { .. }
        | Timer::FastRetransmit
        | Timer::ZeroWindowProbe { .. } => false,
      }
    }))
  }

  fn should_zero_window_probe(
    &self,
    timestamp: Instant,
  ) -> core::result::Result<crate::explicit_answers::ZeroWindowProbe, console_core_never::Never>
  {
    Ok(crate::explicit_answers::ZeroWindowProbe::from({
      match *self {
        Timer::ZeroWindowProbe { expires_at, .. } => timestamp >= expires_at,
        Timer::Idle { .. }
        | Timer::Retransmit { .. }
        | Timer::FastRetransmit
        | Timer::Close { .. } => false,
      }
    }))
  }

  fn poll_at(&self) -> core::result::Result<PollAt, console_core_never::Never> {
    Ok(match *self {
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
    })
  }

  fn set_for_idle(
    &mut self,
    timestamp: Instant,
    interval: Option<Duration>,
  ) -> core::result::Result<(), console_core_never::Never> {
    *self = Timer::Idle {
      keep_alive_at: interval.map(|interval_2| {
        let Ok(deadline) = timestamp.within_limits_add(interval_2);
        deadline
      }),
    };

    Ok(())
  }

  fn set_keep_alive(&mut self) -> core::result::Result<(), console_core_never::Never> {
    match self {
      Timer::Idle { keep_alive_at } => {
        keep_alive_at.get_or_insert(Instant::ZERO);
      }
      Timer::Retransmit { .. }
      | Timer::FastRetransmit
      | Timer::ZeroWindowProbe { .. }
      | Timer::Close { .. } => {}
    };

    Ok(())
  }

  fn rewind_keep_alive(
    &mut self,
    timestamp: Instant,
    interval: Option<Duration>,
  ) -> core::result::Result<(), console_core_never::Never> {
    match self {
      Timer::Idle { keep_alive_at } => {
        *keep_alive_at = interval.map(|interval_2| {
          let Ok(deadline) = timestamp.within_limits_add(interval_2);
          deadline
        })
      }
      Timer::Retransmit { .. }
      | Timer::FastRetransmit
      | Timer::ZeroWindowProbe { .. }
      | Timer::Close { .. } => {}
    };

    Ok(())
  }

  fn set_for_retransmit(
    &mut self,
    timestamp: Instant,
    delay: Duration,
  ) -> core::result::Result<(), console_core_never::Never> {
    match *self {
      Timer::Idle { .. }
      | Timer::FastRetransmit
      | Timer::Retransmit { .. }
      | Timer::ZeroWindowProbe { .. } => {
        *self = Timer::Retransmit {
          expires_at: {
            let Ok(deadline) = timestamp.within_limits_add(delay);
            deadline
          },
        }
      }
      Timer::Close { .. } => (),
    };

    Ok(())
  }

  fn set_for_fast_retransmit(&mut self) -> core::result::Result<(), console_core_never::Never> {
    *self = Timer::FastRetransmit;

    Ok(())
  }

  fn set_for_close(
    &mut self,
    timestamp: Instant,
  ) -> core::result::Result<(), console_core_never::Never> {
    *self = Timer::Close {
      expires_at: {
        let Ok(deadline) = timestamp.within_limits_add(CLOSE_DELAY);
        deadline
      },
    };

    Ok(())
  }

  fn set_for_zero_window_probe(
    &mut self,
    timestamp: Instant,
    delay: Duration,
  ) -> core::result::Result<(), console_core_never::Never> {
    *self = Timer::ZeroWindowProbe {
      expires_at: {
        let Ok(deadline) = timestamp.within_limits_add(delay);
        deadline
      },
      delay,
    };

    Ok(())
  }

  fn rewind_zero_window_probe(
    &mut self,
    timestamp: Instant,
  ) -> core::result::Result<(), console_core_never::Never> {
    match *self {
      Timer::ZeroWindowProbe { mut delay, .. } => {
        let Ok(duration) = Duration::from_millis(u64::from(RTTE_MAX_RTO));
        delay = (delay * 2).min(duration);
        *self = Timer::ZeroWindowProbe {
          expires_at: {
            let Ok(deadline) = timestamp.within_limits_add(delay);
            deadline
          },
          delay,
        }
      }
      Timer::Idle { .. }
      | Timer::Retransmit { .. }
      | Timer::FastRetransmit
      | Timer::Close { .. } => {}
    };

    Ok(())
  }

  fn is_idle(
    &self,
  ) -> core::result::Result<crate::explicit_answers::TimerIdle, console_core_never::Never> {
    Ok(crate::explicit_answers::TimerIdle::from(matches!(
      self,
      Timer::Idle { .. }
    )))
  }

  fn is_zero_window_probe(
    &self,
  ) -> core::result::Result<
    crate::explicit_answers::ZeroWindowProbeTimer,
    console_core_never::Never,
  > {
    Ok(crate::explicit_answers::ZeroWindowProbeTimer::from(
      matches!(self, Timer::ZeroWindowProbe { .. }),
    ))
  }

  fn is_retransmit(
    &self,
  ) -> core::result::Result<crate::explicit_answers::RetransmitTimer, console_core_never::Never>
  {
    Ok(crate::explicit_answers::RetransmitTimer::from(matches!(
      self,
      Timer::Retransmit { .. } | Timer::FastRetransmit
    )))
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

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum CongestionControl {
  None,

  Reno,
}

#[derive(Debug)]
#[cfg_attr(
  dylint_lib = "explicit048_no_unreal_state",
  allow(
    explicit048_no_unreal_state,
    reason = "The TCP state is explicit. Receive FIN, retransmission, peer SACK capability, Nagle and SYN acknowledgment policy are independent of each other and of the optional socket settings."
  )
)]
pub struct Socket<'a> {
  state: State,
  timer: Timer,
  rtte: RoundTripTimeEstimator,
  assembler: Assembler,
  rx_buffer: SocketBuffer<'a>,
  rx_fin_received: bool,
  tx_buffer: SocketBuffer<'a>,
  timeout: Option<Duration>,
  keep_alive: Option<Duration>,
  hop_limit: Option<u8>,
  listen_endpoint: InternetListenEndpoint,
  tuple: Option<Tuple>,
  local_seq_no: TransmissionControlProtocolSeqNumber,
  remote_seq_no: TransmissionControlProtocolSeqNumber,
  remote_last_seq: TransmissionControlProtocolSeqNumber,
  remote_last_ack: Option<TransmissionControlProtocolSeqNumber>,
  remote_last_win: u16,
  remote_win_shift: u8,
  remote_win_len: u32,
  remote_win_scale: Option<u8>,
  remote_has_sack: bool,
  remote_mss: u32,
  remote_last_ts: Option<Instant>,
  local_rx_last_seq: Option<TransmissionControlProtocolSeqNumber>,
  local_rx_last_ack: Option<TransmissionControlProtocolSeqNumber>,
  local_rx_dup_acks: u8,
  pending_fast_retransmit: bool,

  acknowledgment_delay: Option<Duration>,
  ack_delay_timer: AckDelayTimer,

  challenge_ack_timer: Instant,

  nagle: bool,

  congestion_controller: congestion::AnyController,

  tsval_generator: Option<TransmissionControlProtocolTimestampGenerator>,

  last_remote_tsval: u32,

  synack_paused: bool,
}

const DEFAULT_MSS: u32 = 536;

const MIN_REMOTE_MSS: u32 = 48;

impl<'a> Socket<'a> {
  pub fn new<T>(
    receive_storage: T,
    transmit_storage: T,
  ) -> core::result::Result<Socket<'a>, console_core_never::Never>
  where
    T: Into<SocketBuffer<'a>>,
  {
    Ok({
      let (rx_buffer, tx_buffer) = (
        Into::<crate::storage::RingBuffer<'_, u8>>::into(receive_storage),
        Into::<crate::storage::RingBuffer<'_, u8>>::into(transmit_storage),
      );
      let Ok(rx_capacity) = rx_buffer.capacity();

      let rx_cap_log2 = u32::BITS.wrapping_sub(rx_capacity.leading_zeros());

      let Ok(timer) = Timer::new();

      Socket {
        state: State::Closed,
        timer,
        rtte: RoundTripTimeEstimator::default(),
        assembler: {
          let Ok(explicit_value) = Assembler::new();
          explicit_value
        },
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
        remote_win_shift: match console_core_number_conversion::wrapped::<_, u8>(
          rx_cap_log2.within_limits_subtract(16).min(14),
        ) {
          Ok(converted_position) => converted_position,
        },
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
        challenge_ack_timer: {
          let Ok(explicit_value) = Instant::from_secs(0);
          explicit_value
        },
        nagle: true,
        tsval_generator: None,
        last_remote_tsval: 0,
        congestion_controller: {
          let Ok(explicit_value) = congestion::AnyController::new();
          explicit_value
        },

        synack_paused: false,
      }
    })
  }

  pub fn set_timestamp_generator(
    &mut self,
    generator: Option<TransmissionControlProtocolTimestampGenerator>,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      self.tsval_generator = generator;
    };

    Ok(())
  }

  pub fn timestamp_enabled(
    &self,
  ) -> core::result::Result<crate::explicit_answers::Timestamp, console_core_never::Never> {
    Ok(crate::explicit_answers::Timestamp::from(
      self.tsval_generator.is_some(),
    ))
  }

  pub fn set_congestion_control(
    &mut self,
    congestion_control: CongestionControl,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      use congestion::*;

      self.congestion_controller = match congestion_control {
        CongestionControl::None => AnyController::None(no_control::NoControl),

        CongestionControl::Reno => {
          let Ok(reno) = reno::Reno::new();

          AnyController::Reno(reno)
        }
      }
    };

    Ok(())
  }

  pub fn congestion_control(
    &self,
  ) -> core::result::Result<CongestionControl, console_core_never::Never> {
    use congestion::*;

    Ok(match self.congestion_controller {
      AnyController::None(_) => CongestionControl::None,

      AnyController::Reno(_) => CongestionControl::Reno,
    })
  }

  pub fn timeout(&self) -> core::result::Result<Option<Duration>, console_core_never::Never> {
    Ok(self.timeout)
  }

  pub fn acknowledgment_delay(
    &self,
  ) -> core::result::Result<Option<Duration>, console_core_never::Never> {
    Ok(self.acknowledgment_delay)
  }

  pub fn nagle_enabled(
    &self,
  ) -> core::result::Result<crate::explicit_answers::Nagle, console_core_never::Never> {
    Ok(crate::explicit_answers::Nagle::from(self.nagle))
  }

  pub fn pause_syn_acknowledgment(
    &mut self,
    pause: crate::explicit_answers::SynAcknowledgment,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      self.synack_paused = matches!(pause, crate::explicit_answers::SynAcknowledgment::Paused);
    };

    Ok(())
  }

  #[inline]
  fn scaled_window(&self) -> core::result::Result<u16, console_core_never::Never> {
    let Ok(window) = self.rx_buffer.window();

    console_core_number_conversion::fitted::<_, u16>(
      window.wrapping_shr(u32::from(self.remote_win_shift)),
    )
  }

  #[inline]
  fn last_scaled_window(&self) -> core::result::Result<Option<u16>, console_core_never::Never> {
    let last_ack = match self.remote_last_ack {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };
    let next_ack = self.remote_seq_no + ({ self.rx_buffer.len()? });

    let last_win = u32::wrapping_shl(
      u32::from(self.remote_last_win),
      u32::from(self.remote_win_shift),
    );
    let last_win_adjusted = last_ack + last_win - next_ack;

    Ok(Some({
      let Ok(limited) = console_core_number_conversion::fitted::<_, u16>(u32::wrapping_shr(
        last_win_adjusted,
        u32::from(self.remote_win_shift),
      ));
      limited
    }))
  }

  pub fn set_timeout(
    &mut self,
    duration: Option<Duration>,
  ) -> core::result::Result<(), console_core_never::Never> {
    self.timeout = duration;

    Ok(())
  }

  pub fn set_acknowledgment_delay(
    &mut self,
    duration: Option<Duration>,
  ) -> core::result::Result<(), console_core_never::Never> {
    self.acknowledgment_delay = duration;

    Ok(())
  }

  pub fn set_nagle_enabled(
    &mut self,
    enabled: crate::explicit_answers::Nagle,
  ) -> core::result::Result<(), console_core_never::Never> {
    self.nagle = matches!(enabled, crate::explicit_answers::Nagle::Enabled);

    Ok(())
  }

  pub fn keep_alive(&self) -> core::result::Result<Option<Duration>, console_core_never::Never> {
    Ok(self.keep_alive)
  }

  pub fn set_keep_alive(
    &mut self,
    interval: Option<Duration>,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      self.keep_alive = interval;

      match self.keep_alive.as_ref() {
        Some(_present) => {
          let Ok(()) = self.timer.set_keep_alive();
        }
        None => {}
      }
    };

    Ok(())
  }

  pub fn hop_limit(&self) -> core::result::Result<Option<u8>, console_core_never::Never> {
    Ok(self.hop_limit)
  }

  pub fn set_hop_limit(
    &mut self,
    hop_limit: Option<u8>,
  ) -> Result<(), crate::socket::ZeroHopLimit> {
    match hop_limit {
      Some(0) => Err(crate::socket::ZeroHopLimit),
      None | Some(1..) => {
        self.hop_limit = hop_limit;
        Ok(())
      }
    }
  }

  #[inline]
  pub fn listen_endpoint(
    &self,
  ) -> core::result::Result<InternetListenEndpoint, console_core_never::Never> {
    Ok(self.listen_endpoint)
  }

  #[inline]
  pub fn local_endpoint(
    &self,
  ) -> core::result::Result<Option<InternetEndpoint>, console_core_never::Never> {
    let checked_value = match self.tuple {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };

    Ok(Some(checked_value.local))
  }

  #[inline]
  pub fn remote_endpoint(
    &self,
  ) -> core::result::Result<Option<InternetEndpoint>, console_core_never::Never> {
    let checked_value = match self.tuple {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };

    Ok(Some(checked_value.remote))
  }

  #[inline]
  pub fn state(&self) -> core::result::Result<State, console_core_never::Never> {
    Ok(self.state)
  }

  fn reset(&mut self) -> core::result::Result<(), console_core_never::Never> {
    {
      let rx_cap_log2 = u32::BITS.wrapping_sub(({ self.rx_buffer.capacity()? }).leading_zeros());

      let Ok(()) = self.set_state(State::Closed);
      let Ok(timer) = Timer::new();
      self.timer = timer;
      self.rtte = RoundTripTimeEstimator::default();
      let Ok(assembler) = Assembler::new();
      self.assembler = assembler;
      let Ok(()) = self.tx_buffer.clear();
      let Ok(()) = self.rx_buffer.clear();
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
      self.remote_win_shift = match console_core_number_conversion::wrapped::<_, u8>(
        rx_cap_log2.within_limits_subtract(16).min(14),
      ) {
        Ok(converted_position) => converted_position,
      };
      self.remote_mss = DEFAULT_MSS;
      self.remote_last_ts = None;
      self.ack_delay_timer = AckDelayTimer::Idle;
      let Ok(instant) = Instant::from_secs(0);
      self.challenge_ack_timer = instant;
    };

    Ok(())
  }

  pub fn listen<T>(&mut self, local_endpoint: T) -> Result<(), ListenError>
  where
    T: Into<InternetListenEndpoint>,
  {
    let local_endpoint_2 = Into::<crate::wire::InternetListenEndpoint>::into(local_endpoint);

    match local_endpoint_2.port {
      0 => {
        return Err(ListenError::Unaddressable);
      }
      _ => {}
    }

    self.listen_with_local_endpoint(local_endpoint_2)
  }

  fn listen_with_local_endpoint(
    &mut self,
    local_endpoint_2: InternetListenEndpoint,
  ) -> Result<(), ListenError> {
    {
      let Ok(is_open) = self.is_open();

      match is_open {
        crate::explicit_answers::Openness::Open => {
          let Ok(flag) = self.prepare_open(local_endpoint_2);

          match flag {
            crate::explicit_answers::Flag::Set => {
              return Ok(());
            }
            crate::explicit_answers::Flag::Clear => {
              return Err(ListenError::InvalidState);
            }
          }
        }
        crate::explicit_answers::Openness::Closed => {}
      }
    }

    let Ok(()) = self.reset();
    self.listen_endpoint = local_endpoint_2;
    self.tuple = None;
    let Ok(()) = self.set_state(State::PassiveOpen);
    Ok(())
  }

  fn prepare_open(
    &mut self,
    local_endpoint_2: InternetListenEndpoint,
  ) -> Result<crate::explicit_answers::Flag, console_core_never::Never> {
    Ok(
      match crate::explicit_answers::Flag::from(matches!(self.state, State::PassiveOpen)) {
        crate::explicit_answers::Flag::Set => {
          crate::explicit_answers::Flag::from(self.listen_endpoint == local_endpoint_2)
        }
        crate::explicit_answers::Flag::Clear => crate::explicit_answers::Flag::Clear,
      },
    )
  }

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
    let remote_endpoint_2: InternetEndpoint =
      Into::<crate::wire::InternetEndpoint>::into(remote_endpoint);
    let local_endpoint_2: InternetListenEndpoint =
      Into::<crate::wire::InternetListenEndpoint>::into(local_endpoint);

    let port_flag = self.connect_port_flag(remote_endpoint_2)?;

    Self::connect_for_port_flag(local_endpoint_2, port_flag)?;

    let local_endpoint_3 = Self::connect_local_endpoint(cx, remote_endpoint_2, local_endpoint_2)?;

    {
      let match_value = {
        let Ok(version) = local_endpoint_3.addr.version();
        let Ok(remote_endpoint_2_version) = remote_endpoint_2.addr.version();

        version.cmp(&remote_endpoint_2_version)
      };

      match match_value {
        core::cmp::Ordering::Less | core::cmp::Ordering::Greater => {
          return Err(ConnectError::Unaddressable);
        }
        core::cmp::Ordering::Equal => {}
      }
    }

    let Ok(()) = self.reset();
    self.tuple = Some(Tuple {
      local: local_endpoint_3,
      remote: remote_endpoint_2,
    });
    let Ok(()) = self.set_state(State::SynSent);

    let Ok(seq) = Self::random_seq_no(cx);
    self.local_seq_no = seq;
    self.remote_last_seq = seq;
    Ok(())
  }

  fn connect_port_flag(
    &mut self,
    remote_endpoint_2: InternetEndpoint,
  ) -> Result<crate::explicit_answers::Flag, ConnectError> {
    {
      let Ok(is_open) = self.is_open();

      match is_open {
        crate::explicit_answers::Openness::Open => {
          return Err(ConnectError::InvalidState);
        }
        crate::explicit_answers::Openness::Closed => {}
      }
    }

    Ok(
      match crate::explicit_answers::Flag::from(remote_endpoint_2.port == 0) {
        crate::explicit_answers::Flag::Set => crate::explicit_answers::Flag::Set,
        crate::explicit_answers::Flag::Clear => crate::explicit_answers::Flag::from(matches!(
          {
            let Ok(explicit_value) = remote_endpoint_2.addr.is_unspecified();
            explicit_value
          },
          crate::explicit_answers::Specification::Unspecified
        )),
      },
    )
  }

  fn connect_for_port_flag(
    local_endpoint_2: InternetListenEndpoint,
    port_flag: crate::explicit_answers::Flag,
  ) -> Result<(), ConnectError> {
    match port_flag {
      crate::explicit_answers::Flag::Set => {
        return Err(ConnectError::Unaddressable);
      }
      crate::explicit_answers::Flag::Clear => {}
    }

    match local_endpoint_2.port {
      0 => {
        return Err(ConnectError::Unaddressable);
      }
      1.. => {}
    }

    Ok(())
  }

  fn connect_local_endpoint(
    cx: &mut Context,
    remote_endpoint_2: InternetEndpoint,
    local_endpoint_2: InternetListenEndpoint,
  ) -> Result<InternetEndpoint, ConnectError> {
    Ok(InternetEndpoint {
      addr: match local_endpoint_2.addr {
        Some(addr) => {
          {
            let Ok(is_unspecified) = addr.is_unspecified();

            match is_unspecified {
              crate::explicit_answers::Specification::Unspecified => {
                return Err(ConnectError::Unaddressable);
              }
              crate::explicit_answers::Specification::Specified => {}
            }
          }

          addr
        }
        None => {
          let Ok(source_address) = cx.get_source_address(&remote_endpoint_2.addr);

          source_address.ok_or(ConnectError::Unaddressable)?
        }
      },
      port: local_endpoint_2.port,
    })
  }

  #[cfg(test)]
  fn random_seq_no(
    _cx: &mut Context,
  ) -> core::result::Result<TransmissionControlProtocolSeqNumber, console_core_never::Never> {
    Ok(TransmissionControlProtocolSeqNumber(10000))
  }

  #[cfg(not(test))]
  fn random_seq_no(
    cx: &mut Context,
  ) -> core::result::Result<TransmissionControlProtocolSeqNumber, console_core_never::Never> {
    let Ok(random) = cx.random();
    let Ok(rand_u32) = random.rand_u32();

    Ok(TransmissionControlProtocolSeqNumber(u32::cast_signed(
      rand_u32,
    )))
  }

  pub fn close(&mut self) -> core::result::Result<(), console_core_never::Never> {
    match self.state {
      State::PassiveOpen => {
        let Ok(set_state) = self.set_state(State::Closed);

        set_state
      }

      State::SynSent => {
        let Ok(set_state) = self.set_state(State::Closed);

        set_state
      }

      State::SynReceived | State::Established => {
        let Ok(set_state) = self.set_state(State::FinWait1);

        set_state
      }
      State::CloseWait => {
        let Ok(set_state) = self.set_state(State::LastAck);

        set_state
      }

      State::FinWait1
      | State::FinWait2
      | State::Closing
      | State::TimeWait
      | State::LastAck
      | State::Closed => (),
    };

    Ok(())
  }

  pub fn abort(&mut self) -> core::result::Result<(), console_core_never::Never> {
    {
      let Ok(()) = self.set_state(State::Closed);
    };

    Ok(())
  }

  #[inline]
  pub fn is_listening(
    &self,
  ) -> core::result::Result<crate::explicit_answers::ListenerState, console_core_never::Never> {
    Ok(crate::explicit_answers::ListenerState::from({
      match self.state {
        State::PassiveOpen => true,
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
    }))
  }

  #[inline]
  pub fn is_open(
    &self,
  ) -> core::result::Result<crate::explicit_answers::Openness, console_core_never::Never> {
    Ok(crate::explicit_answers::Openness::from({
      match self.state {
        State::Closed => false,
        State::TimeWait => false,
        State::PassiveOpen
        | State::SynSent
        | State::SynReceived
        | State::Established
        | State::FinWait1
        | State::FinWait2
        | State::CloseWait
        | State::Closing
        | State::LastAck => true,
      }
    }))
  }

  #[inline]
  pub fn is_active(
    &self,
  ) -> core::result::Result<crate::explicit_answers::Activity, console_core_never::Never> {
    Ok(crate::explicit_answers::Activity::from({
      match self.state {
        State::Closed => false,
        State::TimeWait => false,
        State::PassiveOpen => false,
        State::SynSent
        | State::SynReceived
        | State::Established
        | State::FinWait1
        | State::FinWait2
        | State::CloseWait
        | State::Closing
        | State::LastAck => true,
      }
    }))
  }

  #[inline]
  pub fn may_send(
    &self,
  ) -> core::result::Result<crate::explicit_answers::SendPermission, console_core_never::Never>
  {
    Ok(crate::explicit_answers::SendPermission::from({
      match self.state {
        State::Established => true,

        State::CloseWait => true,
        State::Closed
        | State::PassiveOpen
        | State::SynSent
        | State::SynReceived
        | State::FinWait1
        | State::FinWait2
        | State::Closing
        | State::LastAck
        | State::TimeWait => false,
      }
    }))
  }

  #[inline]
  pub fn may_receive(
    &self,
  ) -> core::result::Result<crate::explicit_answers::ReceivePermission, console_core_never::Never>
  {
    Ok(crate::explicit_answers::ReceivePermission::from({
      match self.state {
        State::Established => true,

        State::FinWait1 | State::FinWait2 => true,

        State::Closed
        | State::PassiveOpen
        | State::SynSent
        | State::SynReceived
        | State::CloseWait
        | State::Closing
        | State::LastAck
        | State::TimeWait => matches!(
          {
            let Ok(explicit_value) = self.can_receive();
            explicit_value
          },
          crate::explicit_answers::ReceiveReadiness::Ready
        ),
      }
    }))
  }

  #[inline]
  pub fn can_send(
    &self,
  ) -> core::result::Result<crate::explicit_answers::SendReadiness, console_core_never::Never> {
    {
      let Ok(may_send) = self.may_send();

      match may_send {
        crate::explicit_answers::SendPermission::Denied => {
          return Ok(crate::explicit_answers::SendReadiness::NotReady);
        }
        crate::explicit_answers::SendPermission::Allowed => {}
      }
    }

    let Ok(is_full) = self.tx_buffer.is_full();

    Ok(crate::explicit_answers::SendReadiness::from(!matches!(
      is_full,
      crate::explicit_answers::Fullness::Full
    )))
  }

  #[inline]
  pub fn receive_capacity(&self) -> core::result::Result<u32, console_core_never::Never> {
    self.rx_buffer.capacity()
  }

  #[inline]
  pub fn send_capacity(&self) -> core::result::Result<u32, console_core_never::Never> {
    self.tx_buffer.capacity()
  }

  #[inline]
  pub fn can_receive(
    &self,
  ) -> core::result::Result<crate::explicit_answers::ReceiveReadiness, console_core_never::Never>
  {
    let Ok(is_empty) = self.rx_buffer.is_empty();

    Ok(crate::explicit_answers::ReceiveReadiness::from(!matches!(
      is_empty,
      crate::explicit_answers::Emptiness::Empty
    )))
  }

  fn send_impl<'b, F, R>(&'b mut self, f: F) -> Result<R, SendError>
  where
    F: FnOnce(&'b mut SocketBuffer<'a>) -> (u32, R),
  {
    {
      let Ok(may_send) = self.may_send();

      match may_send {
        crate::explicit_answers::SendPermission::Denied => {
          return Err(SendError::InvalidState);
        }
        crate::explicit_answers::SendPermission::Allowed => {}
      }
    }

    let Ok(old_length) = self.tx_buffer.len();
    let (size, result) = f(&mut self.tx_buffer);

    match size {
      1.. => {
        match old_length {
          0 => self.remote_last_ts = None,
          _ => {}
        }

        let remote_win_len_flag =
          match crate::explicit_answers::Flag::from(self.remote_win_len == 0) {
            crate::explicit_answers::Flag::Set => crate::explicit_answers::Flag::from(matches!(
              {
                let Ok(explicit_value) = self.timer.is_idle();
                explicit_value
              },
              crate::explicit_answers::TimerIdle::Idle
            )),
            crate::explicit_answers::Flag::Clear => crate::explicit_answers::Flag::Clear,
          };

        match remote_win_len_flag {
          crate::explicit_answers::Flag::Set => {
            let Ok(delay) = self.rtte.retransmission_timeout();
            net_trace!("starting zero-window-probe timer for t+{}", delay);

            let Ok(()) = self.timer.set_for_zero_window_probe(Instant::ZERO, delay);
          }
          crate::explicit_answers::Flag::Clear => {}
        }

        #[cfg(test)]
        net_trace!(
          "tx buffer: enqueueing {} octets (now {})",
          size,
          u32::wrapping_add(old_length, size)
        );
      }
      0 => {}
    }

    Ok(result)
  }

  pub fn send<'b, F, R>(&'b mut self, f: F) -> Result<R, SendError>
  where
    F: FnOnce(&'b mut [u8]) -> (u32, R),
  {
    self.send_impl(|tx_buffer| {
      let Ok(enqueue_many_with) = tx_buffer.enqueue_many_with(f);

      enqueue_many_with
    })
  }

  pub fn send_slice(&mut self, data: &[u8]) -> Result<u32, SendError> {
    self.send_impl(|tx_buffer| {
      let Ok(size) = tx_buffer.enqueue_slice(data);
      (size, size)
    })
  }

  fn recv_error_check(&mut self) -> Result<(), ReceiveError> {
    {
      let Ok(may_receive) = self.may_receive();

      match may_receive {
        crate::explicit_answers::ReceivePermission::Denied => {
          match crate::explicit_answers::Flag::from(self.rx_fin_received) {
            crate::explicit_answers::Flag::Set => {
              return Err(ReceiveError::Finished);
            }
            crate::explicit_answers::Flag::Clear => {}
          }

          return Err(ReceiveError::InvalidState);
        }
        crate::explicit_answers::ReceivePermission::Allowed => {}
      }
    }

    Ok(())
  }

  fn recv_impl<'b, F, R>(&'b mut self, f: F) -> Result<R, ReceiveError>
  where
    F: FnOnce(&'b mut SocketBuffer<'a>) -> (u32, R),
  {
    self.recv_error_check()?;

    let Ok(_old_length) = self.rx_buffer.len();
    let (size, result) = f(&mut self.rx_buffer);
    self.remote_seq_no += size;

    match size {
      1.. => {
        #[cfg(test)]
        net_trace!(
          "rx buffer: dequeueing {} octets (now {})",
          size,
          u32::wrapping_sub(_old_length, size)
        );
      }
      0 => {}
    }

    Ok(result)
  }

  pub fn receive<'b, F, R>(&'b mut self, f: F) -> Result<R, ReceiveError>
  where
    F: FnOnce(&'b mut [u8]) -> (u32, R),
  {
    self.recv_impl(|rx_buffer| {
      let Ok(dequeue_many_with) = rx_buffer.dequeue_many_with(f);

      dequeue_many_with
    })
  }

  pub fn receive_slice(&mut self, data: &mut [u8]) -> Result<u32, ReceiveError> {
    self.recv_impl(move |rx_buffer| {
      let Ok(size) = rx_buffer.dequeue_slice(data);
      (size, size)
    })
  }

  pub fn peek(&mut self, size: u32) -> Result<&[u8], ReceiveError> {
    self.recv_error_check()?;

    let Ok(buffer) = self
      .rx_buffer
      .get_allocated(BufferRegion { offset: 0, size });

    match buffer {
      [_, ..] => {
        #[cfg(test)]
        net_trace!("rx buffer: peeking at {} octets", {
          let Ok(length) = console_core_number_conversion::fitted::<_, u32>(buffer.len());
          length
        });
      }
      [] => {}
    }

    Ok(buffer)
  }

  pub fn peek_slice(&mut self, data: &mut [u8]) -> Result<u32, ReceiveError> {
    let Ok(count) = self.rx_buffer.read_allocated(0, data);
    Ok(count)
  }

  pub fn send_queue(&self) -> core::result::Result<u32, console_core_never::Never> {
    self.tx_buffer.len()
  }

  fn flight_size(&self) -> core::result::Result<u32, console_core_never::Never> {
    Ok(self.remote_last_seq - self.local_seq_no)
  }

  fn cwnd_remaining(&self) -> core::result::Result<u32, console_core_never::Never> {
    let Ok(inner) = self.congestion_controller.inner();

    match inner.window() {
      Some(window) => {
        let Ok(flight) = self.flight_size();
        Ok(window.within_limits_subtract(flight))
      }
      None => Ok(self.remote_win_len),
    }
  }

  pub fn receive_queue(&self) -> core::result::Result<u32, console_core_never::Never> {
    self.rx_buffer.len()
  }

  fn set_state(&mut self, state: State) -> core::result::Result<(), console_core_never::Never> {
    {
      match crate::explicit_answers::Flag::from(self.state != state) {
        crate::explicit_answers::Flag::Set => {
          net_trace!("state={}=>{}", self.state, state);
        }
        crate::explicit_answers::Flag::Clear => {}
      }

      self.state = state;
    };

    Ok(())
  }
}

impl<'a> fmt::Write for Socket<'a> {
  fn write_str(&mut self, slice: &str) -> fmt::Result {
    let slice_2 = slice.as_bytes();

    let sent = self.send_slice(slice_2).map_err(|_send| fmt::Error)?;
    let Ok(count) = console_core_number_conversion::index(sent);

    match count.cmp(&slice_2.len()) {
      core::cmp::Ordering::Equal => Ok(()),
      core::cmp::Ordering::Less | core::cmp::Ordering::Greater => Err(fmt::Error),
    }
  }
}

#[cfg(test)]
mod tests;
