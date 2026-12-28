//! Durable user requests. A record describes work we know how to restart.
//! Never persist an executable, arbitrary arguments, or a process identity.
//! Controls serialize across processes through the systemd call. The exit
//! helper needs only the short record lock, never held while waiting for it.

use console_core_arithmetic::WithinLimitsSubtract;
use console_core_iteration::reject::*;
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fs::File;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use console_core_atomic_writes::{
  Effect, LocalFiles, filesystem, gone, open_lock_file, read_bounded_text, whole,
  whole_without_overwriting,
};
use console_core_external_programs::Program;
use console_core_never::Never;
use console_core_places::{Base, LocalPlaces};
use console_core_randomness::{Randomness, SystemRandomness, reserve_identifier};
use console_core_state_machine::SingleEffectMachine;
use console_core_universally_unique_identifiers::Claim;
use console_program_contract::background_job::{
  Activity, BuiltInJob, Control, DownloadJob, FileOperation, Id, Key, Media, Outcome, Status,
  Work, WorkPolicy,
};
use console_program_contract::pausable::{
  Intent, Operation, Request, Scheduler, StartDenied, Task,
};
use console_program_contract::{Command, EventGroup, ExitStatus};
use console_program_runtime::commands::{self, Streams};

use console_operating_system_linux_program_runtime::commands::{Linux, Timing};

use super::{JobName, Records, ServiceExit, operate, parse_key};

pub use console_program_contract::background_job::MUSIC;
const LIMIT: u32 = 64 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
  pub key: Key,
  pub work: Work,
  pub intent: Intent,
  binding: Option<String>,
}

mod policy;
mod specification;

use policy::{Completion, Recovery};

impl Entry {
  fn authorize(&self, request: Request) -> io::Result<()> {
    match (WorkPolicy::from(&self.work), request) {
      (WorkPolicy::Installation, Request::Manage(_)) => {
        let activity = self.activity()?;

        match activity {
          Activity::Running => Err(io::Error::other("installation is in progress")),
          Activity::Idle => Ok(()),
        }
      }
      _ => Ok(()),
    }
  }

  pub fn activity(&self) -> io::Result<Activity> {
    let browser = self.browser_activity()?;

    match browser {
      Activity::Running => Ok(Activity::Running),
      Activity::Idle => self.service_activity(),
    }
  }

  fn browser_activity(&self) -> io::Result<Activity> {
    match self.work {
      Work::Download(DownloadJob::Browser { .. }) => {
        let store = Store::open()?;
        store.browser_activity(self.key)
      }
      Work::BuiltIn(_)
      | Work::Artwork { .. }
      | Work::Install { .. }
      | Work::File { .. }
      | Work::Download(DownloadJob::Media { .. }) => Ok(Activity::Idle),
    }
  }

  fn service_activity(&self) -> io::Result<Activity> {
    let records = self.records()?;
    records.status().map(Activity::from)
  }

  fn records(&self) -> io::Result<Records> {
    let Ok(name) = self.name();
    let valid = JobName::try_from(name.as_str())?;
    Records::open(valid)
  }
}

pub const WORKER: &str = "--background-job";

fn identity(path: &str) -> io::Result<String> {
  let metadata = LocalFiles::run(filesystem::link_metadata(path))?;
  let mut stamp = format!("{}:{}", metadata.dev(), metadata.ino());

  let revision = (!metadata.is_dir()).then(|| {
    format!(
      ":{}:{}:{}",
      metadata.len(),
      metadata.mtime(),
      metadata.mtime_nsec()
    )
  });

  match revision {
    Some(details) => stamp.push_str(&details),
    None => {}
  }

  Ok(stamp)
}

fn binding(work: &Work) -> io::Result<Option<String>> {
  match work {
    Work::File { path, operation } => file_binding(path, operation).map(Some),
    Work::BuiltIn(_) | Work::Artwork { .. } | Work::Download(_) | Work::Install { .. } => {
      Ok(None)
    }
  }
}

fn file_binding(path: &str, operation: &FileOperation) -> io::Result<String> {
  let source = identity(path)?;

  match operation {
    FileOperation::Copy { into } | FileOperation::Move { into } => {
      let target = identity(into)?;
      Ok(format!("{source}/{target}"))
    }
    FileOperation::Extract { .. }
    | FileOperation::RenderWallpaper
    | FileOperation::ConvertFolder => Ok(source),
  }
}

impl Entry {
  pub fn capture(work: Work) -> io::Result<Self> {
    Self::capture_with(work, &mut SystemRandomness, |_| Ok(Claim::Reserved))
  }

  fn capture_with(
    work: Work,
    source: &mut impl Randomness<Error = io::Error>,
    claim: impl FnMut(&Key) -> io::Result<Claim>,
  ) -> io::Result<Self> {
    let binding = binding(&work)?;
    let key = reserve_identifier(source, claim)?;
    Ok(Self {
      key,
      binding,
      work,
      intent: Intent::Ready,
    })
  }

  pub fn verify(&self) -> io::Result<()> {
    let current = binding(&self.work)?;
    (self.binding == current)
      .then_some(())
      .ok_or_else(|| io::Error::other("job input changed since submission"))
  }
}

pub fn worker(token: &str) -> io::Result<Entry> {
  let key = parse_key(token)?;
  let store = Store::open()?;
  let entry = store.required(key)?;

  entry
    .intent
    .permit_start()
    .map_err(|_denied| io::ErrorKind::Interrupted)?;
  entry.verify()?;
  Ok(entry)
}

