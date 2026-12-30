//! Exercise the grant boundary through the native OS facade.
use console_kernel::ByteCount;
use console_kernel::identifiers::Uuid;
use console_operating_system_consoleos::events::{
  Begin, BeginError, Completion, Correlation, DeviceId, Envelope, EventId, Grant, OperationId,
  OperationSlot, Refund, Settlement, Source, TargetId, Tick,
};
use core::num::NonZeroU64;

const OWNER: Source = Source::Kernel;
const PROVIDER: Source = Source::Device(DeviceId(5));
const REQUEST: Begin = Begin {
  operation: OperationId(3),
  target: TargetId(7),
  reserved: ByteCount(32),
};

fn slot(bits: u128) -> Result<OperationSlot, BeginError> {
  let Ok(id) = Uuid::from_bits(bits);
  let lifetime = NonZeroU64::new(4).ok_or(BeginError::DeadlineOverflow)?;
  let Ok(slot) = OperationSlot::new(Grant {
    id,
    owner: OWNER,
    operation: REQUEST.operation,
    target: REQUEST.target,
    replies_from: PROVIDER,
    limit: REQUEST.reserved,
    lifetime,
  });
  Ok(slot)
}

fn reply(
  source: Source,
  correlation: Correlation,
) -> Result<Envelope<Completion<u8>>, console_core_never::Never> {
  let Ok(id) = EventId::from_bits(100);
  Envelope::from_context(
    id,
    source,
    Completion {
      correlation,
      value: 42,
    },
  )
}

#[test]
fn refusals_leave_the_owner_and_deadline_intact() -> Result<(), BeginError> {
  let mut active = slot(1)?;
  let start = Tick(10);
  let denied = Err(BeginError::Denied);
  assert_eq!(active.begin(PROVIDER, REQUEST, start), denied);

  for request in [
    Begin {
      target: TargetId(8),
      ..REQUEST
    },
    Begin {
      operation: OperationId(4),
      ..REQUEST
    },
  ] {
    assert_eq!(active.begin(OWNER, request, start), denied);
  }

  let excessive = Begin {
    reserved: ByteCount(33),
    ..REQUEST
  };
  assert_eq!(
    active.begin(OWNER, excessive, start),
    Err(BeginError::OverBudget)
  );
  assert_eq!(
    active.begin(OWNER, REQUEST, Tick(u64::MAX)),
    Err(BeginError::DeadlineOverflow)
  );
  assert_eq!(active.deadline(), Ok(None));

  let key = active.begin(OWNER, REQUEST, start)?;
  assert_eq!(
    active.begin(OWNER, REQUEST, Tick(11)),
    Err(BeginError::Busy)
  );
  assert_eq!(
    active.cancel(PROVIDER, key, Tick(11)),
    Ok(Settlement::Ignored)
  );
  let Ok(forged) = reply(OWNER, key);
  assert_eq!(active.complete(forged, Tick(12)), Ok(Settlement::Ignored));
  assert_eq!(active.expire(Tick(13)), Ok(Settlement::Ignored));
  assert_eq!(active.deadline(), Ok(Some(Tick(14))));
  let Ok(real) = reply(PROVIDER, key);
  let refund = Refund {
    owner: OWNER,
    bytes: REQUEST.reserved,
  };
  assert_eq!(
    active.complete(real, Tick(14)),
    Ok(Settlement::Expired(refund))
  );
  assert_eq!(active.expire(Tick(14)), Ok(Settlement::Ignored));
  assert_eq!(active.deadline(), Ok(None));
  Ok(())
}

