//! A filename index shared by launcher openings in the panel host.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_iteration::reject::*;
use console_core_time::DurationArithmetic;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap, VecDeque};
use std::ffi::OsStr;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;
use std::sync::mpsc::RecvTimeoutError;

use console_actor::{Actor, BootError, Booted, SendError};
use console_concurrency::{Effect, HostWorkers, Worker, Workers};
use console_core_atomic_writes::{LocalFiles, filesystem};
use console_core_directory_listing::{Directories, Listed, LocalDirectories};
use console_core_internal_programs::InternalProgram;
use console_core_never::Never;
use console_core_places::{Folder, LocalPlaces};
use console_core_state_machine::{EffectDependencies, Machine, Queue, Service};
use console_core_time::Duration;
use console_events_client::subscription::{self, LocalSubscriptions, Received, Subscriber};
use console_panel_user_interface::frames::{Notice, tell};
use console_panel_user_interface::page::{Aside, Handler, Picture, Row};
use console_panel_user_interface::running::words_of;
use console_program_contract::Command;
use console_program_contract::EventGroup;
use console_waiting::clock::{Clock, LiveClock, SystemMonotonicClock};

use super::{Query, SearchFault};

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
  lower: String,
  kind: Kind,
}

impl Hit {
  fn from_path(path: &Path, kind: Kind) -> Result<Option<Self>, Never> {
    let indexable_name = path
      .to_str()
      .and_then(|_| path.file_name())
      .and_then(OsStr::to_str)
      .reject(|_| {
        use console_core_file_names::privacy::Visibility;
        Visibility::of(path.as_os_str().as_encoded_bytes()) == Ok(Visibility::Hidden)
      });

    Ok(indexable_name.map(|name| Self {
      name: name.to_owned(),
      lower: name.to_lowercase(),
      kind,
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
  pub(super) fn rows(&self, kind: Kind) -> Result<Vec<Row>, Never> {
    Ok(
      self
        .hits
        .iter()
        .reject(|(_, hit)| hit.kind != kind)
        .flat_map(|(path, hit)| {
          let said = path.to_str()?;
          let Ok(words) = match kind {
            Kind::File => console_default_applications::opening::arguments(said),
            Kind::Folder => {
              let Ok(command) = Command::internal(InternalProgram::Files, &[said]);

              words_of(&command)
            }
          };
          let parent = path.parent()?;
          let location = match parent.strip_prefix(&self.home) {
            Err(_outside_home) => parent.display().to_string(),
            Ok(inside) => match inside.as_os_str().cmp(OsStr::new("")) {
              Ordering::Equal => "~".to_owned(),
              Ordering::Less | Ordering::Greater => format!("~/{}", inside.display()),
            },
          };
          let Ok(row) = Row::new(&hit.name, Aside(&location), Handler::Run(words));
          let Ok(pictured) = row.picturing(match kind {
            Kind::File => Picture::Space,
            Kind::Folder => Picture::Named(console_panel_user_interface::icons::Icon::Folder),
          });

          Some(pictured)
        })
        .collect(),
    )
  }
}

#[cfg_attr(
  dylint_lib = "explicit068_no_global_mutable_state",
  expect(
    explicit068_no_global_mutable_state,
    reason = "this slot retains the resident index actor and its filesystem watcher across launcher openings"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit044_no_ambient_value",
  expect(
    explicit044_no_ambient_value,
    reason = "the process owns one index for all launcher openings; each opening only subscribes and submits queries to the actor"
  )
)]
static CACHE: OnceLock<Option<Cache>> = OnceLock::new();

struct Cache {
  index: Actor<Index>,
  _watcher: Worker,
}

struct Index;

struct Catalog {
  home: PathBuf,
  revision: u64,
  observers: u32,
  entries: BTreeMap<PathBuf, Hit>,
}

enum Request {
  Observe,
  Leave,
  Revision,
  Match(String),
  Patch(Vec<Patch>),
  Replace(BTreeMap<PathBuf, Hit>),
  Reconcile,
  Rescan,
}

struct Patch {
  path: PathBuf,
  entry: Option<Hit>,
}

enum IndexEffect {
  Revision(u64),
  Matches(PathMatches),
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

impl Machine for Index {
  type Input = PathBuf;
  type State = Catalog;
  type Request = Request;
  type Effect = IndexEffect;

  fn initialize(
    home: &PathBuf,
    _previous: Option<Catalog>,
    _effects: &mut Queue<IndexEffect>,
  ) -> Result<Catalog, Never> {
    Ok(Catalog {
      home: home.clone(),
      revision: 0,
      observers: 0,
      entries: BTreeMap::new(),
    })
  }

  fn handle(
    mut catalog: Catalog,
    request: Request,
    effects: &mut Queue<IndexEffect>,
  ) -> Result<Catalog, Never> {
    match request {
      Request::Observe => catalog.observers = catalog.observers.within_limits_add(1),
      Request::Leave => catalog.observers = catalog.observers.within_limits_subtract(1),
      Request::Revision => {
        let Ok(()) = effects.offer(IndexEffect::Revision(catalog.revision));
      }
      Request::Match(word) => {
        let Ok(matches) = catalog.matching(&word);
        let Ok(()) = effects.offer(IndexEffect::Matches(matches));
      }
      Request::Patch(edits) => {
        let Ok(()) = catalog.apply(edits, effects);
      }
      Request::Replace(entries) => match catalog.entries.cmp(&entries) {
        Ordering::Equal => {}
        Ordering::Less | Ordering::Greater => {
          catalog.entries = entries;
          let Ok(()) = catalog.changed(effects);
        }
      },
      Request::Rescan => {
        let Ok(()) = effects.offer(IndexEffect::Rescan);
      }
      Request::Reconcile => match catalog.observers {
        0 => {}
        1.. => {
          let Ok(()) = effects.offer(IndexEffect::Rescan);
        }
      },
    }

    Ok(catalog)
  }
}

enum Edited {
  Unchanged,
  Modified,
}

impl Catalog {
  fn changed(&mut self, effects: &mut Queue<IndexEffect>) -> Result<(), Never> {
    self.revision = self.revision.wrapping_add(1);

    match self.observers {
      0 => Ok(()),
      1.. => effects.offer(IndexEffect::RefreshRows),
    }
  }

  fn apply(&mut self, edits: Vec<Patch>, effects: &mut Queue<IndexEffect>) -> Result<(), Never> {
    let folder_change = edits.iter().any(|edit| {
      matches!(
        self.entries.get(&edit.path),
        Some(Hit {
          kind: Kind::Folder,
          ..
        })
      )
    });
    let mut changed = Edited::Unchanged;

    match folder_change.then_some(IndexEffect::Rescan) {
      Some(rescan) => return effects.offer(rescan),
      None => {}
    }

    for edit in edits {
      let Ok(applied) = self.edit(edit);

      match applied {
        Edited::Modified => changed = Edited::Modified,
        Edited::Unchanged => {}
      }
    }

    self.apply_changed(effects, changed)
  }

  fn apply_changed(
    &mut self,
    effects: &mut Queue<IndexEffect>,
    changed: Edited,
  ) -> Result<(), Never> {
    match changed {
      Edited::Modified => self.changed(effects),
      Edited::Unchanged => Ok(()),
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
    let Ok(count) = self.edit_entries();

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

  fn edit_entries(&mut self) -> Result<u16, Never> {
    Ok(match u16::try_from(self.entries.len()) {
      Ok(count) => count,
      Err(_beyond_catalog_capacity) => u16::MAX,
    })
  }
}

pub(super) fn revision() -> Result<u64, Never> {
  let effects = match CACHE.get() {
    Some(Some(cache)) => cache.index.send(Request::Revision),
    Some(None) | None => return Ok(0),
  };

  Ok(match effects.as_deref() {
    Ok([IndexEffect::Revision(revision)]) => *revision,
    Ok(_) | Err(SendError::Closed | SendError::MachineDefect(_)) => 0,
  })
}

pub(super) struct Observation(Option<&'static Cache>);

impl Observation {
  pub(super) fn begin() -> Result<Self, Never> {
    let cached = CACHE.get_or_init(|| {
      let started = HostWorkers::run(start());

      match started {
        Ok(index) => index,
        Err(fault) => {
          console_core_logging::warn!("launcher: file index could not start: {fault}");

          None
        }
      }
    });
    let cache = cached.as_ref().inspect(|index| {
      let _registered = index.index.send(Request::Observe);
    });

    Ok(Self(cache))
  }

  pub(super) fn matching(&self, word: &str) -> Result<PathMatches, SearchFault> {
    let cache = self.0.ok_or(SearchFault::IndexUnavailable)?;

    Self::matching_with_cache(word, cache)
  }

  fn matching_with_cache(word: &str, cache: &Cache) -> Result<PathMatches, SearchFault> {
    match cache.index.send(Request::Match(word.to_owned())) {
      Ok(mut effects) => match effects.pop() {
        Some(IndexEffect::Matches(matches)) => Ok(matches),
        Some(IndexEffect::Revision(_) | IndexEffect::RefreshRows | IndexEffect::Rescan)
        | None => Err(SearchFault::IndexReplyMissing),
      },
      Err(SendError::Closed) => Err(SearchFault::IndexUnavailable),
      Err(SendError::MachineDefect(_)) => Err(SearchFault::IndexRestarted),
    }
  }
}

impl Drop for Observation {
  fn drop(&mut self) {
    let _released = self.0.map(|cache| cache.index.send(Request::Leave));
  }
}

#[must_use = "this effect does nothing until it is run"]
fn start<Host: Workers<StartError = std::io::Error>>()
-> impl Effect<Option<Cache>, BootError, Host> {
  |host: &mut Host| {
    let Ok(location) = LocalPlaces::run(console_core_places::home());
    let home = match location.reject(|path| !path.is_absolute()) {
      Some(path) => path,
      None => return Ok(None),
    };
    let Ok(roots) = files_places_outside_home(&home);
    let groups = std::iter::once(&home)
      .chain(&roots)
      .map(|path| EventGroup::Path(path.clone()))
      .collect::<Vec<_>>();
    let Booted {
      actor,
      scope,
      effects: _,
    } = console_actor::boot::<Index, _>(home.clone()).run(host)?;
    let index = actor.clone();
    let watching = host.start("launcher file index refresh".to_owned(), move || {
      let Ok(subscription) = LocalSubscriptions::run(subscription::connect(&groups));
      let Ok(()) = maintain(&index, &subscription, &home, &roots);
      let Ok(()) = HostWorkers::run(scope.close());
    });
    let watcher = watching.map_err(|fault| BootError::Thread(fault.kind()))?;

    Ok(Some(Cache {
      index: actor,
      _watcher: watcher,
    }))
  }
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
    .map(|folder| {
      let Ok(root) = LocalPlaces::run(folder.under(home));

      root
    })
    .reject(|root| !root.is_absolute())
    .reject(|root| home.starts_with(root))
    .reject(|root| root.starts_with(home))
    .collect();

  Ok(roots)
}

#[cfg_attr(
  dylint_lib = "explicit055_no_unbounded_loop",
  expect(
    explicit055_no_unbounded_loop,
    reason = "one resident watcher owns the filesystem subscription. It ends when the resident process exits or the index actor stops"
  )
)]
fn maintain(
  index: &Actor<Index>,
  subscription: &Subscriber,
  home: &Path,
  roots: &BTreeSet<PathBuf>,
) -> Result<(), Never> {
  let Ok(received) = subscription.received();
  let Ok(()) = rescan(index, home, roots);
  let Ok(mut last_scan) = SystemMonotonicClock::observe();

  for next in std::iter::from_fn(|| match received.recv_timeout(RECONCILE_AFTER) {
    Ok(change) => Some(Some(change)),
    Err(RecvTimeoutError::Timeout) => Some(None),
    Err(RecvTimeoutError::Disconnected) => None,
  }) {
    let request = match next {
      Some(first) => {
        let Ok(batch) = Batch::receive(first, subscription);
        let Ok(age) = SystemMonotonicClock::elapsed_since(last_scan);

        match age.cmp(&RECONCILE_AFTER) {
          Ordering::Greater | Ordering::Equal => Request::Rescan,
          Ordering::Less => {
            let Ok(request) = batch.request();

            request
          }
        }
      }
      None => Request::Reconcile,
    };

    match index.send(request).as_deref() {
      Ok([IndexEffect::Rescan]) => {
        let Ok(age) = SystemMonotonicClock::elapsed_since(last_scan);
        let Ok(()) = LiveClock::run(space_rescans(MIN_RESCAN_GAP.within_limits_subtract(age)));
        let Ok(()) = rescan(index, home, roots);
        let Ok(scanned) = SystemMonotonicClock::observe();
        last_scan = scanned;
      }
      Ok([IndexEffect::RefreshRows]) => {
        let Ok(()) = tell(Notice::Rows);
      }
      Ok(_) => {}
      Err(SendError::MachineDefect(_)) => {
        let Ok(()) = rescan(index, home, roots);
      }
      Err(SendError::Closed) => break,
    }
  }

  Ok(())
}

#[must_use = "this effect does nothing until it is run"]
fn space_rescans<Time: Clock>(gap: Duration) -> impl Effect<(), Never, Time> {
  move |clock: &mut Time| clock.pause(gap)
}

fn rescan(index: &Actor<Index>, home: &Path, roots: &BTreeSet<PathBuf>) -> Result<(), Never> {
  let Ok(entries) = paths(&LocalDirectories, home, roots);

  match index.send(Request::Replace(entries)).as_deref() {
    Ok([IndexEffect::RefreshRows]) => tell(Notice::Rows),
    Ok(_) | Err(SendError::Closed) => Ok(()),
    Err(fault @ SendError::MachineDefect(_)) => {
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
  fn receive(first: Received, subscription: &Subscriber) -> Result<Self, Never> {
    let Ok(received) = subscription.received();
    let Ok(began) = SystemMonotonicClock::observe();
    let mut batch = Self::default();
    let Ok(()) = batch.note(first);

    for _ in 1..CHANGE_LIMIT {
      let Ok(elapsed) = SystemMonotonicClock::elapsed_since(began);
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
        let _inserted = paths.insert(path);
      }
      (Self::Rescan, Some(Change::Entry(_))) | (_, None) => {}
    }

    Ok(())
  }

  fn request(self) -> Result<Request, Never> {
    let paths = match self {
      Self::Entries(paths) => paths,
      Self::Empty => return Ok(Request::Patch(Vec::new())),
      Self::Rescan => return Ok(Request::Rescan),
    };
    let mut edits = Vec::new();

    for path in paths {
      let metadata = match LocalFiles::run(filesystem::link_metadata(&path)) {
        Ok(metadata) => metadata,
        Err(fault) => {
          edits
            .extend((fault.kind() == ErrorKind::NotFound).then_some(Patch { path, entry: None }));
          continue;
        }
      };
      let kind = metadata.file_type();
      let Ok(entry) = match (kind.is_dir(), kind.is_file(), kind.is_symlink()) {
        (true, _, _) => return Ok(Request::Rescan),
        (_, true, _) | (_, _, true) => Hit::from_path(&path, Kind::File),
        (false, false, false) => Ok(None),
      };

      edits.push(Patch { path, entry });
    }

    Ok(Request::Patch(edits))
  }
}

fn relevant(received: Received) -> Result<Option<Change>, Never> {
  Ok(match received {
    Received::Connected => Some(Change::Rescan),
    Received::Event(event) => match event.event_group {
      EventGroup::Path(root) => {
        let path = PathBuf::from(event.text);

        let relative = match path.strip_prefix(root) {
          Ok(relative) => relative,
          Err(_outside_the_watch) => return Ok(None),
        };

        match relative.as_os_str().cmp(OsStr::new("")) {
          Ordering::Equal => Some(Change::Rescan),
          Ordering::Less | Ordering::Greater => relative
            .components()
            .all(|component| {
              matches!(component, Component::Normal(name) if !name.as_encoded_bytes().starts_with(b"."))
            })
            .then_some(Change::Entry(path)),
        }
      }
      EventGroup::Compositor
      | EventGroup::Sound
      | EventGroup::Network
      | EventGroup::Wifi
      | EventGroup::Bluetooth
      | EventGroup::Battery
      | EventGroup::Notifications
      | EventGroup::Units
      | EventGroup::Player => None,
    },
  })
}

impl Catalog {
  fn matching(&self, word: &str) -> Result<PathMatches, Never> {
    const PER_SECTION: u8 = 12;

    let Ok(query) = Query::new(word);
    let mut files = BinaryHeap::new();
    let mut folders = BinaryHeap::new();

    for (path, hit) in &self.entries {
      let Ok(rank) = query.rank(&hit.lower);
      let relevance = match rank {
        Some(value) => value,
        None => continue,
      };
      let ranked = match hit.kind {
        Kind::File => &mut files,
        Kind::Folder => &mut folders,
      };
      ranked.push((relevance, &hit.lower, path, hit));

      let count = match u8::try_from(ranked.len()) {
        Ok(count) => count,
        Err(_beyond_section_capacity) => u8::MAX,
      };

      match count.cmp(&PER_SECTION) {
        Ordering::Greater => {
          let _outside_limit = ranked.pop();
        }
        Ordering::Less | Ordering::Equal => {}
      }
    }

    let hits = files
      .into_sorted_vec()
      .into_iter()
      .chain(folders.into_sorted_vec())
      .map(|(_, _, path, hit)| (path.clone(), hit.clone()))
      .collect();

    Ok(PathMatches {
      revision: self.revision,
      home: self.home.clone(),
      hits,
    })
  }
}

enum Visit {
  First,
  Repeated,
}

impl From<bool> for Visit {
  fn from(inserted: bool) -> Self {
    match inserted {
      true => Self::First,
      false => Self::Repeated,
    }
  }
}

fn paths(
  directories: &impl Directories,
  home: &Path,
  roots: &BTreeSet<PathBuf>,
) -> Result<BTreeMap<PathBuf, Hit>, Never> {
  let mut pending = VecDeque::from([home.to_path_buf()]);
  pending.extend(roots.iter().cloned());
  let mut visited = BTreeSet::new();
  let mut found = BTreeMap::new();
  let mut entries_left = MAX_ENTRIES;

  'folders: for _ in 0..MAX_ENTRIES {
    let folder = match pending.pop_front() {
      Some(folder) => folder,
      None => break,
    };

    match Visit::from(visited.insert(folder.clone())) {
      Visit::First => {}
      Visit::Repeated => continue,
    }

    let listing = match directories.read(&folder) {
      Ok(listing) => listing,
      Err(_unreadable) => continue,
    };
    let root_hit = roots.get(&folder).and_then(|root| {
      let Ok(hit) = Hit::from_path(root, Kind::Folder);

      hit
    });

    match root_hit {
      Some(hit) => {
        let _previous = found.insert(folder, hit);
      }
      None => {}
    }

    'entries: for entry in listing {
      match entries_left {
        0 => break 'folders,
        1.. => entries_left = entries_left.within_limits_subtract(1),
      }

      let (path, kind) = match entry {
        Ok(Listed::Directory(path)) => (path, Kind::Folder),
        Ok(Listed::File(path)) => (path, Kind::File),
        Err(_unreadable) => continue 'entries,
      };
      let Ok(indexable) = Hit::from_path(&path, kind);
      let hit = match indexable {
        Some(entry_hit) => entry_hit,
        None => continue 'entries,
      };

      let Ok(()) = paths_for_listing(&mut pending, &path, kind);

      let _previous = found.insert(path, hit);
    }
  }

  Ok(found)
}

fn paths_for_listing(
  pending: &mut VecDeque<PathBuf>,
  path: &PathBuf,
  kind: Kind,
) -> Result<(), Never> {
  match kind {
    Kind::Folder => pending.push_back(path.clone()),
    Kind::File => {}
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::search::{Completed, Matches, Progress, Results, settings};
  use console_core_temporary_directories::LocalTemporaryDirectories;

  type Failure = Box<dyn std::error::Error>;

  #[test]
  fn filesystem_order_cannot_put_a_folder_before_a_file() -> Result<(), Failure> {
    let home = LocalTemporaryDirectories::run(console_core_temporary_directories::fresh(
      "launcher-search-sections",
    ))?;
    let folder = home.join("Display");
    LocalFiles::run(filesystem::create_directory(&folder))?;
    LocalFiles::run(console_core_atomic_writes::whole(
      &folder.join("display notes.txt"),
      b"",
    ))?;
    let Ok(entries) = paths(&LocalDirectories, &home, &BTreeSet::new());
    let catalog = Catalog {
      revision: 1,
      observers: 0,
      home: home.clone(),
      entries,
    };
    let Ok(settings_found) = settings("brightness");
    let setting_outcome = match settings_found {
      Matches::Settings(outcome) => outcome,
      Matches::Paths(_) => return Err(Box::new(std::io::Error::other("expected settings"))),
    };
    let Ok(matches) = catalog.matching("display");
    let results = Results {
      sequence: 0,
      settings: Progress::Finished(Completed {
        revision: 0,
        outcome: setting_outcome,
      }),
      paths: Progress::Finished(Completed {
        revision: matches.revision,
        outcome: Ok(matches),
      }),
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
  fn editing_the_index_for_a_rename_does_not_read_the_tree_again() -> Result<(), Failure> {
    let home = LocalTemporaryDirectories::run(console_core_temporary_directories::fresh(
      "launcher-search-rename",
    ))?;
    let old = home.join("original.txt");
    let new = home.join("renamed.txt");
    LocalFiles::run(console_core_atomic_writes::whole(&old, b""))?;
    let Ok(entries) = paths(&LocalDirectories, &home, &BTreeSet::new());
    let catalog = Catalog {
      revision: 1,
      observers: 0,
      home: home.clone(),
      entries,
    };
    LocalFiles::run(filesystem::rename(&old, &new))?;

    let mut batch = Batch::default();

    for path in [&old, &new, &new] {
      let text = path.to_str().ok_or("test path must be UTF-8")?;
      let said = Received::Event(console_program_contract::Change {
        event_group: EventGroup::Path(home.clone()),
        text: text.to_owned(),
      });
      let Ok(()) = batch.note(said);
    }

    let Ok(request) = batch.request();
    let Ok(changed) = Index::transition(catalog, request);
    assert!(changed.effects.is_empty());
    let refreshed = changed.state;
    let Ok(original) = refreshed.matching("original");
    let Ok(renamed) = refreshed.matching("renamed");
    assert!(original.hits.is_empty());
    assert!(matches!(renamed.hits.as_slice(), [(path, _)] if path == &new));

    Ok(())
  }
}
