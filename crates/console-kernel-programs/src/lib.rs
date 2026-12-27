//! A program starts from a generation, holding its closure and one file.
//!
//! `console-kernel-software` says which store paths a program may name, and
//! `console-kernel-files` says which bytes a save publishes. The native session
//! experiment admits its installed Rust service and editor here. The firmware adapter
//! supplies the verified image and the recovered publication record.
//!
//! This is the record of a running generation. A generation is a root the
//! software store is retaining. Admitting a program checks that its path is
//! in that root's closure and that the path is a program, and records the
//! one file it may reopen. Launching it reads `grants` for that path, so the
//! program holds its own closure and not the rest of the generation. The
//! file is not a store path: it is a file identity, so a rename does not take
//! the settings away from the next launch. A restart is a new context over
//! the same path and the same file, because a context number is that one run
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

mod documents;
pub use documents::{Decision, Document, Permission, Review, Scope, Term};

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec::Vec;
use core::cmp::Ordering;
use core::fmt;

use console_core_never::Never;
use console_core_state_machine::identity::{Context, Generation, Program};
use console_kernel_files::{Digest, FileId, Files, FilesError, Operation, VersionId};
use console_kernel_software::{Kind, Right, Store, StoreError, StorePath};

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
  pub settings: FileId,
  pub version: VersionId,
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
  pub settings: FileId,
  pub kinds: &'a [DocumentKind],
}

struct Launch {
  generation: Generation,
  root: StorePath,
  program: Program,
  lifetime: Lifetime,
  path: StorePath,
  settings: FileId,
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

struct Held {
  generation: Generation,
  root: StorePath,
}

struct Admission {
  path: StorePath,
  settings: FileId,
}

#[derive(Clone, Copy)]
enum Phase {
  Running,
  Stopped(Exit),
}

struct Running {
  generation: Generation,
  root: StorePath,
  program: Program,
  lifetime: Lifetime,
  path: StorePath,
  settings: FileId,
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

pub struct Session<D> {
  software: Store<D>,
  files: Files<D>,
  boot: Option<Held>,
  staged: Option<Held>,
  previous: Option<Held>,
  admitted: BTreeMap<u128, BTreeMap<u128, Admission>>,
  handlers: BTreeMap<u128, BTreeMap<DocumentKind, Program>>,
  running: BTreeMap<u64, Running>,
  next_context: u64,
  next_document: u64,
}

impl<D: Digest + Clone> Session<D> {
  pub fn open(software: Store<D>, files: Files<D>) -> Result<Self, Never> {
    Ok(Self {
      software,
      files,
      boot: None,
      staged: None,
      previous: None,
      admitted: BTreeMap::new(),
      handlers: BTreeMap::new(),
      running: BTreeMap::new(),
      next_context: 0,
      next_document: 0,
    })
  }

  pub fn install(&mut self, generation: Generation, root: StorePath) -> Result<(), Fault> {
    match Known::from(self.boot.is_some()) {
      Known::Held => Err(Fault::AlreadyInstalled),
      Known::New => self.retain(generation, root, Role::Boot),
    }
  }

  pub fn stage(&mut self, generation: Generation, root: StorePath) -> Result<(), Fault> {
    match (&self.boot, &self.staged) {
      (None, _) => Err(Fault::NotInstalled),
      (Some(_), Some(_)) => Err(Fault::AlreadyStaged),
      (Some(_), None) => self.retain(generation, root, Role::Staged),
    }
  }

  pub fn activate(&mut self) -> Result<(), Fault> {
    let staged = match self.staged.take() {
      Some(staged) => staged,
      None => return Err(Fault::NothingStaged),
    };

    match Known::from(self.previous.is_some()) {
      Known::Held => {
        self.staged = Some(staged);
        Err(Fault::TrialOpen)
      }
      Known::New => self.promote(staged),
    }
  }

