use std::collections::BTreeSet;

use console_core_never::Never;
use console_core_state_machine::identity::{Context, Generation, Program};
use console_operating_system_consoleos_file_versions::{
  ContentHash, Digest, FileId, Files, FilesError, Operation, Path,
};
use console_operating_system_consoleos_programs::{
  Candidate, DocumentKind, Exit, Fault, Lifetime, ProgramStorage, Session, Started,
};
use console_operating_system_consoleos_software::{
  Kind, Name, Object, Right, Store, StoreError, StorePath,
};

mod bubblewrap;
mod privacy;

const FIRST: Generation = Generation(1);
const SECOND: Generation = Generation(2);
const CALCULATOR: Program = Program(7);
const NOTES: Program = Program(8);
const REPLACEMENT: Program = Program(9);
const CALCULATION: DocumentKind = DocumentKind(1);
const NOTE: DocumentKind = DocumentKind(2);
const SETTINGS: FileId = FileId([1; 16]);
const NOTES_FILE: FileId = FileId([2; 16]);
const REPLACEMENT_FILE: FileId = FileId([3; 16]);

#[derive(Clone)]
struct Hashed;

impl Digest for Hashed {
  fn digest_parts<'a>(
    &self,
    parts: impl IntoIterator<Item = &'a [u8]>,
  ) -> Result<ContentHash, Never> {
    use console_core_checksums::fnv1a::{OFFSET64, update64};

    let hash = parts.into_iter().fold(OFFSET64, |state, part| {
      let Ok(next) = update64(state, part);

      next
    });
    let mut out = [0; 32];

    for (place, byte) in out.iter_mut().zip(hash.to_le_bytes()) {
      *place = byte;
    }

    Ok(ContentHash(out))
  }
}

#[derive(Debug)]
enum Check {
  Store(StoreError),
  Files(FilesError),
  Session(Fault),
}

impl From<StoreError> for Check {
  fn from(error: StoreError) -> Self {
    Self::Store(error)
  }
}

impl From<FilesError> for Check {
  fn from(error: FilesError) -> Self {
    Self::Files(error)
  }
}

impl From<Fault> for Check {
  fn from(error: Fault) -> Self {
    Self::Session(error)
  }
}

impl std::fmt::Display for Check {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Self::Store(error) => write!(to, "{error}"),
      Self::Files(error) => write!(to, "{error}"),
      Self::Session(error) => write!(to, "{error}"),
    }
  }
}

struct World {
  session: Session<Hashed>,
  system: StorePath,
  library: StorePath,
  calculator: StorePath,
  notes: StorePath,
  stranger: StorePath,
  replacement_system: StorePath,
  replacement_library: StorePath,
  replacement: StorePath,
}

fn object(kind: Kind, content: &[u8], references: &[&StorePath]) -> Result<Object, Never> {
  Ok(Object {
    kind,
    references: references.iter().copied().cloned().collect(),
    content: content.to_vec(),
  })
}

fn put(store: &mut Store<Hashed>, named: &str, object: Object) -> Result<StorePath, StoreError> {
  let name = Name::new(named.to_string())?;
  let Ok(path) = store.path(&name, &object);

  store.add(&path, object)?;

  Ok(path)
}

fn world() -> Result<World, Check> {
  let Ok(mut software) = Store::new(Hashed);
  let installed = first_generation(&mut software)?;
  let replacement = second_generation(&mut software)?;
  let files = settings()?;
  let session = boot(software, files, &installed)?;

  Ok(World {
    session,
    system: installed.system,
    library: installed.library,
    calculator: installed.calculator,
    notes: installed.notes,
    stranger: installed.stranger,
    replacement_system: replacement.system,
    replacement_library: replacement.library,
    replacement: replacement.program,
  })
}

struct First {
  system: StorePath,
  library: StorePath,
  calculator: StorePath,
  notes: StorePath,
  stranger: StorePath,
}

struct Second {
  system: StorePath,
  library: StorePath,
  program: StorePath,
}

fn first_generation(store: &mut Store<Hashed>) -> Result<First, Check> {
  let library = add(store, "lib", Kind::Data, b"lib", &[])?;
  let calculator = add(
    store,
    "calculator",
    Kind::Program,
    b"calculator",
    &[&library],
  )?;
  let notes = add(store, "notes", Kind::Program, b"notes", &[&library])?;
  let system = add(
    store,
    "system",
    Kind::Data,
    b"system",
    &[&calculator, &notes],
  )?;
  let stranger = add(store, "stranger", Kind::Program, b"stranger", &[])?;

  Ok(First {
    system,
    library,
    calculator,
    notes,
    stranger,
  })
}

fn second_generation(store: &mut Store<Hashed>) -> Result<Second, Check> {
  let library = add(store, "lib-2", Kind::Data, b"lib-2", &[])?;
  let program = add(
    store,
    "calculator-2",
    Kind::Program,
    b"calculator-2",
    &[&library],
  )?;
  let system = add(store, "system-2", Kind::Data, b"system-2", &[&program])?;

  Ok(Second {
    system,
    library,
    program,
  })
}

fn add(
  store: &mut Store<Hashed>,
  named: &str,
  kind: Kind,
  content: &[u8],
  references: &[&StorePath],
) -> Result<StorePath, Check> {
  let Ok(made) = object(kind, content, references);
  let path = put(store, named, made)?;

  Ok(path)
}

