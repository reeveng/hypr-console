//! A filename index shared by launcher openings in the panel host.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_file_names::privacy::Visibility;
use console_core_schema::{Equivalence, Identity, Schema};
use console_core_time::DurationArithmetic;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};
use std::ffi::OsStr;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError};

use console_core_concurrency_actors::{Actor, BootError, Booted, SendError};
use console_core_effect::pull::{Pull, Take};
use console_core_never::Never;
use console_core_search::{Query, Rank, Search, Term};
use console_core_state_machine::{
  EffectDependencies, Queued, Service, SingleEffectMachine, SingleTransition,
};
use console_core_synchronization::nonpoison::Mutex;
use console_core_time::Duration;
use console_device_events_client::subscription::{
  self, LocalSubscriptions, Received, Subscriptions,
};
use console_device_internal_programs::InternalProgram;
use console_device_launcher_search::{self, Entry, Matches, Provider, Source};
use console_device_locations::{Folder, LocalPlaces};
use console_operating_system_atomic_writes::{LocalFiles, filesystem};
use console_operating_system_directory_listing::{
  Described, Directories, FolderQueue, Listed, LocalDirectories, Unlisted,
};
use console_operating_system_waiting::clock::{Clock, LiveClock};
use console_operating_system_workers::{
  Effect, HostWorkers, Worker, WorkerId, WorkerState, Workers,
};
use console_panel_user_interface::frames::{Notice, tell};
use console_panel_user_interface::page::Picture;
use console_panel_user_interface::running::words_of;
use console_program_contract::Command;
use console_program_contract::EventGroup;

use super::SearchFault;

const RECONCILE_AFTER: Duration = Duration::from_secs(300);
const CHANGE_BATCH: Duration = Duration::from_millis(300);
const MIN_RESCAN_GAP: Duration = Duration::from_secs(3);
const MAX_ENTRIES: u16 = 60_000;
const CHANGE_LIMIT: u16 = 256;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Kind {
  File,
  Folder,
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Hit {
  name: String,
  lower: Term,
  kind: Kind,
}

impl Hit {
  fn from_path(path: &Path, kind: Kind) -> Result<Option<Self>, Never> {
    let Ok(visibility) = Visibility::of(path.as_os_str().as_encoded_bytes());
    let indexable_name = match (visibility, path.to_str()) {
      (Visibility::Visible, Some(_)) => path.file_name().and_then(OsStr::to_str),
      (Visibility::Hidden, _) | (_, None) => None,
    };

    Ok(indexable_name.map(|name| {
      let Ok(lower) = Term::new(name);
      Self {
        name: name.to_owned(),
        lower,
        kind,
      }
    }))
  }
}

#[derive(Clone)]
pub(super) struct PathMatches {
  pub(super) revision: u64,
  home: PathBuf,
  hits: Vec<(PathBuf, Hit)>,
}

impl PathMatches {
  fn sections(&self) -> Result<Matches, Never> {
    let Ok(files) = self.entries(Kind::File);
    let Ok(folders) = self.entries(Kind::Folder);
    Ok(Matches {
      revision: self.revision,
      sections: BTreeMap::from([(Source::Files, files), (Source::Folders, folders)]),
    })
  }

  fn entries(&self, kind: Kind) -> Result<Vec<Entry>, Never> {
    Ok(
      self
        .hits
        .iter()
        .flat_map(|(path, hit)| {
          let Ok(selected) = Identity::SCHEMA.when_equivalent(&hit.kind, &kind, || hit);
          let matching = selected?;
          let said = path.to_str()?;
          let parent = path.parent()?;
          let Ok(location) = self.location(parent);
          let Ok(entry) = matching.entry(said, location);
          Some(entry)
        })
        .collect(),
    )
  }

  fn location(&self, parent: &Path) -> Result<String, Never> {
    Ok(match parent.strip_prefix(&self.home) {
      Err(_outside_home) => parent.display().to_string(),
      Ok(inside) => match inside.as_os_str().cmp(OsStr::new("")) {
        Ordering::Equal => "~".to_owned(),
        Ordering::Less | Ordering::Greater => format!("~/{}", inside.display()),
      },
    })
  }
}

impl Hit {
  fn entry(&self, path: &str, aside: String) -> Result<Entry, Never> {
    let (words, picture) = match self.kind {
      Kind::File => {
        let Ok(words) = console_device_default_applications::opening::arguments(path);
        (words, Picture::Space)
      }
      Kind::Folder => {
        let Ok(command) = Command::internal(InternalProgram::Files, &[path]);
        let Ok(words) = words_of(&command);
        (
          words,
          Picture::Named(console_panel_user_interface::icons::Icon::Folder),
        )
      }
    };
    Ok(Entry {
      title: self.name.clone(),
      aside,
      picture,
      words,
    })
  }
}

type Slot = Mutex<Option<Cache>>;

static CACHE: Slot = Mutex::new(None);

struct Cache {
  actor: Actor<Queued<Index>>,
  watcher: Worker,
  _subscriptions: Subscriptions,
}

#[doc = "An opening or watcher may only use and retire its own index."]
struct Handle<'a> {
  slot: &'a Slot,
  id: WorkerId,
}

impl Handle<'_> {
  fn matches(&self, cache: &Cache) -> Result<Equivalence, Never> {
    let Ok(id) = cache.actor.worker_id();
    Identity::SCHEMA.equivalent(&self.id, &id)
  }

  fn actor(&self) -> Result<Actor<Queued<Index>>, SendError<IndexEffect>> {
    let held = self.slot.lock();
    let cache = held.as_ref().ok_or(SendError::Closed)?;
    let Ok(same) = self.matches(cache);

    match same {
      Equivalence::Equal => Ok(cache.actor.clone()),
      Equivalence::Different => Err(SendError::Closed),
    }
  }

  #[doc = "Disconnect the watcher outside the lock so it can finish and close its actor."]
  fn retire(&self) -> Result<(), Never> {
    let mut held = self.slot.lock();
    let Ok(same) = match held.as_ref() {
      Some(cache) => self.matches(cache),
      None => return Ok(()),
    };

    match same {
      Equivalence::Different => return Ok(()),
      Equivalence::Equal => {}
    }

    let retired = held.take();
    drop(held);
    drop(retired);
    Ok(())
  }

  fn send(&self, request: Request) -> Result<Vec<IndexEffect>, SendError<IndexEffect>> {
    let actor = self.actor()?;
    actor.send(request).inspect_err(|fault| {
      let Ok(()) = self.failed(fault);
    })
  }

  fn failed(&self, fault: &SendError<IndexEffect>) -> Result<(), Never> {
    match fault {
      SendError::Closed | SendError::Stopped(_) | SendError::TimedOut => self.retire(),
      SendError::MachineDefect(_) => Ok(()),
    }
  }
}

impl Cache {
  fn current(slot: Option<&Self>) -> Result<Option<WorkerId>, Never> {
    let cache = match slot {
      Some(cache) => cache,
      None => return Ok(None),
    };
    let Ok(state) = cache.watcher.state();

    match state {
      WorkerState::Pending => cache.actor.worker_id().map(Some),
      WorkerState::Finished => Ok(None),
    }
  }

  #[doc = "Try the existing index first and allow one fresh start per opening."]
  fn observe(
    slot: &Slot,
    start: impl FnOnce() -> Result<Option<Self>, BootError>,
  ) -> Result<Observation<'_>, Never> {
    let Ok(cached) = Self::current(slot.lock().as_ref());
    let Ok(first) = Observation::register(slot, cached);