  pub fn confirm(&mut self) -> Result<(), Fault> {
    let previous = match self.previous.take() {
      Some(previous) => previous,
      None => return Ok(()),
    };

    match self.software.release(&previous.root) {
      Ok(()) => Ok(()),
      Err(error) => {
        self.previous = Some(previous);
        Err(Fault::Store(error))
      }
    }
  }

  pub fn rollback(&mut self) -> Result<(), Fault> {
    let previous = match self.previous.take() {
      Some(previous) => previous,
      None => return Err(Fault::NothingToRollBack),
    };

    self.restore_boot(previous)
  }

  pub fn booted(&self) -> Result<Generation, Fault> {
    match &self.boot {
      Some(boot) => Ok(boot.generation),
      None => Err(Fault::NotInstalled),
    }
  }

  pub fn admit(&mut self, candidate: Candidate<'_>) -> Result<(), Fault> {
    self.available(&candidate)?;
    self.kinds(candidate.generation, candidate.kinds)?;
    let Ok(()) = self.remember(&candidate);

    Ok(())
  }

  pub fn handler(&self, kind: DocumentKind) -> Result<Program, Fault> {
    let generation = match &self.boot {
      Some(boot) => boot.generation,
      None => return Err(Fault::NotInstalled),
    };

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
    let (generation, root) = match &self.boot {
      Some(boot) => (boot.generation, boot.root.clone()),
      None => return Err(Fault::NotInstalled),
    };
    let (path, settings) = match self
      .admitted
      .get(&generation.0)
      .and_then(|programs| programs.get(&program.0))
    {
      Some(admission) => (admission.path.clone(), admission.settings),
      None => return Err(Fault::UnknownProgram),
    };

    self.start(Launch {
      generation,
      root,
      program,
      lifetime,
      path,
      settings,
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

  pub fn settings(&self, context: Context) -> Result<Settings<'_>, Fault> {
    let file = {
      let running = self.live(context)?;
      running.settings
    };
    let version = self.files.head(file)?;
    let bytes = self.files.read(file)?;

    Ok(Settings {
      file,
      version,
      bytes,
    })
  }

  pub fn save_settings(
    &mut self,
    context: Context,
    base: VersionId,
    bytes: &[u8],
  ) -> Result<VersionId, Fault> {
    let file = self.editing(context)?;

    self.write_settings(file, base, bytes)
  }

  pub fn end(&mut self, context: Context, exit: Exit) -> Result<(), Fault> {
    let running = match self.running.get_mut(&context.0) {
      Some(running) => running,
      None => return Err(Fault::NotRunning),
    };

    running.end(exit)
  }

  pub fn stop(&mut self, context: Context) -> Result<(), Fault> {
    self.end(context, Exit::Cancelled)
  }

  pub fn join(&mut self, context: Context) -> Result<Exit, Fault> {
    let exit = self.exited(context)?;

    self.reap(context, exit)
  }

  pub fn restart(&mut self, context: Context) -> Result<Started, Fault> {
    let record = self.stopped(context)?;

    self.anew(context, record)
  }

  pub fn generation_of(&self, context: Context) -> Result<Generation, Fault> {
    match self.running.get(&context.0) {
      Some(running) => Ok(running.generation),
      None => Err(Fault::NotRunning),
    }
  }

  pub fn reboot(&mut self) -> Result<(), Fault> {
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

  fn promote(&mut self, staged: Held) -> Result<(), Fault> {
    let boot = match self.boot.take() {
      Some(boot) => boot,
      None => {
        self.staged = Some(staged);
        return Err(Fault::NotInstalled);
      }
    };
    self.previous = Some(boot);
    self.boot = Some(staged);

    Ok(())
  }

  fn retain(&mut self, generation: Generation, root: StorePath, role: Role) -> Result<(), Fault> {
    self.software.read(&root)?;
    self.claim(generation)?;
    self.software.retain(&root)?;

    let held = Held { generation, root };

    match role {
      Role::Boot => self.boot = Some(held),
      Role::Staged => self.staged = Some(held),
    }

    Ok(())
  }

  fn claim(&self, generation: Generation) -> Result<(), Fault> {
    let taken = [
      self.boot.as_ref(),
      self.staged.as_ref(),
      self.previous.as_ref(),
    ]
    .into_iter()
    .flatten()
    .any(|held| held.generation == generation);

    match Known::from(taken) {
      Known::New => Ok(()),
      Known::Held => Err(Fault::DuplicateGeneration),
    }
  }

  fn root(&self, generation: Generation) -> Result<StorePath, Fault> {
    let found = [
      self.boot.as_ref(),
      self.staged.as_ref(),
      self.previous.as_ref(),
    ]
    .into_iter()
    .flatten()
    .find(|held| held.generation == generation);

    match found {
      Some(held) => Ok(held.root.clone()),
      None => Err(Fault::UnknownGeneration),
    }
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
        settings: candidate.settings,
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

  fn start(&mut self, launch: Launch) -> Result<Started, Fault> {
    let rights = self.rights(&launch.path)?;
    let version = self.files.head(launch.settings)?;

    self.software.retain(&launch.root)?;

    self.seat(launch, rights, version)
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
    version: VersionId,
  ) -> Result<Started, Fault> {
    let next = match self.next_context.checked_add(1) {
      Some(next) => next,
      None => {
        self.software.release(&launch.root)?;

        return Err(Fault::Exhausted);
      }
    };
    self.next_context = next;

    let context = Context(next);
    let started = Started {
      context,
      generation: launch.generation,
      program: launch.program,
      closure: rights.clone(),
      settings: launch.settings,
      version,
    };
    let _placed = self.running.insert(
      next,
      Running {
        generation: launch.generation,
        root: launch.root,
        program: launch.program,
        lifetime: launch.lifetime,
        path: launch.path,
        settings: launch.settings,
        rights,
        documents: documents::Grants::default(),
        phase: Phase::Running,
      },
    );

    Ok(started)
  }

  fn available(&self, candidate: &Candidate<'_>) -> Result<(), Fault> {
    let root = self.root(candidate.generation)?;
    let closure = self.software.closure(&root)?;

    match Reach::from(closure.contains(candidate.path)) {
      Reach::Inside => self.program(candidate),
      Reach::Outside => Err(Fault::OutsideGeneration),
    }
  }

  fn program(&self, candidate: &Candidate<'_>) -> Result<(), Fault> {
    let object = self.software.read(candidate.path)?;

    match object.kind {
      Kind::Program => {
        self.files.head(candidate.settings)?;
        self.fresh(candidate.generation, candidate.program)
      }
      Kind::Data => Err(Fault::NotAProgram),
    }
  }

  fn editing(&self, context: Context) -> Result<FileId, Fault> {
    let running = self.live(context)?;

    Ok(running.settings)
  }

  fn write_settings(
    &mut self,
    file: FileId,
    base: VersionId,
    bytes: &[u8],
  ) -> Result<VersionId, Fault> {
    let head = self.files.head(file)?;

    match head.cmp(&base) {
      Ordering::Equal => self.publish(file, head, bytes),
      Ordering::Less | Ordering::Greater => Err(Fault::Stale),
    }
  }

  fn publish(&mut self, file: FileId, head: VersionId, bytes: &[u8]) -> Result<VersionId, Fault> {
    let next = self.files.apply(&[Operation::Modify {
      file,
      from: head,
      bytes: bytes.to_vec(),
    }])?;
    self.files = next;
    let saved = self.files.head(file)?;

    Ok(saved)
  }

  fn exited(&self, context: Context) -> Result<Exit, Fault> {
    match self.running.get(&context.0) {
      Some(running) => match running.phase {
        Phase::Stopped(exit) => Ok(exit),
        Phase::Running => Err(Fault::StillRunning),
      },
      None => Err(Fault::NotRunning),
    }
  }

  fn reap(&mut self, context: Context, exit: Exit) -> Result<Exit, Fault> {
    let root = match self.running.get(&context.0) {
      Some(running) => running.root.clone(),
      None => return Err(Fault::NotRunning),
    };
    self.software.release(&root)?;
    let _removed = self.running.remove(&context.0);

    Ok(exit)
  }

  fn stopped(&mut self, context: Context) -> Result<Running, Fault> {
    let record = match self.running.remove(&context.0) {
      Some(record) => record,
      None => return Err(Fault::NotRunning),
    };

    match (record.phase, record.lifetime) {
      (Phase::Running, Lifetime::Bound | Lifetime::Supervised) => {
        let _restored = self.running.insert(context.0, record);

        Err(Fault::StillRunning)
      }
      (Phase::Stopped(_), Lifetime::Bound) => {
        let _restored = self.running.insert(context.0, record);

        Err(Fault::NotSupervised)
      }
      (Phase::Stopped(_), Lifetime::Supervised) => Ok(record),
    }
  }

  fn anew(&mut self, context: Context, record: Running) -> Result<Started, Fault> {
    let started = match self.start(Launch {
      generation: record.generation,
      root: record.root.clone(),
      program: record.program,
      lifetime: record.lifetime,
      path: record.path.clone(),
      settings: record.settings,
    }) {
      Ok(started) => started,
      Err(fault) => {
        let _restored = self.running.insert(context.0, record);

        return Err(fault);
      }
    };

    self.keep_previous(context, record, started)
  }

  fn keep_previous(
    &mut self,
    context: Context,
    record: Running,
    started: Started,
  ) -> Result<Started, Fault> {
    match self.software.release(&record.root) {
      Ok(()) => Ok(started),
      Err(error) => self.undo(context, record, started, error),
    }
  }

  fn undo(
    &mut self,
    context: Context,
    record: Running,
    started: Started,
    error: StoreError,
  ) -> Result<Started, Fault> {
    let replacement = match self.running.remove(&started.context.0) {
      Some(replacement) => replacement,
      None => {
        let _restored = self.running.insert(context.0, record);

        return Err(Fault::Store(error));
      }
    };
    let _released = self.software.release(&replacement.root);
    let _restored = self.running.insert(context.0, record);

    Err(Fault::Store(error))
  }

  fn release_running(&mut self, context: u64, running: Running) -> Result<(), Fault> {
    match self.software.release(&running.root) {
      Ok(()) => Ok(()),
      Err(error) => {
        let _restored = self.running.insert(context, running);

        Err(Fault::Store(error))
      }
    }
  }

  fn restore_boot(&mut self, previous: Held) -> Result<(), Fault> {
    let boot = match self.boot.take() {
      Some(boot) => boot,
      None => {
        self.previous = Some(previous);

        return Err(Fault::NotInstalled);
      }
    };

    self.release_boot(previous, boot)
  }

  fn release_boot(&mut self, previous: Held, boot: Held) -> Result<(), Fault> {
    match self.software.release(&boot.root) {
      Ok(()) => {
        self.boot = Some(previous);

        Ok(())
      }
      Err(error) => {
        self.boot = Some(boot);
        self.previous = Some(previous);

        Err(Fault::Store(error))
      }
    }
  }

  fn live(&self, context: Context) -> Result<&Running, Fault> {
    let found = match self.running.get(&context.0) {
      Some(found) => found,
      None => return Err(Fault::NotRunning),
    };

    match found.phase {
      Phase::Running => Ok(found),
      Phase::Stopped(_) => Err(Fault::NotRunning),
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

enum Role {
  Boot,
  Staged,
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

impl Running {
  fn end(&mut self, exit: Exit) -> Result<(), Fault> {
    match self.phase {
      Phase::Running => {
        self.documents = documents::Grants::default();
        self.phase = Phase::Stopped(exit);
        Ok(())
      }
      Phase::Stopped(_) => Err(Fault::Settled),
    }
  }
}
