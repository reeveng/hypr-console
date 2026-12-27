//! Writing a file so that a machine which stops has either the old one or the
//! new one, and reading one so that a file which will not be read says so.
//!
//! Two halves of one fault, and the second is the one that hid the first.
//!
//! # The writing
//!
//! Nothing in this workspace called `fsync` before this crate existed. What
//! everything did instead was one of two things. The better of them -- write
//! beside the file, rename over it -- is atomic against a *reader*: a rename
//! replaces a name, so anything reading gets all of one file or all of the
//! other and never half of either. That is what it was chosen for and it does
//! it perfectly.
//!
//! It says nothing about power. A rename is a change to a directory, and the
//! bytes of the file it names are somewhere else; a kernel is free to have
//! committed the first and not the second when the machine stops. What comes
//! back is a name that resolves to a file of no length. On a handheld that is
//! not a thought experiment -- it is the battery running out, which is a thing
//! this device does.
//!
//! The worse of the two is `fs::write` straight over the live file. That one
//! is not even atomic against a reader: it truncates and then fills, so there
//! is a window in which the file genuinely is half of itself, and a machine
//! that stops inside that window leaves it that way for good.
//!
//! So there is one way to write a file here, and it does four things in an
//! order that matters:
//!
//!   1. write the whole of it beside where it goes,
//!   2. sync the file, using `F_FULLFSYNC` on Apple targets to flush the drive cache,
//!   3. rename it over the live name, which is the moment it happens,
//!   4. `sync_all` the *directory*, so the rename itself is on the disk.
//!
//! Step four is the one that looks superfluous and is not. Without it the file
//! is durable and the fact that it has the live name is not, so a machine that
//! stops can come back with the new bytes sitting under the staging name and
//! the old file still in place -- which is safe, and is also an apply that
//! reported success and did not happen.
//! Session observations can use [`publish`] to make the same atomic name
//! replacement while the process is running, without the persistence steps.
//!
//! # The reading
//!
//! The write side is why a file can be torn. The read side is why no one ever
//! found out.
//!
//! Every one of these files was read with `.ok()` or `unwrap_or_default`, which
//! turns *every* way of failing into the same answer as an empty file. A
//! setting whose file will not open, a setting whose file is half written and a
//! setting no one has ever chosen are three different facts, and all three came
//! back as the third. What that looks like from the outside is a machine that
//! quietly went back to a default, at a moment no one can identify, for a
//! reason no one can recover.
//!
//! `Stored` keeps them apart. A file that is not there is ordinary and means the
//! default. A file that is there and will not be read is a fault, and the
//! caller is handed it rather than a shrug. That is the same rule EXPLICIT006
//! is written for -- an error is not an absence -- applied to the one place it
//! was being broken by a convenience method rather than by a cast.
//!
//! # Which of the four steps it was
//!
//! The write is four things in an order, and for a long time all four failed
//! the same way: a sentence with the path at the front of it. `Unwritten` names
//! them apart, because they are not the same fault. A file that will not be
//! made is a place this desktop may not write; bytes that will not go down is a
//! disk that is full; a rename that will not happen is the old file still being
//! the live one, which is a write that did not take; and a directory that will
//! not sync is a write that did take and may not survive the power going. The
//! sentence each of them used to print is the `Display` arm, so the journal
//! reads as it did and a caller that wants to tell the full disk from the
//! forbidden directory now can.
//!
//! # Two writers at once
//!
//! The staging name used to be one fixed name beside the file, which is only
//! a staging name while there is one writer. Two processes writing one file at
//! the same moment both made that one path, the second truncated the first's
//! half-written bytes, and whichever renamed first could put a torn file in
//! place -- the very thing this crate exists to rule out. So the name carries
//! the process and the thread doing the writing, which are the two things that
//! can be doing it at once. And the file that goes in keeps the mode and the
//! owner of the one it replaces, because a rename puts a new file under the
//! old name rather than new bytes into the old file, and a file that was 0600
//! is not meant to come back 0644 because somebody changed a line in it.
//!
//! # A name nobody has yet
//!
//! A copy made beside a file -- the picture an edit writes -- is somebody's
//! new file rather than a new version of one, and a name that turned up
//! between choosing it and writing it belongs to whoever made it. So the same
//! four steps can end in a rename that refuses a name already taken, which is
//! `RENAME_NOREPLACE`, rather than one that replaces it: the check and the
//! naming are one call, and there is no moment between them to lose.
//!
//! # The directory held by a write
//!
//! A transaction opens its parent without following symlinks, then stages,
//! reads ownership, renames, cleans up and syncs through that same descriptor.
//! Renaming the directory while the write runs cannot redirect those steps.
//! File opens refuse symlinks too; removing a symlink removes only the link.
//! [`read_bytes`] reads a regular file through a symlink-free path, up to
//! [`MAX_TEXT_BYTES`]. [`read_prefix`] uses the same open rules when a
//! caller needs only a bounded prefix of a larger file.
//! A prefix request may include up to 128 MiB and one extra byte for detecting overflow.
//! Reading accepts regular files, including procfs and sysfs regular files,
//! and refuses text larger than `MAX_TEXT_BYTES` rather than accepting a prefix.
//! New files request mode 0644 and new directories 0755, narrowed by the
//! process umask. Replacing a file preserves its existing mode and owner.

use console_core_iteration::reject::*;
use console_core_arithmetic::WithinLimitsAdd;
pub mod filesystem;
mod location;
mod reading;
#[cfg(test)]
mod scoped_tests;
mod writing;

use console_core_never::Never;
use console_operating_system_files::transactions;
use location::Location;
use rustix::fs::{CWD, FileType, Mode, OFlags, RenameFlags};
use rustix::io::Errno;
use std::ffi::OsString;
use std::fmt;
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

pub use console_core_state_machine::portable::{Effect, run_shared};
pub use reading::{
  Reader, number, read, read_bounded_bytes, read_bounded_text, read_bytes, read_prefix,
  read_text, text_or_empty,
};
pub use writing::{
  WritePolicy, Writer, beside, gone, open_lock_file, publish, rename_without_overwriting,
  sync_parent_directory, whole, whole_in_new_file_with_folders, whole_with_folders,
  whole_with_folders_and_permissions, whole_with_permissions, whole_without_overwriting,
  write_and_sync,
};

#[derive(Clone)]
pub struct LocalFiles;

impl LocalFiles {
  #[doc = "Uses services `FileSystem`."]
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide_service(Self).run(&mut ())
  }
}

pub const BESIDE: &str = "console-writing";
const SCOPED_STAGE_PREFIX: &str = ".console-writing-";

pub const MAX_TEXT_BYTES: u32 = 16_777_216;

const MAX_FILE_READ_BYTES: u64 = 128 * 1024 * 1024 + 1;