fn settings() -> Result<Files<Hashed>, Check> {
  let Ok(empty) = Files::new(Hashed);
  let Ok(calculator_settings) = create(SETTINGS, "calculator-settings", b"digits");
  let Ok(notes_settings) = create(NOTES_FILE, "notes-settings", b"blank");
  let Ok(replacement_settings) = create(REPLACEMENT_FILE, "calculator-2-settings", b"digits");
  let Ok(report) = create(REPORT, "work/report.txt", b"first");
  let Ok(secret) = create(SECRET, "work/.env.local", b"hidden");
  let Ok(sibling) = create(SIBLING, "workshop/data", b"outside");
  let Ok(nested) = create(NESTED, "work/project/notes", b"internal");
  let files = empty.apply(&[
    calculator_settings,
    notes_settings,
    replacement_settings,
    report,
    secret,
    sibling,
    nested,
  ])?;

  Ok(files)
}

fn boot(
  software: Store<Hashed>,
  files: Files<Hashed>,
  installed: &First,
) -> Result<Session<Hashed>, Check> {
  let Ok(mut session) = Session::open(software, files);

  session.install(FIRST, installed.system.clone())?;
  session.admit(Candidate {
    generation: FIRST,
    program: CALCULATOR,
    path: &installed.calculator,
    storage: ProgramStorage::PrivateSettings(SETTINGS),
    kinds: &[CALCULATION],
  })?;
  session.admit(Candidate {
    generation: FIRST,
    program: NOTES,
    path: &installed.notes,
    storage: ProgramStorage::PrivateSettings(NOTES_FILE),
    kinds: &[NOTE],
  })?;

  Ok(session)
}

fn create<'a>(file: FileId, path: &str, bytes: &'a [u8]) -> Result<Operation<'a>, Never> {
  Ok(Operation::Create {
    file,
    at: Path(path.to_string()),
    bytes,
  })
}

#[test]
fn a_launch_holds_the_programs_closure_and_nothing_else() -> Result<(), Check> {
  fn check_launch_rights(mut world: World) -> Result<(), Check> {
    let started = world.session.launch(CALCULATOR, Lifetime::Supervised)?;
    let read = started.closure.get(&world.library).cloned();
    let execute = started.closure.get(&world.calculator).cloned();

    assert_eq!(started.generation, FIRST);
    let opened = world.session.settings(started.context)?;
    assert_eq!(opened.file, SETTINGS);
    assert_eq!(
      started.closure.keys().cloned().collect::<BTreeSet<_>>(),
      BTreeSet::from([world.calculator.clone(), world.library.clone()])
    );
    assert_eq!(read, Some(BTreeSet::from([Right::Read])));
    assert_eq!(execute, Some(BTreeSet::from([Right::Read, Right::Execute])));
    let bytes = world.session.read_object(started.context, &world.library)?;
    assert_eq!(bytes, b"lib");
    assert_eq!(
      world.session.executable(started.context, &world.library),
      Err(Fault::Denied)
    );
    assert_eq!(
      world.session.read_object(started.context, &world.notes),
      Err(Fault::Denied)
    );
    assert_eq!(
      world.session.read_object(started.context, &world.system),
      Err(Fault::Denied)
    );
    world
      .session
      .executable(started.context, &world.calculator)?;
    Ok(())
  }

  let world = world()?;
  check_launch_rights(world)
}

#[test]
fn handlers_are_unique_and_require_admitted_programs() -> Result<(), Check> {
  let mut world = world()?;
  let _calculator = world.session.launch(CALCULATOR, Lifetime::Supervised)?;
  let handler = world.session.handler(CALCULATION)?;
  assert_eq!(handler, CALCULATOR);
  let note_handler = world.session.handler(NOTE)?;
  assert_eq!(note_handler, NOTES);
  assert_eq!(
    world.session.handler(DocumentKind(99)),
    Err(Fault::UnknownDocument)
  );
  assert_eq!(
    world.session.admit(Candidate {
      generation: FIRST,
      program: REPLACEMENT,
      path: &world.library,
      storage: ProgramStorage::PrivateSettings(SETTINGS),
      kinds: &[],
    }),
    Err(Fault::NotAProgram)
  );
  assert_eq!(
    world.session.admit(Candidate {
      generation: FIRST,
      program: REPLACEMENT,
      path: &world.stranger,
      storage: ProgramStorage::PrivateSettings(SETTINGS),
      kinds: &[],
    }),
    Err(Fault::OutsideGeneration)
  );
  assert_eq!(
    world.session.admit(Candidate {
      generation: FIRST,
      program: Program(10),
      path: &world.calculator,
      storage: ProgramStorage::PrivateSettings(SETTINGS),
      kinds: &[CALCULATION],
    }),
    Err(Fault::ConflictingHandler)
  );

  Ok(())
}

#[test]
fn a_restart_is_a_new_context_over_the_saved_file() -> Result<(), Check> {
  fn check_restarted_settings(mut world: World, started: Started) -> Result<(), Check> {
    let opened = world.session.settings(started.context)?;
    let version = opened.version;

    assert_eq!(opened.bytes, b"digits");

    let saved = world
      .session
      .save_settings(started.context, version, b"hex")?;
    assert_eq!(
      world
        .session
        .save_settings(started.context, version, b"again"),
      Err(Fault::Stale)
    );
    world.session.end(started.context, Exit::Completed)?;

    let restarted = world.session.restart(started.context)?;
    let settings = world.session.settings(restarted.context)?;

    assert_ne!(restarted.context, started.context);
    assert_eq!(restarted.generation, FIRST);
    assert_eq!(settings.file, SETTINGS);
    assert_eq!(settings.version, saved);
    assert_eq!(settings.bytes, b"hex");
    assert_eq!(
      world.session.generation_of(started.context),
      Err(Fault::NotRunning)
    );
    assert_eq!(
      world.session.restart(started.context),
      Err(Fault::NotRunning)
    );

    Ok(())
  }

  let mut world = world()?;
  let started = world.session.launch(CALCULATOR, Lifetime::Supervised)?;
  check_restarted_settings(world, started)
}

