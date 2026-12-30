use console_core_state_machine::SingleEffectMachine;
use console_operating_system_consoleos_interprocess_communication::document_store::OperationIdentifier;
use console_operating_system_consoleos_interprocess_communication::{
  Call, Effect, Event, Packet, RequestIdentifier, Slot, State,
  storage::{Access, Binding, Channel, Denied, Dispatch, Submission, Window, storage_request},
  system_call::OPEN_DOCUMENT,
};

const OWNER: Binding = Binding::Local(1);
const EMPTY: Channel = {
  let Ok(channel) = Channel::new(OWNER);
  channel
};

fn document(
  packet: Packet,
) -> Result<console_operating_system_consoleos_interprocess_communication::storage::Request, Denied>
{
  let Ok(submission) = storage_request(OWNER, State::EMPTY, packet);

  match submission {
    Submission::Document(request) => Ok(request),
    Submission::Invalid | Submission::Message => Err(Denied),
  }
}

const OPEN: Packet = Packet {
  identifier: RequestIdentifier(1),
  operation: None,
  value: OPEN_DOCUMENT,
};

#[test]
fn only_fresh_document_requests_prompt() {
  let echo = Packet { value: 17, ..OPEN };
  let stale = Packet {
    identifier: RequestIdentifier(0),
    ..OPEN
  };
  assert_eq!(
    storage_request(OWNER, State::EMPTY, echo),
    Ok(Submission::Message)
  );
  assert_eq!(
    storage_request(OWNER, State::EMPTY, stale),
    Ok(Submission::Invalid)
  );
  let Ok(submitted) = Call::handle(State::EMPTY, Event::Submit(OPEN));
  let newer = Packet {
    identifier: RequestIdentifier(2),
    ..OPEN
  };
  assert_eq!(
    storage_request(OWNER, submitted.state, newer),
    Ok(Submission::Invalid)
  );
  let Ok(cancelled) = Call::handle(submitted.state, Event::Cancel(OPEN.identifier));
  let Ok(taken) = Call::handle(cancelled.state, Event::Take(OPEN.identifier));
  assert_eq!(
    storage_request(OWNER, taken.state, OPEN),
    Ok(Submission::Invalid)
  );
}

#[test]
fn an_approval_can_only_be_used_once_by_the_matching_received_packet() -> Result<(), Denied> {
  let Ok(mut window) = Window::new(OWNER);
  let Ok(operation) = OperationIdentifier::from_wire(9001);
  let write = Packet { operation, ..OPEN };
  let review = document(write)?;
  assert_eq!(review.access, Access::Write);
  assert_eq!(
    window.claim(Slot::Received(write), Access::Write),
    Err(Denied)
  );
  window.approve(review)?;
  assert_eq!(
    window.claim(Slot::Queued(write), Access::Write),
    Err(Denied)
  );
  assert_eq!(
    window.claim(Slot::Received(OPEN), Access::Read),
    Err(Denied)
  );
  assert_eq!(
    window.claim(Slot::Received(write), Access::Read),
    Err(Denied)
  );
  let changed = Packet { value: 33, ..write };
  assert_eq!(
    window.claim(Slot::Received(changed), Access::Write),
    Err(Denied)
  );
  window.claim(Slot::Received(write), Access::Write)?;
  assert_eq!(
    window.claim(Slot::Received(write), Access::Write),
    Err(Denied)
  );
  Ok(())
}

#[test]
fn queued_revocation_is_exact_and_cannot_revoke_a_successor() -> Result<(), Denied> {
  let Ok(mut window) = Window::new(OWNER);
  let review = document(OPEN)?;
  window.approve(review)?;
  let next = Packet {
    identifier: RequestIdentifier(2),
    ..OPEN
  };
  let successor = document(next)?;
  assert_eq!(window.approve(successor), Err(Denied));
  assert_eq!(window.revoke(Slot::Queued(next)), Err(Denied));
  window.revoke(Slot::Queued(OPEN))?;
  assert_eq!(window.revoke(Slot::Queued(OPEN)), Err(Denied));
  assert_eq!(
    window.claim(Slot::Received(OPEN), Access::Read),
    Err(Denied)
  );
  let replacement = document(next)?;
  window.approve(replacement)?;
  assert_eq!(window.revoke(Slot::Queued(OPEN)), Err(Denied));
  window.claim(Slot::Received(next), Access::Read)
}