    match first {
      Observation(Some(_)) => return Ok(first),
      Observation(None) => {}
    }

    match Self::acquire(slot, start) {
      Ok(index) => Observation::register(slot, index),
      Err(fault) => {
        console_core_logging::warn!("launcher: file index could not start: {fault}");
        Ok(Observation(None))
      }
    }
  }

  #[doc = "Recheck under the lock in case another opening has already started a replacement."]
  fn acquire(
    slot: &Slot,
    start: impl FnOnce() -> Result<Option<Self>, BootError>,
  ) -> Result<Option<WorkerId>, BootError> {
    let mut held = slot.lock();
    let Ok(current) = Self::current(held.as_ref());

    match current {
      Some(id) => return Ok(Some(id)),
      None => {}
    }

    *held = None;
    let started = start()?;
    *held = started;
    let Ok(id) = Self::current(held.as_ref());
    Ok(id)
  }
}

struct Index;

struct Catalogue {
  home: PathBuf,
  revision: u64,
  observers: u32,
  entries: BTreeMap<PathBuf, Hit>,
}

enum Request {
  Observe,
  Leave,
  Revision,
  Match(Scan),
  Patch(Vec<Patch>),
  Replace(BTreeMap<PathBuf, Hit>),
  Reconcile,
  Rescan,
}

enum Action {
  Reader(Reader),
  Update(Update),
  Maintenance(Maintenance),
}

enum Reader {
  Observe,
  Leave,
  Revision,
  Match(Scan),
}

enum Update {
  Patch(Vec<Patch>),
  Replace(BTreeMap<PathBuf, Hit>),
}

enum Maintenance {
  Reconcile,
  Rescan,
}

impl From<Request> for Action {
  fn from(message: Request) -> Self {
    match message {
      Request::Observe => Self::Reader(Reader::Observe),
      Request::Leave => Self::Reader(Reader::Leave),
      Request::Revision => Self::Reader(Reader::Revision),
      Request::Match(scan) => Self::Reader(Reader::Match(scan)),
      Request::Patch(edits) => Self::Update(Update::Patch(edits)),
      Request::Replace(entries) => Self::Update(Update::Replace(entries)),
      Request::Reconcile => Self::Maintenance(Maintenance::Reconcile),
      Request::Rescan => Self::Maintenance(Maintenance::Rescan),
    }
  }
}

struct Patch {
  path: PathBuf,
  entry: Option<Hit>,
}

enum IndexEffect {
  Revision(u64),
  Matches(Page),
  RefreshRows,
  Rescan,
}

impl EffectDependencies for IndexEffect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Revision(_) | Self::Matches(_) => &[],
      Self::RefreshRows => &[Service::Panels],
      Self::Rescan => &[Service::FileSystem],
    })
  }
}

#[doc = "Owner = Resident launcher index actor"]
#[doc = "Lifetime = 1 cached index until terminal failure or watcher exit"]
#[doc = "Cost = 60000 indexed entries at most, examining up to 2048 per match turn"]
#[doc = "Failure = A closed or restarted actor reports a search fault"]
#[doc = "Recovery = The next opening replaces a failed index and starts a fresh scan"]
#[doc = "Late events = The watcher sends updates in order. With no observers, changes skip refresh."]
#[doc = "Authorize Initialize by the launcher cache -> none"]
#[doc = "Authorize Observe by a new launcher subscription -> none"]
#[doc = "Authorize Leave by a closing subscription -> none"]
#[doc = "Authorize Revision by a search provider -> Revision"]
#[doc = "Authorize Match by a search provider -> Matches"]
#[doc = "Authorize Patch by the filesystem watcher -> RefreshRows, Rescan"]
#[doc = "Authorize Replace by the filesystem watcher -> RefreshRows"]
#[doc = "Authorize Reconcile by the watcher timeout -> Rescan"]
#[doc = "Authorize Rescan by the filesystem watcher -> Rescan"]
impl SingleEffectMachine for Index {
  type Input = PathBuf;
  type State = Catalogue;
  type Request = Request;
  type Effect = IndexEffect;

  fn initialize(
    home: &PathBuf,
    _previous: Option<Catalogue>,
  ) -> Result<SingleTransition<Catalogue, IndexEffect>, Never> {
    Ok(SingleTransition {
      state: Catalogue {
        home: home.clone(),
        revision: 0,
        observers: 0,
        entries: BTreeMap::new(),
      },
      effect: None,
    })
  }

  fn handle(
    mut catalogue: Catalogue,
    request: Request,
  ) -> Result<SingleTransition<Catalogue, IndexEffect>, Never> {
    let Ok(effect) = match Action::from(request) {
      Action::Reader(reader) => catalogue.reader(reader),
      Action::Update(update) => catalogue.update(update),
      Action::Maintenance(scan) => match (scan, catalogue.observers) {
        (Maintenance::Reconcile, 0) => Ok(None),
        (Maintenance::Reconcile, 1..) | (Maintenance::Rescan, _) => Ok(Some(IndexEffect::Rescan)),
      },
    };

    Ok(SingleTransition {
      state: catalogue,
      effect,
    })
  }
}

enum Edited {
  Unchanged,
  Modified,
}

impl Catalogue {
  fn reader(&mut self, request: Reader) -> Result<Option<IndexEffect>, Never> {
    Ok(match request {
      Reader::Observe => {
        self.observers = self.observers.within_limits_add(1);
        None
      }
      Reader::Leave => {
        self.observers = self.observers.within_limits_subtract(1);
        None
      }
      Reader::Revision => Some(IndexEffect::Revision(self.revision)),
      Reader::Match(scan) => {
        let Ok(matches) = self.page(scan);
        Some(IndexEffect::Matches(matches))
      }
    })
  }

  fn update(&mut self, update: Update) -> Result<Option<IndexEffect>, Never> {
    match update {
      Update::Patch(edits) => self.apply(edits),
      Update::Replace(entries) => match self.entries.cmp(&entries) {
        Ordering::Equal => Ok(None),
        Ordering::Less | Ordering::Greater => {
          self.entries = entries;
          self.changed()
        }
      },
    }
  }

  fn changed(&mut self) -> Result<Option<IndexEffect>, Never> {
    self.revision = self.revision.wrapping_add(1);

    Ok(match self.observers {
      0 => None,
      1.. => Some(IndexEffect::RefreshRows),
    })
  }

  fn apply(&mut self, edits: Vec<Patch>) -> Result<Option<IndexEffect>, Never> {
    for edit in &edits {
      match self.entries.get(&edit.path).map(|hit| hit.kind) {
        Some(Kind::Folder) => return Ok(Some(IndexEffect::Rescan)),
        Some(Kind::File) | None => {}
      }
    }

    self.apply_files(edits)
  }

  fn apply_files(&mut self, edits: Vec<Patch>) -> Result<Option<IndexEffect>, Never> {
    let mut changed = Edited::Unchanged;

    for edit in edits {
      let Ok(applied) = self.edit(edit);

      match applied {
        Edited::Modified => changed = Edited::Modified,
        Edited::Unchanged => {}
      }
    }

    match changed {
      Edited::Modified => self.changed(),
      Edited::Unchanged => Ok(None),
    }
  }