fn staging_path(live: &Path) -> Result<PathBuf, Never> {
  let mut name = match live.file_name() {
    Some(name) => name.to_os_string(),
    None => OsString::from("file"),
  };

  let process = rustix::process::getpid().as_raw_pid();
  let Ok(thread) = transactions::stage_thread();

  name.push(format!(".{BESIDE}.{process}.{thread}"));

  Ok(live.with_file_name(name))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stored {
  Text(String),
  Absent,
  Failed(String),
}

impl Stored {
  pub fn text(self) -> Result<Option<String>, Never> {
    Ok(match self {
      Stored::Text(text) => Some(text),
      Stored::Absent | Stored::Failed(_) => None,
    })
  }
}

fn hold_lock_file(at: &Path) -> io::Result<File> {
  let flags = OFlags::CREATE | OFlags::WRONLY | OFlags::CLOEXEC;
  let mode = Mode::RUSR | Mode::WUSR;
  let descriptor = rustix::fs::open(at, flags, mode)?;

  Ok(File::from(descriptor))
}

fn bytes_up_to(at: &Path, limit: u64) -> io::Result<Vec<u8>> {
  let target = Location::new(at)?;

  bytes_in(&target, limit)
}

fn bytes_in(target: &Location, limit: u64) -> io::Result<Vec<u8>> {
  match limit.cmp(&MAX_FILE_READ_BYTES) {
    std::cmp::Ordering::Less | std::cmp::Ordering::Equal => {}
    std::cmp::Ordering::Greater => return Err(io::Error::from(Errno::FBIG)),
  }

  let descriptor = target.open(OFlags::RDONLY | OFlags::NONBLOCK, Mode::empty())?;

  bytes_from_descriptor(descriptor, limit)
}

#[cfg_attr(
  dylint_lib = "explicit057_no_unbounded_wait",
  expect(
    explicit057_no_unbounded_wait,
    reason = "the descriptor is opened nonblocking, must name a regular file, and the reader bounds the byte count"
  )
)]
fn bytes_from_descriptor(descriptor: rustix::fd::OwnedFd, limit: u64) -> io::Result<Vec<u8>> {
  let metadata = rustix::fs::fstat(&descriptor)?;

  match FileType::from_raw_mode(metadata.st_mode) {
    FileType::RegularFile => {}
    FileType::Directory => return Err(io::Error::from(Errno::ISDIR)),
    FileType::Symlink
    | FileType::Fifo
    | FileType::Socket
    | FileType::CharacterDevice
    | FileType::BlockDevice
    | FileType::Unknown => return Err(io::Error::from(Errno::INVAL)),
  }

  let mut reader = File::from(descriptor).take(limit.min(MAX_FILE_READ_BYTES));
  let mut bytes = Vec::new();

  reader.read_to_end(&mut bytes)?;

  Ok(bytes)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unread(pub PathBuf, pub String);

impl fmt::Display for Unread {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    let Unread(at, fault) = self;

    write!(to, "{}: {fault}", at.display())
  }
}

impl std::error::Error for Unread {}

#[derive(Debug)]
pub enum Unwritten {
  Making(PathBuf, std::io::Error),
  Filling(PathBuf, std::io::Error),
  Settling(PathBuf, std::io::Error),
  Moving(PathBuf, std::io::Error),
  Keeping(PathBuf, std::io::Error),
  Naming(PathBuf, std::io::Error),
  Cleaning(PathBuf, Box<Unwritten>, std::io::Error),
}

impl fmt::Display for Unwritten {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Unwritten::Making(at, fault) => write!(to, "{}: making it: {fault}", at.display()),
      Unwritten::Filling(at, fault) => write!(to, "{}: writing it: {fault}", at.display()),
      Unwritten::Settling(at, fault) => {
        write!(to, "{}: putting it on the disk: {fault}", at.display())
      }
      Unwritten::Moving(at, fault) => {
        write!(to, "{}: moving it into place: {fault}", at.display())
      }
      Unwritten::Keeping(at, fault) => {
        write!(to, "{}: keeping its mode and owner: {fault}", at.display())
      }
      Unwritten::Naming(holding, fault) => write!(
        to,
        "{}: telling the disk about the new name: {fault}",
        holding.display()
      ),
      Unwritten::Cleaning(at, original, fault) => write!(
        to,
        "{original}; {}: removing its staging file: {fault}",
        at.display()
      ),
    }
  }
}

impl std::error::Error for Unwritten {}

#[doc = "One leaf resolved relative to a retained directory descriptor."]
pub struct ScopedFile(Location);

impl ScopedFile {
  #[must_use = "this effect does nothing until it is run"]
  pub fn open<FileWriter: Writer>(at: &Path) -> impl Effect<Self, io::Error, FileWriter> {
    move |files: &mut FileWriter| files.open_scoped(at)
  }

  fn open_native(at: &Path) -> io::Result<Self> {
    let leaf = at.file_name().ok_or(Errno::INVAL)?;
    let name = leaf.to_os_string();

    let staging_prefix = SCOPED_STAGE_PREFIX.as_bytes();

    match name.as_encoded_bytes().get(..staging_prefix.len()) {
      Some(prefix) => match prefix.cmp(staging_prefix) {
        std::cmp::Ordering::Equal => return Err(io::Error::from(Errno::INVAL)),
        std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {}
      },
      None => {}
    }

    let parent = at.parent().ok_or(Errno::INVAL)?;
    let directory = location::make_directories(parent)?;

    Ok(Self(Location { directory, name }))
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn read<const N: usize>() -> impl Effect<Option<[u8; N]>, io::Error, Self> {
    |file: &mut Self| file.read_record::<N>()
  }

  fn read_record<const N: usize>(&self) -> io::Result<Option<[u8; N]>> {
    let length = u64::try_from(N).map_err(|_| io::Error::from(Errno::FBIG))?;
    let bytes = match bytes_in(&self.0, length.within_limits_add(1)) {
      Ok(bytes) => bytes,
      Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
        std::cmp::Ordering::Equal => return Ok(None),
        std::cmp::Ordering::Less | std::cmp::Ordering::Greater => return Err(fault),
      },
    };

    bytes
      .try_into()
      .map(Some)
      .map_err(|_| io::Error::from(io::ErrorKind::InvalidData))
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn replace(bytes: &[u8]) -> impl Effect<(), Unwritten, Self> {
    move |file: &mut Self| file.replace_with(bytes, &mut uninterrupted)
  }

  #[doc = "The directory lock protects staging and replacement until this writer finishes or exits."]
  fn replace_with(
    &mut self,
    bytes: &[u8],
    before: &mut impl FnMut(WriteStep<'_>) -> io::Result<()>,
  ) -> Result<(), Unwritten> {
    let live = Path::new(&self.0.name);
    let mut stage = OsString::from(SCOPED_STAGE_PREFIX);
    stage.push(&self.0.name);
    let staged = Path::new(&stage);
    let lock = rustix::fs::openat(
      &self.0.directory,
      ".",
      OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
      Mode::empty(),
    )
    .map_err(|fault| Unwritten::Making(live.to_path_buf(), io::Error::from(fault)))?;
    let lock_2 = File::from(lock);
    run_shared(filesystem::lock(), &lock_2)
      .map_err(|fault| Unwritten::Making(live.to_path_buf(), fault))?;

    match self.0.remove(&stage) {
      Ok(()) | Err(Errno::NOENT) => {
        commit_at(&self.0, live, staged, bytes, Replacement::Allowed, before)
      }
      Err(fault) => Err(Unwritten::Making(
        staged.to_path_buf(),
        io::Error::from(fault),
      )),
    }
  }
}

fn replace_at(at: &Path, bytes: &[u8]) -> Result<(), Unwritten> {
  let target = Location::new(at)
    .map_err(|fault| Unwritten::Making(at.to_path_buf(), io::Error::from(fault)))?;

  commit(&target, at, bytes, Replacement::Allowed)
}

fn publish_at(at: &Path, bytes: &[u8]) -> Result<(), Unwritten> {
  let target = Location::new(at)
    .map_err(|fault| Unwritten::Making(at.to_path_buf(), io::Error::from(fault)))?;

  commit(&target, at, bytes, Replacement::Published)
}

fn replace_with_permissions(
  at: &Path,
  bytes: &[u8],
  permissions: std::fs::Permissions,
) -> Result<(), Unwritten> {
  let target = Location::new(at)
    .map_err(|fault| Unwritten::Making(at.to_path_buf(), io::Error::from(fault)))?;
  let mode = requested_mode(at, permissions)?;

  commit(&target, at, bytes, Replacement::WithMode(mode))
}

#[must_use = "this effect does nothing until it is run"]
#[doc = "Atomically create an owner-only file without replacing an existing entry."]
pub fn create_private<'a>(
  at: &'a Path,
  bytes: &'a [u8],
) -> impl Effect<(), Unwritten, LocalFiles> + 'a {
  move |_files: &mut LocalFiles| create_file(at, bytes, Mode::RUSR | Mode::WUSR)
}