#[test]
fn queued_reads_preserve_single_use_across_restart_and_failed_delivery() -> Result<(), Denied> {
  use console_operating_system_consoleos_interprocess_communication::storage::ReadQueue;
  let mut queue = ReadQueue::default();
  let first = RequestIdentifier(1);
  let next = RequestIdentifier(2);
  let last = RequestIdentifier(3);

  fn read(calls: &mut u32) -> Result<u32, Denied> {
    use console_core_arithmetic::WithinLimitsAdd;
    *calls = calls.within_limits_add(1);
    Ok(42)
  }

  fn fail_delivery(queue: &mut ReadQueue, failed: RequestIdentifier) -> Result<(), Denied> {
    queue.allow_once(failed)?;
    assert_eq!(
      queue.deliver(failed, &mut (), |_| Err::<(), _>(7)),
      Ok(Err(7))
    );
    Ok(())
  }

  fn revoke_across_restart(
    queue: &mut ReadQueue,
    [first, next]: [RequestIdentifier; 2],
  ) -> Result<(), Denied> {
    queue.allow_once(next)?;
    assert_eq!(queue.revoke(first), Err(Denied));
    queue.revoke(next)?;
    queue.restart()
  }

  let mut calls = 0;
  assert_eq!(queue.deliver(first, &mut calls, read), Err(Denied));
  queue.allow_once(first)?;
  assert_eq!(queue.deliver(next, &mut calls, read), Err(Denied));
  assert_eq!(queue.deliver(first, &mut calls, read), Ok(Ok(42)));
  assert_eq!(queue.deliver(first, &mut calls, read), Err(Denied));
  revoke_across_restart(&mut queue, [first, next])?;
  assert_eq!(queue.deliver(next, &mut calls, read), Err(Denied));
  assert_eq!(queue.allow_once(next), Err(Denied));
  queue.allow_once(last)?;
  queue.restart()?;
  assert_eq!(queue.deliver(last, &mut calls, read), Err(Denied));
  let failed = RequestIdentifier(4);
  fail_delivery(&mut queue, failed)?;
  assert_eq!(queue.deliver(failed, &mut calls, read), Err(Denied));
  assert_eq!(calls, 1);
  Ok(())
}

#[test]
fn transport_and_permission_commit_together() -> Result<(), Denied> {
  let review = document(OPEN)?;
  let mut channel = EMPTY;
  let Ok(proposed) = channel.submit(Dispatch::Approved(review));
  assert_eq!(proposed.effect, Some(Effect::Reserved));
  assert_eq!(channel.slot(), Ok(Slot::Free));
  let Ok(retried) = channel.submit(Dispatch::Plain(OPEN));
  channel = retried.state;
  let Ok(delivered) = channel.observe(Event::Receive(OPEN));
  assert_eq!(delivered, Some(Effect::Received));
  assert_eq!(channel.claim(Access::Read), Err(Denied));

  let mut approved = proposed.state;
  assert_eq!(approved.claim(Access::Read), Err(Denied));
  let wrong = Packet { value: 42, ..OPEN };
  let Ok(unmatched) = approved.observe(Event::Receive(wrong));
  assert_eq!(unmatched, None);
  assert_eq!(approved.revoke(wrong), Err(Denied));
  let Ok(received) = approved.observe(Event::Receive(OPEN));
  assert_eq!(received, Some(Effect::Received));
  assert_eq!(approved.revoke(OPEN), Err(Denied));
  assert_eq!(approved.claim(Access::Write), Err(Denied));
  approved.claim(Access::Read)?;
  assert_eq!(approved.claim(Access::Read), Err(Denied));
  Ok(())
}

#[test]
fn restart_settles_once_and_keeps_retired_request_numbers() -> Result<(), Denied> {
  let review = document(OPEN)?;
  let Ok(queued) = EMPTY.submit(Dispatch::Approved(review));
  let Ok(received) = Channel::handle(queued.state, Event::Receive(OPEN));

  for saved in [queued.state, received.state] {
    let Ok(restarted) = Channel::initialize(&OWNER, Some(saved));
    assert!(matches!(restarted.effect, Some(Effect::Refunded { .. })));
    let Ok(again) = Channel::initialize(&OWNER, Some(restarted.state));
    assert_eq!(again.effect, None);
    let mut channel = again.state;
    assert_eq!(channel.reserved(), Ok(0));
    assert_eq!(channel.claim(Access::Read), Err(Denied));
    let Ok(claimed) = channel.observe(Event::Take(OPEN.identifier));
    assert!(matches!(claimed, Some(Effect::Claimed(_))));
    let Ok(replay) = channel.submit(Dispatch::Approved(review));
    assert_eq!(replay.effect, None);
  }

  Ok(())
}