  fn edit(&mut self, Patch { path, entry }: Patch) -> Result<Edited, Never> {
    let incoming = match entry {
      Some(hit) => hit,
      None => {
        return Ok(
          self
            .entries
            .remove(&path)
            .map_or(Edited::Unchanged, |_| Edited::Modified),
        );
      }
    };
    let Ok(count) = console_core_number_conversion::fitted::<_, u16>(self.entries.len());

    Ok(
      match (
        self.entries.get(&path).cmp(&Some(&incoming)),
        count.cmp(&MAX_ENTRIES),
      ) {
        (Ordering::Equal, _) | (_, Ordering::Equal | Ordering::Greater) => Edited::Unchanged,
        (Ordering::Less | Ordering::Greater, Ordering::Less) => {
          let _previous = self.entries.insert(path, incoming);

          Edited::Modified
        }
      },
    )
  }
}

fn revision(slot: &Slot) -> Result<u64, Never> {
  let Ok(current) = match slot.try_lock() {
    Some(held) => Cache::current(held.as_ref()),
    None => return Ok(0),
  };
  let effects = match current {
    Some(id) => Handle { slot, id }.send(Request::Revision),
    None => return Ok(0),
  };

  Ok(match effects.as_deref() {
    Ok([IndexEffect::Revision(revision)]) => *revision,
    Ok(_)
    | Err(
      SendError::Closed
      | SendError::Stopped(_)
      | SendError::TimedOut
      | SendError::MachineDefect(_),
    ) => 0,
  })
}

pub(super) struct Observation<'a>(Option<Handle<'a>>);

struct Pages<'a> {
  index: &'a Observation<'a>,
  next: Option<Scan>,
}

impl<'a> Observation<'a> {
  fn register(slot: &'a Slot, current: Option<WorkerId>) -> Result<Self, Never> {
    let registered = current.and_then(|id| {
      let handle = Handle { slot, id };

      match handle.send(Request::Observe) {
        Ok(_) => Some(handle),
        Err(_failed_registration) => None,
      }
    });
    Ok(Self(registered))
  }

  fn page(&self, scan: Scan) -> Result<Page, SearchFault> {
    let index = self.0.as_ref().ok_or(SearchFault::IndexUnavailable)?;

    match index.send(Request::Match(scan)) {
      Ok(mut effects) => matched(effects.pop()),
      Err(SendError::Closed | SendError::Stopped(_) | SendError::TimedOut) => {
        Err(SearchFault::IndexUnavailable)
      }
      Err(SendError::MachineDefect(_)) => Err(SearchFault::IndexRestarted),
    }
  }
}

fn matched(effect: Option<IndexEffect>) -> Result<Page, SearchFault> {
  match effect {
    Some(IndexEffect::Matches(page)) => Ok(page),
    Some(IndexEffect::Revision(_) | IndexEffect::RefreshRows | IndexEffect::Rescan) | None => {
      Err(SearchFault::IndexReplyMissing)
    }
  }
}

impl Pull<()> for Pages<'_> {
  type Item = console_device_launcher_search::Batch;
  type Error = SearchFault;

  fn pull(&mut self) -> impl Effect<Take<Self::Item>, SearchFault, ()> {
    move |_: &mut ()| {
      let scan = match self.next.take() {
        Some(scan) => scan,
        None => return Ok(Take::End),
      };
      let page = self.index.page(scan)?;
      self.consume(page)
    }
  }
}

impl Pages<'_> {
  fn consume(
    &mut self,
    page: Page,
  ) -> Result<Take<console_device_launcher_search::Batch>, SearchFault> {
    let batch = match page {
      Page::Changed => return Err(SearchFault::IndexChanged),
      Page::Last(found) => {
        let Ok(matches) = found.sections();
        console_device_launcher_search::Batch::Finished(matches)
      }
      Page::More { next, preview } => {
        self.next = Some(next);

        match preview {
          Some(found) => {
            let Ok(matches) = found.sections();
            console_device_launcher_search::Batch::Preview(matches)
          }
          None => console_device_launcher_search::Batch::Checkpoint,
        }
      }
    };
    Ok(Take::Item(batch))
  }
}

impl Search for Observation<'_> {
  type Output = PathMatches;
  type Error = SearchFault;

  fn search(&self, word: &str) -> Result<PathMatches, SearchFault> {
    collect_pages(word, |scan| self.page(scan))
  }
}

fn collect_pages(
  word: &str,
  mut read: impl FnMut(Scan) -> Result<Page, SearchFault>,
) -> Result<PathMatches, SearchFault> {
  let Ok(mut scan) = Scan::new(word);

  for _ in 0..Observation::PULLS {
    let page = read(scan)?;

    match page {
      Page::Changed => return Err(SearchFault::IndexChanged),
      Page::Last(found) => return Ok(found),
      Page::More { next, .. } => scan = next,
    }
  }

  Err(SearchFault::IndexReplyMissing)
}

impl Provider for Observation<'static> {
  const PULLS: u16 = MAX_ENTRIES.div_ceil(PAGE_SIZE);

  fn stream<'a>(
    &'a self,
    word: &'a str,
  ) -> Result<
    impl Pull<(), Item = console_device_launcher_search::Batch, Error = SearchFault> + 'a,
    Never,
  > {
    let Ok(scan) = Scan::new(word);
    Ok(Pages {
      index: self,
      next: Some(scan),
    })
  }

  const WORKER: &'static str = "launcher file search";
  const SOURCES: &'static [Source] = &[Source::Files, Source::Folders];
  const SERVICES: &'static [Service] = &[Service::FileSystem];

  fn revision() -> Result<u64, Never> {
    revision(&CACHE)
  }

  fn open() -> Result<Self, Never> {
    let slot = &CACHE;
    Cache::observe(slot, || HostWorkers::run(start(slot)))
  }

  fn present(hits: PathMatches) -> Result<Matches, Never> {
    hits.sections()
  }
}

impl Drop for Observation<'_> {
  fn drop(&mut self) {
    let _released = self.0.as_ref().map(|index| index.send(Request::Leave));
  }
}

#[must_use = "this effect does nothing until it is run"]
fn start<Host: Workers<StartError = std::io::Error>>(
  slot: &'static Slot,
) -> impl Effect<Option<Cache>, BootError, Host> {
  move |host: &mut Host| {
    let Ok(location) = LocalPlaces::run(console_device_locations::home());
    let home = match location.and_then(|path| {
      let Ok(root) = absolute_root(path);
      root
    }) {
      Some(path) => path,
      None => return Ok(None),
    };
    let Ok(roots) = files_places_outside_home(&home);
    let groups = std::iter::once(&home)
      .chain(&roots)
      .map(|path| {
        let Ok(encoded) = console_operating_system::files::file_paths::encode(path);
        EventGroup::Path(encoded)
      })
      .collect::<Vec<_>>();
    let Booted {
      actor,
      scope,
      effects: _,
    } = console_core_concurrency_actors::boot::<Queued<Index>, _>(home.clone()).run(host)?;
    let Ok(subscription) = LocalSubscriptions::run(subscription::connect(&groups));
    let Ok((subscriptions, received)) = subscription.split();
    let Ok(id) = actor.worker_id();
    let watched = Handle { slot, id };
    let watching = host.start("launcher file index refresh".to_owned(), move || {
      let Ok(()) = maintain(&watched, &received, &home, &roots);
      let Ok(()) = watched.retire();
      let Ok(()) = HostWorkers::run(scope.close());
    });
    let watcher = watching.map_err(|fault| BootError::Thread(fault.kind()))?;

    Ok(Some(Cache {
      actor,
      watcher,
      _subscriptions: subscriptions,
    }))
  }
}