#[test]
fn a_reboot_reopens_the_saved_settings() -> Result<(), Check> {
  fn check_rebooted_settings(
    mut world: World,
    started: Started,
    version: console_operating_system_consoleos_file_versions::VersionId,
  ) -> Result<(), Check> {
    world
      .session
      .save_settings(started.context, version, b"hex")?;
    world.session.reboot()?;

    let again = world.session.launch(CALCULATOR, Lifetime::Supervised)?;
    let settings = world.session.settings(again.context)?;

    assert!(again.context.0 > started.context.0);
    let booted = world.session.booted()?;
    assert_eq!(booted, FIRST);
    assert_eq!(
      world.session.generation_of(started.context),
      Err(Fault::NotRunning)
    );
    assert_eq!(settings.bytes, b"hex");
    assert_eq!(
      world.session.read_object(again.context, &world.notes),
      Err(Fault::Denied)
    );

    Ok(())
  }

  let mut world = world()?;
  let started = world.session.launch(CALCULATOR, Lifetime::Supervised)?;
  let opened = world.session.settings(started.context)?;
  let version = opened.version;

  check_rebooted_settings(world, started, version)
}

#[test]
fn a_trial_keeps_the_generation_a_context_started_on() -> Result<(), Check> {
  fn check_trial_contexts(mut world: World, first: Started) -> Result<(), Check> {
    let second = world.session.launch(REPLACEMENT, Lifetime::Supervised)?;

    let booted = world.session.booted()?;
    assert_eq!(booted, SECOND);
    let generation = world.session.generation_of(first.context)?;
    assert_eq!(generation, FIRST);
    let second_generation = world.session.generation_of(second.context)?;
    assert_eq!(second_generation, SECOND);
    let bytes = world.session.read_object(first.context, &world.library)?;
    assert_eq!(bytes, b"lib");
    check_generation_retention(world, first, second)
  }

  fn check_generation_retention(
    mut world: World,
    first: Started,
    second: Started,
  ) -> Result<(), Check> {
    let bytes = world
      .session
      .read_object(second.context, &world.replacement_library)?;
    assert_eq!(bytes, b"lib-2");
    assert_eq!(
      world
        .session
        .read_object(first.context, &world.replacement_library),
      Err(Fault::Denied)
    );
    world.session.confirm()?;

    let Ok(removed_while_running) = world.session.collect();

    assert!(!removed_while_running.contains(&world.library));
    assert!(!removed_while_running.contains(&world.calculator));
    world.session.end(first.context, Exit::Completed)?;
    world.session.join(first.context)?;

    let Ok(removed) = world.session.collect();

    assert!(removed.contains(&world.system));
    assert!(removed.contains(&world.library));
    assert!(removed.contains(&world.calculator));
    assert!(removed.contains(&world.notes));
    assert!(!removed.contains(&world.replacement_library));
    let retained = world
      .session
      .read_object(second.context, &world.replacement_library)?;
    assert_eq!(retained, b"lib-2");
    assert_eq!(world.session.rollback(), Err(Fault::NothingToRollBack));

    Ok(())
  }

  fn launch_then_activate() -> Result<(World, Started), Check> {
    let mut world = world()?;
    let first = world.session.launch(CALCULATOR, Lifetime::Supervised)?;
    world
      .session
      .stage(SECOND, world.replacement_system.clone())?;
    world.session.admit(Candidate {
      generation: SECOND,
      program: REPLACEMENT,
      path: &world.replacement,
      storage: ProgramStorage::PrivateSettings(REPLACEMENT_FILE),
      kinds: &[CALCULATION],
    })?;
    world.session.activate()?;
    Ok((world, first))
  }

  let (world, first) = launch_then_activate()?;

  check_trial_contexts(world, first)
}

#[test]
fn a_rollback_returns_the_boot_root_and_leaves_the_running_program() -> Result<(), Check> {
  fn collect_after_rollback(mut world: World) -> Result<(), Check> {
    let first = world.session.launch(CALCULATOR, Lifetime::Supervised)?;

    let second = run_rolled_back_trial(&mut world)?;

    check_rollback_contexts(&mut world, first, &second)?;

    let Ok(kept) = world.session.collect();

    assert!(!kept.contains(&world.replacement));
    world.session.end(second.context, Exit::Completed)?;
    world.session.join(second.context)?;

    let Ok(removed) = world.session.collect();

    assert!(removed.contains(&world.replacement));
    assert!(removed.contains(&world.replacement_library));
    assert!(!removed.contains(&world.library));

    Ok(())
  }

  fn check_rollback_contexts(
    world: &mut World,
    first: Started,
    second: &Started,
  ) -> Result<(), Check> {
    let launched = world.session.launch(CALCULATOR, Lifetime::Supervised)?;
    let booted = world.session.booted()?;
    assert_eq!(booted, FIRST);
    let generation = world.session.generation_of(first.context)?;
    assert_eq!(generation, FIRST);
    let second_generation = world.session.generation_of(second.context)?;
    assert_eq!(second_generation, SECOND);
    assert_eq!(launched.program, CALCULATOR);
    let bytes = world
      .session
      .read_object(second.context, &world.replacement_library)?;
    assert_eq!(bytes, b"lib-2");
    Ok(())
  }

  fn run_rolled_back_trial(world: &mut World) -> Result<Started, Check> {
    world
      .session
      .stage(SECOND, world.replacement_system.clone())?;
    world.session.admit(Candidate {
      generation: SECOND,
      program: REPLACEMENT,
      path: &world.replacement,
      storage: ProgramStorage::PrivateSettings(REPLACEMENT_FILE),
      kinds: &[CALCULATION],
    })?;
    world.session.activate()?;
    let second = world.session.launch(REPLACEMENT, Lifetime::Supervised)?;
    world.session.rollback()?;
    Ok(second)
  }

  let world = world()?;
  collect_after_rollback(world)
}