fn create_file(at: &Path, bytes: &[u8], mode: Mode) -> Result<(), Unwritten> {
  let target = Location::new(at)
    .map_err(|fault| Unwritten::Making(at.to_path_buf(), io::Error::from(fault)))?;

  commit(&target, at, bytes, Replacement::Rejected(mode))
}

fn replace_in_folders_with_permissions(
  at: &Path,
  bytes: &[u8],
  permissions: std::fs::Permissions,
) -> Result<(), Unwritten> {
  let mode = requested_mode(at, permissions)?;
  whole_in_folders(at, bytes, Replacement::WithMode(mode))
}

fn requested_mode(at: &Path, permissions: std::fs::Permissions) -> Result<Mode, Unwritten> {
  use std::os::unix::fs::PermissionsExt;

  const PERMISSION_BITS: u32 = 0o7777;

  let raw = rustix::fs::RawMode::try_from(permissions.mode() & PERMISSION_BITS)
    .map_err(|_too_wide| Unwritten::Keeping(at.to_path_buf(), io::Error::from(Errno::INVAL)))?;

  Ok(Mode::from_raw_mode(raw))
}

fn whole_in_folders(at: &Path, bytes: &[u8], replacement: Replacement) -> Result<(), Unwritten> {
  let name = at
    .file_name()
    .ok_or_else(|| Unwritten::Making(at.to_path_buf(), io::Error::from(Errno::INVAL)))?;
  let parent = match at.parent() {
    Some(parent) => parent,
    None => Path::new("."),
  };
  let directory = location::make_directories(parent)
    .map_err(|fault| Unwritten::Making(parent.to_path_buf(), io::Error::from(fault)))?;
  let target = Location {
    directory,
    name: name.to_os_string(),
  };

  commit(&target, at, bytes, replacement)
}

fn move_without_replacing(from: &Path, to: &Path) -> Result<(), io::Error> {
  rustix::fs::renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE).map_err(io::Error::from)
}

fn write_file_and_sync(at: &Path, bytes: &[u8]) -> Result<(), Unwritten> {
  let target = Location::new(at)
    .map_err(|fault| Unwritten::Making(at.to_path_buf(), io::Error::from(fault)))?;
  let descriptor = target
    .open(
      OFlags::WRONLY | OFlags::CREATE | OFlags::TRUNC,
      Mode::from_raw_mode(0o644),
    )
    .map_err(|fault| Unwritten::Making(at.to_path_buf(), io::Error::from(fault)))?;
  let mut file = File::from(descriptor);

  file
    .write_all(bytes)
    .map_err(|fault| Unwritten::Filling(at.to_path_buf(), fault))?;

  transactions::sync_file(&file)
    .map_err(|fault| Unwritten::Settling(at.to_path_buf(), io::Error::from(fault)))
}

#[derive(Clone, Copy)]
enum Replacement {
  Allowed,
  Published,
  WithMode(Mode),
  Rejected(Mode),
}

mod checkpoint {
  pub enum WriteStep<'a> {
    Create,
    Preserve,
    Write(&'a mut std::fs::File),
    SyncFile,
    Rename,
    SyncDirectory,
  }
}

use checkpoint::WriteStep;

#[doc = "Inject failures at the boundaries of a scoped write in recovery tests."]
#[cfg(feature = "fault-injection")]
pub mod fault_injection {
  pub use super::checkpoint::WriteStep;
  use super::{Effect, ScopedFile, Unwritten, io};