const INVALID: io::ErrorKind = io::ErrorKind::InvalidData;

struct Store(PathBuf);

struct KeyName(String);

impl From<Key> for KeyName {
  fn from(key: Key) -> Self {
    Self(format!("{key:032x}"))
  }
}

impl AsRef<Path> for KeyName {
  fn as_ref(&self) -> &Path {
    Path::new(&self.0)
  }
}

enum Lock {
  Control,
  Records,
}

impl Store {
  fn open() -> io::Result<Self> {
    let Ok(root) = LocalPlaces::run(Base::State.ours());
    let state = root.ok_or_else(|| io::Error::other("background jobs need a state directory"))?;
    let folder = state.join("jobs");
    LocalFiles::run(filesystem::create_private_folders(&folder))?;

    Ok(Self(folder))
  }

  fn path(&self, key: Key) -> Result<PathBuf, Never> {
    Ok(self.0.join(KeyName::from(key)).with_extension("job"))
  }

  fn read(&self, key: Key) -> io::Result<Option<Entry>> {
    let Ok(path) = self.path(key);

    let record = super::optional(LocalFiles::run(read_bounded_text(&path, LIMIT)))?;
    record.map(|text| Entry::decode(key, &text)).transpose()
  }

  fn required(&self, key: Key) -> io::Result<Entry> {
    let candidate = self.read(key)?;
    candidate.ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))
  }

  fn retired(&self, key: Key) -> Result<PathBuf, Never> {
    Ok(self.0.join("retired").join(KeyName::from(key)))
  }

  fn claim(&self, key: Key) -> io::Result<Claim> {
    let Ok(prior) = self.retired(key);
    let Ok(active) = self.path(key);

    for path in [prior, active] {
      match LocalFiles::run(filesystem::link_metadata(&path)) {
        Ok(_) => return Ok(Claim::Occupied),
        Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
          Ordering::Equal => continue,
          Ordering::Less | Ordering::Greater => return Err(fault),
        },
      }
    }

    Ok(Claim::Reserved)
  }

  #[doc = "Keep the records lock from the collision check through publication."]
  fn insert(
    &self,
    work: Work,
    source: &mut impl Randomness<Error = io::Error>,
  ) -> io::Result<Entry> {
    let _writing = self.lock(Lock::Records)?;
    let entry = Entry::capture_with(work, source, |key| self.claim(*key))?;
    let Ok(path) = self.path(entry.key);
    let record = entry.encode()?;
    LocalFiles::run(whole_without_overwriting(&path, record.as_bytes()))
      .map_err(io::Error::other)?;

    Ok(entry)
  }

  #[doc = "Persist the UUID before removing the payload so a crash cannot free the key."]
  fn retire(&self, key: Key, path: &Path) -> io::Result<()> {
    let Ok(marker) = self.retired(key);
    LocalFiles::run(filesystem::create_private_folders(&self.0.join("retired")))?;
    LocalFiles::run(whole(&marker, &[])).map_err(io::Error::other)?;
    LocalFiles::run(gone(path)).map_err(io::Error::other)?;
    LocalFiles::run(console_core_atomic_writes::sync_parent_directory(path))
      .map_err(io::Error::other)
  }

  fn save(&self, entry: &Entry) -> io::Result<()> {
    let Ok(path) = self.path(entry.key);

    match entry.intent {
      Intent::Removed => self.retire(entry.key, &path),
      Intent::Ready | Intent::Paused | Intent::Retry | Intent::LastAttempt | Intent::Failed => {
        let record = entry.encode()?;

        LocalFiles::run(whole(&path, record.as_bytes())).map_err(io::Error::other)
      }
    }
  }

  fn observed_entries(&self) -> io::Result<Vec<Entry>> {
    self.list(|_, fault| Err(fault))
  }

  fn entries(&self) -> io::Result<Vec<Entry>> {
    self.list(|name, fault| {
      console_core_logging::warn!("reading background job {name:?}: {fault}");
      Ok(())
    })
  }

  fn list(
    &self,
    on_fault: impl Fn(&std::ffi::OsStr, io::Error) -> io::Result<()>,
  ) -> io::Result<Vec<Entry>> {
    let files = LocalFiles::run(filesystem::read_directory(&self.0))?;
    let mut entries = Vec::new();

    for listing in files {
      let file = listing?;
      let name = file.file_name();
      let entry = self.read_listing(&name, &on_fault)?;
      entries.extend(entry);
    }

    entries.sort_by_key(|entry| entry.key);
    Ok(entries)
  }

  fn read_listing(
    &self,
    name: &std::ffi::OsStr,
    on_fault: &impl Fn(&std::ffi::OsStr, io::Error) -> io::Result<()>,
  ) -> io::Result<Option<Entry>> {
    let stem = match name.to_str().and_then(|text| text.strip_suffix(".job")) {
      Some(stem) => stem,
      None => return Ok(None),
    };

    match parse_key(stem).and_then(|key| self.read(key)) {
      Ok(entry) => Ok(entry),
      Err(fault) => on_fault(name, fault).map(|()| None),
    }
  }

  fn lock(&self, lock: Lock) -> io::Result<File> {
    let path = match lock {
      Lock::Control => self.0.join("control.lock"),
      Lock::Records => self.0.join("records.lock"),
    };
    let file = LocalFiles::run(open_lock_file(&path))?;
    filesystem::lock().run(&mut &file)?;

    Ok(file)
  }

  fn browser_activity(&self, key: Key) -> io::Result<Activity> {
    let Ok(path) = self.path(key);
    let record = super::optional(LocalFiles::run(filesystem::open_read_only(&path)))?;

    match record {
      Some(file) => Self::renderer_lock(&file),
      None => Ok(Activity::Idle),
    }
  }

  fn renderer_lock(mut file: &File) -> io::Result<Activity> {
    match filesystem::try_lock_shared().run(&mut file) {
      Ok(()) => Ok(Activity::Idle),
      Err(std::fs::TryLockError::WouldBlock) => Ok(Activity::Running),
      Err(std::fs::TryLockError::Error(fault)) => Err(fault),
    }
  }

  fn check_input(&self, entry: &mut Entry) -> io::Result<()> {
    match entry.verify() {
      Ok(()) => Ok(()),
      Err(fault) => {
        match fault.kind().cmp(&io::ErrorKind::NotFound) {
          Ordering::Equal => {}
          Ordering::Less | Ordering::Greater => {
            let Ok(rejected) = Task::handle(entry.intent, Request::RequiresAttention);
            entry.intent = rejected.state;
            self.save(entry)?;
          }
        }

        Err(fault)
      }
    }
  }

  fn transition(&self, key: Key, request: Request) -> io::Result<Option<(Entry, Operation)>> {
    let _writing = self.lock(Lock::Records)?;
    let saved = self.read(key)?;

    match saved {
      Some(entry) => self.apply(entry, request),
      None => Ok(None),
    }
  }

  fn apply(&self, mut entry: Entry, request: Request) -> io::Result<Option<(Entry, Operation)>> {
    entry.authorize(request)?;
    let Ok(turn) = Task::handle(entry.intent, request);

    match entry.intent.cmp(&turn.state) {
      Ordering::Less | Ordering::Greater => {
        entry.intent = turn.state;
        self.save(&entry)?;
      }
      Ordering::Equal => {}
    }

    Ok(turn.effect.map(|operation| (entry, operation)))
  }

  fn change(&self, key: Key, request: Request) -> io::Result<()> {
    let pending = self.transition(key, request)?;

    match pending {
      Some((entry, operation)) => self.perform(entry, operation),
      None => Ok(()),
    }
  }

  fn perform(&self, mut entry: Entry, operation: Operation) -> io::Result<()> {
    let Ok(name) = entry.name();

    match operation {
      Operation::Start => {
        self.check_input(&mut entry)?;
        let Ok(command) = entry.command();

        operate(&name, super::Operation::Start(&command, Some(entry.key)))
      }
      Operation::Stop => operate(&name, super::Operation::Stop(None)),
    }
  }
}