#[test]
fn a_bound_run_is_not_restarted() -> Result<(), Check> {
  let mut world = world()?;
  let started = world.session.launch(NOTES, Lifetime::Bound)?;

  world.session.end(started.context, Exit::Completed)?;

  assert_eq!(
    world.session.restart(started.context),
    Err(Fault::NotSupervised)
  );

  let exit = world.session.join(started.context)?;

  assert_eq!(exit, Exit::Completed);
  assert_eq!(world.session.join(started.context), Err(Fault::NotRunning));
  assert_eq!(
    world.session.end(Context(99), Exit::Failed),
    Err(Fault::NotRunning)
  );

  Ok(())
}

#[test]
fn notes_cannot_read_the_calculators_settings() -> Result<(), Check> {
  fn check_settings_isolation(mut world: World, calculator: Started) -> Result<(), Check> {
    let notes = world.session.launch(NOTES, Lifetime::Supervised)?;
    let opened = world.session.settings(calculator.context)?;
    let version = opened.version;

    world
      .session
      .save_settings(calculator.context, version, b"hex")?;

    let calculator_settings = world.session.settings(calculator.context)?;
    let notes_settings = world.session.settings(notes.context)?;

    assert_eq!(calculator_settings.bytes, b"hex");
    assert_eq!(notes_settings.file, NOTES_FILE);
    assert_eq!(notes_settings.bytes, b"blank");

    Ok(())
  }

  let mut world = world()?;
  let calculator = world.session.launch(CALCULATOR, Lifetime::Supervised)?;
  check_settings_isolation(world, calculator)
}

const REPORT: FileId = FileId([10; 16]);
const SECRET: FileId = FileId([11; 16]);
const SIBLING: FileId = FileId([12; 16]);
const NESTED: FileId = FileId([13; 16]);

mod documents {
  use super::*;
  use console_core_state_machine::identity::Grant;
  use console_core_state_machine::portable::{Effect, run_shared};
  use console_operating_system_consoleos_programs::{
    Decision, Document, Permission, Scope, Term, read_document, save_document, save_settings,
  };

  fn editor() -> Result<(Session<Hashed>, Context), Check> {
    let World { mut session, .. } = world()?;
    let started = session.launch(NOTES, Lifetime::Supervised)?;
    Ok((session, started.context))
  }

  fn folder(session: &mut Session<Hashed>, notes: Context) -> Result<Grant, Fault> {
    let scope = Scope::Folder(Path(String::from("work")));
    session.approve_document(notes, scope, Permission::Read, Term::UntilExit)
  }

  fn reader() -> Result<(Session<Hashed>, Context, Grant), Check> {
    let (mut session, notes) = editor()?;
    let read = folder(&mut session, notes)?;
    Ok((session, notes, read))
  }

  #[test]
  fn queued_settings_stay_bound_to_the_original_context() -> Result<(), Check> {
    let (session, context) = editor()?;
    let Ok(mut desktop) = session.into_desktop();
    let current = desktop.settings(context)?;
    let save = save_settings(context, current.version, b"draft");
    let read = console_operating_system_consoleos_programs::settings(context);
    let saved = save.run(&mut desktop)?;
    let changed = run_shared(read, &desktop)?;
    assert_eq!(changed.file, NOTES_FILE);
    assert_eq!(changed.version, saved);
    assert_eq!(changed.bytes, b"draft");

    let late = save_settings(context, saved, b"late");
    let pending = console_operating_system_consoleos_programs::settings(context);
    desktop.stop(context)?;
    let replacement = desktop.restart(context)?;
    assert_eq!(late.run(&mut desktop), Err(Fault::NotRunning));
    assert_eq!(run_shared(pending, &desktop), Err(Fault::NotRunning));
    let restored = desktop.settings(replacement.context)?;
    assert_eq!(restored.version, saved);
    assert_eq!(restored.bytes, b"draft");
    Ok(())
  }

  #[test]
  fn revoked_grants_cannot_run_prepared_reads_or_writes() -> Result<(), Check> {
    let (mut session, context, read) = reader()?;
    let current = session.read_document(context, read, REPORT)?;
    let change = Document {
      version: current.version,
      bytes: b"late",
    };
    let write =
      session.approve_document(context, Scope::File(REPORT), Permission::Write, Term::Once)?;
    let pending_read = read_document(context, read, REPORT, |document| document.version);
    let pending_save = save_document(context, write, REPORT, change);
    session.revoke_document(context, read)?;
    session.revoke_document(context, write)?;
    assert_eq!(pending_read.run(&mut session), Err(Fault::Denied));
    assert_eq!(pending_save.run(&mut session), Err(Fault::Denied));
    let fresh = folder(&mut session, context)?;
    let unchanged = session.read_document(context, fresh, REPORT)?;
    assert_eq!(unchanged.bytes, b"first");
    Ok(())
  }