fn absolute_root(path: PathBuf) -> Result<Option<PathBuf>, Never> {
  Ok(match path.strip_prefix("/") {
    Ok(_) => Some(path),
    Err(_relative) => None,
  })
}

fn files_places_outside_home(home: &Path) -> Result<BTreeSet<PathBuf>, Never> {
  let folders = [
    Folder::Documents,
    Folder::Downloads,
    Folder::Music,
    Folder::Pictures,
    Folder::Videos,
  ];
  let roots = folders
    .into_iter()
    .flat_map(|folder| {
      let Ok(location) = LocalPlaces::run(folder.under(home));
      let Ok(absolute) = absolute_root(location);
      let root = absolute?;

      match (home.strip_prefix(&root), root.strip_prefix(home)) {
        (Err(_outside_root), Err(_outside_home)) => Some(root),
        (Ok(_), _) | (_, Ok(_)) => None,
      }
    })
    .collect();

  Ok(roots)
}

enum Wake {
  Changed(Received),
  Timeout,
}

impl Wake {
  fn next(observed: Result<Received, RecvTimeoutError>) -> Result<Option<Self>, Never> {
    Ok(match observed {
      Ok(change) => Some(Self::Changed(change)),
      Err(RecvTimeoutError::Timeout) => Some(Self::Timeout),
      Err(RecvTimeoutError::Disconnected) => None,
    })
  }

  fn request(
    self,
    received: &Receiver<Received>,
    last_scan: &impl Clock,
  ) -> Result<Request, Never> {
    match self {
      Self::Timeout => Ok(Request::Reconcile),
      Self::Changed(first) => {
        let Ok(batch) = Batch::receive(first, received);
        let Ok(age) = last_scan.elapsed();
        LocalFiles::run(batch.request(age))
      }
    }
  }
}

fn maintain(
  index: &Handle<'_>,
  received: &Receiver<Received>,
  home: &Path,
  roots: &BTreeSet<PathBuf>,
) -> Result<(), Never> {
  let Ok(()) = rescan(index, home, roots);
  let Ok(mut last_scan) = LiveClock::started();

  for wake in std::iter::from_fn(|| {
    let Ok(next) = Wake::next(received.recv_timeout(RECONCILE_AFTER));
    next
  }) {
    let Ok(request) = wake.request(received, &last_scan);

    match index.send(request).as_deref() {
      Ok(effects) => {
        let Ok(()) = maintain_rows(effects, index, home, roots, &mut last_scan);
      }
      Err(SendError::MachineDefect(_)) => {
        let Ok(()) = rescan(index, home, roots);
      }
      Err(SendError::Closed | SendError::Stopped(_) | SendError::TimedOut) => break,
    }
  }

  Ok(())
}

fn maintain_rows(
  effects: &[IndexEffect],
  index: &Handle<'_>,
  home: &Path,
  roots: &BTreeSet<PathBuf>,
  last_scan: &mut LiveClock,
) -> Result<(), Never> {
  match effects {
    [IndexEffect::Rescan] => {
      let Ok(age) = last_scan.elapsed();
      let Ok(()) = LiveClock::run(space_rescans(MIN_RESCAN_GAP.within_limits_subtract(age)));
      let Ok(()) = rescan(index, home, roots);
      let Ok(scanned) = LiveClock::started();
      *last_scan = scanned;
      Ok(())
    }
    [IndexEffect::RefreshRows] => tell(Notice::Rows),
    _ => Ok(()),
  }
}

#[must_use = "this effect does nothing until it is run"]
fn space_rescans<Time: Clock>(gap: Duration) -> impl Effect<(), Never, Time> {
  move |clock: &mut Time| clock.pause(gap)
}

fn rescan(index: &Handle<'_>, home: &Path, roots: &BTreeSet<PathBuf>) -> Result<(), Never> {
  let Ok(entries) = paths(&LocalDirectories, home, roots);

  match index.send(Request::Replace(entries)).as_deref() {
    Ok([IndexEffect::RefreshRows]) => tell(Notice::Rows),
    Ok(_) | Err(SendError::Closed) => Ok(()),
    Err(fault @ (SendError::MachineDefect(_) | SendError::Stopped(_) | SendError::TimedOut)) => {
      console_core_logging::warn!("launcher: file index could not apply the scan: {fault}");

      Ok(())
    }
  }
}

#[derive(Default)]
enum Batch {
  #[default]
  Empty,
  Entries(BTreeSet<PathBuf>),
  Rescan,
}

enum Change {
  Rescan,
  Entry(PathBuf),
}

impl Batch {
  fn receive(first: Received, received: &Receiver<Received>) -> Result<Self, Never> {
    let Ok(began) = LiveClock::started();
    let mut batch = Self::default();
    let Ok(()) = batch.note(first);

    for _ in 1..CHANGE_LIMIT {
      let Ok(elapsed) = began.elapsed();
      let remaining = CHANGE_BATCH.within_limits_subtract(elapsed);

      match received.recv_timeout(remaining) {
        Ok(event) => {
          let Ok(()) = batch.note(event);
        }
        Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => break,
      }
    }

    Ok(batch)
  }

  fn note(&mut self, received: Received) -> Result<(), Never> {
    let Ok(change) = relevant(received);

    match (self, change) {
      (batch, Some(Change::Rescan)) => *batch = Self::Rescan,
      (batch @ Self::Empty, Some(Change::Entry(path))) => {
        *batch = Self::Entries(BTreeSet::from([path]));
      }
      (Self::Entries(paths), Some(Change::Entry(path))) => {
        paths.extend([path]);
      }
      (Self::Rescan, Some(Change::Entry(_))) | (_, None) => {}
    }

    Ok(())
  }

  #[must_use = "this effect does nothing until it is run"]
  fn request<Files: filesystem::FileSystem>(
    self,
    age: Duration,
  ) -> impl Effect<Request, Never, Files> {
    move |files: &mut Files| match (age.cmp(&RECONCILE_AFTER), self) {
      (Ordering::Equal | Ordering::Greater, _) | (Ordering::Less, Self::Rescan) => {
        Ok(Request::Rescan)
      }
      (Ordering::Less, Self::Empty) => Ok(Request::Patch(Vec::new())),
      (Ordering::Less, Self::Entries(paths)) => Self::patch(paths, files),
    }
  }

  fn patch(
    paths: BTreeSet<PathBuf>,
    files: &mut impl filesystem::FileSystem,
  ) -> Result<Request, Never> {
    let mut edits = Vec::new();

    for path in paths {
      let metadata = filesystem::link_metadata(&path).run(files);
      let Ok(change) = Inspection::of(path, metadata);

      match change {
        Inspection::Directory => return Ok(Request::Rescan),
        Inspection::Edit(edit) => edits.push(edit),
        Inspection::Unreadable => {}
      }
    }

    Ok(Request::Patch(edits))
  }
}

enum Inspection {
  Directory,
  Edit(Patch),
  Unreadable,
}

impl Inspection {
  fn of(path: PathBuf, metadata: std::io::Result<std::fs::Metadata>) -> Result<Self, Never> {
    let kind = match metadata {
      Ok(details) => details.file_type(),
      Err(fault) => {
        return Ok(
          match (fault.kind() == ErrorKind::NotFound).then_some(path) {
            Some(missing) => Self::Edit(Patch {
              path: missing,
              entry: None,
            }),
            None => Self::Unreadable,
          },
        );
      }
    };
    Self::entry(path, kind)
  }