#[doc = "The original renderer holds the record lock. Replacement on pause invalidates that attempt even after a rapid resume."]
pub struct BrowserTransfer {
  key: Key,
  record: File,
}

impl BrowserTransfer {
  pub fn track(work: Work) -> io::Result<Self> {
    matches!(&work, Work::Download(DownloadJob::Browser { .. }))
      .then_some(())
      .ok_or(INVALID)?;
    let store = Store::open()?;
    let _control = store.lock(Lock::Control)?;
    Self::attach(&store, work)
  }

  fn attach(store: &Store, work: Work) -> io::Result<Self> {
    let entry = store.insert(work, &mut SystemRandomness)?;
    let Ok(path) = store.path(entry.key);
    let record = LocalFiles::run(filesystem::open_read_only(path))?;
    filesystem::lock().run(&mut &record)?;
    Ok(Self {
      key: entry.key,
      record,
    })
  }

  pub fn activity(&self) -> io::Result<Activity> {
    let metadata = filesystem::file_metadata().run(&mut &self.record)?;
    Ok(match metadata.nlink() {
      0 => Activity::Idle,
      _ => Activity::Running,
    })
  }

  pub fn publish(&self, save: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
    let store = Store::open()?;
    let _control = store.lock(Lock::Control)?;

    let activity = self.activity()?;
    (activity == Activity::Running)
      .then_some(())
      .ok_or(io::ErrorKind::Interrupted)?;
    save()?;
    store.change(self.key, Request::Succeeded)
  }
}

pub fn changes() -> io::Result<EventGroup> {
  let store = Store::open()?;

  Ok(EventGroup::Path(store.0))
}

#[doc = "A partial listing cannot establish that a job is absent."]
pub fn observed_entries() -> io::Result<Vec<Entry>> {
  let store = Store::open()?;
  store.observed_entries()
}

pub fn entries() -> io::Result<Vec<Entry>> {
  let store = Store::open()?;

  store.entries()
}

#[derive(Default)]
struct RecoveryPass {
  network: Option<Connectivity>,
  files: Vec<Entry>,
}

impl RecoveryPass {
  fn visit(&mut self, store: &Store, entry: Entry) -> io::Result<()> {
    let Ok(action) = policy::recovery(WorkPolicy::from(&entry.work), entry.intent);

    match action {
      Recovery::Skip => Ok(()),
      Recovery::QueueFile => {
        self.files.push(entry);
        Ok(())
      }
      Recovery::Resume => store.resume(&entry),
      Recovery::CheckNetwork => self.resume_online(store, &entry),
    }
  }

  fn resume_online(&mut self, store: &Store, entry: &Entry) -> io::Result<()> {
    let Ok(available) = network_for(entry, &mut self.network);

    match available {
      Some(Connectivity::Try) => store.resume(entry),
      None | Some(Connectivity::Offline) => Ok(()),
    }
  }

