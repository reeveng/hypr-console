use console_core_iteration::reject::*;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use super::*;
use crate::storage::BufferRegion;

struct Acknowledged {
  bytes: u32,
  fin: crate::explicit_answers::Flag,
  all_sent: crate::explicit_answers::Flag,
}

impl Acknowledged {
  const NONE: Self = Self {
    bytes: 0,
    fin: crate::explicit_answers::Flag::Clear,
    all_sent: crate::explicit_answers::Flag::Clear,
  };
}

impl Socket<'_> {
  pub(crate) fn reply(
    ip_repr: &InternetRepresentation,
    repr: &TransmissionControlProtocolRepresentation,
  ) -> core::result::Result<
    (
      InternetRepresentation,
      TransmissionControlProtocolRepresentation<'static>,
    ),
    console_core_never::Never,
  > {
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
    let Ok(payload_len) = reply_repr.buffer_len();
    let ip_reply_repr = match *ip_repr {
      InternetRepresentation::InternetProtocolVersion4(request) => {
        InternetRepresentation::InternetProtocolVersion4(
          crate::wire::InternetProtocolVersion4Representation {
            src_addr: request.dst_addr,
            dst_addr: request.src_addr,
            payload_len,
            next_header: InternetProtocol::TransmissionControlProtocol,
            hop_limit: 64,
          },
        )
      }
      InternetRepresentation::InternetProtocolVersion6(request) => {
        InternetRepresentation::InternetProtocolVersion6(
          crate::wire::InternetProtocolVersion6Representation {
            src_addr: request.dst_addr,
            dst_addr: request.src_addr,
            payload_len,
            next_header: InternetProtocol::TransmissionControlProtocol,
            hop_limit: 64,
          },
        )
      }
    };
    Ok((ip_reply_repr, reply_repr))
  }

  pub(crate) fn rst_reply(
    ip_repr: &InternetRepresentation,
    repr: &TransmissionControlProtocolRepresentation,
  ) -> core::result::Result<
    (
      InternetRepresentation,
      TransmissionControlProtocolRepresentation<'static>,
    ),
    console_core_never::Never,
  > {
    let Ok((ip_reply_repr, mut reply_repr)) = Self::reply(ip_repr, repr);

    reply_repr.control = TransmissionControlProtocolControl::Rst;
    reply_repr.seq_number = match repr.ack_number {
      Some(ack) => ack,
      None => TransmissionControlProtocolSeqNumber(0),
    };

    match crate::explicit_answers::Flag::from(
      repr.control == TransmissionControlProtocolControl::Syn && repr.ack_number.is_none(),
    ) {
      crate::explicit_answers::Flag::Set => {
        reply_repr.ack_number = Some(repr.seq_number + ({ repr.segment_len()? }));
      }
      crate::explicit_answers::Flag::Clear => {}
    }

    Ok((ip_reply_repr, reply_repr))
  }

  fn ack_reply(
    &mut self,
    ip_repr: &InternetRepresentation,
    repr: &TransmissionControlProtocolRepresentation,
  ) -> core::result::Result<
    (
      InternetRepresentation,
      TransmissionControlProtocolRepresentation<'static>,
    ),
    console_core_never::Never,
  > {
    let Ok((mut ip_reply_repr, mut reply_repr)) = Self::reply(ip_repr, repr);
    reply_repr.timestamp = repr.timestamp.and_then(|tcp_ts| {
      let Ok(generate_reply) = tcp_ts.generate_reply(self.tsval_generator);

      generate_reply
    });

    reply_repr.seq_number = self.remote_last_seq;
    reply_repr.ack_number = Some(self.remote_seq_no + ({ self.rx_buffer.len()? }));
    self.remote_last_ack = reply_repr.ack_number;

    let Ok(scaled_window) = self.scaled_window();
    reply_repr.window_len = scaled_window;
    self.remote_last_win = reply_repr.window_len;

    match crate::explicit_answers::Flag::from(self.remote_has_sack) {
      crate::explicit_answers::Flag::Set => {
        net_debug!("sending sACK option with current assembler ranges");

        *{
          let [_explicit_part, ..] = &mut reply_repr.sack_ranges;
          _explicit_part
        } = None;

        let ack = match (
          reply_repr.ack_number,
          TransmissionControlProtocolSeqNumber(0),
        ) {
          (Some(option_value), _) => option_value,
          (None, alternate) => alternate,
        };

        match self.local_rx_last_seq {
          Some(last_seg_seq) => {
            let Ok(iter_data) = self.assembler.iter_data();
            *{
              let [_explicit_part, ..] = &mut reply_repr.sack_ranges;
              _explicit_part
            } = iter_data
              .map(|(left, right)| (ack + left, ack + right))
              .find(|&(left, right)| left <= last_seg_seq && right >= last_seg_seq)
              .map(|(left, right)| (i32::cast_unsigned(left.0), i32::cast_unsigned(right.0)));
          }
          None => {}
        }

        match crate::explicit_answers::Flag::from(
          (*match &reply_repr.sack_ranges {
            [element, ..] => element,
          })
          .is_none(),
        ) {
          crate::explicit_answers::Flag::Set => {
            let Ok(iter_data) = self.assembler.iter_data();
            *{
              let [_explicit_part, ..] = &mut reply_repr.sack_ranges;
              _explicit_part
            } = iter_data
              .map(|(left, right)| (ack + left, ack + right))
              .next()
              .map(|(left, right)| (i32::cast_unsigned(left.0), i32::cast_unsigned(right.0)));
          }
          crate::explicit_answers::Flag::Clear => {}
        }
      }
      crate::explicit_answers::Flag::Clear => {}
    }

    let Ok(buffer_len) = reply_repr.buffer_len();
    let Ok(()) = ip_reply_repr.set_payload_len(buffer_len);

    Ok((ip_reply_repr, reply_repr))
  }

  fn challenge_ack_reply(
    &mut self,
    cx: &mut Context,
    ip_repr: &InternetRepresentation,
    repr: &TransmissionControlProtocolRepresentation,
  ) -> core::result::Result<
    Option<(
      InternetRepresentation,
      TransmissionControlProtocolRepresentation<'static>,
    )>,
    console_core_never::Never,
  > {
    {
      let match_value = {
        let Ok(now) = cx.now();
        now.cmp(&self.challenge_ack_timer)
      };

      match match_value {
        core::cmp::Ordering::Less => {
          return Ok(None);
        }
        core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => {}
      }
    }

    let Ok(now) = cx.now();
    let Ok(duration) = Duration::from_secs(1);
    self.challenge_ack_timer = {
      let Ok(deadline) = now.within_limits_add(duration);
      deadline
    };

    let Ok(ack_reply) = self.ack_reply(ip_repr, repr);

    Ok(Some(ack_reply))
  }

  pub(crate) fn accepts(
    &self,
    _cx: &mut Context,
    ip_repr: &InternetRepresentation,
    repr: &TransmissionControlProtocolRepresentation,
  ) -> core::result::Result<crate::explicit_answers::Acceptance, console_core_never::Never> {
    Ok(crate::explicit_answers::Acceptance::from({
      match crate::explicit_answers::Flag::from(self.state == State::Closed) {
        crate::explicit_answers::Flag::Set => {
          return Ok(crate::explicit_answers::Acceptance::Rejected);
        }
        crate::explicit_answers::Flag::Clear => {}
      }

      match crate::explicit_answers::Flag::from(
        self.state == State::PassiveOpen
          && (repr.ack_number.is_some()
            || repr.control == TransmissionControlProtocolControl::Rst),
      ) {
        crate::explicit_answers::Flag::Set => {
          return Ok(crate::explicit_answers::Acceptance::Rejected);
        }
        crate::explicit_answers::Flag::Clear => {}
      }

      match &self.tuple {
        Some(tuple) => {
          let Ok(dst_addr) = ip_repr.dst_addr();

          dst_addr == tuple.local.addr
            && repr.dst_port == tuple.local.port
            && {
              let Ok(explicit_value) = ip_repr.src_addr();
              explicit_value
            } == tuple.remote.addr
            && repr.src_port == tuple.remote.port
        }
        None => {
          let destination_matches = match self.listen_endpoint.addr {
            Some(addr) => {
              let Ok(dst_addr) = ip_repr.dst_addr();

              dst_addr == addr
            }
            None => true,
          };
          destination_matches && repr.dst_port != 0 && repr.dst_port == self.listen_endpoint.port
        }
      }
    }))
  }

  fn out_of_window(
    &mut self,
    cx: &mut Context,
    ip_repr: &InternetRepresentation,
    repr: &TransmissionControlProtocolRepresentation,
  ) -> Result<
    Option<(
      InternetRepresentation,
      TransmissionControlProtocolRepresentation<'static>,
    )>,
    console_core_never::Never,
  > {
    match crate::explicit_answers::Flag::from(
      repr.control == TransmissionControlProtocolControl::Rst,
    ) {
      crate::explicit_answers::Flag::Set => {
        net_debug!("dropping out-of-window RST");
        return Ok(None);
      }
      crate::explicit_answers::Flag::Clear => {}
    }

    match crate::explicit_answers::Flag::from(self.state == State::TimeWait) {
      crate::explicit_answers::Flag::Set => {
        let Ok(now) = cx.now();
        let Ok(()) = self.timer.set_for_close(now);
      }
      crate::explicit_answers::Flag::Clear => {}
    }

    match crate::explicit_answers::Flag::from(
      !repr.payload.is_empty()
        && matches!(
          repr.control,
          TransmissionControlProtocolControl::None
            | TransmissionControlProtocolControl::Psh
            | TransmissionControlProtocolControl::Fin
        ),
    ) {
      crate::explicit_answers::Flag::Set => {
        let Ok(ack_reply) = self.ack_reply(ip_repr, repr);
        return Ok(Some(ack_reply));
      }
      crate::explicit_answers::Flag::Clear => {}
    }

    self.challenge_ack_reply(cx, ip_repr, repr)
  }

  fn acknowledged_data(
    &self,
    repr: &TransmissionControlProtocolRepresentation,
  ) -> Result<Acknowledged, console_core_never::Never> {
    let acknowledged = match (repr.control, repr.ack_number) {
      (TransmissionControlProtocolControl::Rst, _) | (_, None) => return Ok(Acknowledged::NONE),
      (_, Some(number)) => number,
    };
    let syn = matches!(self.state, State::SynSent | State::SynReceived);
    let start = self.local_seq_no + u32::from(syn);

    match crate::explicit_answers::Flag::from(acknowledged >= start) {
      crate::explicit_answers::Flag::Clear => Ok(Acknowledged::NONE),
      crate::explicit_answers::Flag::Set => {
        let length = acknowledged - start;
        let Ok(queued) = self.tx_buffer.len();
        let fin = matches!(
          self.state,
          State::FinWait1 | State::LastAck | State::Closing
        ) && queued.wrapping_add(1) == length;
        let fin_flag = crate::explicit_answers::Flag::from(fin);
        let bytes = match fin_flag {
          crate::explicit_answers::Flag::Set => {
            net_trace!("received ACK of FIN");
            length.within_limits_subtract(1)
          }
          crate::explicit_answers::Flag::Clear => length,
        };

        Ok(Acknowledged {
          bytes,
          fin: fin_flag,
          all_sent: crate::explicit_answers::Flag::from(self.remote_last_seq <= acknowledged),
        })
      }
    }
  }

  fn duplicate_ack(
    &mut self,
    now: Instant,
    ack_number: TransmissionControlProtocolSeqNumber,
  ) -> Result<(), console_core_never::Never> {
    self.local_rx_dup_acks = self.local_rx_dup_acks.within_limits_add(1);

    net_debug!(
      "received duplicate ACK for seq {} (duplicate nr {}{})",
      ack_number,
      self.local_rx_dup_acks,
      match self.local_rx_dup_acks {
        255 => "+",
        0..=254 => "",
      }
    );

    match self.local_rx_dup_acks.cmp(&3) {
      core::cmp::Ordering::Equal => {
        let Ok(()) = self.timer.set_for_fast_retransmit();
        net_debug!("started fast retransmit");
      }
      core::cmp::Ordering::Less | core::cmp::Ordering::Greater => {}
    }

    let Ok(own_inner_mut) = self.congestion_controller.inner_mut();
    let Ok(()) = own_inner_mut.on_dup_ack(now, self.remote_mss);
    Ok(())
  }

  fn update_send_window(
    &mut self,
    now: Instant,
    repr: &TransmissionControlProtocolRepresentation,
    ack_len: u32,
  ) -> Result<(), console_core_never::Never> {
    let scale = match repr.control {
      TransmissionControlProtocolControl::Syn => 0,
      TransmissionControlProtocolControl::None
      | TransmissionControlProtocolControl::Psh
      | TransmissionControlProtocolControl::Fin
      | TransmissionControlProtocolControl::Rst => match self.remote_win_scale {
        Some(option_value) => option_value,
        None => 0,
      },
    };
    let new_remote_win_len = u32::wrapping_shl(u32::from(repr.window_len), u32::from(scale));
    let is_window_update = new_remote_win_len != self.remote_win_len;
    self.remote_win_len = new_remote_win_len;

    let Ok(inner_mut) = self.congestion_controller.inner_mut();
    let Ok(()) = inner_mut.set_remote_window(new_remote_win_len);

    match ack_len.cmp(&0) {
      core::cmp::Ordering::Greater => {
        net_trace!(
          "tx buffer: dequeueing {} octets (now {})",
          ack_len,
          {
            let Ok(explicit_value) = self.tx_buffer.len();
            explicit_value
          }
          .wrapping_sub(ack_len)
        );
        let Ok(()) = self.tx_buffer.dequeue_allocated(ack_len);
      }
      core::cmp::Ordering::Less | core::cmp::Ordering::Equal => {}
    }

    let ack_number = match repr.ack_number {
      Some(number) => number,
      None => return Ok(()),
    };

    match self.local_rx_last_ack.reject(|&last_rx_ack| {
      !repr.payload.is_empty()
        || last_rx_ack != ack_number
        || !(ack_number < self.remote_last_seq)
        || is_window_update
    }) {
      Some(_duplicate) => {
        let Ok(()) = self.duplicate_ack(now, ack_number);
      }

      None => {
        match self.local_rx_dup_acks {
          1.. => {
            self.local_rx_dup_acks = 0;
            net_debug!("reset duplicate ACK count");
          }
          0 => {}
        }

        self.local_rx_last_ack = Some(ack_number);

        let Ok(()) = self.rtte.on_ack(now, ack_number);

        let Ok(own_inner_mut) = self.congestion_controller.inner_mut();
        let Ok(()) = own_inner_mut.on_ack(now, ack_len, &self.rtte);
      }
    };

    self.local_seq_no = ack_number;

    match crate::explicit_answers::Flag::from(self.remote_last_seq < self.local_seq_no) {
      crate::explicit_answers::Flag::Set => self.remote_last_seq = self.local_seq_no,
      crate::explicit_answers::Flag::Clear => {}
    }

    Ok(())
  }

  pub(crate) fn process(
    &mut self,
    cx: &mut Context,
    ip_repr: &InternetRepresentation,
    repr: &TransmissionControlProtocolRepresentation,
  ) -> core::result::Result<
    Option<(
      InternetRepresentation,
      TransmissionControlProtocolRepresentation<'static>,
    )>,
    console_core_never::Never,
  > {
    let sent_syn = matches!(self.state, State::SynSent | State::SynReceived);
    let control_len = u32::from(
      sent_syn
        || matches!(
          self.state,
          State::FinWait1 | State::LastAck | State::Closing
        ),
    );

    match (self.state, repr.control, repr.ack_number) {
      (State::SynSent, TransmissionControlProtocolControl::Rst, None) => {
        net_debug!("unacceptable RST (expecting RST|ACK) in response to initial SYN");
        return Ok(None);
      }
      (State::SynSent, TransmissionControlProtocolControl::Rst, Some(ack_number)) => {
        match crate::explicit_answers::Flag::from(ack_number != self.local_seq_no + 1) {
          crate::explicit_answers::Flag::Set => {
            net_debug!("unacceptable RST|ACK in response to initial SYN");
            return Ok(None);
          }
          crate::explicit_answers::Flag::Clear => {}
        }
      }

      (_, TransmissionControlProtocolControl::Rst, _) => (),

      (State::PassiveOpen, _, None) => (),

      (State::PassiveOpen, _, Some(_)) => return Ok(None),

      (State::SynSent, TransmissionControlProtocolControl::Syn, Some(ack_number)) => {
        match crate::explicit_answers::Flag::from(ack_number != self.local_seq_no + 1) {
          crate::explicit_answers::Flag::Set => {
            net_debug!("unacceptable SYN|ACK in response to initial SYN");
            let Ok(rst_reply) = Self::rst_reply(ip_repr, repr);
            return Ok(Some(rst_reply));
          }
          crate::explicit_answers::Flag::Clear => {}
        }
      }

      (State::SynSent, TransmissionControlProtocolControl::Syn, None) => (),

      (State::SynSent, TransmissionControlProtocolControl::None, Some(ack_number)) => {
        match crate::explicit_answers::Flag::from(ack_number == self.local_seq_no + 1) {
          crate::explicit_answers::Flag::Set => {
            net_debug!(
              "expecting a SYN|ACK, received an ACK with the right ack_number, ignoring."
            );
            return Ok(None);
          }
          crate::explicit_answers::Flag::Clear => {}
        }

        net_debug!(
          "expecting a SYN|ACK, received an ACK with the wrong ack_number, sending RST."
        );
        let Ok(rst_reply) = Self::rst_reply(ip_repr, repr);
        return Ok(Some(rst_reply));
      }

      (State::SynSent, _, _) => {
        net_debug!("expecting a SYN|ACK");
        return Ok(None);
      }

      (_, _, None) => {
        net_debug!("expecting an ACK");
        return Ok(None);
      }

      (State::SynReceived, _, Some(ack_number)) => {
        match crate::explicit_answers::Flag::from(ack_number != self.local_seq_no + 1) {
          crate::explicit_answers::Flag::Set => {
            net_debug!("unacceptable ACK in response to SYN|ACK");
            let Ok(rst_reply) = Self::rst_reply(ip_repr, repr);
            return Ok(Some(rst_reply));
          }
          crate::explicit_answers::Flag::Clear => {}
        }
      }

      (_, _, Some(ack_number)) => {
        let Ok(length) = self.tx_buffer.len();
        let unacknowledged = length.wrapping_add(control_len);

        let mut ack_min = self.local_seq_no;
        let ack_max = self.local_seq_no + unacknowledged;

        match crate::explicit_answers::Flag::from(sent_syn) {
          crate::explicit_answers::Flag::Set => {
            ack_min += 1;
          }
          crate::explicit_answers::Flag::Clear => {}
        }

        match ack_number.0.wrapping_sub(ack_min.0).cmp(&0) {
          core::cmp::Ordering::Less => {
            net_debug!(
              "duplicate ACK ({} not in {}...{})",
              ack_number,
              ack_min,
              ack_max
            );
            return Ok(None);
          }
          core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => {}
        }

        match ack_number.0.wrapping_sub(ack_max.0).cmp(&0) {
          core::cmp::Ordering::Greater => {
            net_debug!(
              "unacceptable ACK ({} not in {}...{})",
              ack_number,
              ack_min,
              ack_max
            );
            let Ok(challenge_ack_reply) = self.challenge_ack_reply(cx, ip_repr, repr);
            return Ok(challenge_ack_reply);
          }
          core::cmp::Ordering::Less | core::cmp::Ordering::Equal => {}
        }
      }
    }

    let window_start = self.remote_seq_no + ({ self.rx_buffer.len()? });
    let window_end = match self.remote_last_ack {
      Some(last_ack) => {
        last_ack
          + u32::wrapping_shl(
            u32::from(self.remote_last_win),
            u32::from(self.remote_win_shift),
          )
      }
      None => window_start,
    };
    let segment_start = repr.seq_number;
    let segment_end = repr.seq_number + {
      let Ok(length) = console_core_number_conversion::fitted::<_, u32>(repr.payload.len());
      length
    };

    let (payload, payload_offset) = match self.state {
      State::PassiveOpen | State::SynSent => ([].as_slice(), 0),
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
          (true, true) => segment_start == window_start,
          (true, false) => window_start <= segment_start && segment_start < window_end,
          (false, true) => false,
          (false, false) => {
            (window_start <= segment_start && segment_start < window_end)
              || (window_start < segment_end && segment_end <= window_end)
          }
        };

        match crate::explicit_answers::Flag::from(segment_in_window) {
          crate::explicit_answers::Flag::Set => {
            let Ok(overlap_start) = window_start.max(segment_start);
            let Ok(overlap_end) = window_end.min(segment_end);

            self.local_rx_last_seq = Some(repr.seq_number);

            (
              {
                let Ok(part) = crate::slice_storage::region(
                  repr.payload,
                  overlap_start - segment_start..overlap_end - segment_start,
                );
                part
              },
              overlap_start - window_start,
            )
          }
          crate::explicit_answers::Flag::Clear => {
            return self.out_of_window(cx, ip_repr, repr);
          }
        }
      }
    };

    let Ok(ack) = self.acknowledged_data(repr);

    let mut control = repr.control;
    let Ok(quash_psh) = control.quash_psh();
    control = quash_psh;

    match crate::explicit_answers::Flag::from(
      control == TransmissionControlProtocolControl::Fin && window_start < segment_start,
    ) {
      crate::explicit_answers::Flag::Set => {
        net_trace!(
          "ignoring FIN because we don't have full data yet. window_start={} segment_start={}",
          window_start,
          segment_start
        );
        control = TransmissionControlProtocolControl::None;
      }
      crate::explicit_answers::Flag::Clear => {}
    }

    match (self.state, control) {
      (State::PassiveOpen, TransmissionControlProtocolControl::Rst) => return Ok(None),

      (State::SynReceived, TransmissionControlProtocolControl::Rst) => {
        match self.listen_endpoint.port {
          0 => {
            let Ok(()) = self.set_state(State::Closed);
            self.tuple = None;
            return Ok(None);
          }
          1.. => {}
        }

        net_trace!("received RST");
        self.tuple = None;
        let Ok(()) = self.set_state(State::PassiveOpen);
        return Ok(None);
      }

      (_, TransmissionControlProtocolControl::Rst) => {
        net_trace!("received RST");
        let Ok(()) = self.set_state(State::Closed);
        self.tuple = None;
        return Ok(None);
      }

      (State::PassiveOpen, TransmissionControlProtocolControl::Syn) => {
        net_trace!("received SYN");

        match repr.max_seg_size {
          Some(max_seg_size) => match max_seg_size {
            0 => {}
            _ => {
              self.remote_mss = u32::from(max_seg_size).max(MIN_REMOTE_MSS);
              let Ok(inner_mut) = self.congestion_controller.inner_mut();
              let Ok(()) = inner_mut.set_mss(self.remote_mss);
            }
          },
          None => {}
        }

        let Ok(dst_addr) = ip_repr.dst_addr();
        let Ok(local) = InternetEndpoint::new(dst_addr, repr.dst_port);
        let Ok(src_addr) = ip_repr.src_addr();
        let Ok(remote) = InternetEndpoint::new(src_addr, repr.src_port);
        self.tuple = Some(Tuple { local, remote });
        let Ok(random_seq_no) = Self::random_seq_no(cx);
        self.local_seq_no = random_seq_no;
        self.remote_seq_no = repr.seq_number + 1;
        self.remote_last_seq = self.local_seq_no;
        self.remote_has_sack = repr.sack_permitted;
        self.remote_win_scale = repr.window_scale;

        match self.remote_win_scale.as_ref() {
          None => {
            self.remote_win_shift = 0;
          }
          Some(_present) => {}
        }

        match repr.timestamp.as_ref() {
          None => {
            self.tsval_generator = None;
          }
          Some(_present) => {}
        }

        let Ok(()) = self.set_state(State::SynReceived);
        let Ok(now) = cx.now();
        let Ok(()) = self.timer.set_for_idle(now, self.keep_alive);
      }

      (State::SynReceived, TransmissionControlProtocolControl::None) => {
        let Ok(()) = self.set_state(State::Established);
      }

      (State::SynReceived, TransmissionControlProtocolControl::Fin) => {
        self.remote_seq_no += 1;
        self.rx_fin_received = true;
        let Ok(()) = self.set_state(State::CloseWait);
      }

      (State::SynSent, TransmissionControlProtocolControl::Syn) => {
        match repr.ack_number.as_ref() {
          Some(_present) => {
            net_trace!("received SYN|ACK");
          }
          None => {
            net_trace!("received SYN");
          }
        }

        match repr.max_seg_size {
          Some(max_seg_size) => match max_seg_size {
            0 => {}
            _ => {
              self.remote_mss = u32::from(max_seg_size).max(MIN_REMOTE_MSS);
              let Ok(inner_mut) = self.congestion_controller.inner_mut();
              let Ok(()) = inner_mut.set_mss(self.remote_mss);
            }
          },
          None => {}
        }

        self.remote_seq_no = repr.seq_number + 1;
        self.remote_last_seq = self.local_seq_no + 1;
        self.remote_last_ack = Some(repr.seq_number);
        self.remote_has_sack = repr.sack_permitted;
        self.remote_win_scale = repr.window_scale;

        match self.remote_win_scale.as_ref() {
          None => {
            self.remote_win_shift = 0;
          }
          Some(_present) => {}
        }

        match repr.timestamp.as_ref() {
          None => {
            self.tsval_generator = None;
          }
          Some(_present) => {}
        }

        match repr.ack_number.as_ref() {
          Some(_present) => {
            let Ok(()) = self.set_state(State::Established);
          }
          None => {
            let Ok(()) = self.set_state(State::SynReceived);
          }
        }
      }

      (State::Established, TransmissionControlProtocolControl::None) => {}

      (State::Established, TransmissionControlProtocolControl::Fin) => {
        self.remote_seq_no += 1;
        self.rx_fin_received = true;
        let Ok(()) = self.set_state(State::CloseWait);
      }

      (State::FinWait1, TransmissionControlProtocolControl::None) => match ack.fin {
        crate::explicit_answers::Flag::Set => {
          let Ok(()) = self.set_state(State::FinWait2);
        }
        crate::explicit_answers::Flag::Clear => {}
      },

      (State::FinWait1, TransmissionControlProtocolControl::Fin) => {
        self.remote_seq_no += 1;
        self.rx_fin_received = true;

        match ack.fin {
          crate::explicit_answers::Flag::Set => {
            let Ok(()) = self.set_state(State::TimeWait);
            let Ok(now) = cx.now();
            let Ok(()) = self.timer.set_for_close(now);
          }
          crate::explicit_answers::Flag::Clear => {
            let Ok(()) = self.set_state(State::Closing);
          }
        }
      }

      (State::FinWait2, TransmissionControlProtocolControl::None) => {}

      (State::FinWait2, TransmissionControlProtocolControl::Fin) => {
        self.remote_seq_no += 1;
        self.rx_fin_received = true;
        let Ok(()) = self.set_state(State::TimeWait);
        let Ok(now) = cx.now();
        let Ok(()) = self.timer.set_for_close(now);
      }

      (State::Closing, TransmissionControlProtocolControl::None) => match ack.fin {
        crate::explicit_answers::Flag::Set => {
          let Ok(()) = self.set_state(State::TimeWait);
          let Ok(now) = cx.now();
          let Ok(()) = self.timer.set_for_close(now);
        }
        crate::explicit_answers::Flag::Clear => {}
      },

      (State::CloseWait, TransmissionControlProtocolControl::None) => {}

      (State::LastAck, TransmissionControlProtocolControl::None) => match ack.fin {
        crate::explicit_answers::Flag::Set => {
          let Ok(()) = self.set_state(State::Closed);
          self.tuple = None;
        }
        crate::explicit_answers::Flag::Clear => match ack.bytes {
          0 => {
            let Ok(challenge_ack_reply) = self.challenge_ack_reply(cx, ip_repr, repr);
            return Ok(challenge_ack_reply);
          }
          _ => {}
        },
      },

      _ => {
        net_debug!("unexpected packet {}", repr);
        return Ok(None);
      }
    }

    self.finish_process(cx, ip_repr, repr, payload, payload_offset, ack)
  }

  fn finish_process(
    &mut self,
    cx: &mut Context,
    ip_repr: &InternetRepresentation,
    repr: &TransmissionControlProtocolRepresentation,
    payload: &[u8],
    payload_offset: u32,
    ack: Acknowledged,
  ) -> Result<
    Option<(
      InternetRepresentation,
      TransmissionControlProtocolRepresentation<'static>,
    )>,
    console_core_never::Never,
  > {
    let Ok(now) = cx.now();
    self.remote_last_ts = Some(now);

    let Ok(()) = self.update_send_window(now, repr, ack.bytes);

    match repr.timestamp {
      Some(timestamp) => {
        self.last_remote_tsval = timestamp.tsval;
      }
      None => {}
    }

    match self.timer {
      Timer::Retransmit { .. } | Timer::FastRetransmit => match ack.all_sent {
        crate::explicit_answers::Flag::Set => {
          let Ok(()) = self.timer.set_for_idle(now, self.keep_alive);
        }
        crate::explicit_answers::Flag::Clear => match ack.bytes.cmp(&0) {
          core::cmp::Ordering::Greater => {
            let Ok(rto) = self.rtte.retransmission_timeout();
            let Ok(()) = self.timer.set_for_retransmit(now, rto);
          }
          core::cmp::Ordering::Less | core::cmp::Ordering::Equal => {}
        },
      },
      Timer::Idle { .. } => {
        let Ok(()) = self.timer.set_for_idle(now, self.keep_alive);
      }
      Timer::ZeroWindowProbe { .. } | Timer::Close { .. } => {}
    }

    match crate::explicit_answers::Flag::from(
      self.remote_win_len == 0
        && !matches!(
          {
            let Ok(explicit_value) = self.tx_buffer.is_empty();
            explicit_value
          },
          crate::explicit_answers::Emptiness::Empty
        )
        && (matches!(
          {
            let Ok(explicit_value) = self.timer.is_idle();
            explicit_value
          },
          crate::explicit_answers::TimerIdle::Idle
        ) || ack.bytes > 0),
    ) {
      crate::explicit_answers::Flag::Set => {
        let Ok(delay) = self.rtte.retransmission_timeout();
        net_trace!("starting zero-window-probe timer for t+{}", delay);
        let Ok(()) = self.timer.set_for_zero_window_probe(now, delay);
      }
      crate::explicit_answers::Flag::Clear => {}
    }

    match crate::explicit_answers::Flag::from(
      self.remote_win_len != 0
        && matches!(
          {
            let Ok(explicit_value) = self.timer.is_zero_window_probe();
            explicit_value
          },
          crate::explicit_answers::ZeroWindowProbeTimer::Probe
        ),
    ) {
      crate::explicit_answers::Flag::Set => {
        net_trace!("stopping zero-window-probe timer");
        let Ok(()) = self.timer.set_for_idle(now, self.keep_alive);
      }
      crate::explicit_answers::Flag::Clear => {}
    }

    self.receive_payload(cx, ip_repr, repr, payload, payload_offset)
  }

  fn update_ack_delay(&mut self, cx: &Context) -> Result<(), console_core_never::Never> {
    use crate::explicit_answers::{Acknowledgment, ImmediateAcknowledgment};
    let delay = match self.acknowledgment_delay {
      Some(delay) => delay,
      None => return Ok(()),
    };
    let Ok(pending) = self.ack_to_transmit();

    match pending {
      Acknowledgment::Idle => return Ok(()),
      Acknowledgment::Pending => {}
    }

    self.ack_delay_timer = match self.ack_delay_timer {
      AckDelayTimer::Idle => {
        net_trace!("starting delayed ack timer");
        let Ok(now) = cx.now();
        let Ok(deadline) = now.within_limits_add(delay);
        AckDelayTimer::Waiting(deadline)
      }
      waiting @ AckDelayTimer::Waiting(_) => {
        let Ok(immediate) = self.immediate_ack_to_transmit();

        match immediate {
          ImmediateAcknowledgment::Pending => {
            net_trace!("delayed ack timer already started, forcing expiry");
            AckDelayTimer::Immediate
          }
          ImmediateAcknowledgment::Idle => {
            net_trace!("waiting until delayed ack timer expires");
            waiting
          }
        }
      }
      AckDelayTimer::Immediate => {
        net_trace!("delayed ack timer already force-expired");
        AckDelayTimer::Immediate
      }
    };
    Ok(())
  }

  fn receive_payload(
    &mut self,
    cx: &Context,
    ip_repr: &InternetRepresentation,
    repr: &TransmissionControlProtocolRepresentation,
    payload: &[u8],
    payload_offset: u32,
  ) -> Result<
    Option<(
      InternetRepresentation,
      TransmissionControlProtocolRepresentation<'static>,
    )>,
    console_core_never::Never,
  > {
    let payload_len = {
      let Ok(length) = console_core_number_conversion::fitted::<_, u32>(payload.len());
      length
    };

    match payload_len {
      0 => {
        return Ok(None);
      }
      _ => {}
    }

    let Ok(is_empty) = self.assembler.is_empty();
    let assembler_was_empty = matches!(is_empty, crate::explicit_answers::Emptiness::Empty);

    let contig_len = match self.assembler.add_then_remove_front(BufferRegion {
      offset: payload_offset,
      size: payload_len,
    }) {
      Ok(length) => length,
      Err(_full) => {
        net_debug!(
          "assembler: too many holes to add {} octets at offset {}",
          payload_len,
          payload_offset
        );
        return Ok(None);
      }
    };

    net_trace!(
      "rx buffer: receiving {} octets at offset {}",
      payload_len,
      payload_offset
    );
    let Ok(_len_written) = self.rx_buffer.write_unallocated(payload_offset, payload);

    match contig_len {
      0 => {}
      _ => {
        net_trace!(
          "rx buffer: enqueueing {} octets (now {})",
          contig_len,
          {
            let Ok(explicit_value) = self.rx_buffer.len();
            explicit_value
          }
          .wrapping_add(contig_len)
        );
        let Ok(()) = self.rx_buffer.enqueue_unallocated(contig_len);
      }
    }

    {
      let Ok(own_is_empty) = self.assembler.is_empty();

      match own_is_empty {
        crate::explicit_answers::Emptiness::NonEmpty => {
          net_trace!("assembler: {}", self.assembler);
        }
        crate::explicit_answers::Emptiness::Empty => {}
      }
    }

    let Ok(()) = self.update_ack_delay(cx);

    Ok({
      let match_value = {
        let Ok(own_is_empty) = self.assembler.is_empty();

        crate::explicit_answers::Flag::from(
          !matches!(own_is_empty, crate::explicit_answers::Emptiness::Empty)
            || !assembler_was_empty,
        )
      };

      match match_value {
        crate::explicit_answers::Flag::Set => {
          net_trace!("ACKing incoming segment");
          let Ok(ack_reply) = self.ack_reply(ip_repr, repr);

          Some(ack_reply)
        }
        crate::explicit_answers::Flag::Clear => None,
      }
    })
  }
}