  fn entry(path: PathBuf, kind: std::fs::FileType) -> Result<Self, Never> {
    let Ok(entry) = match (kind.is_dir(), kind.is_file(), kind.is_symlink()) {
      (true, _, _) => return Ok(Self::Directory),
      (_, true, _) | (_, _, true) => Hit::from_path(&path, Kind::File),
      (false, false, false) => Ok(None),
    };
    Ok(Self::Edit(Patch { path, entry }))
  }
}

fn relevant(received: Received) -> Result<Option<Change>, Never> {
  match received {
    Received::Connected => Ok(Some(Change::Rescan)),
    Received::Event(event) => match event.event_group {
      EventGroup::Path(root) => {
        let Ok(folder) = console_operating_system::files::file_paths::decode(&root);
        Change::under(folder, PathBuf::from(event.text))
      }
      EventGroup::Compositor
      | EventGroup::Sound
      | EventGroup::Network
      | EventGroup::Wifi
      | EventGroup::Bluetooth
      | EventGroup::Battery
      | EventGroup::Notifications
      | EventGroup::Units
      | EventGroup::Default(_)
      | EventGroup::KeyboardShortcuts
      | EventGroup::Player => Ok(None),
    },
  }
}

impl Change {
  fn under(root: &Path, path: PathBuf) -> Result<Option<Self>, Never> {
    let relative = match path.strip_prefix(root) {
      Ok(relative) => relative,
      Err(_outside_the_watch) => return Ok(None),
    };

    match relative.as_os_str().as_encoded_bytes() {
      [] => return Ok(Some(Self::Rescan)),
      _ => {}
    }

    for component in relative.components() {
      match component {
        Component::Normal(name) => match name.as_encoded_bytes() {
          [b'.', ..] => return Ok(None),
          _ => {}
        },
        Component::Prefix(_) | Component::RootDir | Component::CurDir | Component::ParentDir => {
          return Ok(None);
        }
      }
    }

    Ok(Some(Self::Entry(path)))
  }
}

const PAGE_SIZE: u16 = 2048;
const PER_SECTION: u8 = 12;

struct Scan {
  query: Query,
  cursor: Option<Cursor>,
  files: Section,
  folders: Section,
}

struct Cursor {
  revision: u64,
  after: PathBuf,
}

enum Page {
  More {
    next: Scan,
    preview: Option<PathMatches>,
  },
  Last(PathMatches),
  Changed,
}

#[derive(Default)]
struct Section(BinaryHeap<(Rank, Term, PathBuf, Hit)>);

impl Section {
  fn capacity(&self) -> Result<Ordering, Never> {
    Ok(match u8::try_from(self.0.len()) {
      Ok(count) => count.cmp(&PER_SECTION),
      Err(_over_limit) => Ordering::Greater,
    })
  }

  fn consider(&mut self, rank: Rank, path: &PathBuf, hit: &Hit) -> Result<Edited, Never> {
    let Ok(capacity) = self.capacity();

    match (capacity, self.0.peek()) {
      (Ordering::Equal | Ordering::Greater, Some((worst, term, last, _))) => {
        match (rank, &hit.lower, path).cmp(&(*worst, term, last)) {
          Ordering::Greater | Ordering::Equal => return Ok(Edited::Unchanged),
          Ordering::Less => {
            let _outside_limit = self.0.pop();
          }
        }
      }
      (Ordering::Less, _) | (_, None) => {}
    }

    self
      .0
      .push((rank, hit.lower.clone(), path.clone(), hit.clone()));
    Ok(Edited::Modified)
  }
}

impl Scan {
  fn new(word: &str) -> Result<Self, Never> {
    let Ok(query) = Query::new(word);
    Ok(Self {
      query,
      cursor: None,
      files: Section::default(),
      folders: Section::default(),
    })
  }

  fn consider(&mut self, path: &PathBuf, hit: &Hit) -> Result<Edited, Never> {
    let Ok(rank) = self.query.rank(&hit.lower);

    match (rank, hit.kind) {
      (Some(value), Kind::File) => self.files.consider(value, path, hit),
      (Some(value), Kind::Folder) => self.folders.consider(value, path, hit),
      (None, _) => Ok(Edited::Unchanged),
    }
  }

  fn snapshot(&self, catalogue: &Catalogue) -> Result<PathMatches, Never> {
    let hits = [&self.files, &self.folders]
      .into_iter()
      .flat_map(|section| section.0.clone().into_sorted_vec())
      .map(|(_, _, path, hit)| (path, hit))
      .collect();
    Ok(PathMatches {
      revision: catalogue.revision,
      home: catalogue.home.clone(),
      hits,
    })
  }
}

impl Catalogue {
  fn page(&self, mut scan: Scan) -> Result<Page, Never> {
    use std::ops::Bound::{Excluded, Unbounded};

    let start = match scan.cursor.take() {
      Some(cursor) => match cursor.revision.cmp(&self.revision) {
        Ordering::Equal => Excluded(cursor.after),
        Ordering::Less | Ordering::Greater => return Ok(Page::Changed),
      },
      None => Unbounded,
    };
    self.read_page(scan, self.entries.range((start, Unbounded)))
  }

  fn read_page<'a>(
    &self,
    mut scan: Scan,
    mut entries: impl Iterator<Item = (&'a PathBuf, &'a Hit)>,
  ) -> Result<Page, Never> {
    let mut last = None;
    let mut changed = Edited::Unchanged;

    for (_, (path, hit)) in (0..PAGE_SIZE).zip(entries.by_ref()) {
      last = Some(path);
      let Ok(edit) = scan.consider(path, hit);

      match edit {
        Edited::Modified => changed = Edited::Modified,
        Edited::Unchanged => {}
      }
    }

    match (last, entries.next()) {
      (Some(after), Some(_)) => self.continue_scan(scan, after, changed),
      (None, _) | (_, None) => scan.snapshot(self).map(Page::Last),
    }
  }

  fn continue_scan(&self, mut scan: Scan, after: &Path, changed: Edited) -> Result<Page, Never> {
    scan.cursor = Some(Cursor {
      revision: self.revision,
      after: after.to_owned(),
    });
    let preview = match changed {
      Edited::Modified => {
        let Ok(found) = scan.snapshot(self);
        Some(found)
      }
      Edited::Unchanged => None,
    };
    Ok(Page::More {
      next: scan,
      preview,
    })
  }

  #[cfg(test)]
  fn matching(&self, word: &str) -> Result<PathMatches, SearchFault> {
    collect_pages(word, |scan| {
      let Ok(page) = self.page(scan);
      Ok(page)
    })
  }
}

struct Locations<'a> {
  home: &'a Path,
  roots: &'a BTreeSet<PathBuf>,
}

struct Walk<'a> {
  roots: &'a BTreeSet<PathBuf>,
  pending: FolderQueue,
  visited: BTreeSet<PathBuf>,
  found: BTreeMap<PathBuf, Hit>,
  entries_left: u16,
}

struct ReadFolder(PathBuf);

impl EffectDependencies for ReadFolder {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::FileSystem])
  }
}