  fn finish(self, store: &Store) -> io::Result<()> {
    match self.files.as_slice() {
      [] => Ok(()),
      files => {
        let _control = store.lock(Lock::Control)?;
        dispatch_files(store, files)
      }
    }
  }
}

impl Store {
  fn resume(&self, entry: &Entry) -> io::Result<()> {
    let _control = self.lock(Lock::Control)?;

    match recover(self, entry) {
      Ok(()) => {}
      Err(fault) => {
        console_core_logging::warn!("resuming background job {:?}: {fault}", entry.key)
      }
    }

    Ok(())
  }
}

impl Scheduler<Work> for super::BackgroundJobs {
  type Error = io::Error;

  fn recover(&mut self) -> io::Result<()> {
    let store = Store::open()?;
    let entries = store.entries()?;
    let mut pass = RecoveryPass::default();

    for entry in entries {
      pass.visit(&store, entry)?;
    }

    pass.finish(&store)
  }

  fn schedule(&mut self, work: &Work) -> io::Result<()> {
    batch(std::slice::from_ref(work))
  }

  fn manage(&mut self, key: Key, control: Control) -> io::Result<()> {
    let store = Store::open()?;
    let _control = store.lock(Lock::Control)?;

    store.manage(key, control)
  }
}

impl Store {
  fn manage(&self, key: Key, control: Control) -> io::Result<()> {
    let pending = self.transition(key, Request::Manage(control))?;

    match pending {
      Some((
        Entry {
          work: Work::File { .. },
          ..
        },
        Operation::Start,
      )) => {
        let entries = self.entries()?;

        dispatch_files(self, &entries)
      }
      Some((entry, operation)) => self.perform(entry, operation),
      None => Ok(()),
    }
  }
}

#[doc = "Persist the entire selection before launching the first worker."]
pub fn batch(items: &[Work]) -> io::Result<()> {
  let store = Store::open()?;
  let _control = store.lock(Lock::Control)?;
  let entries = store.entries()?;
  let Ok(selection) = Selection::persist(&store, &entries, items);
  selection.launch(&store, &entries, items)
}

struct Selection {
  added: Vec<Entry>,
  ready: Vec<Entry>,
  outcome: io::Result<()>,
}

impl Selection {
  fn persist(store: &Store, existing: &[Entry], items: &[Work]) -> Result<Self, Never> {
    let mut known = BTreeMap::new();

    for entry in existing {
      let Ok(identity) = Identity::of(&entry.work);
      known.insert(identity, entry.clone());
    }

    let mut selection = Self {
      added: Vec::new(),
      ready: Vec::new(),
      outcome: Ok(()),
    };

    for work in items {
      let Ok(identity) = Identity::of(work);

      match selection.include(store, work, known.entry(identity)) {
        Ok(()) => {}
        Err(fault) => selection.outcome = Err(fault),
      }
    }

    Ok(selection)
  }

  fn include(
    &mut self,
    store: &Store,
    work: &Work,
    destination: std::collections::btree_map::Entry<'_, Identity<'_>, Entry>,
  ) -> io::Result<()> {
    use std::collections::btree_map::Entry::{Occupied, Vacant};
    let entry = match destination {
      Occupied(slot) => slot.into_mut(),
      Vacant(slot) => {
        let added = create(store, work)?;
        self.added.push(added.clone());
        slot.insert(added)
      }
    };
    self
      .ready
      .extend((WorkPolicy::from(work) != WorkPolicy::File).then(|| entry.clone()));
    Ok(())
  }

  fn launch(mut self, store: &Store, existing: &[Entry], items: &[Work]) -> io::Result<()> {
    for entry in self.ready {
      match recover(store, &entry) {
        Ok(()) => {}
        Err(fault) => self.outcome = Err(fault),
      }
    }

    items
      .iter()
      .any(|work| WorkPolicy::from(work) == WorkPolicy::File)
      .then(|| dispatch_files(store, existing.iter().chain(&self.added)))
      .transpose()?;

    self.outcome
  }
}

const FILE_WORKERS: u32 = 2;

fn dispatch_files<'a>(
  store: &Store,
  entries: impl IntoIterator<Item = &'a Entry>,
) -> io::Result<()> {
  let Ok((available, waiting)) = file_capacity(entries);

  start_waiting(store, available, waiting)
}

fn file_capacity<'a>(
  entries: impl IntoIterator<Item = &'a Entry>,
) -> Result<(u32, Vec<&'a Entry>), Never> {
  let mut available = FILE_WORKERS;
  let mut waiting = Vec::new();

  for entry in entries
    .into_iter()
    .reject(|entry| WorkPolicy::from(&entry.work) != WorkPolicy::File)
  {
    match (entry.intent.permit_start(), entry.activity()) {
      (_, Ok(Activity::Running)) => available = available.within_limits_subtract(1),
      (Ok(()), Ok(Activity::Idle)) => waiting.push(entry),
      (Err(StartDenied::Suspended | StartDenied::RequiresAttention), Ok(Activity::Idle)) => {}
      (_, Err(fault)) => console_core_logging::warn!("checking file worker: {fault}"),
    }
  }

  Ok((available, waiting))
}

