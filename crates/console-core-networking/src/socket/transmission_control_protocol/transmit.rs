use super::*;
use crate::storage::BufferRegion;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};

use crate::explicit_answers::{Flag, ZeroWindowProbe};

enum Sent {
  Probe,
  KeepAlive,
  Segment {
    end: TransmissionControlProtocolSeqNumber,
    length: u32,
    ack: Option<TransmissionControlProtocolSeqNumber>,
    window: u16,
  },
}

impl Socket<'_> {
  fn timed_out(
    &self,
    timestamp: Instant,
  ) -> core::result::Result<crate::explicit_answers::Timeout, console_core_never::Never> {
    Ok(crate::explicit_answers::Timeout::from({
      match (self.remote_last_ts, self.timeout) {
        (Some(remote_last_ts), Some(timeout)) => {
          timestamp >= {
            let Ok(deadline) = remote_last_ts.within_limits_add(timeout);
            deadline
          }
        }
        (_, _) => false,
      }
    }))
  }

  fn seq_to_transmit(
    &self,
    cx: &mut Context,
  ) -> core::result::Result<crate::explicit_answers::SequenceTransmit, console_core_never::Never>
  {
    let Ok(flag) = self.seq_to_transmit_flag();

    match flag {
      crate::explicit_answers::Flag::Set => {
        return Ok(crate::explicit_answers::SequenceTransmit::Pending);
      }
      crate::explicit_answers::Flag::Clear => {}
    }

    let local = match self.tuple {
      Some(pair) => pair.local,
      None => return Ok(crate::explicit_answers::SequenceTransmit::Idle),
    };
    let Ok(effective_mss) = self.seq_to_transmit_effective_mss(cx, local);

    let data_in_flight = self.remote_last_seq != self.local_seq_no;

    match (
      crate::explicit_answers::Flag::from(matches!(
        self.state,
        State::SynSent | State::SynReceived
      )),
      crate::explicit_answers::Flag::from(!data_in_flight),
    ) {
      (crate::explicit_answers::Flag::Set, crate::explicit_answers::Flag::Set) => {
        return Ok(crate::explicit_answers::SequenceTransmit::Pending);
      }
      (crate::explicit_answers::Flag::Clear, _) | (_, crate::explicit_answers::Flag::Clear) => {}
    }

    let Ok(queued) = self.tx_buffer.len();
    let max_send_seq = self.local_seq_no + core::cmp::min(self.remote_win_len, queued);
    let Ok(max_send) = self.seq_to_transmit_max_send(max_send_seq);
    let want_fin = matches!(
      self.state,
      State::FinWait1 | State::Closing | State::LastAck
    );

    match (
      self.nagle,
      data_in_flight,
      max_send < effective_mss,
      want_fin,
    ) {
      (true, true, true, false) => return Ok(crate::explicit_answers::SequenceTransmit::Idle),
      _ => {}
    }

    Ok(match (max_send, want_fin) {
      (0, false) => crate::explicit_answers::SequenceTransmit::Idle,
      (0, true) => crate::explicit_answers::SequenceTransmit::from(
        self.remote_last_seq == self.local_seq_no + queued,
      ),
      _ => crate::explicit_answers::SequenceTransmit::Pending,
    })
  }

  fn seq_to_transmit_flag(&self) -> core::result::Result<Flag, console_core_never::Never> {
    Ok(
      match crate::explicit_answers::Flag::from(self.pending_fast_retransmit) {
        crate::explicit_answers::Flag::Set => crate::explicit_answers::Flag::from(!matches!(
          {
            let Ok(explicit_value) = self.tx_buffer.is_empty();
            explicit_value
          },
          crate::explicit_answers::Emptiness::Empty
        )),
        crate::explicit_answers::Flag::Clear => crate::explicit_answers::Flag::Clear,
      },
    )
  }

  fn seq_to_transmit_effective_mss(
    &self,
    cx: &mut Context,
    local: crate::wire::internet_protocol::InternetEndpoint,
  ) -> core::result::Result<u32, console_core_never::Never> {
    let ip_header_len = match local.addr {
      InternetAddress::InternetProtocolVersion4(_) => crate::wire::IPV4_HEADER_LEN,
      InternetAddress::InternetProtocolVersion6(_) => crate::wire::IPV6_HEADER_LEN,
    };

    let options_len = match self.tsval_generator.as_ref() {
      Some(_present) => 12,
      None => 0,
    };

    let Ok(internet_packet_size_limit) = cx.internet_packet_size_limit();
    let local_mss = internet_packet_size_limit
      .wrapping_sub(ip_header_len)
      .wrapping_sub(TCP_HEADER_LEN);
    Ok(
      local_mss
        .min(self.remote_mss)
        .within_limits_subtract(options_len),
    )
  }

  fn seq_to_transmit_max_send(
    &self,
    max_send_seq: TransmissionControlProtocolSeqNumber,
  ) -> core::result::Result<u32, console_core_never::Never> {
    let capped_send_seq =
      match crate::explicit_answers::Flag::from(max_send_seq >= self.remote_last_seq) {
        crate::explicit_answers::Flag::Set => max_send_seq - self.remote_last_seq,
        crate::explicit_answers::Flag::Clear => 0,
      };

    let Ok(cwnd_remaining) = self.cwnd_remaining();
    Ok(capped_send_seq.min(cwnd_remaining))
  }

  fn delayed_ack_expired(
    &self,
    timestamp: Instant,
  ) -> core::result::Result<
    crate::explicit_answers::DelayedAcknowledgment,
    console_core_never::Never,
  > {
    Ok(crate::explicit_answers::DelayedAcknowledgment::from({
      match self.ack_delay_timer {
        AckDelayTimer::Idle => true,
        AckDelayTimer::Waiting(t) => t <= timestamp,
        AckDelayTimer::Immediate => true,
      }
    }))
  }

  pub(super) fn ack_to_transmit(
    &self,
  ) -> core::result::Result<crate::explicit_answers::Acknowledgment, console_core_never::Never>
  {
    Ok(crate::explicit_answers::Acknowledgment::from({
      match self.remote_last_ack {
        Some(remote_last_ack) => {
          remote_last_ack
            < self.remote_seq_no + {
              let Ok(explicit_value) = self.rx_buffer.len();
              explicit_value
            }
        }
        None => false,
      }
    }))
  }

  pub(super) fn immediate_ack_to_transmit(
    &self,
  ) -> core::result::Result<
    crate::explicit_answers::ImmediateAcknowledgment,
    console_core_never::Never,
  > {
    Ok(crate::explicit_answers::ImmediateAcknowledgment::from({
      match self.remote_last_ack {
        Some(remote_last_ack) => {
          remote_last_ack + self.remote_mss
            < self.remote_seq_no + {
              let Ok(explicit_value) = self.rx_buffer.len();
              explicit_value
            }
        }
        None => false,
      }
    }))
  }

  pub(super) fn window_to_update(
    &self,
  ) -> core::result::Result<crate::explicit_answers::WindowUpdate, console_core_never::Never> {
    Ok(crate::explicit_answers::WindowUpdate::from({
      match self.state {
        State::SynSent
        | State::SynReceived
        | State::Established
        | State::FinWait1
        | State::FinWait2 => {
          let Ok(new_win) = self.scaled_window();

          let Ok(last_scaled_window) = self.last_scaled_window();

          match (new_win, last_scaled_window) {
            (1.., Some(last_win)) => u16::wrapping_div(new_win, 2) >= last_win,
            _ => false,
          }
        }
        State::Closed
        | State::PassiveOpen
        | State::CloseWait
        | State::Closing
        | State::LastAck
        | State::TimeWait => false,
      }
    }))
  }

  fn transmission_pending(
    &mut self,
    cx: &mut Context,
  ) -> core::result::Result<crate::explicit_answers::SequenceTransmit, console_core_never::Never>
  {
    use crate::explicit_answers::{
      Acknowledgment, CloseTimer, DelayedAcknowledgment, KeepAlive, SequenceTransmit,
      WindowUpdate, ZeroWindowProbe,
    };
    let Ok(sequence) = self.seq_to_transmit(cx);

    match sequence {
      SequenceTransmit::Pending => return Ok(sequence),
      SequenceTransmit::Idle => {}
    }

    let Ok(now) = cx.now();
    let Ok(ack) = self.ack_to_transmit();
    let Ok(delay) = self.delayed_ack_expired(now);
    let Ok(window) = self.window_to_update();

    match (ack, delay, window, self.state) {
      (Acknowledgment::Pending, DelayedAcknowledgment::Expired, _, _)
      | (_, _, WindowUpdate::Pending, _)
      | (_, _, _, State::Closed) => return Ok(SequenceTransmit::Pending),
      (_, _, WindowUpdate::Idle, _) => {}
    }

    let Ok(keep_alive) = self.timer.should_keep_alive(now);
    let Ok(probe) = self.timer.should_zero_window_probe(now);
    let Ok(close) = self.timer.should_close(now);

    match (keep_alive, probe, close) {
      (KeepAlive::Due, _, _) | (_, ZeroWindowProbe::Due, _) => Ok(SequenceTransmit::Pending),
      (KeepAlive::Waiting, ZeroWindowProbe::Waiting, CloseTimer::Due) => {
        let Ok(()) = self.reset();
        Ok(SequenceTransmit::Idle)
      }
      (KeepAlive::Waiting, ZeroWindowProbe::Waiting, CloseTimer::Waiting) => {
        Ok(SequenceTransmit::Idle)
      }
    }
  }

  fn prepare_transmit(&mut self, now: Instant) -> Result<(), console_core_never::Never> {
    use crate::explicit_answers::{Retransmit, Timeout};
    self.remote_last_ts.get_or_insert(now);
    let Ok(controller) = self.congestion_controller.inner_mut();
    let Ok(()) = controller.pre_transmit(now);
    let Ok(timeout) = self.timed_out(now);

    match timeout {
      Timeout::Expired => {
        net_debug!("timeout exceeded");
        return self.set_state(State::Closed);
      }
      Timeout::Alive => {}
    }

    let Ok(retransmit) = self.timer.should_retransmit(now);

    match retransmit {
      Retransmit::Waiting => return Ok(()),
      Retransmit::Due => {}
    }

    self.prepare_flight_size(now)
  }

  fn prepare_flight_size(&mut self, now: Instant) -> Result<(), console_core_never::Never> {
    let Ok(in_flight) = self.flight_size();
    let Ok(controller_2) = self.congestion_controller.inner_mut();

    match self.timer {
      Timer::Retransmit { .. } => {
        net_debug!("retransmitting after rto");
        let Ok(()) = controller_2.on_rto(now, in_flight);
        self.remote_last_seq = self.local_seq_no;
        let Ok(()) = self.rtte.on_rto();
      }
      Timer::Idle { .. }
      | Timer::FastRetransmit
      | Timer::ZeroWindowProbe { .. }
      | Timer::Close { .. } => {
        net_debug!("retransmitting for fast-retransmit");
        let Ok(()) = controller_2.on_loss(now, in_flight);
        self.pending_fast_retransmit = true;
      }
    }

    let Ok(()) = self.timer.set_for_idle(now, self.keep_alive);
    self.rtte.on_retransmit()
  }

  fn send_limit(
    &self,
    now: Instant,
    segment_size: u32,
  ) -> Result<(u32, crate::explicit_answers::ZeroWindowProbe), console_core_never::Never> {
    use crate::explicit_answers::ZeroWindowProbe;
    let right = self.local_seq_no + self.remote_win_len;
    let available = match crate::explicit_answers::Flag::from(right >= self.remote_last_seq) {
      crate::explicit_answers::Flag::Set => right - self.remote_last_seq,
      crate::explicit_answers::Flag::Clear => 0,
    };
    let Ok(probe) = self.timer.should_zero_window_probe(now);

    match (available, probe) {
      (0, ZeroWindowProbe::Due) => Ok((segment_size.min(1), ZeroWindowProbe::Due)),
      (1.., _) | (0, ZeroWindowProbe::Waiting) => {
        let Ok(remaining) = self.cwnd_remaining();
        Ok((
          available.min(segment_size).min(remaining),
          ZeroWindowProbe::Waiting,
        ))
      }
    }
  }

  fn payload_region(
    &mut self,
    cx: &Context,
    now: Instant,
    ip: &InternetRepresentation,
    segment: &mut TransmissionControlProtocolRepresentation,
  ) -> Result<(BufferRegion, crate::explicit_answers::ZeroWindowProbe), console_core_never::Never>
  {
    use crate::explicit_answers::ZeroWindowProbe;
    let Ok(header) = segment.header_len();
    let options = header.within_limits_subtract(TCP_HEADER_LEN);
    let Ok(limit) = cx.internet_packet_size_limit();
    let Ok(ip_header) = ip.header_len();
    let local = limit
      .within_limits_subtract(ip_header)
      .within_limits_subtract(TCP_HEADER_LEN);
    let maximum = local.min(self.remote_mss).within_limits_subtract(options);

    match crate::explicit_answers::Flag::from(self.pending_fast_retransmit) {
      crate::explicit_answers::Flag::Set => {
        let Ok(queued) = self.tx_buffer.len();
        segment.seq_number = self.local_seq_no;
        self.pending_fast_retransmit = false;
        Ok((
          BufferRegion {
            offset: 0,
            size: maximum.min(queued),
          },
          ZeroWindowProbe::Waiting,
        ))
      }
      crate::explicit_answers::Flag::Clear => {
        let Ok((size, probe)) = self.send_limit(now, maximum);
        let Ok(offset) = self.flight_size();
        Ok((BufferRegion { offset, size }, probe))
      }
    }
  }

  fn outgoing_header(
    &self,
    tuple: Tuple,
  ) -> Result<TransmissionControlProtocolRepresentation<'static>, console_core_never::Never> {
    let Ok(received) = self.rx_buffer.len();
    let Ok(window_len) = self.scaled_window();
    let Ok(timestamp) =
      TransmissionControlProtocolTimestampRepresentation::generate_reply_with_tsval(
        self.tsval_generator,
        self.last_remote_tsval,
      );
    Ok(TransmissionControlProtocolRepresentation {
      src_port: tuple.local.port,
      dst_port: tuple.remote.port,
      control: TransmissionControlProtocolControl::None,
      seq_number: self.remote_last_seq,
      ack_number: Some(self.remote_seq_no + received),
      window_len,
      window_scale: None,
      max_seg_size: None,
      sack_permitted: false,
      sack_ranges: [None, None, None],
      timestamp,
      payload: &[],
    })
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
    let tuple = match self.tuple {
      Some(pair) => pair,
      None => return Ok(()),
    };

    {
      let Ok(has_internet_address) = cx.has_internet_address(tuple.local.addr);

      match has_internet_address {
        crate::explicit_answers::Presence::Absent => {
          net_debug!("source IP address no longer available, closing socket");
          let Ok(()) = self.reset();
          return Ok(());
        }
        crate::explicit_answers::Presence::Present => {}
      }
    }

    let Ok(now) = cx.now();
    let Ok(()) = self.prepare_transmit(now);

    match (
      crate::explicit_answers::Flag::from(matches!(self.state, State::SynReceived)),
      crate::explicit_answers::Flag::from(self.synack_paused),
    ) {
      (crate::explicit_answers::Flag::Set, crate::explicit_answers::Flag::Set) => {
        return Ok(());
      }
      (crate::explicit_answers::Flag::Clear, _) | (_, crate::explicit_answers::Flag::Clear) => {}
    }

    let Ok(pending) = self.transmission_pending(cx);

    match pending {
      crate::explicit_answers::SequenceTransmit::Pending => {}
      crate::explicit_answers::SequenceTransmit::Idle => return Ok(()),
    }

    let mut ip_repr = match InternetRepresentation::new(
      tuple.local.addr,
      tuple.remote.addr,
      InternetProtocol::TransmissionControlProtocol,
      0,
      match self.hop_limit {
        Some(option_value) => option_value,
        None => 64,
      },
    ) {
      Ok(value) => value,
      Err(crate::wire::Error) => {
        net_debug!("Mismatched IP address families");
        return Ok(());
      }
    };

    let Ok(mut repr) = self.outgoing_header(tuple);

    let mut window_probe = ZeroWindowProbe::Waiting;

    let packet_meta = DevicePacketMetadata::default();

    match self.state {
      State::Closed => {
        repr.control = TransmissionControlProtocolControl::Rst;
      }

      State::PassiveOpen => return Ok(()),

      State::SynSent | State::SynReceived => {
        repr.control = TransmissionControlProtocolControl::Syn;
        repr.seq_number = self.local_seq_no;

        let Ok(window) = self.rx_buffer.window();
        repr.window_len = {
          let Ok(limited) = console_core_number_conversion::fitted::<_, u16>(window);
          limited
        };

        let Ok(()) = self.dispatch_syn_sent(&mut repr);
      }

      State::Established
      | State::FinWait1
      | State::Closing
      | State::CloseWait
      | State::LastAck => {
        let Ok((region, probe)) = self.payload_region(cx, now, &ip_repr, &mut repr);
        window_probe = probe;
        let Ok(data) = self.tx_buffer.get_allocated(region);
        repr.payload = data;
        let Ok(length) = console_core_number_conversion::fitted::<_, u32>(data.len());
        let Ok(queued) = self.tx_buffer.len();
        let Ok(control) =
          self.segment_control(region.offset.within_limits_add(length).cmp(&queued), data);
        repr.control = control;
      }

      State::FinWait2 | State::TimeWait => {}
    }

    let Ok(is_keep_alive) = self.apply_keep_alive(cx, &mut repr);
    let Ok(()) = self.trace_outgoing(is_keep_alive, &repr);
    let Ok(()) = Self::stamp_syn_mss(cx, &ip_repr, &mut repr);

    let Ok(buffer_len) = repr.buffer_len();
    let Ok(()) = ip_repr.set_payload_len(buffer_len);
    emit(cx, packet_meta, (ip_repr, repr))?;

    let Ok(sent) = Self::dispatch_sent(repr, window_probe, is_keep_alive);
    let Ok(cx_now) = cx.now();
    let Ok(()) = self.finish_outgoing(cx_now, sent);
    Ok(())
  }

  fn dispatch_syn_sent(
    &mut self,
    repr: &mut TransmissionControlProtocolRepresentation<'_>,
  ) -> core::result::Result<(), console_core_never::Never> {
    match crate::explicit_answers::Flag::from(self.state == State::SynSent) {
      crate::explicit_answers::Flag::Set => {
        repr.ack_number = None;
        repr.window_scale = Some(self.remote_win_shift);
        repr.sack_permitted = true;
      }
      crate::explicit_answers::Flag::Clear => {
        repr.sack_permitted = self.remote_has_sack;
        repr.window_scale = self.remote_win_scale.map(|_| self.remote_win_shift);
      }
    }

    Ok(())
  }

  fn dispatch_sent(
    repr: TransmissionControlProtocolRepresentation<'_>,
    window_probe: ZeroWindowProbe,
    is_keep_alive: Flag,
  ) -> core::result::Result<Sent, console_core_never::Never> {
    let Ok(length) = repr.segment_len();
    Ok(match (window_probe, is_keep_alive) {
      (ZeroWindowProbe::Due, Flag::Set | Flag::Clear) => Sent::Probe,
      (ZeroWindowProbe::Waiting, Flag::Set) => Sent::KeepAlive,
      (ZeroWindowProbe::Waiting, Flag::Clear) => Sent::Segment {
        end: repr.seq_number + length,
        length,
        ack: repr.ack_number,
        window: repr.window_len,
      },
    })
  }

  fn apply_keep_alive(
    &self,
    cx: &mut Context,
    repr: &mut TransmissionControlProtocolRepresentation<'_>,
  ) -> Result<crate::explicit_answers::Flag, console_core_never::Never> {
    let Ok(cx_now) = cx.now();
    let Ok(should_keep_alive) = self.timer.should_keep_alive(cx_now);
    let due = match crate::explicit_answers::Flag::from(matches!(
      should_keep_alive,
      crate::explicit_answers::KeepAlive::Due
    )) {
      crate::explicit_answers::Flag::Set => crate::explicit_answers::Flag::from(matches!(
        {
          let Ok(explicit_value) = repr.is_empty();
          explicit_value
        },
        crate::explicit_answers::Emptiness::Empty
      )),
      crate::explicit_answers::Flag::Clear => crate::explicit_answers::Flag::Clear,
    };

    match due {
      crate::explicit_answers::Flag::Set => {
        repr.seq_number = repr.seq_number - 1;
        repr.payload = b"\x00";
      }
      crate::explicit_answers::Flag::Clear => {}
    }

    Ok(due)
  }

  fn trace_outgoing(
    &self,
    is_keep_alive: crate::explicit_answers::Flag,
    repr: &TransmissionControlProtocolRepresentation<'_>,
  ) -> Result<(), console_core_never::Never> {
    let Ok(()) = self.trace_outgoing_is_keep_alive(is_keep_alive, repr);

    match crate::explicit_answers::Flag::from(!matches!(
      (repr.control, repr.payload.len()),
      (TransmissionControlProtocolControl::None, 1..)
    )) {
      crate::explicit_answers::Flag::Set => {
        let flags = match (repr.control, repr.ack_number) {
          (TransmissionControlProtocolControl::Syn, None) => "SYN",
          (TransmissionControlProtocolControl::Syn, Some(_)) => "SYN|ACK",
          (TransmissionControlProtocolControl::Fin, Some(_)) => "FIN|ACK",
          (TransmissionControlProtocolControl::Rst, Some(_)) => "RST|ACK",
          (TransmissionControlProtocolControl::Psh, Some(_)) => "PSH|ACK",
          (TransmissionControlProtocolControl::None, Some(_)) => "ACK",
          _ => "<unreachable>",
        };
        net_trace!("sending {}", flags);
      }
      crate::explicit_answers::Flag::Clear => {}
    }

    Ok(())
  }

  fn trace_outgoing_is_keep_alive(
    &self,
    is_keep_alive: crate::explicit_answers::Flag,
    repr: &TransmissionControlProtocolRepresentation<'_>,
  ) -> core::result::Result<(), console_core_never::Never> {
    match is_keep_alive {
      crate::explicit_answers::Flag::Set => {
        net_trace!("sending a keep-alive");
      }
      crate::explicit_answers::Flag::Clear => {
        match crate::explicit_answers::Flag::from(!repr.payload.is_empty()) {
          crate::explicit_answers::Flag::Set => {
            net_trace!(
              "tx buffer: sending {} octets at offset {}",
              {
                let Ok(length) =
                  console_core_number_conversion::fitted::<_, u32>(repr.payload.len());
                length
              },
              {
                let Ok(explicit_value) = self.flight_size();
                explicit_value
              }
            );
          }
          crate::explicit_answers::Flag::Clear => {}
        }
      }
    }

    Ok(())
  }

  fn stamp_syn_mss(
    cx: &mut Context,
    ip_repr: &InternetRepresentation,
    repr: &mut TransmissionControlProtocolRepresentation<'_>,
  ) -> Result<(), console_core_never::Never> {
    match crate::explicit_answers::Flag::from(
      repr.control == TransmissionControlProtocolControl::Syn,
    ) {
      crate::explicit_answers::Flag::Set => {
        let Ok(internet_packet_size_limit) = cx.internet_packet_size_limit();
        let Ok(header_len) = ip_repr.header_len();
        let max_segment_size = internet_packet_size_limit
          .wrapping_sub(header_len)
          .wrapping_sub(TCP_HEADER_LEN);
        repr.max_seg_size = Some(
          match console_core_number_conversion::wrapped::<_, u16>(max_segment_size) {
            Ok(converted_position) => converted_position,
          },
        );
      }
      crate::explicit_answers::Flag::Clear => {}
    }

    Ok(())
  }

  fn finish_outgoing(
    &mut self,
    cx_now: Instant,
    sent: Sent,
  ) -> Result<(), console_core_never::Never> {
    let Ok(()) = self.timer.rewind_keep_alive(cx_now, self.keep_alive);

    match self.ack_delay_timer {
      AckDelayTimer::Idle => {}
      AckDelayTimer::Waiting(_) => {
        net_trace!("stop delayed ack timer")
      }
      AckDelayTimer::Immediate => {
        net_trace!("stop delayed ack timer (was force-expired)")
      }
    }

    self.ack_delay_timer = AckDelayTimer::Idle;

    self.finish_sent(cx_now, sent)
  }

  fn finish_sent(
    &mut self,
    cx_now: Instant,
    sent: Sent,
  ) -> Result<(), console_core_never::Never> {
    match sent {
      Sent::Probe => self.timer.rewind_zero_window_probe(cx_now),
      Sent::KeepAlive => Ok(()),
      Sent::Segment {
        end,
        length,
        ack,
        window,
      } => self.record_segment(cx_now, end, length, ack, window),
    }
  }

  fn record_segment(
    &mut self,
    now: Instant,
    end: TransmissionControlProtocolSeqNumber,
    length: u32,
    ack: Option<TransmissionControlProtocolSeqNumber>,
    window: u16,
  ) -> Result<(), console_core_never::Never> {
    let Ok(last) = self.remote_last_seq.max(end);
    self.remote_last_seq = last;
    self.remote_last_ack = ack;
    self.remote_last_win = window;

    match length {
      0 => {}
      1.. => {
        let Ok(()) = self.rtte.on_send(now, end);
        let Ok(controller) = self.congestion_controller.inner_mut();
        let Ok(()) = controller.post_transmit(now, length);
        let Ok(()) = self.record_is_retransmit(now);
      }
    }

    match self.state {
      State::Closed => self.tuple = None,
      State::PassiveOpen
      | State::SynSent
      | State::SynReceived
      | State::Established
      | State::FinWait1
      | State::FinWait2
      | State::CloseWait
      | State::Closing
      | State::LastAck
      | State::TimeWait => {}
    }

    Ok(())
  }

  fn record_is_retransmit(
    &mut self,
    now: Instant,
  ) -> core::result::Result<(), console_core_never::Never> {
    let Ok(timer) = self.timer.is_retransmit();

    match timer {
      crate::explicit_answers::RetransmitTimer::Retransmit => {}
      crate::explicit_answers::RetransmitTimer::Other => {
        let Ok(timeout) = self.rtte.retransmission_timeout();
        let Ok(()) = self.timer.set_for_retransmit(now, timeout);
      }
    }

    Ok(())
  }

  fn segment_control(
    &self,
    end: core::cmp::Ordering,
    payload: &[u8],
  ) -> Result<TransmissionControlProtocolControl, console_core_never::Never> {
    use core::cmp::Ordering;

    Ok(match (end, self.state, payload) {
      (Ordering::Equal, State::FinWait1 | State::LastAck | State::Closing, _) => {
        TransmissionControlProtocolControl::Fin
      }
      (Ordering::Equal, State::Established | State::CloseWait, [_, ..]) => {
        TransmissionControlProtocolControl::Psh
      }
      (Ordering::Less | Ordering::Greater, _, _)
      | (Ordering::Equal, State::Established | State::CloseWait, [])
      | (
        Ordering::Equal,
        State::Closed
        | State::PassiveOpen
        | State::SynSent
        | State::SynReceived
        | State::FinWait2
        | State::TimeWait,
        _,
      ) => TransmissionControlProtocolControl::None,
    })
  }

  pub(crate) fn poll_at(
    &self,
    cx: &mut Context,
  ) -> core::result::Result<PollAt, console_core_never::Never> {
    use crate::explicit_answers::{Acknowledgment, SequenceTransmit, WindowUpdate};
    let last = match (&self.tuple, self.remote_last_ts, self.state) {
      (None, _, _) => return Ok(PollAt::Ingress),
      (Some(_), None, _) | (Some(_), Some(_), State::Closed) => return Ok(PollAt::Now),
      (Some(_), Some(time), _) => time,
    };
    let Ok(sequence) = self.seq_to_transmit(cx);
    let Ok(window) = self.window_to_update();

    match (sequence, window) {
      (SequenceTransmit::Pending, _) | (_, WindowUpdate::Pending) => return Ok(PollAt::Now),
      (SequenceTransmit::Idle, WindowUpdate::Idle) => {}
    }

    let Ok(ack) = self.ack_to_transmit();
    let delayed = match (ack, self.ack_delay_timer) {
      (Acknowledgment::Idle, _) => PollAt::Ingress,
      (Acknowledgment::Pending, AckDelayTimer::Idle | AckDelayTimer::Immediate) => PollAt::Now,
      (Acknowledgment::Pending, AckDelayTimer::Waiting(at)) => PollAt::Time(at),
    };
    let timeout = match self.timeout {
      Some(delay) => {
        let Ok(at) = last.within_limits_add(delay);
        PollAt::Time(at)
      }
      None => PollAt::Ingress,
    };
    let Ok(timer) = self.timer.poll_at();
    Ok(timer.min(timeout).min(delayed))
  }
}