  #[test]
  fn stale_writes_spend_only_the_accepted_one_use_grant() -> Result<(), Check> {
    let (mut session, context, read) = reader()?;
    let version = read_document(context, read, REPORT, |doc| doc.version).run(&mut session)?;
    let write =
      session.approve_document(context, Scope::File(REPORT), Permission::Write, Term::Once)?;
    let other =
      session.approve_document(context, Scope::File(REPORT), Permission::Write, Term::Once)?;
    let late = save_document(
      context,
      write,
      REPORT,
      Document {
        version,
        bytes: b"late",
      },
    );
    let change = Document {
      version,
      bytes: b"new",
    };
    let next = save_document(context, other, REPORT, change).run(&mut session)?;
    assert_eq!(late.run(&mut session), Err(Fault::Stale));
    let retry = Document {
      version: next,
      bytes: b"retry",
    };
    assert_eq!(
      save_document(context, write, REPORT, retry).run(&mut session),
      Err(Fault::Denied)
    );
    let latest = session.read_document(context, read, REPORT)?;
    assert_eq!(latest.version, next);
    assert_eq!(latest.bytes, b"new");
    Ok(())
  }

  #[test]
  fn folder_access_excludes_other_programs_siblings_and_secrets() -> Result<(), Check> {
    let (mut session, notes) = editor()?;
    let other = session.launch(CALCULATOR, Lifetime::Bound)?;
    let read = folder(&mut session, notes)?;

    for (context, file) in [(other.context, REPORT), (notes, SIBLING), (notes, SECRET)] {
      assert_eq!(
        session.read_document(context, read, file),
        Err(Fault::Denied)
      );
    }

    assert_eq!(
      session.approve_document(notes, Scope::File(SECRET), Permission::Read, Term::Once),
      Err(Fault::Denied)
    );
    session.revoke_document(notes, read)?;
    assert_eq!(
      session.read_document(notes, read, REPORT),
      Err(Fault::Denied)
    );
    Ok(())
  }

  #[test]
  fn denied_requests_leave_a_one_use_grant_available() -> Result<(), Check> {
    let (mut session, notes) = editor()?;
    let grant =
      session.approve_document(notes, Scope::File(REPORT), Permission::Read, Term::Once)?;

    for (file, permission) in [(SIBLING, Permission::Read), (REPORT, Permission::Write)] {
      assert_eq!(
        session.authorize_document(notes, grant, file, permission),
        Err(Fault::Denied)
      );
    }

    session.authorize_document(notes, grant, REPORT, Permission::Read)?;
    assert_eq!(
      session.authorize_document(notes, grant, REPORT, Permission::Read),
      Err(Fault::Denied)
    );
    Ok(())
  }

  #[test]
  fn a_folder_grant_requires_visible_nonempty_path_components() -> Result<(), Check> {
    let (mut session, notes) = editor()?;

    for name in ["work//notes", "work/", "/work/\nnotes", "/work/.private"] {
      let scope = Scope::Folder(Path(String::from(name)));
      assert_eq!(
        session.approve_document(notes, scope, Permission::Read, Term::Once),
        Err(Fault::Denied)
      );
    }

    Ok(())
  }

  #[test]
  fn a_single_write_is_separate_from_read_access() -> Result<(), Check> {
    let (mut session, notes, read) = reader()?;
    let opened = session.read_document(notes, read, REPORT)?;
    let version = opened.version;
    assert_eq!(
      session.save_document(
        notes,
        read,
        REPORT,
        Document {
          version,
          bytes: b"wrong"
        }
      ),
      Err(Fault::Denied)
    );
    let write =
      session.approve_document(notes, Scope::File(REPORT), Permission::Write, Term::Once)?;
    let next = session.save_document(
      notes,
      write,
      REPORT,
      Document {
        version,
        bytes: b"saved",
      },
    )?;
    assert_eq!(
      session.save_document(
        notes,
        write,
        REPORT,
        Document {
          version: next,
          bytes: b"again"
        }
      ),
      Err(Fault::Denied)
    );
    let saved = session.read_document(notes, read, REPORT)?;
    assert_eq!(saved.bytes, b"saved");
    Ok(())
  }

  #[test]
  fn the_owner_can_only_answer_the_exact_pending_request() -> Result<(), Check> {
    let (mut session, context) = editor()?;
    let asked = session.request_document(context, REPORT, Permission::Read)?;
    assert_eq!(asked.program, NOTES);
    assert_eq!(asked.generation, FIRST);
    let path = session.review_path(asked)?;
    assert_eq!(path.0, "work/report.txt");
    let mut changed = asked;
    changed.permission = Permission::Write;
    let once = Decision::Allow(Term::Once);
    assert_eq!(session.decide_document(changed, once), Err(Fault::Stale));
    let denied = session.decide_document(asked, Decision::Deny)?;
    assert_eq!(denied, None);
    let _again = session.request_document(context, REPORT, Permission::Read)?;
    assert_eq!(session.decide_document(asked, once), Err(Fault::Stale));
    Ok(())
  }

  #[test]
  fn one_permission_answer_allows_one_read() -> Result<(), Check> {
    let (mut session, context) = editor()?;
    let asked = session.request_document(context, REPORT, Permission::Read)?;
    let once = Decision::Allow(Term::Once);
    let granted = session.decide_document(asked, once)?;
    let grant = granted.ok_or(Fault::Denied)?;
    assert_eq!(session.decide_document(asked, once), Err(Fault::Stale));
    let opened = session.read_document(context, grant, REPORT)?;
    assert_eq!(opened.bytes, b"first");
    assert_eq!(
      session.read_document(context, grant, REPORT),
      Err(Fault::Denied)
    );
    Ok(())
  }

