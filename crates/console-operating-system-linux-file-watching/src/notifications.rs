//! Readiness sources for entry changes, new devices, and writes to open files.
//! Keep watches on open files tied to their inode across renames.

use std::fs::File;
use std::io;
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, OwnedFd};
use std::path::Path;

use console_operating_system_files::transactions::descriptor_path;
use rustix::fs::inotify::{self, CreateFlags, ReadFlags, WatchFlags};
use rustix::io::Errno;

use super::NoticeBuffer;

pub fn notifications() -> io::Result<OwnedFd> {
  Ok(inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK)?)
}

pub fn watch_devices(listening: &OwnedFd, input: &Path) -> io::Result<()> {
  let _watch = inotify::add_watch(listening, input, WatchFlags::CREATE | WatchFlags::ATTRIB)?;
  Ok(())
}

pub fn watch_configuration(listening: &OwnedFd, directory: &Path) -> io::Result<()> {
  let written =
    WatchFlags::CLOSE_WRITE | WatchFlags::MOVED_TO | WatchFlags::CREATE | WatchFlags::DELETE;
  let _watch = inotify::add_watch(listening, directory, written)?;
  Ok(())
}

pub fn directory_entries(root: &Path) -> io::Result<File> {
  let fd = notifications()?;
  let _watch = inotify::add_watch(
    &fd,
    root,
    WatchFlags::CREATE | WatchFlags::DELETE | WatchFlags::MOVE,
  )?;
  Ok(File::from(fd))
}

pub fn entries_changed(watch: &File) -> io::Result<Option<()>> {
  match rustix::io::read(watch, &mut [0; 8192]) {
    Ok(0) | Err(Errno::AGAIN | Errno::INTR) => Ok(None),
    Ok(_events) => Ok(Some(())),
    Err(fault) => Err(io::Error::from(fault)),
  }
}

pub fn release(descriptor: &OwnedFd, id: i32) -> io::Result<()> {
  match inotify::remove_watch(descriptor, id) {
    Ok(()) | Err(Errno::INVAL) => Ok(()),
    Err(fault) => Err(io::Error::from(fault)),
  }
}

const LOG_FLAGS: WatchFlags = WatchFlags::MODIFY
  .union(WatchFlags::MOVE_SELF)
  .union(WatchFlags::DELETE_SELF);
const LOG_CHANGES: ReadFlags = ReadFlags::MODIFY
  .union(ReadFlags::MOVE_SELF)
  .union(ReadFlags::DELETE_SELF)
  .union(ReadFlags::QUEUE_OVERFLOW);

pub fn watch_file(descriptor: &OwnedFd, file: &File) -> io::Result<i32> {
  let at = descriptor_path(&file.as_fd())?;
  let watch = inotify::add_watch(descriptor, at.as_path(), LOG_FLAGS)?;

  Ok(watch)
}

#[derive(Debug, PartialEq, Eq)]
pub enum FileChange {
  Unchanged,
  Modified,
}

pub fn read_changes(reading: &OwnedFd, buffer: &mut [MaybeUninit<u8>]) -> io::Result<FileChange> {
  let mut reader = inotify::Reader::new(reading, buffer);
  let mut changes = ReadFlags::empty();

  for _ in 0..256 {
    match reader.next() {
      Ok(event) => changes |= event.events() & LOG_CHANGES,
      Err(Errno::INTR) => continue,
      Err(Errno::AGAIN) => break,
      Err(fault) => return Err(io::Error::from(fault)),
    }

    match NoticeBuffer::from(reader.is_buffer_empty()) {
      NoticeBuffer::Empty => break,
      NoticeBuffer::Buffered => {}
    }
  }

  Ok(match changes.bits() {
    0 => FileChange::Unchanged,
    _events => FileChange::Modified,
  })
}
