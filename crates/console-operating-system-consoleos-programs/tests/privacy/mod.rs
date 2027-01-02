use super::*;
use console_core_state_machine::identity::Grant;
use console_core_state_machine::portable::Effect;
use console_operating_system_consoleos_programs::{
  Decision, Desktop, Document, Permission, Review, Scope, Term,
  activity::{Coverage, Outcome, Selection},
  read_document,
};

fn editor() -> Result<(Session<Hashed>, Context), Check> {
  let World { mut session, .. } = world()?;
  let started = session.launch(NOTES, Lifetime::Bound)?;
  Ok((session, started.context))
}

fn read_once(session: &mut Session<Hashed>, context: Context) -> Result<Grant, Fault> {
  session.approve_document(context, Scope::File(REPORT), Permission::Read, Term::Once)
}

#[test]
fn ephemeral_context_has_no_implicit_record_even_after_replacement() -> Result<(), Check> {
  fn check_replacement(mut session: Session<Hashed>, context: Context) -> Result<(), Check> {
    let grant = read_once(&mut session, context)?;
    let pending = read_document(context, grant, REPORT, |doc| doc.version);
    session.end(context, Exit::Failed)?;
    assert_eq!(
      session.document_activity(context).map(drop),
      Err(Fault::NotRunning)
    );
    let replacement = session.restart(context)?;
    assert_eq!(pending.run(&mut session), Err(Fault::NotRunning));
    assert_eq!(session.settings(replacement.context), Err(Fault::Denied));
    let activity = session.document_activity(replacement.context)?;
    let Ok(events) = activity.events();
    assert_eq!(events.count(), 0);
    assert_eq!(
      session.read_document(replacement.context, grant, REPORT),
      Err(Fault::Denied)
    );
    Ok(())
  }

  let (mut session, owner) = editor()?;
  assert_eq!(ProgramStorage::default(), ProgramStorage::Ephemeral);
  let private = session.launch_ephemeral(NOTES, Lifetime::Supervised)?;
  let context = private.context;
  let original = session.settings(owner)?;
  let base = original.version;
  assert_eq!(session.settings(context), Err(Fault::Denied));
  assert_eq!(
    session.save_settings(context, base, b"private"),
    Err(Fault::Denied)
  );
  assert_eq!(
    session.request_document(context, NOTES_FILE, Permission::Read),
    Err(Fault::Denied)
  );
  let unchanged = session.settings(owner)?;
  assert_eq!(unchanged.bytes, b"blank");
  check_replacement(session, context)
}

#[test]
fn settings_cannot_be_rebound_or_exposed_through_an_existing_folder_grant() -> Result<(), Check> {
  fn bind_private(session: &mut Session<Hashed>, notes: &StorePath) -> Result<(), Fault> {
    let candidate = |storage| Candidate {
      generation: FIRST,
      program: REPLACEMENT,
      path: notes,
      storage,
      kinds: &[],
    };

    for storage in [
      ProgramStorage::PrivateSettings(SETTINGS),
      ProgramStorage::ServiceRecord(SETTINGS),
    ] {
      assert_eq!(session.admit(candidate(storage)), Err(Fault::Denied));
    }

    session.admit(candidate(ProgramStorage::PrivateSettings(NESTED)))
  }

  fn check_private(
    mut desktop: Session<Hashed, Desktop>,
    pending: Review,
    read: Grant,
  ) -> Result<(), Check> {
    let context = pending.context;
    let private = desktop.launch(REPLACEMENT, Lifetime::Bound)?;
    assert_eq!(
      desktop.decide_document(pending, Decision::Allow(Term::Once)),
      Err(Fault::Denied)
    );
    assert_eq!(
      desktop.decide_document(pending, Decision::Deny),
      Err(Fault::Stale)
    );
    let fresh = desktop.request_document(context, REPORT, Permission::Write)?;
    assert_eq!(desktop.decide_document(fresh, Decision::Deny), Ok(None));
    let settings = desktop.settings(private.context)?;
    assert_eq!(settings.bytes, b"internal");
    assert_eq!(
      desktop.read_document(context, read, NESTED),
      Err(Fault::Denied)
    );
    assert_eq!(
      desktop.request_document(context, NESTED, Permission::Read),
      Err(Fault::Denied)
    );
    assert_eq!(
      desktop.approve_document(context, Scope::File(NESTED), Permission::Write, Term::Once),
      Err(Fault::Denied)
    );
    let allowed = desktop.read_document(context, read, REPORT)?;
    assert_eq!(allowed.bytes, b"first");
    Ok(())
  }

  let World {
    mut session, notes, ..
  } = world()?;
  let started = session.launch(NOTES, Lifetime::Bound)?;
  let folder = Scope::Folder(Path(String::from("work")));
  let read =
    session.approve_document(started.context, folder, Permission::Read, Term::UntilExit)?;
  let pending = session.request_document(started.context, NESTED, Permission::Read)?;
  bind_private(&mut session, &notes)?;
  let Ok(desktop) = session.into_desktop();
  check_private(desktop, pending, read)
}

