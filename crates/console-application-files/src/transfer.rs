//! Each selected item has its own persistent job. Publish a staged copy with
//! a no-replace rename. A conflicting destination always leaves the source alone.

use crate::paths::ChildName;
use console_operating_system_atomic_writes::{LocalFiles, filesystem, rename_without_overwriting};
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::Program;
use console_operating_system_temporary_directories::{LocalTemporaryDirectories, private_under};
use console_operating_system::program_runtime::background_job::queue::Entry;
use console_program_contract::background_job::{FileOperation, Work};
use std::io;
use std::path::Path;

pub fn perform(entry: &Entry) -> io::Result<()> {
  let (source, into, operation) = chosen(&entry.work)?;
  entry.verify()?;
  let destination = named(source, into)?;
  free(&destination)?;
  let placed = place(entry, source, into, &destination, operation)?;

  finish(entry, source, operation, placed)
}

fn chosen(work: &Work) -> io::Result<(&Path, &Path, &FileOperation)> {
  match work {
    Work::File {
      path,
      operation: operation @ (FileOperation::Copy { into } | FileOperation::Move { into }),
    } => Ok((Path::new(path), Path::new(into), operation)),
    Work::File {
      operation:
        FileOperation::ConvertFolder
        | FileOperation::RenderWallpaper
        | FileOperation::Extract { .. },
      ..
    }
    | Work::Artwork { .. }
    | Work::BuiltIn(console_program_contract::background_job::BuiltInJob::AnalyzeMusic)
    | Work::Download(console_program_contract::background_job::DownloadJob::Media { .. })
    | Work::BuiltIn(console_program_contract::background_job::BuiltInJob::ConvertMusic)
    | Work::BuiltIn(console_program_contract::background_job::BuiltInJob::DictationModel)
    | Work::BuiltIn(console_program_contract::background_job::BuiltInJob::DictationEngine)
    | Work::Download(console_program_contract::background_job::DownloadJob::Browser { .. })
    | Work::Install { .. } => Err(io::Error::from(io::ErrorKind::InvalidInput)),
  }
}

fn named(source: &Path, into: &Path) -> io::Result<std::path::PathBuf> {
  let name = source.file_name().ok_or(io::ErrorKind::InvalidInput)?;
  let child = ChildName::new(name).map_err(io::Error::other)?;

  Ok(into.join(child))
}

fn free(destination: &Path) -> io::Result<()> {
  match LocalFiles::run(filesystem::link_metadata(destination)) {
    Ok(_) => Err(io::Error::from(io::ErrorKind::AlreadyExists)),
    Err(fault) => missing(fault),
  }
}

fn missing(fault: io::Error) -> io::Result<()> {
  match fault.kind().cmp(&io::ErrorKind::NotFound) {
    std::cmp::Ordering::Equal => Ok(()),
    std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Err(fault),
  }
}

struct Transfer<'a> {
  entry: &'a Entry,
  source: &'a Path,
  into: &'a Path,
  destination: &'a Path,
}

enum Placed {
  Done,
  Copied,
}

enum Attempt {
  Done,
  Copy,
}

fn place(
  entry: &Entry,
  source: &Path,
  into: &Path,
  destination: &Path,
  operation: &FileOperation,
) -> io::Result<Placed> {
  let attempted = attempt(source, destination, operation)?;

  match attempted {
    Attempt::Done => Ok(Placed::Done),
    Attempt::Copy => {
      staged(Transfer {
        entry,
        source,
        into,
        destination,
      })?;

      Ok(Placed::Copied)
    }
  }
}

fn attempt(source: &Path, destination: &Path, operation: &FileOperation) -> io::Result<Attempt> {
  match operation {
    FileOperation::Move { .. } => renamed(source, destination),
    FileOperation::Copy { .. } => Ok(Attempt::Copy),
    FileOperation::Extract { .. }
    | FileOperation::ConvertFolder
    | FileOperation::RenderWallpaper => Err(io::Error::from(io::ErrorKind::InvalidInput)),
  }
}

fn renamed(source: &Path, destination: &Path) -> io::Result<Attempt> {
  match LocalFiles::run(rename_without_overwriting(source, destination)) {
    Ok(()) => Ok(Attempt::Done),
    Err(fault) => across(fault),
  }
}

fn across(fault: io::Error) -> io::Result<Attempt> {
  match fault.kind().cmp(&io::ErrorKind::CrossesDevices) {
    std::cmp::Ordering::Equal => Ok(Attempt::Copy),
    std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Err(fault),
  }
}

fn staged(transfer: Transfer<'_>) -> io::Result<()> {
  let owner = stage_dir(transfer.into)?;
  let staged_path = copy_item(transfer.source, &owner)?;
  transfer.entry.verify()?;
  publish_staged(&staged_path, transfer.destination)?;

  owner.remove()
}

fn stage_dir(into: &Path) -> io::Result<filesystem::TemporaryPath> {
  let stage =
    LocalTemporaryDirectories::run(private_under(into, "transfer")).map_err(io::Error::other)?;
  let Ok(owner) = filesystem::TemporaryPath::directory(stage, |_, fault| {
    console_core_logging::warn!("cleaning a transfer: {fault}")
  });

  Ok(owner)
}

fn copy_item(source: &Path, owner: &filesystem::TemporaryPath) -> io::Result<std::path::PathBuf> {
  let staged = owner.join("item");
  let Ok(mut copy) = Program::Cp.command();
  copy.args(["-aT", "--"]).arg(source).arg(&staged);
  let status =
    console_program_lifetime::Effect::run(console_program_lifetime::wait_for_exit(), &mut copy)?;
  copied(status)?;

  Ok(staged)
}

fn copied(status: std::process::ExitStatus) -> io::Result<()> {
  status
    .success()
    .then_some(())
    .ok_or_else(|| io::Error::other("copy failed"))
}

fn publish_staged(staged: &Path, destination: &Path) -> io::Result<()> {
  LocalFiles::run(rename_without_overwriting(staged, destination))?;
  LocalFiles::run(console_operating_system_atomic_writes::sync_parent_directory(
    destination,
  ))
  .map_err(io::Error::other)
}

fn finish(
  entry: &Entry,
  source: &Path,
  operation: &FileOperation,
  placed: Placed,
) -> io::Result<()> {
  match placed {
    Placed::Done => Ok(()),
    Placed::Copied => trash_if_moved(entry, source, operation),
  }
}

fn trash_if_moved(entry: &Entry, source: &Path, operation: &FileOperation) -> io::Result<()> {
  match operation {
    FileOperation::Move { .. } => {
      entry.verify()?;
      console_operating_system::gio::Gio::run(console_device_applications::service::trash(source))
    }
    FileOperation::Copy { .. } => Ok(()),
    FileOperation::Extract { .. }
    | FileOperation::ConvertFolder
    | FileOperation::RenderWallpaper => Err(io::Error::from(io::ErrorKind::InvalidInput)),
  }
}