fn start_waiting(store: &Store, mut available: u32, waiting: Vec<&Entry>) -> io::Result<()> {
  let mut outcome = Ok(());

  for entry in waiting {
    match available {
      0 => break,
      _ => {}
    }

    match recover(store, entry) {
      Ok(()) => available = available.within_limits_subtract(1),
      Err(fault) => {
        console_core_logging::warn!("starting file worker: {fault}");
        outcome = Err(fault);
      }
    }
  }

  outcome
}

#[doc = "An exit helper must never block on a control operation waiting for systemd to stop this service. The session watch also checks for pending files."]
fn next_files(store: &Store) -> io::Result<()> {
  let gate = LocalFiles::run(open_lock_file(&store.0.join("control.lock")))?;

  match filesystem::try_lock().run(&mut &gate) {
    Ok(()) => {}
    Err(std::fs::TryLockError::WouldBlock) => return Ok(()),
    Err(std::fs::TryLockError::Error(fault)) => return Err(fault),
  }

  let entries = store.entries()?;

  dispatch_files(store, &entries)
}

fn start(work: &Work) -> io::Result<(Records, Id)> {
  let store = Store::open()?;
  let _control = store.lock(Lock::Control)?;
  let entry = find_or_create(&store, work)?;
  require_startable(entry.intent)?;
  capture_attempt(&store, &entry)
}

fn find_or_create(store: &Store, work: &Work) -> io::Result<Entry> {
  let entries = store.entries()?;
  let Ok(identity) = Identity::of(work);

  match entries.into_iter().find(|entry| {
    let Ok(other) = Identity::of(&entry.work);

    other == identity
  }) {
    Some(entry) => Ok(entry),
    None => create(store, work),
  }
}

fn create(store: &Store, work: &Work) -> io::Result<Entry> {
  store.insert(work.clone(), &mut SystemRandomness)
}

fn require_startable(intent: Intent) -> io::Result<()> {
  match intent.permit_start() {
    Err(StartDenied::Suspended) => Err(io::Error::from(io::ErrorKind::Interrupted)),
    Err(StartDenied::RequiresAttention) => {
      Err(io::Error::other("retry the job in Background Jobs"))
    }
    Ok(()) => Ok(()),
  }
}