  #[must_use = "this effect does nothing until it is run"]
  pub fn replace(
    bytes: &[u8],
    before: &mut impl FnMut(WriteStep<'_>) -> io::Result<()>,
  ) -> impl Effect<(), Unwritten, ScopedFile> {
    move |file: &mut ScopedFile| file.replace_with(bytes, before)
  }
}

fn uninterrupted(step: WriteStep<'_>) -> io::Result<()> {
  match step {
    WriteStep::Write(file) => {
      let _ = file;
      Ok(())
    }
    WriteStep::Create
    | WriteStep::Preserve
    | WriteStep::SyncFile
    | WriteStep::Rename
    | WriteStep::SyncDirectory => Ok(()),
  }
}

fn commit(
  target: &Location,
  at: &Path,
  bytes: &[u8],
  replacement: Replacement,
) -> Result<(), Unwritten> {
  let Ok(staged) = staging_path(at);

  commit_at(target, at, &staged, bytes, replacement, &mut uninterrupted)
}

fn commit_at(
  target: &Location,
  at: &Path,
  staged: &Path,
  bytes: &[u8],
  replacement: Replacement,
  before: &mut impl FnMut(WriteStep<'_>) -> io::Result<()>,
) -> Result<(), Unwritten> {
  let name = staged
    .file_name()
    .ok_or_else(|| Unwritten::Making(staged.to_path_buf(), io::Error::from(Errno::INVAL)))?;

  stage_and_sync(target, staged, bytes, replacement, before)?;

  let flags = match replacement {
    Replacement::Allowed | Replacement::Published | Replacement::WithMode(_) => {
      RenameFlags::empty()
    }
    Replacement::Rejected(_) => RenameFlags::NOREPLACE,
  };

  let renamed = before(WriteStep::Rename).and_then(|()| {
    rustix::fs::renameat_with(
      &target.directory,
      name,
      &target.directory,
      &target.name,
      flags,
    )
    .map_err(io::Error::from)
  });

  match renamed {
    Ok(()) => {}
    Err(fault) => {
      return clear_after(target, staged, Unwritten::Moving(at.to_path_buf(), fault));
    }
  }

  match replacement {
    Replacement::Published => Ok(()),
    Replacement::Allowed | Replacement::WithMode(_) | Replacement::Rejected(_) => {
      sync_renamed_directory(target, at, before)
    }
  }
}

fn sync_renamed_directory(
  target: &Location,
  at: &Path,
  before: &mut impl FnMut(WriteStep<'_>) -> io::Result<()>,
) -> Result<(), Unwritten> {
  let sync = before(WriteStep::SyncDirectory)
    .and_then(|()| rustix::fs::fsync(&target.directory).map_err(io::Error::from));

  sync.map_err(|fault| {
    let parent = at.parent().reject(|path| path.as_os_str().is_empty());
    let holding = match parent {
      Some(path) => path,
      None => Path::new("."),
    };

    Unwritten::Naming(holding.to_path_buf(), fault)
  })
}

fn stage_and_sync(
  target: &Location,
  at: &Path,
  bytes: &[u8],
  replacement: Replacement,
  before: &mut impl FnMut(WriteStep<'_>) -> io::Result<()>,
) -> Result<(), Unwritten> {
  let name = at
    .file_name()
    .ok_or_else(|| Unwritten::Making(at.to_path_buf(), io::Error::from(Errno::INVAL)))?;
  let mode = match replacement {
    Replacement::WithMode(_) => Mode::RUSR | Mode::WUSR,
    Replacement::Rejected(mode) => mode,
    Replacement::Allowed | Replacement::Published => Mode::from_raw_mode(0o644),
  };
  before(WriteStep::Create).map_err(|fault| Unwritten::Making(at.to_path_buf(), fault))?;
  let descriptor = target
    .open_name(name, OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL, mode)
    .map_err(|fault| Unwritten::Making(at.to_path_buf(), io::Error::from(fault)))?;
  let mut file = File::from(descriptor);

  let written = fill_staged(&mut file, target, at, bytes, replacement, before);

  match written {
    Ok(()) => Ok(()),
    Err(fault) => clear_after(target, at, fault),
  }
}

fn clear_after(target: &Location, at: &Path, original: Unwritten) -> Result<(), Unwritten> {
  let name = match at.file_name() {
    Some(name) => name,
    None => {
      return Err(Unwritten::Cleaning(
        at.to_path_buf(),
        Box::new(original),
        io::Error::from(Errno::INVAL),
      ));
    }
  };

  match remove_at(target, name) {
    Ok(()) => Err(original),
    Err(cleanup) => Err(Unwritten::Cleaning(
      at.to_path_buf(),
      Box::new(original),
      cleanup,
    )),
  }
}

fn fill_staged(
  file: &mut File,
  target: &Location,
  at: &Path,
  bytes: &[u8],
  replacement: Replacement,
  before: &mut impl FnMut(WriteStep<'_>) -> io::Result<()>,
) -> Result<(), Unwritten> {
  match replacement {
    Replacement::Allowed | Replacement::Published => {
      let live = at.with_file_name(&target.name);
      before(WriteStep::Preserve).map_err(|fault| Unwritten::Keeping(live.clone(), fault))?;
      copy_ownership(target, &live, file)?
    }
    Replacement::WithMode(_) | Replacement::Rejected(_) => {}
  }

  before(WriteStep::Write(file)).map_err(|fault| Unwritten::Filling(at.to_path_buf(), fault))?;
  file
    .write_all(bytes)
    .map_err(|fault| Unwritten::Filling(at.to_path_buf(), fault))?;

  match replacement {
    Replacement::WithMode(mode) => rustix::fs::fchmod(&*file, mode).map_err(|fault| {
      Unwritten::Keeping(at.with_file_name(&target.name), io::Error::from(fault))
    })?,
    Replacement::Allowed | Replacement::Published | Replacement::Rejected(_) => {}
  }

  match replacement {
    Replacement::Published => Ok(()),
    Replacement::Allowed | Replacement::WithMode(_) | Replacement::Rejected(_) => {
      before(WriteStep::SyncFile)
        .and_then(|()| transactions::sync_file(file).map_err(io::Error::from))
        .map_err(|fault| Unwritten::Settling(at.to_path_buf(), fault))
    }
  }
}

fn copy_ownership(target: &Location, live: &Path, staged: &File) -> Result<(), Unwritten> {
  let was = match target.metadata() {
    Ok(was) => was,
    Err(Errno::NOENT) => return Ok(()),
    Err(fault) => {
      return Err(Unwritten::Keeping(
        live.to_path_buf(),
        io::Error::from(fault),
      ));
    }
  };

  match FileType::from_raw_mode(was.st_mode) {
    FileType::Symlink => {
      return Err(Unwritten::Keeping(
        live.to_path_buf(),
        io::Error::from(Errno::LOOP),
      ));
    }
    FileType::RegularFile
    | FileType::Directory
    | FileType::Fifo
    | FileType::Socket
    | FileType::CharacterDevice
    | FileType::BlockDevice
    | FileType::Unknown => {}
  }

  let keeping = |fault| Unwritten::Keeping(live.to_path_buf(), fault);

  let made = rustix::fs::fstat(staged)
    .map_err(io::Error::from)
    .map_err(keeping)?;

  match (made.st_uid == was.st_uid, made.st_gid == was.st_gid) {
    (true, true) => {}
    (_, _) => rustix::fs::fchown(
      staged,
      Some(rustix::process::Uid::from_raw(was.st_uid)),
      Some(rustix::process::Gid::from_raw(was.st_gid)),
    )
    .map_err(std::io::Error::from)
    .map_err(keeping)?,
  }

  rustix::fs::fchmod(staged, Mode::from_raw_mode(was.st_mode))
    .map_err(io::Error::from)
    .map_err(keeping)
}

fn sync_parent(at: &Path) -> Result<(), Unwritten> {
  let holding = match at.parent() {
    Some(holding) => match holding.as_os_str().len() {
      0 => Path::new("."),
      1.. => holding,
    },
    None => return Ok(()),
  };

  let directory = location::open_directory(holding)
    .map_err(|fault| Unwritten::Naming(holding.to_path_buf(), io::Error::from(fault)))?;

  rustix::fs::fsync(directory)
    .map_err(|fault| Unwritten::Naming(holding.to_path_buf(), io::Error::from(fault)))
}

#[derive(Debug)]
pub struct Ungone(pub PathBuf, pub std::io::Error);

impl fmt::Display for Ungone {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    let Ungone(at, fault) = self;

    write!(to, "{} will not go away: {fault}", at.display())
  }
}

impl std::error::Error for Ungone {}

fn remove(at: &Path) -> Result<(), Ungone> {
  let target = match Location::new(at) {
    Ok(target) => target,
    Err(Errno::NOENT) => return Ok(()),
    Err(fault) => return Err(Ungone(at.to_path_buf(), io::Error::from(fault))),
  };

  remove_at(&target, &target.name).map_err(|fault| Ungone(at.to_path_buf(), fault))
}

fn remove_at(target: &Location, name: &std::ffi::OsStr) -> io::Result<()> {
  match target.remove(name) {
    Ok(()) => Ok(()),
    Err(Errno::NOENT) => Ok(()),
    Err(fault) => Err(io::Error::from(fault)),
  }
}

#[cfg(test)]
#[cfg_attr(
  dylint_lib = "explicit083_no_path_as_root",
  expect(
    explicit083_no_path_as_root,
    reason = "only test fixtures use this to resolve the operating system's temporary directory alias before exercising the symlink-free writer"
  )
)]
fn fixture_directory(temporary: &Path) -> io::Result<PathBuf> {
  temporary.canonicalize()
}

#[cfg(test)]
mod tests {
  use console_core_arithmetic::WithinLimitsAdd;
  use super::*;
  use std::error::Error;

  fn somewhere(named: &str) -> Result<PathBuf, Box<dyn Error>> {
    let here = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh(&format!("writing-{named}")),
    )?;
    let resolved = fixture_directory(&here)?;

    Ok(resolved)
  }

  #[test]
  fn creating_private_folders_keeps_every_new_directory_private() -> Result<(), Box<dyn Error>> {
    let existing = somewhere("private-folders")?;
    let parent = existing.join("parent");
    let leaf = parent.join("leaf");

    LocalFiles::run(filesystem::create_private_folders(&leaf))?;
    LocalFiles::run(filesystem::create_private_folders(&leaf))?;

    for path in [&parent, &leaf] {
      let permissions = metadata(path)?;

      assert_eq!(permissions.st_mode & 0o077, 0);
    }

    LocalFiles::run(filesystem::remove_folder_tree(&existing))?;

    Ok(())
  }

  #[test]
  fn opening_a_kernel_attribute_never_creates_a_missing_node() -> Result<(), Box<dyn Error>> {
    let directory = somewhere("kernel-attribute")?;
    let path = directory.join("control");
    let opened = LocalFiles::run(filesystem::open_kernel_attribute(&path));
    assert!(matches!(opened, Err(fault) if fault.kind() == io::ErrorKind::NotFound));

    LocalFiles::run(whole(&path, b"old value"))?;
    let mut attribute = LocalFiles::run(filesystem::open_kernel_attribute(&path))?;
    io::Write::write_all(&mut attribute, b"new")?;
    let recorded = LocalFiles::run(filesystem::read(&path))?;
    assert_eq!(recorded, b"new");

    Ok(())
  }

  pub(super) fn metadata(at: &Path) -> io::Result<rustix::fs::Stat> {
    let target = Location::new(at)?;

    target.metadata().map_err(io::Error::from)
  }

  pub(super) fn mkdir(at: &Path) -> io::Result<()> {
    let target = Location::new(at)?;

    rustix::fs::mkdirat(&target.directory, &target.name, Mode::from_raw_mode(0o755))
      .map_err(io::Error::from)
  }

  pub(super) fn symlink(source: &Path, at: &Path) -> io::Result<()> {
    let target = Location::new(at)?;

    rustix::fs::symlinkat(source, &target.directory, &target.name).map_err(io::Error::from)
  }

  fn chmod(at: &Path, mode: Mode) -> io::Result<()> {
    let target = Location::new(at)?;
    let fd = target.open(OFlags::WRONLY, Mode::empty())?;

    rustix::fs::fchmod(fd, mode).map_err(io::Error::from)
  }

  fn directory_names(at: &Path) -> io::Result<Vec<OsString>> {
    use std::os::unix::ffi::OsStringExt;

    let directory = location::open_directory(at)?;
    let entries = rustix::fs::Dir::new(directory)?;

    entries
      .flat_map(|entry| match entry {
        Ok(found) => match found.file_name().to_bytes() {
          b"." | b".." => None,
          name => Some(Ok(OsString::from_vec(name.to_vec()))),
        },
        Err(fault) => Some(Err(io::Error::from(fault))),
      })
      .collect()
  }

  #[test]
  fn a_transaction_keeps_the_directory_it_opened_after_its_path_is_replaced()
  -> Result<(), Box<dyn Error>> {
    let here = somewhere("parent-swapped")?;
    let parent = here.join("parent");
    let moved = here.join("moved");
    let outside = here.join("outside");

    mkdir(&parent)?;
    mkdir(&outside)?;
    LocalFiles::run(whole(&parent.join("live"), b"original"))?;
    LocalFiles::run(whole(&outside.join("live"), b"untouched"))?;

    let at = parent.join("live");
    let target = Location::new(&at)?;
    let source = Location::new(&parent)?;
    let destination = Location::new(&moved)?;

    rustix::fs::renameat(
      &source.directory,
      &source.name,
      &destination.directory,
      &destination.name,
    )?;
    symlink(&outside, &parent)?;
    commit(&target, &at, b"replacement", Replacement::Allowed)?;

    let written = LocalFiles::run(read_bytes(&moved.join("live")))?;
    let untouched = LocalFiles::run(read_bytes(&outside.join("live")))?;
    let moved_names = directory_names(&moved)?;
    let outside_names = directory_names(&outside)?;

    assert_eq!(written, b"replacement");
    assert_eq!(untouched, b"untouched");
    assert_eq!(moved_names, vec![OsString::from("live")]);
    assert_eq!(outside_names, vec![OsString::from("live")]);

    Ok(())
  }

  #[test]
  fn a_symlink_in_a_parent_path_cannot_redirect_any_operation() -> Result<(), Box<dyn Error>> {
    let here = somewhere("parent-link")?;
    let outside = here.join("outside");
    let link = here.join("link");

    mkdir(&outside)?;
    LocalFiles::run(whole(&outside.join("live"), b"untouched"))?;
    symlink(&outside, &link)?;

    let through = link.join("live");

    let _opened = location::walk_directory(&outside, OFlags::empty())?;
    assert!(matches!(
      location::walk_directory(&link, OFlags::empty()),
      Err(Errno::LOOP | Errno::NOTDIR)
    ));

    assert!(matches!(
      LocalFiles::run(whole(&through, b"changed")),
      Err(Unwritten::Making(..))
    ));
    assert!(matches!(
      LocalFiles::run(whole_without_overwriting(&through, b"changed")),
      Err(Unwritten::Making(..))
    ));
    assert!(matches!(
      LocalFiles::run(write_and_sync(&through, b"changed")),
      Err(Unwritten::Making(..))
    ));
    assert!(matches!(
      LocalFiles::run(whole_with_folders(&link.join("new/thing"), b"changed")),
      Err(Unwritten::Making(..))
    ));
    assert!(matches!(LocalFiles::run(gone(&through)), Err(Ungone(..))));
    assert!(matches!(
      LocalFiles::run(sync_parent_directory(&through)),
      Err(Unwritten::Naming(..))
    ));

    let Ok(stored) = LocalFiles::run(read(&through));
    let untouched = LocalFiles::run(read_bytes(&outside.join("live")))?;
    let outside_names = directory_names(&outside)?;

    assert!(matches!(stored, Stored::Failed(_fault)));
    assert_eq!(untouched, b"untouched");
    assert_eq!(outside_names, vec![OsString::from("live")]);

    Ok(())
  }

  #[test]
  fn file_symlinks_are_not_read_or_truncated_and_removal_only_unlinks_them()
  -> Result<(), Box<dyn Error>> {
    let here = somewhere("file-link")?;
    let victim = here.join("victim");
    let link = here.join("link");

    LocalFiles::run(whole(&victim, b"untouched"))?;
    symlink(&victim, &link)?;

    let Ok(stored) = LocalFiles::run(read(&link));
    let prefix = LocalFiles::run(read_prefix(&victim, 3))?;

    assert!(matches!(stored, Stored::Failed(_fault)));
    assert!(matches!(
      LocalFiles::run(read_prefix(&link, 3)),
      Err(_symlink)
    ));
    assert_eq!(prefix, b"unt");
    assert!(matches!(
      LocalFiles::run(whole(&link, b"changed")),
      Err(Unwritten::Keeping(..))
    ));
    assert!(matches!(
      LocalFiles::run(write_and_sync(&link, b"changed")),
      Err(Unwritten::Making(..))
    ));

    LocalFiles::run(gone(&link))?;

    let untouched = LocalFiles::run(read_bytes(&victim))?;
    let names = directory_names(&here)?;

    assert_eq!(untouched, b"untouched");
    assert_eq!(names, vec![OsString::from("victim")]);

    Ok(())
  }

  #[test]
  fn opening_an_append_file_keeps_earlier_records_and_supports_two_writers()
  -> Result<(), Box<dyn Error>> {
    use filesystem::AppendFile;
    use std::os::unix::fs::PermissionsExt;

    let here = somewhere("append")?;
    let at = here.join("journal");
    let missing = LocalFiles::run(filesystem::open_append(&at, AppendFile::Existing));
    assert!(matches!(missing, Err(fault) if fault.kind() == io::ErrorKind::NotFound));

    let mut first = LocalFiles::run(filesystem::open_append(&at, AppendFile::CreateIfMissing))?;
    first.write_all(b"first\n")?;
    let mut second = LocalFiles::run(filesystem::open_append(&at, AppendFile::CreateIfMissing))?;
    second.write_all(b"second\n")?;
    first.write_all(b"third\n")?;

    let read = LocalFiles::run(read_bytes(&at))?;
    assert_eq!(read, b"first\nsecond\nthird\n");

    let private = here.join("private-journal");
    let append = LocalFiles::run(filesystem::open_append(
      &private,
      AppendFile::CreatePrivateIfMissing,
    ))?;
    let metadata = filesystem::file_metadata().run(&mut &append)?;
    assert_eq!(metadata.permissions().mode() & 0o077, 0);

    Ok(())
  }

  #[test]
  fn opened_files_and_directories_close_on_exec() -> Result<(), Box<dyn Error>> {
    let here = somewhere("cloexec")?;
    let at = here.join("file");

    LocalFiles::run(whole(&at, b"data"))?;

    let target = Location::new(&at)?;
    let descriptor = target.open(OFlags::RDONLY, Mode::empty())?;
    let parent_flags = rustix::io::fcntl_getfd(&target.directory)?;
    let file_flags = rustix::io::fcntl_getfd(descriptor)?;

    assert!(parent_flags.contains(rustix::io::FdFlags::CLOEXEC));
    assert!(file_flags.contains(rustix::io::FdFlags::CLOEXEC));

    Ok(())
  }

  #[test]
  fn non_utf8_file_names_keep_their_own_staging_names() -> Result<(), Box<dyn Error>> {
    use std::os::unix::ffi::OsStrExt;

    let here = somewhere("non-utf8")?;
    let at = here
      .join("file")
      .with_file_name(std::ffi::OsStr::from_bytes(b"\xff"));

    LocalFiles::run(whole(&at, b"data"))?;

    let Ok(staged) = LocalFiles::run(beside(&at));
    let filename = staged.file_name().ok_or(io::Error::from(Errno::INVAL))?;
    let written = LocalFiles::run(read_bytes(&at))?;

    assert!(filename.as_bytes().starts_with(b"\xff.console-writing."));
    assert_eq!(written, b"data");

    Ok(())
  }

  #[test]
  fn the_text_limit_accepts_an_exact_fit_and_refuses_a_prefix_of_an_oversized_file()
  -> Result<(), Box<dyn Error>> {
    let here = somewhere("read-limit")?;
    let at = here.join("file");

    LocalFiles::run(whole(&at, b""))?;

    let target = Location::new(&at)?;
    let file = target.open(OFlags::WRONLY, Mode::empty())?;

    rustix::fs::ftruncate(&file, u64::from(MAX_TEXT_BYTES))?;

    let exact = LocalFiles::run(read_bytes(&at))?;
    let length = u32::try_from(exact.len())?;

    assert_eq!(length, MAX_TEXT_BYTES);

    rustix::fs::ftruncate(&file, u64::from(MAX_TEXT_BYTES).within_limits_add(1))?;

    let refused = LocalFiles::run(read_bytes(&at)).map_err(|fault| fault.kind());
    let prefix = LocalFiles::run(read_prefix(&at, 3))?;
    let Ok(stored) = LocalFiles::run(read(&at));

    assert_eq!(refused, Err(io::ErrorKind::FileTooLarge));
    assert_eq!(prefix, [0; 3]);
    assert!(matches!(stored, Stored::Failed(_too_long)));

    Ok(())
  }

  #[test]
  fn invalid_utf8_is_a_read_failure_instead_of_replacement_text() -> Result<(), Box<dyn Error>> {
    let here = somewhere("invalid-text")?;
    let at = here.join("file");

    LocalFiles::run(whole(&at, b"\xff"))?;

    let Ok(stored) = LocalFiles::run(read(&at));

    assert!(matches!(stored, Stored::Failed(_not_text)));

    Ok(())
  }

  #[test]
  fn a_file_that_was_never_there_is_already_gone() -> Result<(), Box<dyn Error>> {
    let here = somewhere("gone")?;
    let at = here.join("never");

    LocalFiles::run(gone(&at))?;
    LocalFiles::run(whole(&at, b"here"))?;
    LocalFiles::run(gone(&at))?;

    assert_eq!(
      LocalFiles::run(read_bytes(&at)).map_err(|fault| fault.kind()),
      Err(io::ErrorKind::NotFound)
    );

    Ok(())
  }

  #[test]
  fn private_records_are_owner_only_and_cannot_replace_a_live_record()
  -> Result<(), Box<dyn Error>> {
    let here = somewhere("private-record")?;
    let at = here.join("authority");
    LocalFiles::run(create_private(&at, b"original"))?;
    let about = metadata(&at)?;
    let duplicate = LocalFiles::run(create_private(&at, b"replacement"));
    let kept = LocalFiles::run(read_bytes(&at))?;

    assert_eq!(about.st_mode & 0o777, 0o600);
    assert!(matches!(duplicate, Err(Unwritten::Moving(..))));
    assert_eq!(kept, b"original");
    Ok(())
  }

  #[test]
  fn a_name_somebody_already_has_is_refused_rather_than_written_over()
  -> Result<(), Box<dyn Error>> {
    let here = somewhere("without-overwriting")?;
    let at = here.join("beach edited.png");

    LocalFiles::run(whole_without_overwriting(&at, b"first"))?;

    let second = LocalFiles::run(whole_without_overwriting(&at, b"second"));
    let kept = LocalFiles::run(read_bytes(&at))?;
    let left = directory_names(&here)?;

    let refused = match &second {
      Err(Unwritten::Moving(_, fault)) => Some(fault.kind()),
      Ok(())
      | Err(
        Unwritten::Making(..)
        | Unwritten::Filling(..)
        | Unwritten::Settling(..)
        | Unwritten::Keeping(..)
        | Unwritten::Naming(..)
        | Unwritten::Cleaning(..),
      ) => None,
    };

    assert_eq!(
      refused,
      Some(std::io::ErrorKind::AlreadyExists),
      "{second:?}"
    );
    assert_eq!(kept, b"first");
    assert_eq!(
      left,
      vec![OsString::from("beach edited.png")],
      "the staged copy was left beside it"
    );

    Ok(())
  }

  #[test]
  fn the_folders_a_file_goes_in_are_made_for_it() -> Result<(), Box<dyn Error>> {
    let here = somewhere("folders")?;
    let at = here.join("one/two/thing");

    LocalFiles::run(whole_with_folders(&at, b"deep"))?;

    let written = LocalFiles::run(read_bytes(&at))?;

    assert_eq!(written, b"deep");

    Ok(())
  }

  #[test]
  fn a_file_that_is_not_there_reads_as_nothing_and_one_that_cannot_be_read_says_so()
  -> Result<(), Box<dyn Error>> {
    let here = somewhere("unread")?;

    assert_eq!(
      LocalFiles::run(text_or_empty(&here.join("never"))),
      Ok(String::new())
    );
    assert!(
      matches!(LocalFiles::run(text_or_empty(&here)), Err(Unread(..))),
      "a folder read as a file"
    );

    Ok(())
  }

  #[test]
  fn a_number_kept_in_a_file_is_read_back_and_anything_else_is_none() -> Result<(), Box<dyn Error>>
  {
    let here = somewhere("number")?;

    LocalFiles::run(whole(&here.join("kept"), b"42\n"))?;
    LocalFiles::run(whole(&here.join("words"), b"forty-two"))?;

    assert_eq!(
      LocalFiles::run(number::<u32, _>(&here.join("kept"))),
      Ok(Some(42))
    );
    assert_eq!(
      LocalFiles::run(number::<u32, _>(&here.join("words"))),
      Ok(None)
    );
    assert_eq!(
      LocalFiles::run(number::<u32, _>(&here.join("never"))),
      Ok(None)
    );

    Ok(())
  }

  #[test]
  fn a_folder_is_not_a_file_to_take_away() -> Result<(), Box<dyn Error>> {
    let at = somewhere("folder")?;

    assert!(
      matches!(LocalFiles::run(gone(&at)), Err(Ungone(..))),
      "a folder was answered as gone"
    );

    Ok(())
  }

  #[test]
  fn a_file_is_written_and_is_what_was_written() -> Result<(), Box<dyn Error>> {
    let here = somewhere("plain")?;
    let at = here.join("thing");

    LocalFiles::run(whole(&at, b"what it says"))?;

    let written = LocalFiles::run(read_bytes(&at))?;

    assert_eq!(written, b"what it says");
    Ok(())
  }

  #[test]
  fn what_waits_is_in_the_directory_it_is_going_into() {
    let live = Path::new("/usr/local/bin/launcher");
    let Ok(beside) = LocalFiles::run(beside(live));

    assert_eq!(beside.parent(), live.parent());
  }

  #[test]
  fn nothing_is_left_beside_the_file_afterwards() -> Result<(), Box<dyn Error>> {
    let here = somewhere("tidy")?;
    let at = here.join("thing");

    LocalFiles::run(whole(&at, b"one"))?;

    let Ok(beside) = LocalFiles::run(beside(&at));

    assert_eq!(
      metadata(&beside)
        .map(|_metadata| ())
        .map_err(|fault| fault.kind()),
      Err(io::ErrorKind::NotFound)
    );
    Ok(())
  }

  #[test]
  fn writing_over_a_file_replaces_all_of_it() -> Result<(), Box<dyn Error>> {
    let here = somewhere("over")?;
    let at = here.join("thing");

    LocalFiles::run(whole(&at, b"a long first version"))?;
    LocalFiles::run(whole(&at, b"short"))?;

    let written = LocalFiles::run(read_bytes(&at))?;

    assert_eq!(written, b"short");
    Ok(())
  }

  #[test]
  fn a_write_that_fails_leaves_the_old_file_and_no_litter() -> Result<(), Box<dyn Error>> {
    let here = somewhere("cannot")?;
    let at = here.join("thing");

    LocalFiles::run(whole(&at, b"the one that was there"))?;

    let Ok(beside) = LocalFiles::run(beside(&at));

    mkdir(&beside)?;

    let through = match LocalFiles::run(whole(&at, b"the new one")) {
      Ok(()) => "it wrote through an obstacle",
      Err(_unwritten) => "it stopped at the obstacle",
    };

    assert_eq!(through, "it stopped at the obstacle");
    let written = LocalFiles::run(read_bytes(&at))?;

    assert_eq!(written, b"the one that was there");
    Ok(())
  }

  #[test]
  fn a_staging_symlink_is_refused_and_neither_target_is_changed() -> Result<(), Box<dyn Error>> {
    let here = somewhere("staging-symlink")?;
    let at = here.join("live");
    let victim = here.join("victim");

    LocalFiles::run(whole(&at, b"original"))?;
    LocalFiles::run(whole(&victim, b"untouched"))?;

    let Ok(staged) = LocalFiles::run(beside(&at));

    symlink(&victim, &staged)?;

    assert!(matches!(
      LocalFiles::run(whole(&at, b"replacement")),
      Err(Unwritten::Making(..))
    ));
    assert!(matches!(
      LocalFiles::run(whole_without_overwriting(&at, b"replacement")),
      Err(Unwritten::Making(..))
    ));

    let written = LocalFiles::run(read_bytes(&at))?;
    let untouched = LocalFiles::run(read_bytes(&victim))?;
    let about = metadata(&staged)?;

    assert_eq!(written, b"original");
    assert_eq!(untouched, b"untouched");
    assert_eq!(FileType::from_raw_mode(about.st_mode), FileType::Symlink);

    Ok(())
  }

  #[test]
  fn a_staging_file_owned_by_somebody_else_is_left_alone() -> Result<(), Box<dyn Error>> {
    let here = somewhere("staging-collision")?;
    let at = here.join("live");
    let Ok(staged) = LocalFiles::run(beside(&at));

    LocalFiles::run(write_and_sync(&staged, b"somebody else's bytes"))?;

    assert!(matches!(
      LocalFiles::run(whole(&at, b"replacement")),
      Err(Unwritten::Making(..))
    ));

    let untouched = LocalFiles::run(read_bytes(&staged))?;
    let absent = LocalFiles::run(read_bytes(&at)).map_err(|fault| fault.kind());

    assert_eq!(untouched, b"somebody else's bytes");
    assert_eq!(absent, Err(std::io::ErrorKind::NotFound));

    Ok(())
  }

  #[test]
  fn a_relative_file_syncs_the_current_directory() -> Result<(), Unwritten> {
    LocalFiles::run(sync_parent_directory(Path::new("relative-file")))
  }

  #[test]
  fn a_file_keeps_its_mode_when_it_is_written_over() -> Result<(), Box<dyn Error>> {
    let here = somewhere("mode")?;
    let at = here.join("thing");

    LocalFiles::run(whole(&at, b"private"))?;
    chmod(&at, Mode::from_raw_mode(0o600))?;
    LocalFiles::run(whole(&at, b"still private"))?;

    let about = metadata(&at)?;
    let mode = about.st_mode & 0o777;

    assert_eq!(
      mode, 0o600,
      "writing a file over itself changed who may read it"
    );
    Ok(())
  }

  #[test]
  fn a_new_lock_record_is_private_and_closes_on_exec() -> Result<(), Box<dyn Error>> {
    let here = somewhere("lock-record")?;
    let at = here.join("picker.lock");
    let file = LocalFiles::run(filesystem::open_lock_record(
      &at,
      filesystem::LockRecord::CreateIfMissing,
    ))?;
    let about = metadata(&at)?;
    let flags = rustix::io::fcntl_getfd(&file)?;

    assert_eq!(about.st_mode & 0o077, 0);
    assert!(flags.contains(rustix::io::FdFlags::CLOEXEC));
    Ok(())
  }

  #[test]
  fn a_lock_record_read_stops_at_its_limit_or_at_eof() -> Result<(), Box<dyn Error>> {
    let here = somewhere("bounded-lock-record")?;
    let at = here.join("picker.lock");
    let opened = LocalFiles::run(filesystem::open_lock_record(
      &at,
      filesystem::LockRecord::CreateIfMissing,
    ))?;
    let mut file = &opened;

    filesystem::write_lock_record(format_args!("123 menu")).run(&mut file)?;
    let prefix = filesystem::read_lock_record::<3>().run(&mut file)?;
    let whole = filesystem::read_lock_record::<32>().run(&mut file)?;

    assert_eq!(prefix, "123");
    assert_eq!(whole, "123 menu");

    Ok(())
  }

  #[test]
  fn a_file_can_be_published_with_the_callers_mode() -> Result<(), Box<dyn Error>> {
    use std::os::unix::fs::PermissionsExt;

    let here = somewhere("supplied-mode")?;
    let at = here.join("program");

    LocalFiles::run(whole_with_permissions(
      &at,
      b"executable",
      std::fs::Permissions::from_mode(0o751),
    ))?;

    let about = metadata(&at)?;
    let contents = LocalFiles::run(read_bytes(&at))?;

    assert_eq!(about.st_mode & 0o777, 0o751);
    assert_eq!(contents, b"executable");

    Ok(())
  }

  #[test]
  #[cfg_attr(
    dylint_lib = "explicit057_no_unbounded_wait",
    expect(
      explicit057_no_unbounded_wait,
      reason = "two scoped workers perform fifty writes each to regular files in a local fixture; joining them is required before their borrowed buffers are released, and completion of filesystem I/O is the kernel's responsibility"
    )
  )]
  fn two_writers_at_once_each_leave_a_whole_file() -> Result<(), Box<dyn Error>> {
    let here = somewhere("two")?;
    let at = here.join("thing");
    let long = vec![b'a'; 1_048_576];
    let short = vec![b'b'; 1_024];

    LocalFiles::run(whole(&at, &short))?;

    std::thread::scope(|scope| {
      let one = scope.spawn(|| {
        for _ in 0..50 {
          LocalFiles::run(whole(&at, &long))?;
        }

        Ok::<(), Unwritten>(())
      });
      let two = scope.spawn(|| {
        for _ in 0..50 {
          LocalFiles::run(whole(&at, &short))?;
        }

        Ok::<(), Unwritten>(())
      });

      for _ in 0..100 {
        let held = LocalFiles::run(read_bytes(&at))?;

        assert!(
          held == long || held == short,
          "a write came back torn, {} bytes",
          held.len()
        );
      }

      let first = one.join().map_err(|_panicked| io::Error::from(Errno::IO))?;
      let second = two.join().map_err(|_panicked| io::Error::from(Errno::IO))?;

      first?;
      second?;

      Ok(())
    })
  }

  #[test]
  fn nothing_there_and_will_not_be_read_are_two_different_answers() -> Result<(), Box<dyn Error>>
  {
    let here = somewhere("held")?;
    let Ok(never) = LocalFiles::run(read(&here.join("never-written")));

    assert_eq!(never, Stored::Absent);

    let at = here.join("thing");

    LocalFiles::run(whole(&at, b"said"))?;

    let Ok(held) = LocalFiles::run(read(&at));

    assert_eq!(held, Stored::Text("said".to_string()));

    let Ok(directory) = LocalFiles::run(read(&here));
    let read_as = match directory {
      Stored::Failed(_) => "a fault",
      Stored::Text(_) => "text",
      Stored::Absent => "nothing",
    };

    assert_eq!(
      read_as, "a fault",
      "a directory read as something other than a fault"
    );

    Ok(())
  }

  #[test]
  fn folding_the_two_together_is_possible_and_has_to_be_said() {
    let Ok(said) = Stored::Text(String::from("x")).text();
    let Ok(nothing) = Stored::Absent.text();
    let Ok(unreadable) = Stored::Failed(String::from("boom")).text();

    assert_eq!(said, Some("x".to_string()));
    assert_eq!(nothing, None);
    assert_eq!(unreadable, None);
  }
}
