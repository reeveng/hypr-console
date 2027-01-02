//! A program starts with its closure. Persistent storage requires explicit admission.
//!
//! `console-operating-system-consoleos-software` says which store paths a program may name, and
//! `console-operating-system-consoleos-file-versions` says which bytes a save publishes. The native session
//! experiment admits its installed Rust service and editor here. The firmware adapter
//! supplies the verified image and the recovered publication record.
//!
//! Each session drives one boot trial and one lifecycle per context. A context
//! owns its pending document review and approvals. An exit clears only that
//! context's access. A join releases its root. A supervised restart launches
//! the replacement before joining the stopped instance.
//!
//! This is the record of a running generation. A generation is a root the
//! software store is retaining. Admitting a program checks that its path is
//! in that root's closure and that the path is a program, and records the
//! storage it may reopen. Launching it reads `grants` for that path, so the
//! program holds its own closure and not the rest of the generation. The
//! optional file has a stable identity, so a rename does not take
//! the settings away from the next launch. A restart is a new context over
//! the same path and storage policy, because a context number is that one run
//! and is not issued again. The generation a context started on stays
//! retained until the context is joined, including across a trial of the
//! next generation, so confirming or rolling back the boot root cannot pull
//! a running program's bytes out from under it. A reboot drops the contexts
//! and leaves both stores, which is this record outliving the program the
//! way the publication record already outlives the storage service.
//!
//! What was rejected was putting the kernel's handle table in this crate.
//! The software store already explains why: a path is this store's, and a
//! handle is the kernel's. Whoever asks the kernel for a handle reads the
//! closure this returns. The native session translates its storage executable
//! into a sealed source and a fresh process-local grant on every launch.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod activity;
mod documents;
mod generations;
mod lifecycle;
pub mod links;
pub mod notifications;
mod storage;
pub use documents::{Decision, Document, Permission, Review, Scope, Term};
use generations::{Generations, Held};
use lifecycle::{Phase, Request, Work};
pub use storage::{read_document, save_document, save_settings, settings};

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec::Vec;
use core::fmt;