#[test]
fn settlement_discards_unspent_grants_and_stale_events_leave_the_successor_alone()
-> Result<(), Denied> {
  let review = document(OPEN)?;
  let next = Packet {
    identifier: RequestIdentifier(2),
    ..OPEN
  };
  let successor = document(next)?;

  for end in [
    Event::Cancel(OPEN.identifier),
    Event::ServerExit,
    Event::ClientExit,
  ] {
    let Ok(reserved) = EMPTY.submit(Dispatch::Approved(review));
    let mut channel = reserved.state;
    let Ok(refund) = channel.observe(end);
    assert!(matches!(refund, Some(Effect::Refunded { .. })));
    let Ok(plain) = EMPTY.submit(Dispatch::Plain(OPEN));
    let Ok(settled) = Channel::handle(plain.state, end);
    assert_eq!(channel, settled.state);
    let Ok(_taken) = channel.observe(Event::Take(OPEN.identifier));
    assert_eq!(channel.slot(), Ok(Slot::Free));
    let Ok(stale) = channel.submit(Dispatch::Approved(review));
    assert_eq!(stale.effect, None);
    let Ok(replacement) = channel.submit(Dispatch::Approved(successor));
    channel = replacement.state;
    let Ok(late) = channel.observe(Event::Cancel(OPEN.identifier));
    assert_eq!(late, None);
    assert_eq!(channel.revoke(OPEN), Err(Denied));
    let Ok(delivered) = channel.observe(Event::Receive(next));
    assert_eq!(delivered, Some(Effect::Received));
    channel.claim(Access::Read)?;
  }

  Ok(())
}

#[test]
fn a_write_needs_the_reviewed_access_and_cannot_be_claimed_after_revocation() -> Result<(), Denied>
{
  let Ok(operation) = OperationIdentifier::from_wire(9001);
  let packet = Packet { operation, ..OPEN };
  let request = document(packet)?;
  let mut altered = request;
  altered.access = Access::Read;
  let Ok(rejected) = EMPTY.submit(Dispatch::Approved(altered));
  assert_eq!(rejected.effect, None);
  assert_eq!(rejected.state, EMPTY);
  let Ok(accepted) = EMPTY.submit(Dispatch::Approved(request));
  let mut channel = accepted.state;
  channel.revoke(packet)?;
  assert_eq!(channel.revoke(packet), Err(Denied));
  let Ok(delivered) = channel.observe(Event::Receive(packet));
  assert_eq!(delivered, Some(Effect::Received));
  assert_eq!(channel.claim(Access::Write), Err(Denied));
  Ok(())
}

#[test]
fn identical_packets_on_separate_channels_cannot_share_a_review() -> Result<(), Denied> {
  let approval = document(OPEN)?;
  let Ok(other) = Channel::new(Binding::Local(2));
  let Ok(refused) = other.submit(Dispatch::Approved(approval));
  assert_eq!(refused.effect, None);
  assert_eq!(refused.state, other);
  let Ok(allowed) = EMPTY.submit(Dispatch::Approved(approval));
  assert_eq!(allowed.effect, Some(Effect::Reserved));
  Ok(())
}

#[test]
fn the_caller_comes_from_the_kernel_endpoint() -> Result<(), console_kernel::handles::HandleError>
{
  use console_kernel::handles::{ByteCount, Kernel};
  let mut boot = Kernel::boot_with_memory_backing(ByteCount(65536), ByteCount(0), 0)?;
  let client = boot.kernel.create_process(boot.root, boot.root_job)?;
  let other = boot.kernel.create_process(boot.root, boot.root_job)?;
  let Ok(channel) = Channel::new(Binding::Client {
    process: client.id,
    channel: client.channel,
  });
  assert_eq!(channel.authorize_client(client.id), Ok(()));
  assert_eq!(channel.authorize_client(other.id), Err(Denied));
  assert_eq!(EMPTY.authorize_client(client.id), Err(Denied));
  Ok(())
}
