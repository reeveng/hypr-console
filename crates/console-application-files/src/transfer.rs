//! Each selected item has its own persistent job. Publish a staged copy with
//! a no-replace rename. A conflicting destination always leaves the source alone.

use crate::paths::ChildName;
use console_core_atomic_writes::{LocalFiles, filesystem, rename_without_overwriting};
use console_core_external_programs::Program;
use console_core_temporary_directories::{LocalTemporaryDirectories, private_under};
use console_operating_system_linux::program_runtime::background_job::queue::Entry;
use console_program_contract::background_job::{FileOperation, Work};
use std::io;
use std::path::Path;

pub fn perform(entry: &Entry) -> io::Result<()> {
  let (source, into, operation) = match &entry.work {
    Work::File {
      path,
      operation: operation @ (FileOperation::Copy { into } | FileOperation::Move { into }),
    } => (Path::new(path), Path::new(into), operation),
    Work::File {
      operation:
        FileOperation::ConvertFolder
        | FileOperation::RenderWallpaper
        | FileOperation::Extract { .. },
      ..
    }
    | Work::Artwork { .. }
    | Work::AnalyzeMusic
    | Work::Download { .. }
    | Work::ConvertMusic
    | Work::DictationModel
    | Work::DictationEngine
    | Work::BrowserDownload { .. }
    | Work::Install { .. } => return Err(io::Error::from(io::ErrorKind::InvalidInput)),
  };
  entry.verify()?;
  let name = source.file_name().ok_or(io::ErrorKind::InvalidInput)?;
  let child = ChildName::new(name).map_err(io::Error::other)?;
  let destination = into.join(child);

  match LocalFiles::run(filesystem::link_metadata(&destination)) {
    Ok(_) => return Err(io::Error::from(io::ErrorKind::AlreadyExists)),
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
      std::cmp::Ordering::Equal => {}
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => return Err(fault),
    },
  }

  match operation {
    FileOperation::Move { .. } => {
      match LocalFiles::run(rename_without_overwriting(source, &destination)) {
        Ok(()) => return Ok(()),
        Err(fault) => match fault.kind().cmp(&io::ErrorKind::CrossesDevices) {
          std::cmp::Ordering::Equal => {}
          std::cmp::Ordering::Less | std::cmp::Ordering::Greater => return Err(fault),
        },
      }
    }
    FileOperation::Copy { .. } => {}
    FileOperation::Extract { .. }
    | FileOperation::ConvertFolder
    | FileOperation::RenderWallpaper => return Err(io::Error::from(io::ErrorKind::InvalidInput)),
  }

  let stage =
    LocalTemporaryDirectories::run(private_under(into, "transfer")).map_err(io::Error::other)?;
  let Ok(owner) = filesystem::TemporaryPath::directory(stage, |_, fault| {
    console_core_logging::warn!("cleaning a transfer: {fault}")
  });
  let staged = owner.join("item");
  let Ok(mut copy) = Program::Cp.command();
  copy.args(["-aT", "--"]).arg(source).arg(&staged);
  let status =
    console_program_lifetime::Effect::run(console_program_lifetime::wait_for_exit(), &mut copy)?;
  status
    .success()
    .then_some(())
    .ok_or_else(|| io::Error::other("copy failed"))?;
  entry.verify()?;
  LocalFiles::run(rename_without_overwriting(&staged, &destination))?;
  LocalFiles::run(console_core_atomic_writes::sync_parent_directory(
    &destination,
  ))
  .map_err(io::Error::other)?;

  match operation {
    FileOperation::Move { .. } => {
      entry.verify()?;
      console_operating_system_linux::gio::Gio::run(console_applications::service::trash(
        source,
      ))?;
    }
    FileOperation::Copy { .. } => {}
    FileOperation::Extract { .. }
    | FileOperation::ConvertFolder
    | FileOperation::RenderWallpaper => return Err(io::Error::from(io::ErrorKind::InvalidInput)),
  }

  owner.remove()
}