  #[test]
  fn a_new_instance_cannot_answer_or_spend_the_previous_instances_review() -> Result<(), Check> {
    let (mut session, first, old) = reader()?;
    let asked = session.request_document(first, REPORT, Permission::Write)?;
    session.stop(first)?;
    let replacement = session.restart(first)?;
    let allow = Decision::Allow(Term::UntilExit);
    assert_eq!(
      session.decide_document(asked, allow),
      Err(Fault::NotRunning)
    );
    let current = folder(&mut session, replacement.context)?;
    assert_ne!(old, current);
    assert_eq!(
      session.read_document(replacement.context, old, REPORT),
      Err(Fault::Denied)
    );
    Ok(())
  }

  #[test]
  fn the_parent_choice_only_covers_visible_descendants_with_the_requested_right()
  -> Result<(), Check> {
    let (mut session, notes) = editor()?;
    let request = session.request_document(notes, REPORT, Permission::Read)?;
    let granted = session.decide_document(request, Decision::AllowParentUntilExit)?;
    let grant = granted.ok_or(Fault::Denied)?;
    let opened = session.read_document(notes, grant, NESTED)?;
    assert_eq!(opened.bytes, b"internal");
    assert_eq!(
      session.authorize_document(notes, grant, NESTED, Permission::Write),
      Err(Fault::Denied)
    );
    assert_eq!(
      session.read_document(notes, grant, SIBLING),
      Err(Fault::Denied)
    );
    assert_eq!(
      session.read_document(notes, grant, SECRET),
      Err(Fault::Denied)
    );
    Ok(())
  }

  #[test]
  fn hidden_files_never_trigger_review_and_busy_requests_cannot_replace_it() -> Result<(), Check>
  {
    let (mut session, context) = editor()?;

    for permission in [Permission::Read, Permission::Write] {
      assert_eq!(
        session.request_document(context, SECRET, permission),
        Err(Fault::Denied)
      );
    }

    let pending = session.request_document(context, REPORT, Permission::Read)?;
    assert_eq!(
      session.request_document(context, SIBLING, Permission::Write),
      Err(Fault::Denied)
    );
    let denied = session.decide_document(pending, Decision::Deny)?;
    assert_eq!(denied, None);
    Ok(())
  }
}

#[test]
fn replacing_one_editor_leaves_the_other_editors_review_live() -> Result<(), Check> {
  use console_operating_system_consoleos_programs::{Decision, Permission, Review, Term};

  fn ask(session: &mut Session<Hashed>) -> Result<Review, Fault> {
    let started = session.launch(NOTES, Lifetime::Supervised)?;
    session.request_document(started.context, REPORT, Permission::Read)
  }

  fn replace(session: &mut Session<Hashed>, context: Context) -> Result<Review, Fault> {
    assert_eq!(session.restart(context), Err(Fault::StillRunning));
    assert_eq!(session.end(context, Exit::Failed), Ok(()));
    assert_eq!(session.stop(context), Err(Fault::Settled));
    let replacement = session.restart(context)?;
    session.request_document(replacement.context, REPORT, Permission::Read)
  }

  let World { mut session, .. } = world()?;
  let old = ask(&mut session)?;
  let pending = ask(&mut session)?;
  let fresh = replace(&mut session, old.context)?;
  let once = Decision::Allow(Term::Once);
  assert_eq!(session.decide_document(old, once), Err(Fault::NotRunning));
  let granted = session.decide_document(pending, once)?;
  assert!(granted.is_some());
  assert_eq!(session.decide_document(fresh, Decision::Deny), Ok(None));
  Ok(())
}

#[test]
fn the_next_candidate_survives_either_outcome_of_a_trial() -> Result<(), Check> {
  const THIRD: Generation = Generation(3);

  for expected in [FIRST, SECOND] {
    let mut world = world()?;
    let session = &mut world.session;
    assert_eq!(session.stage(SECOND, world.replacement_system), Ok(()));
    assert_eq!(session.activate(), Ok(()));
    assert_eq!(session.activate(), Err(Fault::NothingStaged));
    assert_eq!(
      session.stage(FIRST, world.system.clone()),
      Err(Fault::DuplicateGeneration)
    );
    assert_eq!(session.stage(THIRD, world.system), Ok(()));
    assert_eq!(session.activate(), Err(Fault::TrialOpen));
    assert_eq!(session.booted(), Ok(SECOND));

    let result = match expected {
      FIRST => session.rollback(),
      Generation(_) => session.confirm(),
    };
    assert_eq!(result, Ok(()));
    assert_eq!(session.booted(), Ok(expected));
    assert_eq!(session.confirm(), Ok(()));
    assert_eq!(session.activate(), Ok(()));
    assert_eq!(session.booted(), Ok(THIRD));
    assert_eq!(session.rollback(), Ok(()));
    assert_eq!(session.booted(), Ok(expected));
  }

  Ok(())
}

#[test]
fn staging_checks_storage_before_duplicates_but_never_overwrites_a_candidate() -> Result<(), Check>
{
  let mut world = world()?;
  let mut missing = world.system.clone();
  missing.hash = ContentHash([0xff; 32]);
  let session = &mut world.session;

  for generation in [FIRST, SECOND] {
    assert_eq!(
      session.stage(generation, missing.clone()),
      Err(Fault::Store(StoreError::NotFound(missing.clone())))
    );
    assert_eq!(session.activate(), Err(Fault::NothingStaged));
    assert_eq!(session.booted(), Ok(FIRST));
  }

  session.stage(SECOND, world.replacement_system)?;
  assert_eq!(session.stage(FIRST, missing), Err(Fault::AlreadyStaged));
  session.activate()?;
  assert_eq!(session.booted(), Ok(SECOND));
  Ok(())
}

