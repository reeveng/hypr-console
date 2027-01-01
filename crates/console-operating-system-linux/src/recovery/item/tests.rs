use super::*;
use crate::recovery::draft::MAX_BYTES;
use crate::recovery::{LIMIT, Preparation, Reason, tests::with_runtime};
use console_core_state_machine::{Decoder, Encoder, ParseError, RecoveryRecord, Serializable};

#[derive(Clone, PartialEq, Eq)]
struct Example {
  pub cursor: u32,
  pub body: String,
}

impl RecoveryRecord for Example {
  const APPLICATION: &'static str = "example";
  const VERSION: u8 = 1;
}

impl Serializable for Example {
  fn encode(&self, out: &mut Encoder) -> Result<(), Never> {
    let Ok(()) = self.cursor.encode(out);
    let Ok(()) = self.body.encode(out);
    Ok(())
  }

  fn decode(input: &mut Decoder<'_>) -> Result<Self, ParseError> {
    let cursor = Serializable::decode(input)?;
    let body = Serializable::decode(input)?;
    Ok(Self { cursor, body })
  }
}

fn edit(cursor: u32) -> Result<Example, Never> {
  Ok(Example {
    cursor,
    body: "draft".to_owned(),
  })
}

#[test]
fn recovery_layout_preserves_version_cursor_and_counted_text() {
  let Ok(original) = edit(42);
  let expected = b"\x01\x00\x00\x00\x2a\x00\x00\x00\x00\x00\x00\x00\x05draft";
  let Ok(bytes) = original.to_bytes();
  assert_eq!(bytes.as_slice(), expected);
  let decoded = Example::from_bytes(expected);
  assert_eq!(
    decoded.map(|record| (record.cursor, record.body)),
    Ok((42, "draft".to_owned()))
  );
}

#[test]
fn periodic_publication_survives_restart_and_a_later_discard() -> io::Result<()> {
  with_runtime(|base| {
    let Ok(mut item) = Recovery::<Example>::under(base);
    let Ok(original) = edit(1);
    let Ok(revised) = edit(2);
    item.update_at(Some(original), Duration::ZERO)?;
    item.update_at(Some(revised.clone()), Duration::from_secs(15))?;
    let early = item.drive(Duration::from_secs(29), Event::Poll)?;
    assert_eq!(early, Outcome::AtRisk);
    assert_eq!(item.id(), Ok(None));
    let due = item.drive(Duration::from_secs(30), Event::Poll)?;
    assert_eq!(due, Outcome::Committed(2));
    item.update_at(Some(revised.clone()), Duration::from_secs(31))?;
    assert_eq!(item.delay(), Ok(None));
    let identity = item.id();
    drop(item);

    let Ok(mut next) = Recovery::<Example>::under(base);
    let deferred = next.restore(|_, _| Ok(Review::Later))?;
    assert!(deferred.is_none());
    let saved = next.restore(|_, _| Ok(Review::Open))?;
    assert!(saved == Some(revised));
    assert_eq!(next.id(), identity);
    next.discard()?;
    let empty = next.restore(|_, _| Ok(Review::Open))?;
    assert!(empty.is_none());
    Ok(())
  })
}

#[test]
fn session_requests_flush_latest_before_the_periodic_deadline() -> io::Result<()> {
  with_runtime(|base| {
    let endpoint = Participant::register_at(base)?;
    let Ok(mut item) = Recovery::<Example>::under(base);

    for (revision, reason) in [
      (1, Reason::Pause),
      (2, Reason::Sleep),
      (3, Reason::Hibernate),
    ] {
      let Ok(draft) = edit(revision);
      item.update(Some(draft))?;
      let batch = Preparation::start(base, reason, LIMIT)?;
      item.turn(Some(&endpoint))?;
      let report = batch.finish()?;
      assert_eq!(report.outcomes, [Outcome::Committed(u64::from(revision))]);
    }

    drop(item);
    let Ok(mut next) = Recovery::<Example>::under(base);
    let Ok(latest) = edit(3);
    let restored = next.restore(|_, _| Ok(Review::Open))?;
    assert!(restored == Some(latest));
    next.update(None)?;
    let cleared = next.restore(|_, _| Ok(Review::Open))?;
    assert!(cleared.is_none());
    Ok(())
  })
}

