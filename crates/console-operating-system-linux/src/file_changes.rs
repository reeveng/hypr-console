//! Linux directory notifications shared by the relay and the desktop.

use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use console_core_never::Never;
use console_core_state_machine::{SingleEffectMachine, SingleTransition};
use console_program_contract::FilePath;
use console_program_contract::file_changes::FileInvalidation;
use rustix::fs::inotify::{self, CreateFlags, ReadFlags, WatchFlags};
use rustix::io::{self, Errno};

mod tree;
pub use tree::{Listening, TreeWatch, WatchRound};

const BUFFER: u32 = 16 << 10;
const RECORDS_PER_BUFFER: u32 = BUFFER / 16;
const MASK: WatchFlags = WatchFlags::CLOSE_WRITE
  .union(WatchFlags::CREATE)
  .union(WatchFlags::DELETE)
  .union(WatchFlags::DELETE_SELF)
  .union(WatchFlags::MOVED_FROM)
  .union(WatchFlags::MOVED_TO)
  .union(WatchFlags::MOVE_SELF)
  .union(WatchFlags::ONLYDIR);

struct Watcher(OwnedFd);

impl Watcher {
  fn open() -> io::Result<Self> {
    inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK).map(Self)
  }

  fn add(&self, directory: &Path, flags: WatchFlags) -> io::Result<i32> {
    inotify::add_watch(&self.0, directory, MASK | flags)
  }

  fn reader<'a>(
    &'a self,
    room: &'a mut [MaybeUninit<u8>],
  ) -> Result<inotify::Reader<'a, &'a OwnedFd>, Never> {
    Ok(inotify::Reader::new(&self.0, room))
  }
}

enum Notice {
  Overflow,
  Ignored,
  Changed {
    directory: i32,
    name: Option<OsString>,
    flags: ReadFlags,
  },
}

enum NoticeBuffer {
  Empty,
  Buffered,
}

impl From<bool> for NoticeBuffer {
  fn from(empty: bool) -> Self {
    match empty {
      true => Self::Empty,
      false => Self::Buffered,
    }
  }
}

fn next(reader: &mut inotify::Reader<'_, &OwnedFd>) -> io::Result<Notice> {
  let record = reader.next()?;
  let flags = record.events();

  Ok(
    match (
      flags.contains(ReadFlags::QUEUE_OVERFLOW),
      flags.contains(ReadFlags::IGNORED),
    ) {
      (true, _) => Notice::Overflow,
      (false, true) => Notice::Ignored,
      (false, false) => Notice::Changed {
        directory: record.wd(),
        name: record
          .file_name()
          .map(|name| OsStr::from_bytes(name.to_bytes()).to_os_string()),
        flags,
      },
    },
  )
}

#[cfg_attr(
  dylint_lib = "explicit086_no_climbing_join",
  expect(
    explicit086_no_climbing_join,
    reason = "the inotify record supplies one directory entry name relative to the watched directory"
  )
)]
fn changed_path(directory: &Path, name: Option<&OsStr>) -> Result<PathBuf, Never> {
  Ok(match name {
    Some(entry) => directory.join(entry),
    None => directory.to_path_buf(),
  })
}

pub struct Directories {
  watch: Watcher,
  watched: RefCell<BTreeMap<i32, BTreeSet<PathBuf>>>,
}

pub trait Service {
  fn open(&mut self) -> io::Result<Directories>;
}

pub struct LocalWatches;

impl Service for LocalWatches {
  fn open(&mut self) -> io::Result<Directories> {
    Directories::start()
  }
}

impl Directories {
  #[must_use]
  pub fn open<ServiceProvider: Service>() -> impl crate::Effect<Self, Errno, ServiceProvider> {
    ServiceProvider::open
  }

  fn start() -> io::Result<Self> {
    let watch = Watcher::open()?;

    Ok(Self {
      watch,
      watched: RefCell::default(),
    })
  }