#[doc = "Owner = Filesystem index watcher"]
#[doc = "Lifetime = 1 scan of the configured roots"]
#[doc = "Cost = 60000 directory reads at most, with a separate 60000 entry limit"]
#[doc = "Failure = An unreadable folder contributes no entries"]
#[doc = "Recovery = Continue with the next queued folder and revisit skipped paths on the next scan"]
#[doc = "Late events = The driver reads one folder synchronously before advancing the walk"]
#[doc = "Authorize Initialize by the index watcher -> ReadFolder"]
#[doc = "Authorize Ok by the directory reader -> ReadFolder"]
#[doc = "Authorize Err by the directory reader -> ReadFolder"]
impl<'a> SingleEffectMachine for Walk<'a> {
  type Input = Locations<'a>;
  type State = Self;
  type Request = Result<(PathBuf, Vec<Described>), Unlisted>;
  type Effect = ReadFolder;

  fn initialize(
    input: &Locations<'a>,
    _: Option<Self>,
  ) -> Result<SingleTransition<Self, ReadFolder>, Never> {
    let roots = std::iter::once(input.home.to_path_buf()).chain(input.roots.iter().cloned());
    let Ok(pending) = FolderQueue::new(roots, u32::from(MAX_ENTRIES));
    Self {
      roots: input.roots,
      pending,
      visited: BTreeSet::new(),
      found: BTreeMap::new(),
      entries_left: MAX_ENTRIES,
    }
    .next_folder()
  }

  fn handle(
    mut state: Self,
    reply: Self::Request,
  ) -> Result<SingleTransition<Self, ReadFolder>, Never> {
    let (folder, listing) = match reply {
      Ok(read) => read,
      Err(_unreadable) => return state.next_folder(),
    };
    let Ok(()) = state.listed(folder, listing);
    state.next_folder()
  }
}

impl Walk<'_> {
  fn next_folder(mut self) -> Result<SingleTransition<Self, ReadFolder>, Never> {
    let Ok(effect) = match self.entries_left {
      0 => Ok(None),
      1.. => self.unvisited(),
    };
    Ok(SingleTransition {
      state: self,
      effect,
    })
  }

  fn unvisited(&mut self) -> Result<Option<ReadFolder>, Never> {
    for _ in 0..MAX_ENTRIES {
      let Ok(next) = self.pending.next_folder();
      let folder = match next {
        Some(folder) => folder,
        None => break,
      };

      match self.visited.replace(folder.clone()) {
        None => return Ok(Some(ReadFolder(folder))),
        Some(_) => continue,
      }
    }

    Ok(None)
  }

  fn listed(&mut self, folder: PathBuf, listing: Vec<Described>) -> Result<(), Never> {
    let root_hit = self.roots.get(&folder).and_then(|root| {
      let Ok(hit) = Hit::from_path(root, Kind::Folder);
      hit
    });

    match root_hit {
      Some(hit) => {
        let _previous = self.found.insert(folder, hit);
      }
      None => {}
    }

    for entry in listing {
      match self.entries_left {
        0 => break,
        1.. => self.entries_left = self.entries_left.within_limits_subtract(1),
      }

      let Ok(()) = self.entry(entry);
    }

    Ok(())
  }

  fn entry(&mut self, entry: Described) -> Result<(), Never> {
    let (path, kind) = match entry {
      Ok(Listed::Directory(path)) => (path, Kind::Folder),
      Ok(Listed::File(path)) => (path, Kind::File),
      Err(_unreadable) => return Ok(()),
    };
    let Ok(indexable) = Hit::from_path(&path, kind);

    match indexable {
      Some(hit) => {
        let Ok(()) = self.queue_folder(&path, kind);
        let _previous = self.found.insert(path, hit);
      }
      None => {}
    }

    Ok(())
  }

  fn queue_folder(&mut self, path: &Path, kind: Kind) -> Result<(), Never> {
    match kind {
      Kind::Folder => return self.pending.enqueue(path.to_path_buf()),
      Kind::File => {}
    }

    Ok(())
  }
}