#[doc = "Read both observations under the control lock so no other controller can replace the run."]
fn capture_attempt(store: &Store, entry: &Entry) -> io::Result<(Records, Id)> {
  let records = entry.records()?;
  let prior = records.status()?;
  recover(store, entry)?;
  let observed = records.status()?;
  let id = recovered_id(prior, observed)?;

  Ok((records, id))
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Identity<'a> {
  Download(Media, &'a str),
  Install(&'a str),
  Extract(&'a str),
  Exact(&'a Work),
}

impl<'a> Identity<'a> {
  fn of(work: &'a Work) -> Result<Self, Never> {
    Ok(match work {
      Work::Install { package, .. } => Self::Install(package),
      Work::File {
        path,
        operation: FileOperation::Extract { .. },
      } => Self::Extract(path),
      Work::Download(DownloadJob::Media { media, url, .. }) => Self::Download(*media, url),
      Work::File { .. }
      | Work::BuiltIn(BuiltInJob::AnalyzeMusic)
      | Work::BuiltIn(BuiltInJob::ConvertMusic)
      | Work::Artwork { .. }
      | Work::Download(DownloadJob::Browser { .. })
      | Work::BuiltIn(BuiltInJob::DictationModel)
      | Work::BuiltIn(BuiltInJob::DictationEngine) => Self::Exact(work),
    })
  }
}

struct Attempt {
  id: Id,
  outcome: Option<Outcome>,
}

impl TryFrom<Status> for Attempt {
  type Error = io::Error;

  fn try_from(status: Status) -> io::Result<Self> {
    match status {
      Status::Running(Some(id)) => Ok(Self { id, outcome: None }),
      Status::Finished { id, outcome } => Ok(Self {
        id,
        outcome: Some(outcome),
      }),
      Status::Idle | Status::Running(None) => Err(io::Error::from(io::ErrorKind::Interrupted)),
    }
  }
}

fn recovered_id(prior: Status, observed: Status) -> io::Result<Id> {
  let attempt = Attempt::try_from(observed)?;
  let completed = match prior {
    Status::Finished { id, .. } => Some(id),
    Status::Idle | Status::Running(_) => None,
  };

  Some(attempt.id)
    .reject(|id| Some(*id) == completed)
    .ok_or_else(|| io::Error::from(io::ErrorKind::Interrupted))
}

fn attempt_outcome(expected: Id, observed: Status) -> io::Result<Option<Outcome>> {
  let attempt = Attempt::try_from(observed)?;

  match attempt.id.cmp(&expected) {
    Ordering::Equal => Ok(attempt.outcome),
    Ordering::Less | Ordering::Greater => Err(io::Error::from(io::ErrorKind::Interrupted)),
  }
}

#[doc = "Wait for one attempt. Dropping the caller leaves the service and recovery independent."]
pub fn run_and_wait(work: &Work) -> io::Result<()> {
  use console_core_time::Duration;
  use console_waiting::{Schedule, clock::LiveClock, until_some_handed_result};
  let (mut records, invocation) = start(work)?;
  let Ok(schedule) =
    Schedule::asking_every(Duration::from_secs(86400), Duration::from_millis(500));
  let outcome = LiveClock::run(until_some_handed_result(schedule, &mut records, |job| {
    let observed = job.status()?;
    attempt_outcome(invocation, observed)
  }))?;

  wait_result(outcome)
}

fn wait_result(outcome: Option<Outcome>) -> io::Result<()> {
  match outcome {
    Some(Outcome::Succeeded) => Ok(()),
    Some(Outcome::Failed) => Err(io::Error::other("background job failed")),
    Some(Outcome::Cancelled) => Err(io::Error::from(io::ErrorKind::Interrupted)),
    None => Err(io::Error::from(io::ErrorKind::TimedOut)),
  }
}

#[derive(Clone, Copy)]
enum Connectivity {
  Try,
  Offline,
}

fn network_for(
  entry: &Entry,
  network: &mut Option<Connectivity>,
) -> Result<Option<Connectivity>, Never> {
  match entry.activity() {
    Ok(Activity::Idle) => {}
    Ok(Activity::Running) => return Ok(None),
    Err(fault) => {
      console_core_logging::warn!("checking job activity: {fault}");
      return Ok(None);
    }
  }

  Ok(Some(*network.get_or_insert_with(|| {
    let Ok(status) = connectivity();
    status
  })))
}

fn connectivity() -> Result<Connectivity, Never> {
  let Ok(mut platform) = Linux::new(Timing::Background);
  let Ok(query) = Command::external(Program::Nmcli, &["-t", "-f", "CONNECTIVITY", "general"]);

  Ok(
    match commands::run(&query, Streams::COLLECT).run(&mut platform) {
      Ok(answer) => match (answer.status, answer.output.trim()) {
        (ExitStatus::Success, "none" | "portal") => Connectivity::Offline,
        (ExitStatus::Success | ExitStatus::Failure(_) | ExitStatus::Interrupt, _) => {
          Connectivity::Try
        }
      },
      Err(fault) => {
        console_core_logging::debug!("could not check download connectivity: {fault}");
        Connectivity::Try
      }
    },
  )
}

fn recover(store: &Store, entry: &Entry) -> io::Result<()> {
  let activity = entry.activity()?;

  store.change(entry.key, Request::Recover(activity))
}

pub fn finished(name: &str, key: Key, invocation: Id, exit: ServiceExit) -> io::Result<()> {
  let store = Store::open()?;
  let saved = store.read(key)?;

  match saved {
    Some(entry) => entry.finish(&store, name, invocation, exit),
    None => Ok(()),
  }
}

impl Entry {
  fn finish(
    &self,
    store: &Store,
    name: &str,
    invocation: Id,
    exit: ServiceExit,
  ) -> io::Result<()> {
    let Ok(expected) = self.name();
    let valid = JobName::try_from(expected.as_str())?;
    let records = Records::open(valid)?;
    let current = records.active_id()?;

    match (expected.as_str(), current).cmp(&(name, Some(invocation))) {
      Ordering::Equal => {
        let Ok(completion) = policy::completion(WorkPolicy::from(&self.work), exit);
        store.complete(self.key, completion)
      }
      Ordering::Less | Ordering::Greater => Ok(()),
    }
  }
}

impl Store {
  fn complete(&self, key: Key, completion: Completion) -> io::Result<()> {
    match completion {
      Completion::Record(request) => self.change(key, request),
      Completion::RecordAndDispatchFiles(request) => {
        self.change(key, request)?;

        match next_files(self) {
          Ok(()) => {}
          Err(fault) => console_core_logging::warn!("continuing file jobs: {fault}"),
        }

        Ok(())
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_atomic_writes::filesystem::TemporaryPath;
  use console_core_temporary_directories::{LocalTemporaryDirectories, private};

  #[test]
  fn a_waiter_only_observes_its_own_attempt() -> io::Result<()> {
    let Ok(expected) = Id::from_bits(7);
    let Ok(replacement) = Id::from_bits(8);
    let pending = attempt_outcome(expected, Status::Running(Some(expected)))?;
    assert_eq!(pending, None);

    for outcome in [Outcome::Cancelled, Outcome::Failed, Outcome::Succeeded] {
      let own = Status::Finished {
        id: expected,
        outcome,
      };
      let completed = attempt_outcome(expected, own)?;
      assert_eq!(completed, Some(outcome));
      let other = Status::Finished {
        id: replacement,
        outcome,
      };
      assert!(
        matches!(attempt_outcome(expected, other), Err(e) if e.kind() == io::ErrorKind::Interrupted)
      );
    }

    for absent in [
      Status::Idle,
      Status::Running(None),
      Status::Running(Some(replacement)),
    ] {
      assert!(
        matches!(attempt_outcome(expected, absent), Err(e) if e.kind() == io::ErrorKind::Interrupted)
      );
    }

    Ok(())
  }

  #[test]
  fn recovery_never_claims_an_already_finished_invocation() -> io::Result<()> {
    let Ok(old) = Id::from_bits(7);
    let Ok(new) = Id::from_bits(8);
    let finished = Status::Finished {
      id: old,
      outcome: Outcome::Succeeded,
    };

    for stale in [
      Status::Idle,
      Status::Running(None),
      Status::Running(Some(old)),
      finished,
    ] {
      assert!(
        matches!(recovered_id(finished, stale), Err(e) if e.kind() == io::ErrorKind::Interrupted)
      );
    }

    for prior in [
      Status::Idle,
      Status::Running(None),
      Status::Running(Some(new)),
      finished,
    ] {
      for observed in [
        Status::Running(Some(new)),
        Status::Finished {
          id: new,
          outcome: Outcome::Failed,
        },
      ] {
        let captured = recovered_id(prior, observed)?;
        assert_eq!(captured, new);
      }
    }

    Ok(())
  }

  #[test]
  fn a_colliding_draw_cannot_replace_or_reuse_a_persisted_job()
  -> Result<(), Box<dyn std::error::Error>> {
    struct Draws(std::vec::IntoIter<u8>);

    impl Randomness for Draws {
      type Error = std::io::Error;

      fn fill(&mut self, bytes: &mut [u8]) -> io::Result<()> {
        let byte = self.0.next().ok_or(io::ErrorKind::UnexpectedEof)?;
        bytes.fill(byte);
        Ok(())
      }
    }

    let path = LocalTemporaryDirectories::run(private("job-identity"))?;
    let Ok(owner) = TemporaryPath::directory(path.clone(), |_, fault| {
      console_core_logging::warn!("cleaning up job identity test: {fault}")
    });
    let store = Store(path);
    let work = Work::BuiltIn(BuiltInJob::AnalyzeMusic);
    let (prior, retired) = existing_jobs(&store, &work)?;
    let mut draws = Draws(vec![0x11, 0x22, 0x33].into_iter());
    let saved = store.insert(work, &mut draws)?;
    assert_eq!(
      saved.key.to_string(),
      "33333333-3333-4333-b333-333333333333"
    );
    check_persisted_jobs(&store, prior, retired, saved)?;
    owner.remove()?;
    Ok(())
  }

  #[doc = "Model records left by another process, absent from the in-memory set."]
  fn existing_jobs(store: &Store, work: &Work) -> io::Result<(Entry, Key)> {
    let Ok(active) = Key::from_bits(0x11111111_1111_4111_9111_111111111111);
    let Ok(retired) = Key::from_bits(0x22222222_2222_4222_a222_222222222222);
    let prior = Entry {
      key: active,
      work: work.clone(),
      binding: None,
      intent: Intent::Paused,
    };
    store.save(&prior)?;
    store.save(&Entry {
      key: retired,
      intent: Intent::Removed,
      ..prior.clone()
    })?;
    Ok((prior, retired))
  }

  fn check_persisted_jobs(
    store: &Store,
    prior: Entry,
    retired: Key,
    saved: Entry,
  ) -> io::Result<()> {
    let original = store.read(prior.key)?;
    let removed = store.read(retired)?;
    let inserted = store.read(saved.key)?;
    assert_eq!(original, Some(prior));
    assert_eq!(removed, None);
    assert_eq!(inserted, Some(saved));
    Ok(())
  }

  #[test]
  fn a_failed_file_does_not_discard_the_rest_of_a_selection()
  -> Result<(), Box<dyn std::error::Error>> {
    let path = LocalTemporaryDirectories::run(private("job-selection"))?;
    let Ok(owner) = TemporaryPath::directory(path.clone(), |_, fault| {
      console_core_logging::warn!("cleaning up job selection: {fault}")
    });
    let absent = path.join("missing");
    let name = absent.to_str().ok_or("test needs a text path")?;
    let missing = Work::File {
      path: name.to_owned(),
      operation: FileOperation::ConvertFolder,
    };
    let store = Store(path);
    let music = Work::BuiltIn(BuiltInJob::AnalyzeMusic);
    let Ok(selection) = Selection::persist(&store, &[], &[missing, music.clone(), music]);
    assert!(matches!(selection.outcome, Err(error) if error.kind() == io::ErrorKind::NotFound));
    let saved = store.entries()?;
    assert_eq!(saved, selection.added);
    assert_eq!(saved.len(), 1);
    assert!(selection.ready.iter().eq(saved.iter().chain(&saved)));
    owner.remove()?;
    Ok(())
  }

  #[test]
  fn recovery_keeps_exact_arguments_and_paused_work_until_completion()
  -> Result<(), Box<dyn std::error::Error>> {
    let path = LocalTemporaryDirectories::run(private("job-recovery"))?;
    let Ok(owner) = TemporaryPath::directory(path.clone(), |_, fault| {
      console_core_logging::warn!("cleaning up job recovery test: {fault}")
    });
    let store = Store(path);
    let work = Work::Download(DownloadJob::Media {
      media: Media::Audio,
      url: "https://example.invalid/watch?v=abc&part=1".to_owned(),
      title: "--A title\nwith a second line".to_owned(),
    });
    let Ok(key) = Key::from_bits(7);
    let entry = Entry {
      key,
      binding: None,
      work,
      intent: Intent::Ready,
    };
    store.save(&entry)?;
    store.change(entry.key, Request::Interrupted)?;
    let reopened = Store(owner.to_path_buf());
    let saved = reopened.required(entry.key)?;
    assert_eq!(saved, entry);
    let Ok(command) = saved.command();
    assert_eq!(
      command.arguments,
      [
        "--audio",
        "https://example.invalid/watch?v=abc&part=1",
        "--A title\nwith a second line"
      ]
    );
    finish_alongside_paused_job(&reopened, entry.key)?;
    owner.remove().map_err(Into::into)
  }

  fn finish_alongside_paused_job(reopened: &Store, download: Key) -> io::Result<()> {
    let Ok(paused_key) = Key::from_bits(9);
    let paused = Entry {
      key: paused_key,
      binding: None,
      work: Work::BuiltIn(BuiltInJob::ConvertMusic),
      intent: Intent::Paused,
    };
    reopened.save(&paused)?;
    reopened.change(paused.key, Request::Recover(Activity::Idle))?;
    reopened.change(download, Request::Succeeded)?;
    reopened.change(download, Request::Failed)?;
    let remaining = reopened.entries()?;
    assert_eq!(remaining, [paused]);
    Ok(())
  }

  #[test]
  fn every_restartable_job_round_trips_and_keeps_private_arguments_off_the_command_line()
  -> Result<(), Box<dyn std::error::Error>> {
    let path = LocalTemporaryDirectories::run(private("typed-jobs"))?;
    let Ok(owner) = TemporaryPath::directory(path.clone(), |_, fault| {
      console_core_logging::warn!("cleaning up job records: {fault}")
    });
    let text = path.to_str().ok_or("test needs a text path")?;
    let store = Store(path.clone());
    let Ok(jobs) = restartable_jobs(text);

    for work in jobs {
      check_round_trip(&store, work)?;
    }

    owner.remove().map_err(Into::into)
  }

  fn check_round_trip(store: &Store, work: Work) -> io::Result<()> {
    let entry = Entry::capture(work)?;
    store.save(&entry)?;
    let restored = store.required(entry.key)?;
    assert_eq!(restored, entry);
    let Ok(command) = restored.command();
    assert!(command.arguments.iter().all(|arg| !arg.contains("secret")));
    Ok(())
  }

  fn restartable_jobs(text: &str) -> Result<Vec<Work>, Never> {
    let mut jobs = vec![
      Work::BuiltIn(BuiltInJob::AnalyzeMusic),
      Work::BuiltIn(BuiltInJob::DictationModel),
      Work::BuiltIn(BuiltInJob::DictationEngine),
      Work::Artwork {
        album: "two\nlines".to_owned(),
        lookup: "{}".to_owned(),
      },
      Work::Install {
        package: "nix\tfirefox".to_owned(),
        title: "Firefox".to_owned(),
      },
      Work::Download(DownloadJob::Browser {
        id: "original".to_owned(),
        address: "https://example.org/a?secret".to_owned(),
        filename: "a.zip".to_owned(),
      }),
    ];

    for operation in [
      FileOperation::ConvertFolder,
      FileOperation::RenderWallpaper,
      FileOperation::Extract {
        folder: format!("{text}-destination"),
      },
      FileOperation::Copy {
        into: text.to_owned(),
      },
      FileOperation::Move {
        into: text.to_owned(),
      },
    ] {
      jobs.push(Work::File {
        path: text.to_owned(),
        operation,
      });
    }

    Ok(jobs)
  }

  #[test]
  fn a_renderer_lease_ends_on_exit_or_record_replacement()
  -> Result<(), Box<dyn std::error::Error>> {
    let path = LocalTemporaryDirectories::run(private("browser-lease"))?;
    let Ok(owner) = TemporaryPath::directory(path.clone(), |_, fault| {
      console_core_logging::warn!("cleaning up browser transfer test: {fault}")
    });
    let store = Store(path);
    let work = Work::Download(DownloadJob::Browser {
      id: "test".to_owned(),
      address: "https://example.org/a".to_owned(),
      filename: "a".to_owned(),
    });
    check_lease_release(&store, work.clone())?;
    check_lease_replacement(&store, work)?;
    owner.remove().map_err(Into::into)
  }

  fn check_lease_release(store: &Store, work: Work) -> io::Result<()> {
    let first = BrowserTransfer::attach(store, work)?;
    let key = first.key;
    let active = store.browser_activity(key)?;
    assert_eq!(active, Activity::Running);
    drop(first);
    let available = store.browser_activity(key)?;
    assert_eq!(available, Activity::Idle);
    Ok(())
  }

  fn check_lease_replacement(store: &Store, work: Work) -> io::Result<()> {
    let second = BrowserTransfer::attach(store, work)?;
    let mut entry = store.required(second.key)?;
    entry.intent = Intent::Paused;
    store.save(&entry)?;
    entry.intent = Intent::Ready;
    store.save(&entry)?;
    let expired = second.activity()?;
    assert_eq!(expired, Activity::Idle);
    drop(second);
    Ok(())
  }

  #[test]
  fn a_broken_record_invalidates_observation_but_does_not_block_recovery()
  -> Result<(), Box<dyn std::error::Error>> {
    let path = LocalTemporaryDirectories::run(private("job-observation"))?;
    let Ok(owner) = TemporaryPath::directory(path.clone(), |_, fault| {
      console_core_logging::warn!("cleaning up job observation test: {fault}")
    });
    let store = Store(path);
    let valid = Entry::capture(Work::BuiltIn(BuiltInJob::ConvertMusic))?;
    store.save(&valid)?;
    let Ok(broken_key) = Key::from_bits(1);
    let Ok(broken) = store.path(broken_key);
    LocalFiles::run(whole(&broken, b"broken")).map_err(io::Error::other)?;

    assert!(matches!(store.observed_entries(), Err(fault) if fault.kind() == INVALID));
    let recovered = store.entries()?;
    assert_eq!(recovered, [valid]);
    owner.remove().map_err(Into::into)
  }

  #[test]
  fn a_saved_record_cannot_choose_a_program_or_add_arguments() {
    let Ok(invalid_key) = Key::from_bits(10);

    for record in [
      "ready\0shell\0cmd",
      "ready\0audio\0--flag\0title",
      "ready\0book\0url\0title\0extra",
      "unknown\0music",
    ] {
      assert!(
        matches!(Entry::decode(invalid_key, record), Err(fault) if fault.kind() == INVALID)
      );
    }
  }
}