#[test]
fn an_empty_session_rejects_a_missing_root_without_starting_a_trial() -> Result<(), Check> {
  let Ok(mut store) = Store::new(Hashed);
  let installed = first_generation(&mut store)?;
  let missing = installed.system;
  let Ok(empty) = Store::new(Hashed);
  let Ok(files) = Files::new(Hashed);
  let Ok(mut session) = Session::open(empty, files);
  assert_eq!(
    session.stage(FIRST, missing.clone()),
    Err(Fault::NotInstalled)
  );
  assert_eq!(
    session.install(FIRST, missing.clone()),
    Err(Fault::Store(StoreError::NotFound(missing)))
  );
  assert_eq!(session.booted(), Err(Fault::NotInstalled));
  assert_eq!(session.activate(), Err(Fault::NothingStaged));
  assert_eq!(session.confirm(), Ok(()));
  assert_eq!(session.rollback(), Err(Fault::NothingToRollBack));
  Ok(())
}

#[test]
fn refused_delivery_preserves_the_visible_ticket_and_cannot_activate_a_retry() -> Result<(), Check>
{
  use console_core_state_machine::portable::Effect;
  use console_operating_system_consoleos_notifications::Output;
  use console_operating_system_consoleos_programs::notifications::{
    Activation, Notice, PostError,
  };
  use std::num::NonZeroU64;

  let mut session = world()?.session;
  let source = session.launch(NOTES, Lifetime::Bound)?;
  let current = session.arm_notification(source.context, 7, NonZeroU64::MIN)?;
  let mut failed = None;
  let result = session
    .post_notification(source.context, 7, NonZeroU64::MAX, "replacement")
    .run(&mut Output(|notice: &Notice<&str>| {
      failed = Some(notice.id);
      Err("full")
    }));
  assert_eq!(result, Err(PostError::Output("full")));
  assert_eq!(
    session.activate_notification(current)?,
    Activation::Running {
      context: source.context,
      action: NonZeroU64::MIN
    }
  );
  let retry = session
    .post_notification(source.context, 7, NonZeroU64::MAX, "retry")
    .run(&mut Output(|notice: &Notice<&str>| {
      assert_eq!(notice.value, "retry");
      Ok::<(), Never>(())
    }))
    .map_err(|error| match error {
      PostError::Session(fault) => fault,
      PostError::Output(never) => match never {},
    })?;
  let stale = failed.ok_or(Fault::Stale)?;
  assert_eq!(session.activate_notification(stale), Err(Fault::Denied));
  assert_eq!(
    session.activate_notification(retry)?,
    Activation::Running {
      context: source.context,
      action: NonZeroU64::MAX
    }
  );
  Ok(())
}

#[test]
fn notification_tickets_target_one_live_or_relaunched_context() -> Result<(), Check> {
  use console_operating_system_consoleos_programs::notifications::Activation;
  use std::num::NonZeroU64;
  let world = world()?;
  let Ok(mut session) = world.session.into_desktop();
  let source = session.launch(NOTES, Lifetime::Bound)?;
  let action = NonZeroU64::MIN;
  let old = session.arm_notification(source.context, 7, action)?;
  let current = session.arm_notification(source.context, 7, action)?;
  assert_eq!(session.activate_notification(old), Err(Fault::Denied));
  assert_eq!(
    session.activate_notification(current)?,
    Activation::Running {
      context: source.context,
      action
    }
  );
  let removed = session.arm_notification(source.context, 9, action)?;
  session.withdraw_notification(removed)?;
  assert_eq!(session.activate_notification(removed), Err(Fault::Denied));
  let held = session.arm_notification(source.context, 8, action)?;
  session.stop(source.context)?;
  session.join(source.context)?;
  assert_eq!(
    session.arm_notification(source.context, 7, action),
    Err(Fault::NotRunning)
  );
  let next = match session.activate_notification(held)? {
    Activation::Running { .. } => return Err(Check::Session(Fault::StillRunning)),
    Activation::Started {
      launch,
      action: received,
    } => {
      assert_eq!(received, action);
      assert_eq!(launch.program, NOTES);
      assert_ne!(launch.context, source.context);
      launch.context
    }
  };
  assert_eq!(session.activate_notification(held), Err(Fault::Denied));
  session.stop(next)?;
  session.join(next)?;
  Ok(())
}

#[test]
fn a_generation_rollback_cannot_restore_an_old_notification() -> Result<(), Check> {
  use std::num::NonZeroU64;

  let mut world = world()?;
  let session = &mut world.session;
  let notes = session.launch(NOTES, Lifetime::Bound)?;
  let old = session.arm_notification(notes.context, 7, NonZeroU64::MIN)?;
  session.stage(SECOND, world.replacement_system)?;
  session.admit(Candidate {
    generation: SECOND,
    program: REPLACEMENT,
    path: &world.replacement,
    storage: ProgramStorage::PrivateSettings(REPLACEMENT_FILE),
    kinds: &[CALCULATION],
  })?;
  session.activate()?;
  let trial = session.launch(REPLACEMENT, Lifetime::Bound)?;
  let trial_ticket = session.arm_notification(trial.context, 7, NonZeroU64::MIN)?;
  assert_eq!(
    session.arm_notification(notes.context, 7, NonZeroU64::MIN),
    Err(Fault::Denied)
  );
  session.rollback()?;
  assert_eq!(session.activate_notification(old), Err(Fault::Denied));
  assert_eq!(
    session.withdraw_notification(trial_ticket),
    Err(Fault::Denied)
  );
  let fresh = session.arm_notification(notes.context, 7, NonZeroU64::MIN)?;
  assert_ne!(fresh, old);
  assert_eq!(session.activate(), Err(Fault::NothingStaged));
  assert_eq!(session.rollback(), Err(Fault::NothingToRollBack));
  session.withdraw_notification(fresh)?;
  Ok(())
}