#[test]
fn timeout_and_replacement_do_not_revive_previous_authority() -> Result<(), BeginError> {
  let mut original = slot(1)?;
  let old = original.begin(OWNER, REQUEST, Tick(0))?;
  let original_refund = Refund {
    owner: OWNER,
    bytes: REQUEST.reserved,
  };
  assert_eq!(
    original.revoke(Tick(1)),
    Ok(Settlement::Complete {
      value: (),
      refund: original_refund
    })
  );

  let mut active = slot(2)?;
  let expired = active.begin(OWNER, REQUEST, Tick(2))?;
  let Ok(late) = reply(PROVIDER, old);
  assert_eq!(active.complete(late, Tick(3)), Ok(Settlement::Ignored));
  let refund = Refund {
    owner: OWNER,
    bytes: REQUEST.reserved,
  };
  assert_eq!(active.expire(Tick(6)), Ok(Settlement::Expired(refund)));
  let retry = Begin {
    reserved: ByteCount(8),
    ..REQUEST
  };
  let fresh = active.begin(OWNER, retry, Tick(7))?;
  let Ok(stale) = reply(PROVIDER, expired);
  assert_eq!(active.complete(stale, Tick(8)), Ok(Settlement::Ignored));
  assert_eq!(
    active.cancel(OWNER, expired, Tick(8)),
    Ok(Settlement::Ignored)
  );
  let Ok(valid) = reply(PROVIDER, fresh);
  let retry_refund = Refund {
    owner: OWNER,
    bytes: retry.reserved,
  };
  assert_eq!(
    active.complete(valid, Tick(9)),
    Ok(Settlement::Complete {
      value: 42,
      refund: retry_refund
    })
  );
  assert_eq!(active.revoke(Tick(10)), Ok(Settlement::Ignored));
  Ok(())
}

#[test]
fn only_authorized_claims_can_retire_overdue_work() -> Result<(), BeginError> {
  let mut active = slot(4)?;
  let first = active.begin(OWNER, REQUEST, Tick(0))?;
  let due = Tick(4);
  let Ok(forged) = reply(OWNER, first);
  assert_eq!(active.complete(forged, due), Ok(Settlement::Ignored));
  assert_eq!(active.cancel(PROVIDER, first, due), Ok(Settlement::Ignored));
  assert_eq!(active.deadline(), Ok(Some(due)));
  let refund = || Refund {
    owner: OWNER,
    bytes: REQUEST.reserved,
  };
  assert_eq!(
    active.cancel(OWNER, first, due),
    Ok(Settlement::Expired(refund()))
  );
  assert_eq!(active.expire(due), Ok(Settlement::Ignored));

  let next = active.begin(OWNER, REQUEST, due)?;
  assert_ne!(first, next);
  let later = Tick(9);
  let Ok(stale) = reply(PROVIDER, first);
  assert_eq!(active.complete(stale, later), Ok(Settlement::Ignored));
  assert_eq!(active.cancel(OWNER, first, later), Ok(Settlement::Ignored));
  assert_eq!(active.deadline(), Ok(Some(Tick(8))));
  assert_eq!(active.revoke(later), Ok(Settlement::Expired(refund())));
  Ok(())
}

#[test]
fn the_timer_can_retire_silent_work_without_a_provider_reply() -> Result<(), BeginError> {
  use console_core_time::Duration;
  use console_operating_system_consoleos::timers::Timer;
  use console_program_contract::services::{Clock, identity::Operation};

  let mut active = slot(3)?;
  let key = active.begin(OWNER, REQUEST, Tick(0))?;
  let end = Tick(4);
  assert_eq!(active.deadline(), Ok(Some(end)));
  let mut timer = Timer::default();
  let delay = Duration::from_millis(end.0);
  let alarm = Operation(1);
  assert_eq!(timer.schedule(delay), Ok(alarm));
  assert_eq!(timer.advance(Duration::from_millis(3)), Ok(None));
  assert_eq!(timer.advance(delay), Ok(Some(alarm)));
  let refund = Refund {
    owner: OWNER,
    bytes: REQUEST.reserved,
  };
  assert_eq!(active.expire(end), Ok(Settlement::Expired(refund)));
  let Ok(late) = reply(PROVIDER, key);
  assert_eq!(active.complete(late, Tick(5)), Ok(Settlement::Ignored));
  assert_eq!(active.revoke(Tick(5)), Ok(Settlement::Ignored));
  Ok(())
}
