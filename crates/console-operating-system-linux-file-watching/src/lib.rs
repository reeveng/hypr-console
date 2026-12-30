//! Linux directory notifications shared by the relay and the desktop.

#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]

use console_core_iteration::reject::*;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use console_core_never::Never;
use console_operating_system_file_watching::{
  DirectoryWatch, DirectoryWatches, FileInvalidation, InvalidationBatch,
};
use console_operating_system_linux_interprocess_communication::{latch, unix_stream};
use console_operating_system_unix::file_paths;
use rustix::fs::inotify::{self, CreateFlags, ReadFlags, WatchFlags};
use rustix::io::{self, Errno};

pub use console_operating_system_file_watching::Effect;
mod tree;
pub use tree::{TreeWatch, WatchControl, WatchRound};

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
  Modified {
    directory: i32,
    name: Option<OsString>,
    flags: ReadFlags,
  },
}

pub enum NoticeBuffer {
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
      (false, false) => Notice::Modified {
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

pub struct LocalWatches;

impl DirectoryWatches for LocalWatches {
  type Watch = Directories;

  fn open(&mut self) -> io::Result<Directories> {
    Directories::start()
  }
}

impl Directories {
  fn start() -> io::Result<Self> {
    let watch = Watcher::open()?;

    Ok(Self {
      watch,
      watched: RefCell::default(),
    })
  }
}

impl DirectoryWatch for Directories {
  type Path = PathBuf;
  type Error = Errno;

  fn refresh(&self, folders: &[PathBuf]) -> Result<(), Never> {
    let mut watched = match self.watched.try_borrow_mut() {
      Ok(watched) => watched,
      Err(fault) => {
        console_core_logging::warn!("could not refresh active directory watches: {fault}");

        return Ok(());
      }
    };
    let Ok(wanted) = self.refresh_wanted(folders);

    let Ok(()) = self.refresh_descriptor(&watched, &wanted);

    *watched = wanted;

    Ok(())
  }

  fn changed(&self, folders: &[PathBuf]) -> io::Result<Option<FileInvalidation>> {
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
    let mut change = InvalidationBatch::default();

    for _ in 0..RECORDS_PER_BUFFER {
      match next(&mut reader) {
        Ok(Notice::Overflow) => {
          let Ok(()) = change.accumulate(FileInvalidation::Rescan);
        }
        Ok(Notice::Ignored) => {}
        Err(Errno::INTR) => continue,
        Ok(Notice::Modified {
          directory, name, ..
        }) => {
          let directories = watched.get(&directory);
          let Ok(()) = scope.changed(directories, name.as_deref(), &mut change);
        }
        Err(Errno::AGAIN) => break,
        Err(fault) => return Err(fault),
      }

      match NoticeBuffer::from(reader.is_buffer_empty()) {
        NoticeBuffer::Empty => break,
        NoticeBuffer::Buffered => {}
      }
    }

    let Ok(pending) = change.flush();
    Ok(pending)
  }
}

impl Directories {
  fn refresh_wanted(
    &self,
    folders: &[PathBuf],
  ) -> Result<BTreeMap<i32, BTreeSet<PathBuf>>, Never> {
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

    Ok(wanted)
  }

  fn refresh_descriptor(
    &self,
    watched: &std::cell::RefMut<'_, BTreeMap<i32, BTreeSet<PathBuf>>>,
    wanted: &BTreeMap<i32, BTreeSet<PathBuf>>,
  ) -> Result<(), Never> {
    for descriptor in watched
      .keys()
      .reject(|descriptor| wanted.contains_key(descriptor))
    {
      match inotify::remove_watch(&self.watch.0, *descriptor) {
        Ok(()) => {}
        Err(Errno::INVAL) => continue,
        Err(fault) => console_core_logging::warn!("could not remove a file watch: {fault}"),
      }
    }

    Ok(())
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
    change: &mut InvalidationBatch,
  ) -> Result<(), Never> {
    for directory in directories.into_iter().flatten() {
      let Ok(changed) = changed_path(directory, name);
      let relevant = !matches!(
        (
          self.ancestors.contains(changed.as_path()),
          changed
            .parent()
            .is_some_and(|parent| self.requested.contains(parent))
        ),
        (false, false)
      );

      match relevant.then_some(changed) {
        Some(at) => {
          let Ok(path) = file_paths::encode(&at);
          let Ok(()) = change.accumulate(FileInvalidation::Modified(path));
        }
        None => {}
      }
    }

    Ok(())
  }
}

impl AsFd for Directories {
  fn as_fd(&self) -> BorrowedFd<'_> {
    self.watch.0.as_fd()
  }
}

pub mod notifications;