#[test]
fn notification_capacity_recovers_after_withdrawal_and_reboot() -> Result<(), Check> {
  use std::num::NonZeroU64;

  let mut world = world()?;
  let session = &mut world.session;
  let notes = session.launch(NOTES, Lifetime::Bound)?;
  let first = session.arm_notification(notes.context, 0, NonZeroU64::MIN)?;

  for slot in 1..256 {
    let _held = session.arm_notification(notes.context, slot, NonZeroU64::MIN)?;
  }

  assert_eq!(
    session.arm_notification(notes.context, 256, NonZeroU64::MIN),
    Err(Fault::Exhausted)
  );
  let replacement = session.arm_notification(notes.context, 0, NonZeroU64::MAX)?;
  assert_eq!(session.withdraw_notification(first), Err(Fault::Denied));
  session.withdraw_notification(replacement)?;
  let last = session.arm_notification(notes.context, 256, NonZeroU64::MAX)?;
  session.reboot()?;
  assert_eq!(session.activate_notification(last), Err(Fault::Denied));
  Ok(())
}

#[test]
fn an_ephemeral_notification_cannot_reopen_private_settings() -> Result<(), Check> {
  use console_operating_system_consoleos_programs::notifications::Activation;
  use std::num::NonZeroU64;

  let mut world = world()?;
  let session = &mut world.session;
  let private = session.launch(NOTES, Lifetime::Bound)?;
  let transient = session.launch_ephemeral(NOTES, Lifetime::Bound)?;
  let ticket = session.arm_notification(transient.context, 7, NonZeroU64::MIN)?;
  session.stop(transient.context)?;
  session.join(transient.context)?;
  let activated = session.activate_notification(ticket)?;

  match activated {
    Activation::Running { .. } => return Err(Check::Session(Fault::StillRunning)),
    Activation::Started { launch, .. } => {
      assert_ne!(launch.context, private.context);
      assert!(matches!(session.settings(launch.context), Err(Fault::Denied)));
    }
  }

  Ok(())
}

#[test]
fn links_open_only_the_registered_window_and_preserve_its_storage() -> Result<(), Check> {
  use console_operating_system_consoleos_programs::links::{Delivery, Link, Window};

  let mut session = world()?.session;
  let open = Link::parse("console://notes/open").map_err(|_| Fault::Denied)?;
  let new = Link::parse("console://notes/new").map_err(|_| Fault::Denied)?;
  session.register_link(FIRST, NOTES, open.clone(), Window::Reuse)?;
  assert_eq!(
    session.register_link(FIRST, CALCULATOR, new.clone(), Window::New),
    Err(Fault::ConflictingHandler)
  );
  session.register_link(FIRST, NOTES, new.clone(), Window::New)?;
  assert_eq!(
    session.register_link(FIRST, NOTES, open.clone(), Window::New),
    Err(Fault::ConflictingHandler)
  );

  let Ok(mut session) = session.into_desktop();
  let source = session.launch(CALCULATOR, Lifetime::Bound)?.context;
  let other = session.launch_ephemeral(NOTES, Lifetime::Bound)?.context;
  let hidden = Link::parse("console://notes/delete").map_err(|_| Fault::Denied)?;
  assert_eq!(session.open_link(source, hidden), Err(Fault::Denied));
  let Delivery::Started { launch, link } = session.open_link(source, open.clone())? else {
    return Err(Fault::Denied.into());
  };
  assert_eq!(link, open);
  assert_eq!(launch.program, NOTES);
  assert_ne!(launch.context, other);
  assert_eq!(
    session.open_link(source, open.clone())?,
    Delivery::Running {
      context: launch.context,
      link: open.clone()
    }
  );
  let Delivery::Started { launch: second, .. } = session.open_link(launch.context, new)? else {
    return Err(Fault::Denied.into());
  };
  assert_ne!(launch.context, second.context);
  session.stop(launch.context)?;
  assert_eq!(
    session.open_link(launch.context, open.clone()),
    Err(Fault::NotRunning)
  );
  assert_eq!(
    session.open_link(source, open.clone())?,
    Delivery::Running {
      context: second.context,
      link: open
    }
  );
  Ok(())
}

#[test]
fn links_do_not_cross_a_generation_switch() -> Result<(), Check> {
  use console_operating_system_consoleos_programs::links::{Link, Window};

  let mut world = world()?;
  let session = &mut world.session;
  let open = Link::parse("console://notes/open").map_err(|_| Fault::Denied)?;
  session.register_link(FIRST, NOTES, open.clone(), Window::Reuse)?;
  let old = session.launch(CALCULATOR, Lifetime::Bound)?.context;
  session.stage(SECOND, world.replacement_system)?;
  session.admit(Candidate {
    generation: SECOND,
    program: REPLACEMENT,
    path: &world.replacement,
    storage: ProgramStorage::PrivateSettings(REPLACEMENT_FILE),
    kinds: &[CALCULATION],
  })?;
  session.activate()?;
  let fresh = session.launch(REPLACEMENT, Lifetime::Bound)?.context;
  assert_eq!(session.open_link(old, open.clone()), Err(Fault::Denied));
  assert_eq!(session.open_link(fresh, open), Err(Fault::Denied));
  Ok(())
}