use console_core_never::Never;
use console_core_state_machine::identity::{Context, Generation, Program};
use console_core_state_machine::{Fit, SingleEffectMachine, portable::Effect, scope};
use console_operating_system_consoleos_file_versions::{
  Digest, FileId, Files, FilesError, VersionId,
};
use console_operating_system_consoleos_software::{Kind, Right, Store, StoreError, StorePath};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct DocumentKind(pub u128);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lifetime {
  Bound,
  Supervised,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exit {
  Completed,
  Cancelled,
  Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Started {
  pub context: Context,
  pub generation: Generation,
  pub program: Program,
  pub closure: BTreeMap<StorePath, BTreeSet<Right>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProgramStorage {
  #[default]
  Ephemeral,
  PrivateSettings(FileId),
  #[doc = "The service manages this record. Other contexts still need document grants."]
  ServiceRecord(FileId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Binding {
  Private(Program),
  Managed(Program),
}

impl ProgramStorage {
  fn binding(self, program: Program) -> Result<Option<(FileId, Binding)>, Never> {
    Ok(match self {
      Self::Ephemeral => None,
      Self::PrivateSettings(file) => Some((file, Binding::Private(program))),
      Self::ServiceRecord(file) => Some((file, Binding::Managed(program))),
    })
  }

  fn file(self) -> Result<FileId, Fault> {
    match self {
      Self::Ephemeral => Err(Fault::Denied),
      Self::PrivateSettings(file) | Self::ServiceRecord(file) => Ok(file),
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings<'a> {
  pub file: FileId,
  pub version: VersionId,
  pub bytes: &'a [u8],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Candidate<'a> {
  pub generation: Generation,
  pub program: Program,
  pub path: &'a StorePath,
  pub storage: ProgramStorage,
  pub kinds: &'a [DocumentKind],
}

struct Launch {
  generation: Generation,
  root: StorePath,
  program: Program,
  lifetime: Lifetime,
  path: StorePath,
  storage: ProgramStorage,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fault {
  AlreadyInstalled,
  AlreadyStaged,
  AlreadyAdmitted,
  DuplicateGeneration,
  NotInstalled,
  NotAProgram,
  OutsideGeneration,
  UnknownGeneration,
  UnknownProgram,
  UnknownDocument,
  ConflictingHandler,
  NotRunning,
  StillRunning,
  Settled,
  NotSupervised,
  NothingStaged,
  NothingToRollBack,
  TrialOpen,
  Stale,
  Denied,
  Exhausted,
  Store(StoreError),
  Files(FilesError),
}

struct Admission {
  path: StorePath,
  storage: ProgramStorage,
}

struct Running {
  generation: Generation,
  root: StorePath,
  program: Program,
  path: StorePath,
  storage: ProgramStorage,
  rights: BTreeMap<StorePath, BTreeSet<Right>>,
  documents: documents::Grants,
  phase: Phase,
}

enum Known {
  New,
  Held,
}

enum Claim {
  First,
  Again,
}

enum Reach {
  Inside,
  Outside,
}

impl From<bool> for Known {
  fn from(held: bool) -> Self {
    match held {
      true => Self::Held,
      false => Self::New,
    }
  }
}

impl From<bool> for Claim {
  fn from(first: bool) -> Self {
    match first {
      true => Self::First,
      false => Self::Again,
    }
  }
}

impl From<bool> for Reach {
  fn from(inside: bool) -> Self {
    match inside {
      true => Self::Inside,
      false => Self::Outside,
    }
  }
}

impl From<StoreError> for Fault {
  fn from(error: StoreError) -> Self {
    Self::Store(error)
  }
}

impl From<FilesError> for Fault {
  fn from(error: FilesError) -> Self {
    Self::Files(error)
  }
}

#[doc = r"Bootstrap can manage generations and admit programs. Handing off the
session consumes this role, leaving no path back to installation."]
pub enum Administration {}

#[doc = r"Execution alone cannot install software or access program settings.

```compile_fail,E0599
use console_operating_system_consoleos_programs::{Execution, Session};
use console_operating_system_consoleos_file_versions::Digest;
fn update<D: Digest + Clone>(session: &mut Session<D, Execution>) {
  let _result = session.activate();
}
```

```compile_fail,E0599
use console_operating_system_consoleos_programs::{Execution, Session};
use console_operating_system_consoleos_file_versions::Digest;
use console_core_state_machine::identity::Context;
fn read<D: Digest + Clone>(session: &Session<D, Execution>, context: Context) {
  let _result = session.settings(context);
}
```"]
pub enum Execution {}

#[doc = r"The desktop mediates document grants after admission. It cannot change
generations or admit a replacement executable.

```compile_fail,E0599
use console_operating_system_consoleos_programs::{Desktop, Session};
use console_operating_system_consoleos_file_versions::Digest;
fn rollback<D: Digest + Clone>(session: &mut Session<D, Desktop>) {
  let _result = session.rollback();
}
```"]
pub enum Desktop {}

pub trait DocumentAccess {}

impl DocumentAccess for Administration {}

impl DocumentAccess for Desktop {}

pub struct Session<D, Role = Administration> {
  role: core::marker::PhantomData<Role>,
  software: Store<D>,
  files: Files<D>,
  generations: Generations,
  admitted: BTreeMap<u128, BTreeMap<u128, Admission>>,
  bindings: BTreeMap<FileId, Binding>,
  handlers: BTreeMap<u128, BTreeMap<DocumentKind, Program>>,
  running: BTreeMap<u64, Running>,
  next_context: u64,
  notices: notifications::Notices,
  links: links::Registry,
  next_document: u64,
}

impl<D: Digest + Clone> Session<D> {
  pub fn open(software: Store<D>, files: Files<D>) -> Result<Self, Never> {
    Ok(Self {
      role: core::marker::PhantomData,
      software,
      files,
      generations: Generations::Empty,
      admitted: BTreeMap::new(),
      bindings: BTreeMap::new(),
      handlers: BTreeMap::new(),
      running: BTreeMap::new(),
      next_context: 0,
      notices: notifications::Notices::default(),
      links: links::Registry::default(),
      next_document: 0,
    })
  }

  pub fn into_execution(self) -> Result<Session<D, Execution>, Never> {
    self.handoff()
  }

  pub fn into_desktop(self) -> Result<Session<D, Desktop>, Never> {
    self.handoff()
  }

  fn handoff<Role>(self) -> Result<Session<D, Role>, Never> {
    Ok(Session {
      role: core::marker::PhantomData,
      software: self.software,
      files: self.files,
      generations: self.generations,
      admitted: self.admitted,
      bindings: self.bindings,
      handlers: self.handlers,
      running: self.running,
      next_context: self.next_context,
      notices: self.notices,
      links: self.links,
      next_document: self.next_document,
    })
  }

  pub fn install(&mut self, generation: Generation, root: StorePath) -> Result<(), Fault> {
    self
      .generations
      .change(generations::Request::Install(Held { generation, root }))
      .run(&mut self.software)
  }

  pub fn stage(&mut self, generation: Generation, root: StorePath) -> Result<(), Fault> {
    self
      .generations
      .change(generations::Request::Stage(Held { generation, root }))
      .run(&mut self.software)
  }

  pub fn activate(&mut self) -> Result<(), Fault> {
    self
      .generations
      .change(generations::Request::Activate)
      .run(&mut self.software)?;
    let Ok(()) = self.notices.retire();
    Ok(())
  }

  pub fn confirm(&mut self) -> Result<(), Fault> {
    self
      .generations
      .change(generations::Request::Confirm)
      .run(&mut self.software)
  }

  pub fn rollback(&mut self) -> Result<(), Fault> {
    self
      .generations
      .change(generations::Request::Rollback)
      .run(&mut self.software)?;
    let Ok(()) = self.notices.retire();
    Ok(())
  }
}

impl<D: Digest + Clone, Role> Session<D, Role> {
  pub fn booted(&self) -> Result<Generation, Fault> {
    let current = self.generations.current()?;
    Ok(current.generation)
  }
}

impl<D: Digest + Clone> Session<D> {
  pub fn admit(&mut self, candidate: Candidate<'_>) -> Result<(), Fault> {
    self.available(&candidate)?;
    self.kinds(candidate.generation, candidate.kinds)?;
    self.bind_storage(candidate.storage, candidate.program)?;
    let Ok(()) = self.remember(&candidate);

    Ok(())
  }

  fn bind_storage(&mut self, storage: ProgramStorage, program: Program) -> Result<(), Fault> {
    let Ok(binding) = storage.binding(program);
    let (file, owner) = match binding {
      None => return Ok(()),
      Some(pair) => pair,
    };
    self.files.head(file)?;

    let binding_slot = self.bindings.entry(file);

    match binding_slot {
      alloc::collections::btree_map::Entry::Occupied(entry) => {
        let Ok(fit) = Fit::between(entry.get(), &owner);

        match fit {
          Fit::Same => Ok(()),
          Fit::Different => Err(Fault::Denied),
        }
      }
      alloc::collections::btree_map::Entry::Vacant(entry) => {
        entry.insert(owner);
        Ok(())
      }
    }
  }
}

impl<D: Digest + Clone, Role> Session<D, Role> {
  pub fn handler(&self, kind: DocumentKind) -> Result<Program, Fault> {
    let generation = self.booted()?;

    match self
      .handlers
      .get(&generation.0)
      .and_then(|claimed| claimed.get(&kind))
    {
      Some(program) => Ok(*program),
      None => Err(Fault::UnknownDocument),
    }
  }

  pub fn launch(&mut self, program: Program, lifetime: Lifetime) -> Result<Started, Fault> {
    let launch = self.admitted_launch(program, lifetime)?;
    self.start(launch)
  }

  #[doc = "Omit the admitted storage binding for this invocation and its supervised"]
  #[doc = "replacements. The owner can still grant individual document operations."]
  pub fn launch_ephemeral(
    &mut self,
    program: Program,
    lifetime: Lifetime,
  ) -> Result<Started, Fault> {
    let mut launch = self.admitted_launch(program, lifetime)?;
    launch.storage = ProgramStorage::Ephemeral;
    self.start(launch)
  }

  fn admitted_launch(&self, program: Program, lifetime: Lifetime) -> Result<Launch, Fault> {
    let current = self.generations.current()?;
    let generation = current.generation;
    let (path, storage) = match self
      .admitted
      .get(&generation.0)
      .and_then(|programs| programs.get(&program.0))
    {
      Some(admission) => (admission.path.clone(), admission.storage),
      None => return Err(Fault::UnknownProgram),
    };

    Ok(Launch {
      generation,
      root: current.root.clone(),
      program,
      lifetime,
      path,
      storage,
    })
  }

  pub fn read_object(&self, context: Context, path: &StorePath) -> Result<&[u8], Fault> {
    self.permit(context, path, Right::Read)?;

    let object = self.software.read(path)?;

    Ok(&object.content)
  }

  pub fn executable(&self, context: Context, path: &StorePath) -> Result<(), Fault> {
    self.permit(context, path, Right::Execute)
  }
}

impl<D: Digest + Clone, Role> Session<D, Role> {
  pub fn end(&mut self, context: Context, exit: Exit) -> Result<(), Fault> {
    let running = self.running.get_mut(&context.0).ok_or(Fault::NotRunning)?;
    let Ok(work) = running.phase.observe(Request::End(exit));

    match work {
      Some(Work::ClearDocuments) => {
        let Ok(()) = running.documents.stop();
        Ok(())
      }
      Some(Work::Refused(fault)) => Err(fault),
      None | Some(Work::Replace | Work::ReleaseGeneration(_)) => Err(Fault::Settled),
    }
  }

  pub fn stop(&mut self, context: Context) -> Result<(), Fault> {
    self.end(context, Exit::Cancelled)
  }

  pub fn join(&mut self, context: Context) -> Result<Exit, Fault> {
    let running = self.running.get_mut(&context.0).ok_or(Fault::NotRunning)?;
    let Ok(work) = running.phase.observe(Request::Join);

    match work {
      Some(Work::ReleaseGeneration(exit)) => {
        self.software.release(&running.root)?;
        let _removed = self.running.remove(&context.0);
        Ok(exit)
      }
      Some(Work::Refused(fault)) => Err(fault),
      None | Some(Work::Replace | Work::ClearDocuments) => Err(Fault::StillRunning),
    }
  }

  pub fn restart(&mut self, context: Context) -> Result<Started, Fault> {
    scope::provision(
      |session: &mut Self| {
        let launch = session.replacement(context)?;
        session.start(launch)
      },
      |session, _started| session.join(context),
      |session, started| session.undo_restart(started.context),
    )
    .map(|(started, _exit)| started)
    .run(self)
  }

  fn undo_restart(&mut self, context: Context) -> Result<(), Fault> {
    self.stop(context)?;
    self.join(context).map(|_exit| ())
  }

  fn replacement(&mut self, context: Context) -> Result<Launch, Fault> {
    let running = self.running.get_mut(&context.0).ok_or(Fault::NotRunning)?;
    let Ok(work) = running.phase.observe(Request::Restart);

    match work {
      Some(Work::Replace) => {}
      Some(Work::Refused(fault)) => return Err(fault),
      None | Some(Work::ReleaseGeneration(_) | Work::ClearDocuments) => {
        return Err(Fault::NotSupervised);
      }
    }

    Ok(Launch {
      generation: running.generation,
      root: running.root.clone(),
      program: running.program,
      lifetime: Lifetime::Supervised,
      path: running.path.clone(),
      storage: running.storage,
    })
  }

  pub fn generation_of(&self, context: Context) -> Result<Generation, Fault> {
    match self.running.get(&context.0) {
      Some(running) => Ok(running.generation),
      None => Err(Fault::NotRunning),
    }
  }
}

impl<D: Digest + Clone> Session<D> {
  pub fn reboot(&mut self) -> Result<(), Fault> {
    let Ok(()) = self.notices.retire();
    let mut pending = core::mem::take(&mut self.running).into_iter();

    for (context, running) in pending.by_ref() {
      match self.release_running(context, running) {
        Ok(()) => {}
        Err(fault) => {
          self.running.extend(pending);
          return Err(fault);
        }
      }
    }

    Ok(())
  }

  pub fn collect(&mut self) -> Result<Vec<StorePath>, Never> {
    self.software.collect()
  }

  fn fresh(&self, generation: Generation, program: Program) -> Result<(), Fault> {
    match Known::from(
      self
        .admitted
        .get(&generation.0)
        .and_then(|programs| programs.get(&program.0))
        .is_some(),
    ) {
      Known::Held => Err(Fault::AlreadyAdmitted),
      Known::New => Ok(()),
    }
  }

  fn kinds(&self, generation: Generation, kinds: &[DocumentKind]) -> Result<(), Fault> {
    let mut seen = BTreeSet::new();

    for kind in kinds {
      self.one_kind(generation, kind, &mut seen)?;
    }

    Ok(())
  }

  fn one_kind(
    &self,
    generation: Generation,
    kind: &DocumentKind,
    seen: &mut BTreeSet<DocumentKind>,
  ) -> Result<(), Fault> {
    match Claim::from(seen.insert(*kind)) {
      Claim::First => {}
      Claim::Again => return Err(Fault::ConflictingHandler),
    }

    match Known::from(
      self
        .handlers
        .get(&generation.0)
        .and_then(|claimed| claimed.get(kind))
        .is_some(),
    ) {
      Known::Held => Err(Fault::ConflictingHandler),
      Known::New => Ok(()),
    }
  }

  fn remember(&mut self, candidate: &Candidate<'_>) -> Result<(), Never> {
    let programs = match self.admitted.entry(candidate.generation.0) {
      alloc::collections::btree_map::Entry::Occupied(occupied) => occupied.into_mut(),
      alloc::collections::btree_map::Entry::Vacant(vacant) => vacant.insert(BTreeMap::new()),
    };
    let _placed = programs.insert(
      candidate.program.0,
      Admission {
        path: candidate.path.clone(),
        storage: candidate.storage,
      },
    );
    let handled = match self.handlers.entry(candidate.generation.0) {
      alloc::collections::btree_map::Entry::Occupied(occupied) => occupied.into_mut(),
      alloc::collections::btree_map::Entry::Vacant(vacant) => vacant.insert(BTreeMap::new()),
    };

    for kind in candidate.kinds {
      let _placed = handled.insert(*kind, candidate.program);
    }

    Ok(())
  }
}

impl<D: Digest + Clone, Role> Session<D, Role> {
  fn start(&mut self, launch: Launch) -> Result<Started, Fault> {
    let rights = self.rights(&launch.path)?;
    self.seat(launch, rights)
  }

  fn rights(&self, path: &StorePath) -> Result<BTreeMap<StorePath, BTreeSet<Right>>, Fault> {
    let listed = self.software.grants(path)?;
    let mut rights = BTreeMap::new();

    for grant in listed {
      let grant_2 = grant?;
      let _placed = rights.insert(grant_2.path, grant_2.rights);
    }

    Ok(rights)
  }

  fn seat(
    &mut self,
    launch: Launch,
    rights: BTreeMap<StorePath, BTreeSet<Right>>,
  ) -> Result<Started, Fault> {
    let next = self.next_context.checked_add(1).ok_or(Fault::Exhausted)?;
    self.software.retain(&launch.root)?;
    self.next_context = next;

    let context = Context(next);
    let started = Started {
      context,
      generation: launch.generation,
      program: launch.program,
      closure: rights.clone(),
    };
    let _placed = self.running.insert(
      next,
      Running {
        generation: launch.generation,
        root: launch.root,
        program: launch.program,
        path: launch.path,
        storage: launch.storage,
        rights,
        documents: documents::Grants::default(),
        phase: Phase::Running(launch.lifetime),
      },
    );

    Ok(started)
  }
}

impl<D: Digest + Clone> Session<D> {
  fn available(&self, candidate: &Candidate<'_>) -> Result<(), Fault> {
    let root = self.generations.root(candidate.generation)?;
    let closure = self.software.closure(root)?;

    match Reach::from(closure.contains(candidate.path)) {
      Reach::Inside => self.program(candidate),
      Reach::Outside => Err(Fault::OutsideGeneration),
    }
  }

  fn program(&self, candidate: &Candidate<'_>) -> Result<(), Fault> {
    let object = self.software.read(candidate.path)?;

    match object.kind {
      Kind::Program => self.fresh(candidate.generation, candidate.program),
      Kind::Data => Err(Fault::NotAProgram),
    }
  }
}

impl<D: Digest + Clone> Session<D> {
  fn release_running(&mut self, context: u64, running: Running) -> Result<(), Fault> {
    match self.software.release(&running.root) {
      Ok(()) => Ok(()),
      Err(error) => {
        let _restored = self.running.insert(context, running);

        Err(Fault::Store(error))
      }
    }
  }
}

impl<D: Digest + Clone, Role> Session<D, Role> {
  fn live(&self, context: Context) -> Result<&Running, Fault> {
    let found = match self.running.get(&context.0) {
      Some(found) => found,
      None => return Err(Fault::NotRunning),
    };

    match found.phase {
      Phase::Running(_) => Ok(found),
      Phase::Stopped(..) => Err(Fault::NotRunning),
    }
  }

  fn permit(&self, context: Context, path: &StorePath, right: Right) -> Result<(), Fault> {
    let running = self.live(context)?;
    let rights = match running.rights.get(path) {
      Some(rights) => rights,
      None => return Err(Fault::Denied),
    };

    match Known::from(rights.contains(&right)) {
      Known::Held => Ok(()),
      Known::New => Err(Fault::Denied),
    }
  }
}

impl fmt::Display for Fault {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Store(error) => write!(to, "{error}"),
      Self::Files(error) => write!(to, "{error}"),
      Self::AlreadyInstalled
      | Self::AlreadyStaged
      | Self::AlreadyAdmitted
      | Self::DuplicateGeneration
      | Self::NotInstalled
      | Self::NotAProgram
      | Self::OutsideGeneration
      | Self::UnknownGeneration
      | Self::UnknownProgram
      | Self::UnknownDocument
      | Self::ConflictingHandler
      | Self::NotRunning
      | Self::StillRunning
      | Self::Settled
      | Self::NotSupervised
      | Self::NothingStaged
      | Self::NothingToRollBack
      | Self::TrialOpen
      | Self::Stale
      | Self::Denied
      | Self::Exhausted => self.sentence(to),
    }
  }
}

impl Fault {
  fn sentence(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::AlreadyInstalled
      | Self::AlreadyStaged
      | Self::AlreadyAdmitted
      | Self::DuplicateGeneration => self.installed(to),
      Self::NotInstalled
      | Self::NotAProgram
      | Self::OutsideGeneration
      | Self::UnknownGeneration => self.present(to),
      Self::UnknownProgram
      | Self::UnknownDocument
      | Self::ConflictingHandler
      | Self::NotRunning => self.chosen(to),
      Self::StillRunning | Self::Settled | Self::NotSupervised | Self::NothingStaged => {
        self.closed(to)
      }
      Self::NothingToRollBack
      | Self::TrialOpen
      | Self::Stale
      | Self::Denied
      | Self::Exhausted
      | Self::Store(_)
      | Self::Files(_) => self.later(to),
    }
  }

  fn installed(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::AlreadyInstalled => to.write_str("a generation is already installed"),
      Self::AlreadyStaged => to.write_str("a generation is already staged"),
      Self::AlreadyAdmitted => to.write_str("that program is already admitted to the generation"),
      Self::DuplicateGeneration => to.write_str("that generation is already retained"),
      Self::NotInstalled
      | Self::NotAProgram
      | Self::OutsideGeneration
      | Self::UnknownGeneration
      | Self::UnknownProgram
      | Self::UnknownDocument
      | Self::ConflictingHandler
      | Self::NotRunning
      | Self::StillRunning
      | Self::Settled
      | Self::NotSupervised
      | Self::NothingStaged
      | Self::NothingToRollBack
      | Self::TrialOpen
      | Self::Stale
      | Self::Denied
      | Self::Exhausted
      | Self::Store(_)
      | Self::Files(_) => to.write_str(""),
    }
  }

  fn present(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::NotInstalled => to.write_str("no generation is installed"),
      Self::NotAProgram => to.write_str("the path is in the generation and is not a program"),
      Self::OutsideGeneration => to.write_str("the path is not in the generation's closure"),
      Self::UnknownGeneration => to.write_str("that generation is not retained"),
      Self::AlreadyInstalled
      | Self::AlreadyStaged
      | Self::AlreadyAdmitted
      | Self::DuplicateGeneration
      | Self::UnknownProgram
      | Self::UnknownDocument
      | Self::ConflictingHandler
      | Self::NotRunning
      | Self::StillRunning
      | Self::Settled
      | Self::NotSupervised
      | Self::NothingStaged
      | Self::NothingToRollBack
      | Self::TrialOpen
      | Self::Stale
      | Self::Denied
      | Self::Exhausted
      | Self::Store(_)
      | Self::Files(_) => to.write_str(""),
    }
  }

  fn chosen(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::UnknownProgram => {
        to.write_str("that program is not admitted to the booted generation")
      }
      Self::UnknownDocument => to.write_str("no admitted program handles that document"),
      Self::ConflictingHandler => to.write_str("that document already has a program"),
      Self::NotRunning => to.write_str("that context is not running"),
      Self::AlreadyInstalled
      | Self::AlreadyStaged
      | Self::AlreadyAdmitted
      | Self::DuplicateGeneration
      | Self::NotInstalled
      | Self::NotAProgram
      | Self::OutsideGeneration
      | Self::UnknownGeneration
      | Self::StillRunning
      | Self::Settled
      | Self::NotSupervised
      | Self::NothingStaged
      | Self::NothingToRollBack
      | Self::TrialOpen
      | Self::Stale
      | Self::Denied
      | Self::Exhausted
      | Self::Store(_)
      | Self::Files(_) => to.write_str(""),
    }
  }

  fn closed(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::StillRunning => to.write_str("that context has not exited"),
      Self::Settled => to.write_str("that context already has an exit"),
      Self::NotSupervised => to.write_str("a bound context is not restarted"),
      Self::NothingStaged => to.write_str("no generation is staged"),
      Self::AlreadyInstalled
      | Self::AlreadyStaged
      | Self::AlreadyAdmitted
      | Self::DuplicateGeneration
      | Self::NotInstalled
      | Self::NotAProgram
      | Self::OutsideGeneration
      | Self::UnknownGeneration
      | Self::UnknownProgram
      | Self::UnknownDocument
      | Self::ConflictingHandler
      | Self::NotRunning
      | Self::NothingToRollBack
      | Self::TrialOpen
      | Self::Stale
      | Self::Denied
      | Self::Exhausted
      | Self::Store(_)
      | Self::Files(_) => to.write_str(""),
    }
  }

  fn later(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::NothingToRollBack | Self::TrialOpen | Self::Stale | Self::Denied => self.refused(to),
      Self::Exhausted => to.write_str("the context numbers are exhausted"),
      Self::AlreadyInstalled
      | Self::AlreadyStaged
      | Self::AlreadyAdmitted
      | Self::DuplicateGeneration
      | Self::NotInstalled
      | Self::NotAProgram
      | Self::OutsideGeneration
      | Self::UnknownGeneration
      | Self::UnknownProgram
      | Self::UnknownDocument
      | Self::ConflictingHandler
      | Self::NotRunning
      | Self::StillRunning
      | Self::Settled
      | Self::NotSupervised
      | Self::NothingStaged
      | Self::Store(_)
      | Self::Files(_) => to.write_str(""),
    }
  }

  fn refused(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::NothingToRollBack => to.write_str("the booted generation is not a trial"),
      Self::TrialOpen => to.write_str("a trial is already open"),
      Self::Stale => {
        to.write_str("the file has changed since the version that was saved against")
      }
      Self::Denied => to.write_str("the context was not granted that path"),
      Self::AlreadyInstalled
      | Self::AlreadyStaged
      | Self::AlreadyAdmitted
      | Self::DuplicateGeneration
      | Self::NotInstalled
      | Self::NotAProgram
      | Self::OutsideGeneration
      | Self::UnknownGeneration
      | Self::UnknownProgram
      | Self::UnknownDocument
      | Self::ConflictingHandler
      | Self::NotRunning
      | Self::StillRunning
      | Self::Settled
      | Self::NotSupervised
      | Self::NothingStaged
      | Self::Exhausted
      | Self::Store(_)
      | Self::Files(_) => to.write_str(""),
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_operating_system_consoleos_file_versions::{ContentHash, Operation, Path};
  use console_operating_system_consoleos_software::{Name, Object};

  use alloc::string::String;

  #[derive(Clone)]
  struct Fixed;

  impl Digest for Fixed {
    fn digest_parts<'a>(
      &self,
      _: impl IntoIterator<Item = &'a [u8]>,
    ) -> Result<ContentHash, Never> {
      Ok(ContentHash([1; 32]))
    }
  }

  fn program(store: &mut Store<Fixed>, label: &str) -> Result<StorePath, Fault> {
    let object = Object {
      kind: Kind::Program,
      references: BTreeSet::new(),
      content: Vec::new(),
    };
    let name = Name::new(String::from(label))?;
    let Ok(path) = store.path(&name, &object);
    store.add(&path, object)?;
    Ok(path)
  }

  fn initial_files(settings: FileId) -> Result<Files<Fixed>, FilesError> {
    let Ok(empty) = Files::new(Fixed);
    empty.apply(&[Operation::Create {
      file: settings,
      at: Path(String::from("settings")),
      bytes: &[],
    }])
  }

  #[test]
  fn a_failed_restart_leaves_the_original_exit_joinable() -> Result<(), Fault> {
    let Ok(mut store) = Store::new(Fixed);
    let path = program(&mut store, "editor")?;
    let settings = FileId([1; 16]);
    let files = initial_files(settings)?;
    let Ok(mut session) = Session::open(store, files);
    session.install(Generation(1), path.clone())?;
    session.admit(Candidate {
      generation: Generation(1),
      program: Program(1),
      path: &path,
      storage: ProgramStorage::PrivateSettings(settings),
      kinds: &[],
    })?;
    let started = session.launch(Program(1), Lifetime::Supervised)?;
    assert_eq!(session.end(started.context, Exit::Failed), Ok(()));
    session.next_context = u64::MAX;
    assert_eq!(session.restart(started.context), Err(Fault::Exhausted));
    assert_eq!(session.join(started.context), Ok(Exit::Failed));
    assert_eq!(session.join(started.context), Err(Fault::NotRunning));
    Ok(())
  }

  #[test]
  fn failed_store_releases_leave_both_trial_roots_available_for_retry() -> Result<(), Fault> {
    let Ok(mut store) = Store::new(Fixed);
    let old = program(&mut store, "old")?;
    let new = program(&mut store, "new")?;
    let Ok(files) = Files::new(Fixed);
    let Ok(mut session) = Session::open(store, files);
    assert_eq!(session.install(Generation(1), old.clone()), Ok(()));
    assert_eq!(session.stage(Generation(2), new.clone()), Ok(()));
    assert_eq!(session.activate(), Ok(()));

    assert_eq!(session.software.release(&old), Ok(()));
    assert_eq!(
      session.confirm(),
      Err(Fault::Store(StoreError::NotRetained(old.clone())))
    );
    assert_eq!(session.software.retain(&old), Ok(()));
    assert_eq!(session.software.release(&new), Ok(()));
    assert_eq!(
      session.rollback(),
      Err(Fault::Store(StoreError::NotRetained(new.clone())))
    );
    assert_eq!(session.booted(), Ok(Generation(2)));
    assert_eq!(session.software.retain(&new), Ok(()));
    assert_eq!(session.rollback(), Ok(()));
    assert_eq!(session.booted(), Ok(Generation(1)));
    Ok(())
  }
}
