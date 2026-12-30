use super::*;
use crate::interprocess_communication::document_store::Document;

const AUTHORIZED: Grant = Grant(42);
const OTHER: Grant = Grant(99);
const BODY: [u8; 8] = *b"document";
const RECEIPT: [u8; 16] = *b"\x01\0\0\0\0\0\0\0document";

enum Source {
  Ready(Option<Document>),
  Failed,
  Used,
}

impl Recovery for Source {
  type Error = Failure;

  fn reopen(&mut self) -> Result<Option<Document>, Failure> {
    match core::mem::replace(self, Self::Used) {
      Self::Ready(document) => Ok(document),
      Self::Failed | Self::Used => Err(Failure::Storage),
    }
  }
}

fn source(record: [u8; 16]) -> Result<Source, Failure> {
  let store = Record
    .decode_effect(&record)
    .run(&mut ())
    .map_err(|_| Failure::InvalidReceipt)?;
  let Ok(document) = store.published();
  Ok(Source::Ready(document))
}

struct Peer {
  sent: Option<[u8; 8]>,
  reply: Result<[u8; 8], Failure>,
}

impl Default for Peer {
  fn default() -> Self {
    Self {
      sent: None,
      reply: Ok(BODY),
    }
  }
}

impl Network for Peer {
  fn echo(&mut self, bytes: [u8; 8]) -> Result<[u8; 8], Failure> {
    assert_eq!(
      self.sent.replace(bytes),
      None,
      "a second send reached the peer"
    );
    self.reply
  }
}

#[test]
fn approval_requires_a_live_grant_and_an_occupied_canonical_receipt() {
  assert!(matches!(
    Transfer::approve(Grant(0), RECEIPT),
    Err(Failure::Denied)
  ));

  for malformed in [[0; 16], *b"\0\0\0\0\0\0\0\0document"] {
    assert!(matches!(
      Transfer::approve(AUTHORIZED, malformed),
      Err(Failure::InvalidReceipt)
    ));
  }
}

#[test]
fn constructing_dropping_and_denied_requests_leave_the_approval_unspent() -> Result<(), Failure> {
  let mut transfer = Transfer::approve(AUTHORIZED, RECEIPT)?;
  let mut volume = source(RECEIPT)?;
  let mut peer = Peer::default();
  drop(transfer.send::<_, Peer>(AUTHORIZED, &mut volume));
  assert_eq!(
    transfer.send_confirmed(AUTHORIZED).run(&mut peer),
    Err(Failure::Unconfirmed)
  );
  assert_eq!(transfer.cancel(OTHER), Err(Failure::Denied));
  assert_eq!(
    transfer.confirm(OTHER).run(&mut volume),
    Err(Failure::Denied)
  );
  assert!(matches!(volume, Source::Ready(_)));
  assert_eq!(peer.sent, None);

  transfer.confirm(AUTHORIZED).run(&mut volume)?;
  assert_eq!(transfer.revoke(OTHER), Err(Failure::Denied));
  assert_eq!(
    transfer.send_confirmed(OTHER).run(&mut peer),
    Err(Failure::Denied)
  );
  assert_eq!(peer.sent, None);
  assert_eq!(transfer.send_confirmed(AUTHORIZED).run(&mut peer), Ok(BODY));
  assert_eq!(peer.sent, Some(BODY));
  assert_eq!(
    transfer.send_confirmed(AUTHORIZED).run(&mut peer),
    Err(Failure::Spent)
  );
  Ok(())
}

#[test]
fn reopening_must_match_both_operation_and_bytes() -> Result<(), Failure> {
  for different in [
    [0; 16],
    *b"\x02\0\0\0\0\0\0\0document",
    *b"\x01\0\0\0\0\0\0\0changed!",
  ] {
    let mut transfer = Transfer::approve(AUTHORIZED, RECEIPT)?;
    let mut volume = source(different)?;
    let mut peer = Peer::default();
    assert_eq!(
      transfer.send(AUTHORIZED, &mut volume).run(&mut peer),
      Err(Failure::Mismatch)
    );
    assert_eq!(peer.sent, None);
    assert_eq!(
      transfer.send_confirmed(AUTHORIZED).run(&mut peer),
      Err(Failure::Mismatch)
    );
  }

  Ok(())
}

#[test]
fn failed_recovery_and_revocation_cannot_disclose_the_body() -> Result<(), Failure> {
  let mut transfer = Transfer::approve(AUTHORIZED, RECEIPT)?;
  let mut failed = Source::Failed;
  let mut peer = Peer::default();
  assert_eq!(
    transfer.send(AUTHORIZED, &mut failed).run(&mut peer),
    Err(Failure::Storage)
  );

  let mut approved = Transfer::approve(OTHER, RECEIPT)?;
  let mut volume = source(RECEIPT)?;
  approved.confirm(OTHER).run(&mut volume)?;
  approved.revoke(OTHER)?;
  assert_eq!(
    approved.send_confirmed(OTHER).run(&mut peer),
    Err(Failure::Revoked)
  );
  assert_eq!(peer.sent, None);
  Ok(())
}

#[test]
fn failure_timeout_or_an_incorrect_echo_never_resends() -> Result<(), Failure> {
  for (reply, expected) in [
    (Err(Failure::Network), Err(Failure::Network)),
    (Err(Failure::Expired), Err(Failure::Expired)),
    (Ok(*b"changed!"), Err(Failure::Mismatch)),
  ] {
    let mut transfer = Transfer::approve(AUTHORIZED, RECEIPT)?;
    let mut volume = source(RECEIPT)?;
    let mut peer = Peer { sent: None, reply };
    assert_eq!(
      transfer.send(AUTHORIZED, &mut volume).run(&mut peer),
      expected
    );
    assert_eq!(peer.sent, Some(BODY));
    assert_eq!(transfer.send_confirmed(AUTHORIZED).run(&mut peer), expected);
  }

  Ok(())
}

#[test]
fn cancellation_retires_approval_before_reopening() -> Result<(), Failure> {
  let mut transfer = Transfer::approve(AUTHORIZED, RECEIPT)?;
  transfer.cancel(AUTHORIZED)?;
  let mut volume = source(RECEIPT)?;
  let mut peer = Peer::default();
  assert_eq!(
    transfer.send(AUTHORIZED, &mut volume).run(&mut peer),
    Err(Failure::Cancelled)
  );
  assert!(matches!(volume, Source::Ready(_)));
  assert_eq!(peer.sent, None);
  Ok(())
}
