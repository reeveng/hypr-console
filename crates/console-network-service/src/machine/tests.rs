use super::*;

type Network = NetworkMachine<(), ()>;

#[test]
fn draining_checks_for_shutdown_between_packets() {
  let Ok(start) = Network::initialize(&(), None);
  assert_eq!(start.effect, Some(Effect::Wait(Wait::Continue)));
  let Ok(now) = Instant::from_millis(10);
  let ready = Reply::Observed(Observation::Ready(now), Completions::Waiting);
  let Ok(receive) = Network::handle(start.state, ready);
  assert_eq!(receive.effect, Some(Effect::Receive(now)));
  let Ok(work) = Network::handle(
    receive.state,
    Reply::Received(ReceivePollOutcome::PacketProcessed),
  );
  assert_eq!(work.effect, Some(Effect::ProcessApplication(now)));
  let Ok(send) = Network::handle(work.state, Reply::Processed(ApplicationWork::Drained));
  assert_eq!(send.effect, Some(Effect::Transmit(now)));
  let Ok(next) = Network::handle(send.state, Reply::Transmitted(SocketPollOutcome::None));
  assert_eq!(next.effect, Some(Effect::Wait(Wait::Continue)));
  assert_eq!(
    next.state,
    State::Waiting {
      previous: now,
      receive: ReceiveWork::Drain
    }
  );
  let Ok(stopped) = Network::handle(
    next.state,
    Reply::Observed(Observation::Shutdown, Completions::Both),
  );
  assert_eq!(stopped.state, State::Stopped(Ok(ServiceStop::Shutdown)));
  assert_eq!(stopped.effect, None);
}

#[test]
fn application_backlog_skips_receive_until_a_device_signal_arrives() {
  let now = Instant::ZERO;
  let Ok(work) = Network::handle(
    State::Receiving(now),
    Reply::Received(ReceivePollOutcome::None),
  );
  let Ok(send) = Network::handle(work.state, Reply::Processed(ApplicationWork::MorePending));
  let Ok(next) = Network::handle(send.state, Reply::Transmitted(SocketPollOutcome::None));
  assert_eq!(next.effect, Some(Effect::Wait(Wait::Continue)));

  for (sources, effect) in [
    (Completions::Waiting, Effect::ProcessApplication(now)),
    (Completions::Second, Effect::ProcessApplication(now)),
    (Completions::First, Effect::Receive(now)),
    (Completions::Both, Effect::Receive(now)),
  ] {
    let waiting = State::Waiting {
      previous: now,
      receive: ReceiveWork::WaitForDevice,
    };
    let Ok(turn) = Network::handle(waiting, Reply::Observed(Observation::Ready(now), sources));
    assert_eq!(turn.effect, Some(effect));
  }
}

#[test]
fn a_full_transmit_buffer_suppresses_only_due_deadlines() {
  let Ok(now) = Instant::from_millis(10);
  let Ok(future) = Instant::from_millis(11);

  for (outcome, deadline, expected) in [
    (
      SocketPollOutcome::TransmitBufferUnavailable,
      Instant::ZERO,
      None,
    ),
    (SocketPollOutcome::TransmitBufferUnavailable, now, None),
    (
      SocketPollOutcome::TransmitBufferUnavailable,
      future,
      Some(future),
    ),
    (SocketPollOutcome::SocketStateChanged, now, Some(now)),
    (SocketPollOutcome::None, now, Some(now)),
  ] {
    let active = State::Processing {
      observed_at: now,
      receive: ReceiveWork::WaitForDevice,
    };
    let Ok(sending) = Network::handle(active, Reply::Processed(ApplicationWork::Drained));
    assert_eq!(sending.effect, Some(Effect::Transmit(now)));
    let Ok(poll) = Network::handle(sending.state, Reply::Transmitted(outcome));
    assert_eq!(poll.effect, Some(Effect::PollDeadline(now)));
    let Ok(next) = Network::handle(poll.state, Reply::Deadline(Some(deadline)));
    assert_eq!(next.effect, Some(Effect::Wait(Wait::Until(expected))));
  }
}

#[test]
fn a_failure_stops_work_and_late_replies_cannot_restart_it() {
  let Ok(start) = Network::initialize(&(), None);
  let Ok(wrong) = Network::handle(start.state, Reply::Deadline(None));
  assert_eq!(
    wrong.state,
    State::Stopped(Err(ServiceError::UnexpectedCompletion))
  );
  assert_eq!(wrong.effect, None);
  let Ok(failed) = Network::handle(
    State::Receiving(Instant::ZERO),
    Reply::Failed(ServiceError::Host(())),
  );
  assert_eq!(failed.state, State::Stopped(Err(ServiceError::Host(()))));
  assert_eq!(failed.effect, None);
  let Ok(late) = Network::handle(failed.state, Reply::Received(ReceivePollOutcome::None));
  assert_eq!(late.state, State::Stopped(Err(ServiceError::Host(()))));
  assert_eq!(late.effect, None);
}

#[test]
fn a_failed_transmission_discards_the_pending_deadline_poll() {
  let active = State::Processing {
    observed_at: Instant::ZERO,
    receive: ReceiveWork::WaitForDevice,
  };
  let Ok(sending) = Network::handle(active, Reply::Processed(ApplicationWork::Drained));
  let Ok(failed) = Network::handle(sending.state, Reply::Failed(ServiceError::Host(())));
  assert_eq!(failed.effect, None);
  let Ok(late) = Network::handle(failed.state, Reply::Transmitted(SocketPollOutcome::None));
  assert_eq!(late.state, State::Stopped(Err(ServiceError::Host(()))));
  assert_eq!(late.effect, None);
}

#[test]
fn a_final_drain_consumes_no_more_application_or_socket_work() {
  let active = State::Processing {
    observed_at: Instant::ZERO,
    receive: ReceiveWork::Drain,
  };
  let Ok(last) = Network::handle(active, Reply::Processed(ApplicationWork::Finished));
  assert_eq!(last.state, State::Draining);
  assert_eq!(last.effect, Some(Effect::Drain));
  let Ok(done) = Network::handle(last.state, Reply::Drained);
  assert_eq!(done.state, State::Stopped(Ok(ServiceStop::Drained)));
  assert_eq!(done.effect, None);
  let Ok(stale) = Network::handle(done.state, Reply::Processed(ApplicationWork::MorePending));
  assert_eq!(stale.state, State::Stopped(Ok(ServiceStop::Drained)));
  assert_eq!(stale.effect, None);
}