  #[must_use]
  pub fn refresh<'dependency>(
    folders: &[PathBuf],
  ) -> impl crate::Effect<(), Never, &'dependency Self> {
    move |watch: &mut &'dependency Self| watch.update(folders)
  }

  fn update(&self, folders: &[PathBuf]) -> Result<(), Never> {
    let mut watched = match self.watched.try_borrow_mut() {
      Ok(watched) => watched,
      Err(fault) => {
        console_core_logging::warn!("could not refresh active directory watches: {fault}");

        return Ok(());
      }
    };
    let mut wanted = BTreeMap::<i32, BTreeSet<PathBuf>>::new();

    for ancestor in folders
      .iter()
      .flat_map(|folder| folder.ancestors())
      .collect::<BTreeSet<_>>()
    {
      match self.watch.add(ancestor, WatchFlags::empty()) {
        Ok(descriptor) => {
          let _ = wanted
            .entry(descriptor)
            .or_default()
            .insert(ancestor.to_path_buf());
        }
        Err(Errno::NOENT | Errno::NOTDIR) => continue,
        Err(fault) => {
          console_core_logging::warn!("could not watch {}: {fault}", ancestor.display())
        }
      }
    }

    for descriptor in watched
      .keys()
      .filter(|descriptor| !wanted.contains_key(descriptor))
    {
      match inotify::remove_watch(&self.watch.0, *descriptor) {
        Ok(()) => {}
        Err(Errno::INVAL) => continue,
        Err(fault) => console_core_logging::warn!("could not remove a file watch: {fault}"),
      }
    }

    *watched = wanted;

    Ok(())
  }

  #[must_use]
  pub fn changed<'dependency>(
    folders: &[PathBuf],
  ) -> impl crate::Effect<Option<FileInvalidation>, Errno, &'dependency Self> {
    move |watch: &mut &'dependency Self| watch.read_changes(folders)
  }

  fn read_changes(&self, folders: &[PathBuf]) -> io::Result<Option<FileInvalidation>> {
    let mut room = [MaybeUninit::uninit(); 16 << 10];
    let Ok(mut reader) = self.watch.reader(&mut room);
    let watched = self
      .watched
      .try_borrow()
      .map_err(|_refreshing| Errno::BUSY)?;
    let scope = WatchScope {
      requested: folders.iter().map(PathBuf::as_path).collect(),
      ancestors: folders
        .iter()
        .flat_map(|folder| folder.ancestors())
        .collect(),
    };
    let Ok(initial) = InvalidationBatch::initialize(&(), None);
    let mut change = initial.state;

    for _ in 0..RECORDS_PER_BUFFER {
      match next(&mut reader) {
        Ok(Notice::Overflow) => {
          let Ok(turn) = InvalidationBatch::handle(change, FileInvalidation::Rescan);
          change = turn.state;
        }
        Ok(Notice::Ignored) => {}
        Err(Errno::INTR) => continue,
        Ok(Notice::Changed {
          directory, name, ..
        }) => {
          let directories = watched.get(&directory);
          let Ok(combined) = scope.changed(directories, name.as_deref(), change);
          change = combined;
        }
        Err(Errno::AGAIN) => break,
        Err(fault) => return Err(fault),
      }

      match NoticeBuffer::from(reader.is_buffer_empty()) {
        NoticeBuffer::Empty => break,
        NoticeBuffer::Buffered => {}
      }
    }

    Ok(change)
  }
}

struct WatchScope<'a> {
  requested: BTreeSet<&'a Path>,
  ancestors: BTreeSet<&'a Path>,
}

impl WatchScope<'_> {
  fn changed(
    &self,
    directories: Option<&BTreeSet<PathBuf>>,
    name: Option<&OsStr>,
    mut change: Option<FileInvalidation>,
  ) -> Result<Option<FileInvalidation>, Never> {
    for directory in directories.into_iter().flatten() {
      let Ok(at) = changed_path(directory, name);
      let relevant = self.ancestors.contains(at.as_path())
        || at
          .parent()
          .is_some_and(|parent| self.requested.contains(parent));

      match relevant.then(|| FileInvalidation::Changed(FilePath::from(at))) {
        Some(notice) => {
          let Ok(turn) = InvalidationBatch::handle(change, notice);
          change = turn.state;
        }
        None => {}
      }
    }

    Ok(change)
  }
}

struct InvalidationBatch;

impl SingleEffectMachine for InvalidationBatch {
  type Input = ();
  type State = Option<FileInvalidation>;
  type Request = FileInvalidation;
  type Effect = Never;

  fn initialize(
    _: &(),
    previous: Option<Self::State>,
  ) -> Result<SingleTransition<Self::State, Never>, Never> {
    let state = match previous {
      Some(pending) => pending,
      None => None,
    };

    Ok(SingleTransition {
      state,
      effect: None,
    })
  }

  fn handle(
    current: Self::State,
    notice: FileInvalidation,
  ) -> Result<SingleTransition<Self::State, Never>, Never> {
    let pending = match (current, notice) {
      (Some(FileInvalidation::Rescan), _) | (_, FileInvalidation::Rescan) => {
        FileInvalidation::Rescan
      }
      (None, changed @ FileInvalidation::Changed(_)) => changed,
      (Some(FileInvalidation::Changed(earlier)), FileInvalidation::Changed(at)) => {
        match earlier.cmp(&at) {
          Ordering::Equal => FileInvalidation::Changed(at),
          Ordering::Less | Ordering::Greater => FileInvalidation::Rescan,
        }
      }
    };

    Ok(SingleTransition {
      state: Some(pending),
      effect: None,
    })
  }
}

impl AsFd for Directories {
  fn as_fd(&self) -> BorrowedFd<'_> {
    self.watch.0.as_fd()
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn repeated_notices_keep_the_path_and_distinct_notices_require_a_rescan() {
    let at = PathBuf::from("first");
    let Ok(initial) = InvalidationBatch::initialize(&(), None);
    let Ok(first) = InvalidationBatch::handle(
      initial.state,
      FileInvalidation::Changed(FilePath::from(at.clone())),
    );
    let Ok(repeat) = InvalidationBatch::handle(
      first.state,
      FileInvalidation::Changed(FilePath::from(at.clone())),
    );
    assert_eq!(
      repeat.state,
      Some(FileInvalidation::Changed(FilePath::from(at.clone())))
    );

    let Ok(distinct) = InvalidationBatch::handle(
      repeat.state,
      FileInvalidation::Changed(FilePath::from("second")),
    );
    assert_eq!(distinct.state, Some(FileInvalidation::Rescan));

    let Ok(pending) = InvalidationBatch::handle(
      distinct.state,
      FileInvalidation::Changed(FilePath::from(at)),
    );
    assert_eq!(pending.state, Some(FileInvalidation::Rescan));
  }
}
