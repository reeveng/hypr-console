//! Inductive checks on the production transition for one fresh approval.
//! The caller has already checked consent. Only the authenticated recovery
//! provider supplies Reopened events. No assumption about its reply bytes,
//! event order, grant freshness on incoming events or successful I/O.
//! This proof stops at an emitted effect, before any driver or device.

use super::*;

type Payload = [u8; 8];
type Record = Document<u64, Payload>;
type State = Session<u64, u64, Payload>;
type Step = Event<u64, Payload>;

fn document() -> Record {
  Document {
    revision: kani::any(),
    payload: kani::any(),
  }
}

fn failure() -> Failure {
  match kani::any::<u8>() {
    0 => Failure::Denied,
    1 => Failure::Cancelled,
    2 => Failure::Revoked,
    3 => Failure::InvalidReceipt,
    4 => Failure::Storage,
    5 => Failure::Mismatch,
    6 => Failure::Network,
    7 => Failure::Expired,
    8 => Failure::Spent,
    _ => Failure::Unconfirmed,
  }
}

fn event() -> Step {
  match kani::any::<u8>() {
    0 => Event::Confirm,
    1 => Event::Reopened(Ok(document())),
    2 => Event::Reopened(Err(failure())),
    3 => Event::Send,
    4 => Event::Echoed(Ok(kani::any())),
    5 => Event::Echoed(Err(failure())),
    6 => Event::Cancel,
    _ => Event::Revoke,
  }
}

fn invariant(phase: Phase<u64, Payload>, approved: Record) -> u8 {
  match phase {
    Phase::Approved(record) => {
      assert_eq!(record, approved);
      0
    }
    Phase::Checking(record) => {
      assert_eq!(record, approved);
      1
    }
    Phase::Confirmed(bytes) => {
      assert_eq!(bytes, approved.payload);
      2
    }
    Phase::Sending(bytes) => {
      assert_eq!(bytes, approved.payload);
      3
    }
    Phase::Delivered | Phase::Failed(_) => 4,
  }
}

#[kani::proof]
fn fresh_approval_starts_before_any_io() {
  let grant = kani::any::<u64>();
  let approved = document();
  let Ok(start) = State::initialize(
    &Tagged {
      id: grant,
      value: approved,
    },
    None,
  );
  assert_eq!(start.state.grant, grant);
  assert_eq!(invariant(start.state.phase, approved), 0);
  assert!(start.effect.is_none());
}

#[kani::proof]
fn only_an_exact_reopen_can_authorize_one_send() {
  let grant = kani::any::<u64>();
  let approved = document();
  let phase = match kani::any::<u8>() {
    0 => Phase::Approved(approved),
    1 => Phase::Checking(approved),
    2 => Phase::Confirmed(approved.payload),
    3 => Phase::Sending(approved.payload),
    4 => Phase::Delivered,
    _ => Phase::Failed(failure()),
  };
  let before = invariant(phase, approved);
  let id = kani::any::<u64>();
  let value = event();
  let accepts = id == grant;
  let reopen = accepts && before == 0 && matches!(value, Event::Confirm);
  let confirm =
    accepts && before == 1 && matches!(value,Event::Reopened(Ok(record)) if record == approved);
  let send = accepts && before == 2 && matches!(value, Event::Send);
  let reopen_failed = accepts
    && before == 1
    && match &value {
      Event::Reopened(Ok(recovered)) => *recovered != approved,
      Event::Reopened(Err(_)) => true,
      _ => false,
    };
  let echo_failed = accepts
    && before == 3
    && match &value {
      Event::Echoed(Ok(echo)) => *echo != approved.payload,
      Event::Echoed(Err(_)) => true,
      _ => false,
    };
  let deliver = accepts
    && before == 3
    && matches!(value,Event::Echoed(Ok(bytes)) if bytes == approved.payload);
  let cancel = accepts && matches!(value, Event::Cancel);
  let revoke = accepts && matches!(value, Event::Revoke);
  let Ok(next) = State::handle(Session { grant, phase }, Tagged { id, value });
  let after = invariant(next.state.phase, approved);
  assert_eq!(next.state.grant, grant);
  assert!(after >= before);
  assert_eq!(
    next.effect,
    if send {
      Some(Work::Echo(approved.payload))
    } else if reopen {
      Some(Work::Reopen)
    } else {
      None
    }
  );
  assert_eq!(after == 1 && before != 1, reopen);
  assert_eq!(after == 2 && before != 2, confirm);
  assert_eq!(after == 3 && before != 3, send);
  assert_eq!(
    matches!(next.state.phase, Phase::Delivered),
    deliver || matches!(phase, Phase::Delivered)
  );

  if !accepts {
    assert_eq!(after, before);
  }

  if reopen_failed || echo_failed {
    assert!(matches!(next.state.phase, Phase::Failed(_)));
  }

  if before < 4 && cancel {
    assert!(matches!(
      next.state.phase,
      Phase::Failed(Failure::Cancelled)
    ));
  }

  if before < 4 && revoke {
    assert!(matches!(next.state.phase, Phase::Failed(Failure::Revoked)));
  }

  if let Phase::Failed(fault) = phase {
    assert!(matches!(next.state.phase,Phase::Failed(same) if same == fault));
  }

  kani::cover!(send);
  kani::cover!(confirm);
  kani::cover!(revoke && before == 2);
  kani::cover!(deliver);
}

struct Disk(Option<Result<Record, Failure>>);

impl Recovery<u64, Payload> for Disk {
  fn reopen(&mut self) -> Result<Record, Failure> {
    self.0.take().expect("recovery attempted twice")
  }
}

struct Link {
  sent: Option<Payload>,
  reply: Result<Payload, Failure>,
}

impl Network<Payload> for Link {
  fn echo(&mut self, payload: Payload) -> Result<Payload, Failure> {
    assert!(self.sent.replace(payload).is_none());
    self.reply
  }
}

#[kani::proof]
fn the_public_send_effect_obeys_the_approval_even_when_retried() {
  let approved = document();
  let grant = kani::any::<u64>();
  let presented = kani::any::<u64>();
  let recovered = if kani::any() {
    Ok(document())
  } else {
    Err(failure())
  };
  let reply = if kani::any() {
    Ok(kani::any())
  } else {
    Err(failure())
  };
  let mut disk = Disk(Some(recovered));
  let mut link = Link { sent: None, reply };
  let Ok(mut transfer) = Transfer::approve(grant, approved);
  let result = transfer.send(presented, &mut disk).run(&mut link);
  let allowed = grant == presented && recovered == Ok(approved);
  assert_eq!(disk.0.is_none(), grant == presented);
  assert_eq!(link.sent, allowed.then_some(approved.payload));
  assert_eq!(result.is_ok(), allowed && reply == Ok(approved.payload));
  let retry = transfer.send(presented, &mut disk).run(&mut link);
  assert!(retry.is_err());
  assert_eq!(link.sent, allowed.then_some(approved.payload));
  kani::cover!(result.is_ok());
  kani::cover!(allowed && reply.is_err());
}
