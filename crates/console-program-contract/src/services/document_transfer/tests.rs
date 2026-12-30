use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Permit {
  Owner,
  Other,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Draft {
  First,
  Revised,
}

const APPROVED: Document<Draft, &str> = Document {
  revision: Draft::First,
  payload: "notes",
};

struct Archive(Document<Draft, &'static str>);

impl Recovery<Draft, &'static str> for Archive {
  fn reopen(&mut self) -> Result<Document<Draft, &'static str>, Failure> {
    Ok(self.0)
  }
}

#[derive(Default)]
struct Peer(Option<&'static str>);

impl Network<&'static str> for Peer {
  fn echo(&mut self, text: &'static str) -> Result<&'static str, Failure> {
    assert_eq!(self.0.replace(text), None);
    Ok(text)
  }
}

#[test]
fn the_peer_only_receives_the_approved_text_once() {
  let Ok(mut transfer) = Transfer::approve(Permit::Owner, APPROVED);
  let mut archive = Archive(APPROVED);
  let mut peer = Peer::default();
  assert_eq!(
    transfer.send(Permit::Other, &mut archive).run(&mut peer),
    Err(Failure::Denied)
  );
  assert_eq!(peer.0, None);
  assert_eq!(
    transfer.send(Permit::Owner, &mut archive).run(&mut peer),
    Ok("notes")
  );
  assert_eq!(peer.0, Some("notes"));
  assert_eq!(
    transfer.send_confirmed(Permit::Owner).run(&mut peer),
    Err(Failure::Spent)
  );
}

#[test]
fn the_approved_revision_and_its_payload_must_both_match() {
  for changed in [
    Document {
      revision: Draft::Revised,
      ..APPROVED
    },
    Document {
      payload: "replacement",
      ..APPROVED
    },
  ] {
    let Ok(mut transfer) = Transfer::approve(Permit::Owner, APPROVED);
    let mut peer = Peer::default();
    assert_eq!(
      transfer
        .send(Permit::Owner, &mut Archive(changed))
        .run(&mut peer),
      Err(Failure::Mismatch)
    );
    assert_eq!(peer.0, None);
  }
}

#[test]
fn late_or_foreign_completions_cannot_settle_an_export() -> Result<(), Failure> {
  let Ok(mut transfer) = Transfer::approve(Permit::Owner, APPROVED);
  transfer
    .confirm(Permit::Owner)
    .run(&mut Archive(APPROVED))?;
  assert_eq!(
    transfer.apply(Permit::Owner, Event::Send),
    Ok(Some(Work::Echo("notes")))
  );
  assert_eq!(transfer.apply(Permit::Owner, Event::Send), Ok(None));
  let Ok(foreign) = transfer.0.observe(Tagged {
    id: Permit::Other,
    value: Event::Echoed(Ok("notes")),
  });
  assert_eq!(foreign, None);
  assert!(matches!(transfer.0.phase, Phase::Sending(_)));

  transfer.cancel(Permit::Owner)?;
  let Ok(late) = transfer.0.observe(Tagged {
    id: Permit::Owner,
    value: Event::Echoed(Ok("notes")),
  });
  assert_eq!(late, None);
  assert!(matches!(
    transfer.0.phase,
    Phase::Failed(Failure::Cancelled)
  ));
  Ok(())
}
