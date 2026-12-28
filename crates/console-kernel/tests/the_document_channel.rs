use console_core_state_machine::SingleEffectMachine;
use console_kernel::document_store::OperationIdentifier;
use console_kernel::interprocess_communication::{
  Call, Event, Packet, RequestIdentifier, Slot, State,
  storage::{Access, Denied, Submission, Window},
  system_call::OPEN_DOCUMENT,
};

fn document(
  packet: Packet,
) -> Result<console_kernel::interprocess_communication::storage::Request, Denied> {
  let Ok(submission) = State::EMPTY.storage_request(packet);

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
  assert_eq!(State::EMPTY.storage_request(echo), Ok(Submission::Message));
  assert_eq!(State::EMPTY.storage_request(stale), Ok(Submission::Invalid));
  let Ok(submitted) = Call::handle(State::EMPTY, Event::Submit(OPEN));
  let newer = Packet {
    identifier: RequestIdentifier(2),
    ..OPEN
  };
  assert_eq!(
    submitted.state.storage_request(newer),
    Ok(Submission::Invalid)
  );
  let Ok(cancelled) = Call::handle(submitted.state, Event::Cancel(OPEN.identifier));
  let Ok(taken) = Call::handle(cancelled.state, Event::Take(OPEN.identifier));
  assert_eq!(taken.state.storage_request(OPEN), Ok(Submission::Invalid));
}

#[test]
fn an_approval_can_only_be_used_once_by_the_matching_received_packet() -> Result<(), Denied> {
  let mut window = Window::default();
  let Ok(operation) = OperationIdentifier::from_wire(9001);
  let write = Packet { operation, ..OPEN };
  let review = document(write)?;
  assert_eq!(review.access, Access::Write);
  assert_eq!(
    window.claim(Slot::Received(write), Access::Write),
    Err(Denied)
  );
  let Ok(()) = window.approve(review);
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
  let mut window = Window::default();
  let review = document(OPEN)?;
  let Ok(()) = window.approve(review);
  let next = Packet {
    identifier: RequestIdentifier(2),
    ..OPEN
  };
  assert_eq!(window.revoke(Slot::Queued(next)), Err(Denied));
  window.revoke(Slot::Queued(OPEN))?;
  assert_eq!(window.revoke(Slot::Queued(OPEN)), Err(Denied));
  assert_eq!(
    window.claim(Slot::Received(OPEN), Access::Read),
    Err(Denied)
  );
  let replacement = document(next)?;
  let Ok(()) = window.approve(replacement);
  assert_eq!(window.revoke(Slot::Queued(OPEN)), Err(Denied));
  window.claim(Slot::Received(next), Access::Read)
}

#[test]
fn queued_reads_preserve_single_use_across_restart_and_failed_delivery() -> Result<(), Denied> {
  use console_kernel::interprocess_communication::storage::ReadQueue;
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