#[test]
fn an_unreadable_version_is_never_offered_for_discard_or_overwritten() -> io::Result<()> {
  with_runtime(|base| {
    let store = Drafts::under(base, Example::APPLICATION)?;
    let mut slot = store.reserve()?;
    slot.publish(&[9, 0, 0])?;
    drop(slot);
    let Ok(mut item) = Recovery::<Example>::under(base);
    let result = item.restore(|_, _| Ok(Review::Discard));
    assert!(matches!(result, Err(error) if error.kind() == io::ErrorKind::Unsupported));
    let mut found = store.discover()?;
    let entry = found.pop().ok_or(io::ErrorKind::NotFound)?;
    let preserved = entry?;
    assert_eq!(preserved.bytes, [9, 0, 0]);
    Ok(())
  })
}

#[test]
fn a_failed_clear_never_republishes_the_cleared_value() -> io::Result<()> {
  use console_operating_system_atomic_writes::{LocalFiles, filesystem};
  with_runtime(|base| {
    let Ok(mut item) = Recovery::<Example>::under(base);
    let Ok(first) = edit(1);
    let Ok(second) = edit(2);
    item.update(Some(first))?;
    item.flush()?;
    item.update(Some(second))?;
    let drafts = base.join("drafts");
    let absent = base.join("away");
    LocalFiles::run(filesystem::rename(&drafts, &absent))?;
    assert!(matches!(item.discard(), Err(fault) if fault.kind() == io::ErrorKind::NotFound));
    assert!(item.latest.is_none());
    LocalFiles::run(filesystem::rename(&absent, &drafts))?;
    item.flush()?;
    assert_eq!(item.id(), Ok(None));
    let restored = item.restore(|_, _| Ok(Review::Open))?;
    assert!(restored.is_none());
    Ok(())
  })
}

#[test]
fn shrinking_a_refused_record_arms_a_fresh_deadline() -> io::Result<()> {
  with_runtime(|base| {
    let Ok(mut item) = Recovery::<Example>::under(base);
    let Ok(limit) = console_core_number_conversion::index(MAX_BYTES);
    item.update(Some(Example {
      cursor: 1,
      body: "x".repeat(limit),
    }))?;
    assert!(matches!(item.flush(), Err(fault) if fault.kind() == io::ErrorKind::FileTooLarge));
    assert_eq!(item.delay(), Ok(None));
    let Ok(smaller) = edit(2);
    item.update_at(Some(smaller), Duration::from_secs(10))?;
    assert_eq!(item.machine.due(), Ok(Some(Duration::from_secs(40))));
    let retried = item.drive(Duration::from_secs(40), Event::Poll)?;
    assert_eq!(retried, Outcome::Committed(2));
    Ok(())
  })
}

#[test]
fn oversized_input_leaves_the_previous_record_recoverable() -> io::Result<()> {
  with_runtime(|base| {
    let Ok(mut item) = Recovery::<Example>::under(base);
    let Ok(prior) = edit(2);
    item.update(Some(prior.clone()))?;
    item.flush()?;
    let Ok(limit) = console_core_number_conversion::index(MAX_BYTES);
    item.update(Some(Example {
      cursor: 3,
      body: "x".repeat(limit),
    }))?;
    assert!(matches!(item.flush(), Err(error) if error.kind() == io::ErrorKind::FileTooLarge));
    drop(item);
    let Ok(mut next) = Recovery::<Example>::under(base);
    let restored = next.restore(|_, _| Ok(Review::Open))?;
    assert!(restored == Some(prior));
    Ok(())
  })
}