#[test]
fn service_record_needs_a_client_grant_and_only_successful_reads_complete() -> Result<(), Check> {
  fn check_client_read(session: &mut Session<Hashed>) -> Result<(), Fault> {
    let started = session.launch(NOTES, Lifetime::Bound)?;
    let context = started.context;
    let ask = session.request_document(context, REPORT, Permission::Read)?;
    assert_eq!(session.decide_document(ask, Decision::Deny), Ok(None));
    let grant = read_once(session, context)?;
    let granted = session.read_document(context, grant, REPORT)?;
    assert_eq!(granted.bytes, b"first");
    assert_eq!(
      session.read_document(context, grant, REPORT),
      Err(Fault::Denied)
    );
    let activity = session.document_activity(context)?;
    let Ok(events) = activity.events();
    let outcomes: Vec<_> = events.map(|event| event.outcome).collect();
    assert_eq!(
      outcomes,
      [
        Outcome::Requested,
        Outcome::Declined,
        Outcome::Granted(Selection::File, Term::Once),
        Outcome::Authorized(Selection::File, Term::Once),
        Outcome::Completed,
        Outcome::Blocked,
      ]
    );
    Ok(())
  }

  let World {
    mut session, notes, ..
  } = world()?;
  session.admit(Candidate {
    generation: FIRST,
    program: REPLACEMENT,
    path: &notes,
    storage: ProgramStorage::ServiceRecord(REPORT),
    kinds: &[],
  })?;
  let service = session.launch(REPLACEMENT, Lifetime::Supervised)?;
  assert_eq!(
    session.settings(service.context).map(|record| record.bytes),
    Ok(b"first".as_slice())
  );
  check_client_read(&mut session)?;
  let activity = session.document_activity(service.context)?;
  let Ok(events) = activity.events();
  assert_eq!(events.count(), 0);
  Ok(())
}

#[test]
fn stale_edits_and_revoked_reads_have_different_outcomes() -> Result<(), Check> {
  fn stale_edit(
    session: &mut Session<Hashed>,
    context: Context,
    read: Grant,
    write: Grant,
  ) -> Result<(), Fault> {
    let original = session.read_document(context, read, REPORT)?;
    let version = original.version;
    session.save_document(
      context,
      write,
      REPORT,
      Document {
        version,
        bytes: b"first edit",
      },
    )?;
    session.clear_document_activity(context)?;
    let late = Document {
      version,
      bytes: b"private draft",
    };
    assert_eq!(
      session.save_document(context, write, REPORT, late),
      Err(Fault::Stale)
    );
    Ok(())
  }

  let (mut session, context) = editor()?;
  let read = session.approve_document(
    context,
    Scope::File(REPORT),
    Permission::Read,
    Term::UntilExit,
  )?;
  let write = session.approve_document(
    context,
    Scope::File(REPORT),
    Permission::Write,
    Term::UntilExit,
  )?;
  stale_edit(&mut session, context, read, write)?;
  assert_eq!(session.revoke_document(context, read), Ok(()));
  assert_eq!(
    session.read_document(context, read, REPORT),
    Err(Fault::Denied)
  );
  let activity = session.document_activity(context)?;
  let Ok(events) = activity.events();
  let labels: Vec<_> = events.map(|event| event.to_string()).collect();
  assert_eq!(
    labels,
    [
      "Document write authorized (file, until exit)",
      "Document write failed after authorization",
      "Document read grant revoked",
      "Document read blocked",
    ]
  );
  Ok(())
}

#[test]
fn activity_is_bounded_and_clearable_without_changing_grants() -> Result<(), Check> {
  fn check_clear(
    mut session: Session<Hashed>,
    context: Context,
    read: Grant,
  ) -> Result<(), Check> {
    session.clear_document_activity(context)?;
    let empty = session.document_activity(context)?;
    assert_eq!(empty.coverage(), Ok(Coverage::SinceClear));
    let Ok(events) = empty.events();
    assert_eq!(events.count(), 0);
    let granted = session.read_document(context, read, REPORT)?;
    assert_eq!(granted.bytes, b"first");
    session.stop(context)?;
    assert_eq!(
      session.document_activity(context).map(drop),
      Err(Fault::NotRunning)
    );
    Ok(())
  }

  let (mut session, context) = editor()?;
  let read = read_once(&mut session, context)?;

  for _ in 0..16 {
    assert_eq!(
      session.read_document(context, Grant(0), REPORT),
      Err(Fault::Denied)
    );
  }

  let activity = session.document_activity(context)?;
  assert_eq!(activity.coverage(), Ok(Coverage::EarlierEventsDropped));
  let Ok(events) = activity.events();
  let outcomes: Vec<_> = events.map(|event| event.outcome).collect();
  assert_eq!(outcomes, [Outcome::Blocked; 16]);
  check_clear(session, context, read)
}