fn paths(
  mut directories: &impl Directories,
  home: &Path,
  roots: &BTreeSet<PathBuf>,
) -> Result<BTreeMap<PathBuf, Hit>, Never> {
  let Ok(first) = Walk::initialize(&Locations { home, roots }, None);
  let walked = Walk::run_effects(
    first,
    u32::from(MAX_ENTRIES),
    &mut directories,
    |source, ReadFolder(folder)| source.read(&folder).map(|listing| (folder, listing)),
  );
  Ok(match walked {
    Ok(done) => done.found,
    Err(at_limit) => at_limit.state.found,
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::search::{Completed, Progress, ProviderId, Results, Settings};
  use console_core_concurrency_actors::{Scope, StopReason};
  use console_operating_system_temporary_directories::LocalTemporaryDirectories;
  use console_panel_user_interface::page::{Aside, Handler, Row};
  use std::sync::mpsc::TryRecvError;

  type Failure = Box<dyn std::error::Error>;

  #[doc = "Keep the receiver to verify watcher shutdown without a desktop event service."]
  fn test_index() -> Result<(Cache, Scope, Receiver<Received>), BootError> {
    let home = PathBuf::from("/home/example");
    let boot = console_core_concurrency_actors::boot::<Queued<Index>, _>(home);
    let Booted { actor, scope, .. } = HostWorkers::run(boot)?;
    let Ok(subscription) = LocalSubscriptions::run(subscription::connect(&[]));
    let Ok((subscriptions, received)) = subscription.split();
    let Ok(id) = actor.worker_id();
    let Ok(watcher) = Worker::new(id, || Ok(()));
    let cache = Cache {
      actor,
      watcher,
      _subscriptions: subscriptions,
    };
    Ok((cache, scope, received))
  }

  #[test]
  fn a_closed_index_is_replaced_on_the_opening_that_discovers_it() -> Result<(), Failure> {
    let (old, scope, received) = test_index()?;
    let slot = Mutex::new(Some(old));
    let Ok(previous) = Cache::observe(&slot, || Ok(None));
    assert!(matches!(
      previous.search("notes"),
      Ok(PathMatches { revision: 0, .. })
    ));
    HostWorkers::run(scope.finish())?;

    let (fresh, replacement, _events) = test_index()?;
    let Ok(opened) = Cache::observe(&slot, || Ok(Some(fresh)));
    assert_eq!(received.try_recv(), Err(TryRecvError::Disconnected));
    let index = opened.0.as_ref().ok_or("missing replacement")?;
    let Ok(()) = add_notes(index);
    assert!(matches!(
      previous.search("notes"),
      Err(SearchFault::IndexUnavailable)
    ));
    drop(previous);
    check_shared_index(index)?;
    drop(opened);
    HostWorkers::run(replacement.finish()).map_err(Failure::from)
  }

  fn add_notes(index: &Handle<'_>) -> Result<(), Never> {
    let mut entries = BTreeMap::new();

    for (name, kind) in [
      ("/home/example/notes.txt", Kind::File),
      ("/home/example/notes", Kind::Folder),
    ] {
      let path = PathBuf::from(name);
      let Ok(hit) = Hit::from_path(&path, kind);
      entries.extend(hit.map(|found| (path, found)));
    }

    assert!(matches!(
      index.send(Request::Replace(entries)).as_deref(),
      Ok([IndexEffect::RefreshRows])
    ));
    Ok(())
  }

  fn check_shared_index(index: &Handle<'_>) -> Result<(), Failure> {
    assert_eq!(revision(index.slot), Ok(1));
    let Ok(shared) = Cache::observe(index.slot, || Ok(None));
    let found = shared
      .search("notes")
      .map_err(|_| "search did not recover")?;
    let Ok(matches) = found.sections();

    for source in [Source::Files, Source::Folders] {
      assert_eq!(matches.sections.get(&source).map(Vec::len), Some(1));
    }

    drop(shared);
    let actor = index.actor().map_err(|_| "missing worker")?;
    let observers = actor.project(|state| Ok(state.observers))?;
    assert_eq!(observers, 1);
    Ok(())
  }

  #[test]
  fn terminal_faults_release_the_watcher_and_allow_a_fresh_attempt() -> Result<(), Failure> {
    for fault in [
      SendError::TimedOut,
      SendError::Stopped(StopReason::RestartLimit),
    ] {
      let (cache, scope, received) = test_index()?;
      let slot = Mutex::new(Some(cache));
      let Ok(opened) = Cache::observe(&slot, || Ok(None));
      let index = opened.0.as_ref().ok_or("missing first observation")?;
      let Ok(()) = index.failed(&SendError::MachineDefect(Vec::new()));
      assert!(matches!(
        index.send(Request::Revision).as_deref(),
        Ok([IndexEffect::Revision(0)])
      ));

      let Ok(()) = index.failed(&fault);
      assert_eq!(received.try_recv(), Err(TryRecvError::Disconnected));
      assert!(matches!(
        opened.search("notes"),
        Err(SearchFault::IndexUnavailable)
      ));
      HostWorkers::run(scope.finish())?;
      check_retry(index)?;
    }

    Ok(())
  }

  fn check_retry(previous: &Handle<'_>) -> Result<(), Failure> {
    let Ok(unavailable) = Cache::observe(previous.slot, || {
      Err(BootError::Thread(ErrorKind::WouldBlock))
    });
    assert!(matches!(
      unavailable.search("notes"),
      Err(SearchFault::IndexUnavailable)
    ));
    let (fresh, replacement, _events) = test_index()?;
    let Ok(reopened) = Cache::observe(previous.slot, || Ok(Some(fresh)));
    let Ok(()) = previous.failed(&SendError::Closed);
    assert!(matches!(
      reopened.search("notes"),
      Ok(PathMatches { revision: 0, .. })
    ));
    drop(reopened);
    HostWorkers::run(replacement.finish())?;
    Ok(())
  }

  #[test]
  fn an_empty_batch_reconciles_only_when_the_last_scan_expires() {
    let Ok(fresh) = LocalFiles::run(Batch::Empty.request(Duration::ZERO));
    assert!(matches!(fresh, Request::Patch(edits) if edits.is_empty()));
    let Ok(due) = LocalFiles::run(Batch::Empty.request(RECONCILE_AFTER));
    assert!(matches!(due, Request::Rescan));
  }

  #[test]
  fn a_missing_file_is_removed_but_an_unreadable_file_is_kept() {
    let path = PathBuf::from("notes");
    let Ok(removed) =
      Inspection::of(path.clone(), Err(std::io::Error::from(ErrorKind::NotFound)));
    assert!(matches!(
      removed,
      Inspection::Edit(Patch { entry: None, .. })
    ));
    let Ok(kept) = Inspection::of(path, Err(std::io::Error::from(ErrorKind::PermissionDenied)));
    assert!(matches!(kept, Inspection::Unreadable));
  }

  #[test]
  fn a_walk_skips_hidden_folders_and_continues_after_an_unreadable_root() -> Result<(), Failure> {
    let home = Path::new("/home/example");
    let root = PathBuf::from("/external");
    let roots = BTreeSet::from([root.clone()]);
    let Ok(first) = Walk::initialize(
      &Locations {
        home,
        roots: &roots,
      },
      None,
    );
    let ReadFolder(start) = first.effect.ok_or("expected home")?;
    assert_eq!(start, home);
    let visible = home.join("Photos");
    let listing = vec![
      Ok(Listed::Directory(home.join(".hidden"))),
      Ok(Listed::Directory(visible.clone())),
      Ok(Listed::Directory(visible.clone())),
    ];
    let Ok(second) = Walk::handle(first.state, Ok((start, listing)));
    let ReadFolder(outside) = second.effect.ok_or("expected external root")?;
    assert_eq!(outside, root);
    let fault = Unlisted {
      directory: outside,
      fault: std::io::Error::from(ErrorKind::PermissionDenied),
    };
    let Ok(third) = Walk::handle(second.state, Err(fault));
    let ReadFolder(child) = third.effect.ok_or("expected visible child")?;
    assert_eq!(child, visible);
    let Ok(done) = Walk::handle(third.state, Ok((child, Vec::new())));
    assert!(done.effect.is_none());
    assert_eq!(done.state.found.len(), 1);
    assert!(done.state.found.contains_key(&visible));
    Ok(())
  }

  fn early_matches(effect: Option<IndexEffect>) -> Result<(Scan, PathMatches), Failure> {
    match effect {
      Some(IndexEffect::Matches(Page::More {
        next,
        preview: Some(found),
      })) => Ok((next, found)),
      Some(IndexEffect::Matches(
        Page::More { preview: None, .. } | Page::Last(_) | Page::Changed,
      ))
      | Some(IndexEffect::Revision(_) | IndexEffect::RefreshRows | IndexEffect::Rescan)
      | None => Err(Failure::from("expected early results")),
    }
  }

  #[test]
  fn a_later_page_can_improve_the_ranking_but_cannot_mix_revisions() -> Result<(), Failure> {
    let home = PathBuf::from("/home/example");
    let Ok(initial) = Index::initialize(&home, None);
    let mut entries = BTreeMap::new();

    for name in (0..PAGE_SIZE)
      .map(|n| format!("a hit {n:04}"))
      .chain(["hit".to_owned()])
    {
      let path = PathBuf::from(format!("/home/example/{name}"));
      let Ok(hit) = Hit::from_path(&path, Kind::File);
      entries.extend(hit.map(|found| (path, found)));
    }

    let Ok(loaded) = Index::handle(initial.state, Request::Replace(entries));
    let Ok(scan) = Scan::new("hit");
    let Ok(first) = Index::handle(loaded.state, Request::Match(scan));
    let (next, preview) = early_matches(first.effect)?;
    assert_eq!(preview.hits.len(), 12);
    assert!(matches!(preview.hits.first(), Some((_, hit)) if hit.name == "a hit 0000"));
    let Ok(page) = first.state.page(next);
    assert!(matches!(&page, Page::Last(found) if found.hits.len() == 12));
    assert!(
      matches!(&page, Page::Last(found) if matches!(found.hits.first(), Some((_, hit)) if hit.name == "hit"))
    );
    let Ok(other) = Scan::new("absent");
    let Ok(empty) = first.state.page(other);
    let cursor = match empty {
      Page::More {
        next: continuation,
        preview: None,
      } => continuation,
      Page::More {
        preview: Some(_), ..
      }
      | Page::Last(_)
      | Page::Changed => {
        return Err(Failure::from("empty page must not repaint"));
      }
    };
    let Ok(replaced) = Index::handle(first.state, Request::Replace(BTreeMap::new()));
    assert!(matches!(replaced.state.page(cursor), Ok(Page::Changed)));
    Ok(())
  }

  #[test]
  fn ranking_keeps_the_best_twelve_files_and_folders_independently() -> Result<(), SearchFault> {
    let home = PathBuf::from("/home/example");
    let Ok(initial) = Index::initialize(&home, None);
    let mut entries = BTreeMap::new();

    for (location, kind) in [("files", Kind::File), ("folders", Kind::Folder)] {
      for name in (0..15)
        .map(|n| format!("a match {n:02}"))
        .chain(["match".to_owned()])
      {
        let path = PathBuf::from(format!("/home/example/{location}/{name}"));
        let Ok(hit) = Hit::from_path(&path, kind);
        entries.extend(hit.map(|found| (path, found)));
      }
    }

    let Ok(loaded) = Index::handle(initial.state, Request::Replace(entries));
    let matches = loaded.state.matching("match")?;
    let names: Vec<_> = matches
      .hits
      .iter()
      .map(|(_, hit)| hit.name.as_str())
      .collect();
    assert_eq!(names.len(), 24);

    for section in names.chunks(12) {
      assert_eq!(section.first(), Some(&"match"));
      assert_eq!(section.last(), Some(&"a match 10"));
    }

    let refined = loaded.state.matching("match 14")?;
    assert_eq!(refined.hits.len(), 2);

    for (_, hit) in &refined.hits {
      assert_eq!(hit.name, "a match 14");
    }

    Ok(())
  }

  #[test]
  fn filesystem_order_cannot_put_a_folder_before_a_file() -> Result<(), Failure> {
    let home = LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("launcher-search-sections"),
    )?;
    let folder = home.join("Display");
    LocalFiles::run(filesystem::create_directory(&folder))?;
    LocalFiles::run(console_operating_system_atomic_writes::whole(
      &folder.join("display notes.txt"),
      b"",
    ))?;
    let Ok(entries) = paths(&LocalDirectories, &home, &BTreeSet::new());
    let catalogue = Catalogue {
      revision: 1,
      observers: 0,
      home: home.clone(),
      entries,
    };
    let Ok(index) = Settings::open();
    let Ok(tabs) = index.search("brightness");
    let Ok(settings) = Settings::present(tabs);
    let hits = catalogue
      .matching("display")
      .map_err(|_| "missing display results")?;
    let Ok(matches) = hits.sections();
    let finished = |found: Matches| Progress {
      completed: Some(Completed {
        revision: found.revision,
        outcome: Ok(found),
      }),
      ..Progress::default()
    };
    let results = Results {
      providers: BTreeMap::from([
        (ProviderId::Settings, finished(settings)),
        (ProviderId::Paths, finished(matches)),
      ]),
    };
    let Ok(app) = Row::new("Display Viewer", Aside(""), Handler::Run(Vec::new()));
    let Ok(web) = Row::new("Look up display", Aside(""), Handler::Run(Vec::new()));
    let Ok(rows) = results.sections(
      console_application_settings::search_sources::Sources::default(),
      vec![app],
      Some(web),
    );
    let names: Vec<_> = rows.iter().map(|row| row.says.as_str()).collect();

    assert_eq!(
      names,
      [
        "Apps",
        "Display Viewer",
        "Settings",
        "Display",
        "Files",
        "display notes.txt",
        "Look up display",
        "Folders",
        "Display"
      ]
    );

    Ok(())
  }

  #[test]
  fn timeouts_only_rescan_for_observers_and_disconnect_ends_the_watch() {
    let Ok(timeout) = Wake::next(Err(RecvTimeoutError::Timeout));
    assert!(matches!(timeout, Some(Wake::Timeout)));
    let Ok(disconnected) = Wake::next(Err(RecvTimeoutError::Disconnected));
    assert!(disconnected.is_none());

    let Ok(initial) = Index::initialize(&PathBuf::new(), None);
    let Ok(idle) = Index::handle(initial.state, Request::Reconcile);
    assert!(idle.effect.is_none());
    let Ok(watching) = Index::handle(idle.state, Request::Observe);
    let Ok(active) = Index::handle(watching.state, Request::Reconcile);
    assert!(matches!(active.effect, Some(IndexEffect::Rescan)));
    let Ok(left) = Index::handle(active.state, Request::Leave);
    let Ok(quiet) = Index::handle(left.state, Request::Reconcile);
    assert!(quiet.effect.is_none());
  }

  #[test]
  fn an_observed_batch_refreshes_once_or_requests_a_full_rescan() {
    let home = PathBuf::from("/home/example");
    let Ok(initial) = Index::initialize(&home, None);
    assert!(initial.effect.is_none());
    let Ok(watching) = Index::handle(initial.state, Request::Observe);
    assert!(watching.effect.is_none());

    let file = home.join("notes.txt");
    let folder = home.join("albums");
    let Ok(document) = Hit::from_path(&file, Kind::File);
    let Ok(albums) = Hit::from_path(&folder, Kind::Folder);
    let additions = vec![
      Patch {
        path: file.clone(),
        entry: document,
      },
      Patch {
        path: folder.clone(),
        entry: albums,
      },
    ];
    let Ok(added) = Index::handle(watching.state, Request::Patch(additions));
    assert!(matches!(added.effect, Some(IndexEffect::RefreshRows)));
    assert_eq!(added.state.revision, 1);

    let removals = vec![
      Patch {
        path: file.clone(),
        entry: None,
      },
      Patch {
        path: folder.clone(),
        entry: None,
      },
    ];
    let Ok(rescan) = Index::handle(added.state, Request::Patch(removals));
    assert!(matches!(rescan.effect, Some(IndexEffect::Rescan)));
    assert_eq!(rescan.state.revision, 1);
    assert!(rescan.state.entries.contains_key(&file));
    assert!(rescan.state.entries.contains_key(&folder));
  }

  #[test]
  fn editing_the_index_for_a_rename_does_not_read_the_tree_again() -> Result<(), Failure> {
    let home = LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("launcher-search-rename"),
    )?;
    let old = home.join("original.txt");
    let new = home.join("renamed.txt");
    LocalFiles::run(console_operating_system_atomic_writes::whole(&old, b""))?;
    let Ok(entries) = paths(&LocalDirectories, &home, &BTreeSet::new());
    let catalogue = Catalogue {
      revision: 1,
      observers: 0,
      home: home.clone(),
      entries,
    };
    LocalFiles::run(filesystem::rename(&old, &new))?;

    let batch = rename_batch(&home, [&old, &new, &new])?;
    let Ok(request) = LocalFiles::run(batch.request(Duration::ZERO));
    let Ok(changed) = Index::handle(catalogue, request);
    assert!(changed.effect.is_none());
    check_rename(&changed.state, &new)
  }

  fn check_rename(refreshed: &Catalogue, new: &Path) -> Result<(), Failure> {
    let original = refreshed
      .matching("original")
      .map_err(|_| "missing original results")?;
    let renamed = refreshed
      .matching("renamed")
      .map_err(|_| "missing renamed results")?;
    assert!(original.hits.is_empty());
    assert!(matches!(renamed.hits.as_slice(), [(path, _)] if path == new));

    Ok(())
  }

  fn rename_batch(home: &Path, paths: [&Path; 3]) -> Result<Batch, Failure> {
    let Ok(directory) = console_operating_system::files::file_paths::encode(home);
    let mut batch = Batch::default();

    for path in paths {
      let text = path.to_str().ok_or("test path must be UTF-8")?;
      let said = Received::Event(console_program_contract::Change {
        event_group: EventGroup::Path(directory.clone()),
        text: text.to_owned(),
      });
      let Ok(()) = batch.note(said);
    }

    Ok(batch)
  }
}
