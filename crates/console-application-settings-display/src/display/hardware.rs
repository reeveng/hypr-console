//! Saved preferences for the native compositor. Each edit reloads the file
//! under a nonblocking lock and replaces only the selected hardware settings.

pub use console_compositor::hardware::{
  ADAPTIVE_SYNC, HARDWARE, HDR, Hardware, HardwareSchema, MAX_FILE_BYTES, VirtualOutput,
};
use console_core_display_modes::{DynamicRange, SyncMode};
use console_core_schema::Schema;
use console_device_locations::{Base, LocalPlaces};
use console_operating_system_atomic_writes::{
  Effect, LocalFiles, Reader, filesystem, read_bounded_bytes, run_shared, whole_with_permissions,
  whole_without_overwriting,
};
use std::io;
use std::path::{Path, PathBuf};

pub const FILE: &str = "compositor.json";

pub enum Change {
  Sync(String, SyncMode),
  Hdr(String, DynamicRange),
  Mirror(String, Option<String>),
  Route(String, String),
  Disable(String),
  Automatic(String),
  AddCard(u8),
  RemoveCard(u8),
  Replace(Hardware),
  Headless(Hardware),
}

impl Change {
  pub fn apply(self, current: &Hardware) -> io::Result<Hardware> {
    let mut next = current.clone();
    match self {
      Self::Sync(output, sync) => {
        let Ok(signal) = next.signal_mut(output);
        signal.adaptive_sync = sync;
      }
      Self::Hdr(output, range) => {
        let Ok(signal) = next.signal_mut(output);
        signal.hdr = range;
      }
      Self::Mirror(output, source) => {
        let Ok(()) = next.set_mirror(output, source);
      }
      Self::Route(device, output) => {
        let _previous = next.touchscreens.insert(device, Some(output));
      }
      Self::Disable(device) => {
        let _previous = next.touchscreens.insert(device, None);
      }
      Self::Automatic(device) => {
        let _previous = next.touchscreens.remove(&device);
      }
      Self::AddCard(card) => next.additional_drm_cards.push(card),
      Self::RemoveCard(card) => next.additional_drm_cards.retain(|number| *number != card),
      Self::Replace(hardware) => match hardware.virtual_outputs.as_slice() {
        [] => next = hardware,
        [_, ..] => {
          return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "virtual outputs require the headless command and a compositor running with --headless",
          ));
        }
      },
      Self::Headless(hardware) => next = hardware,
    }
    HARDWARE.check(&next)?;
    Ok(next)
  }
}

pub fn directory() -> io::Result<PathBuf> {
  let Ok(folder) = LocalPlaces::run(Base::Configuration.ours());
  folder.ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no user configuration directory"))
}

fn document<Files: Reader + filesystem::FileSystem>(
  path: &Path,
  files: &mut Files,
) -> io::Result<Option<(Vec<u8>, std::fs::Permissions)>> {
  let attributes = match filesystem::link_metadata(path).run(files) {
    Ok(attributes) => attributes,
    Err(fault) if fault.kind() == io::ErrorKind::NotFound => return Ok(None),
    Err(fault) => return Err(fault),
  };
  match attributes.is_file() {
    true => {
      let bytes = read_bounded_bytes(path, MAX_FILE_BYTES).run(files)?;
      Ok(Some((bytes, attributes.permissions())))
    }
    false => Err(io::Error::new(
      io::ErrorKind::InvalidInput,
      "compositor.json must be a regular file",
    )),
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn read<Files: Reader + filesystem::FileSystem>(
  directory: &Path,
) -> impl Effect<Hardware, io::Error, Files> {
  move |files: &mut Files| match document(&directory.join(FILE), files)? {
    Some((bytes, _)) => Hardware::extract(&bytes),
    None => Ok(Hardware::default()),
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn save(directory: &Path, change: Change) -> impl Effect<(), io::Error, LocalFiles> {
  move |files: &mut LocalFiles| {
    filesystem::create_private_folders(directory).run(files)?;
    let guard = filesystem::open_nonblocking_lock_file(&directory.join("compositor.json.lock"))
      .run(files)?;
    run_shared(filesystem::try_lock(), &guard).map_err(io::Error::from)?;
    let path = directory.join(FILE);
    let source = document(&path, files)?;
    let original = match &source {
      Some((bytes, _)) => bytes.as_slice(),
      None => br#"{"version":1}"#,
    };
    let current = Hardware::extract(original)?;
    let next = change.apply(&current)?;
    match next == current {
      true => return Ok(()),
      false => {}
    }
    let bytes = next.merge_into(original)?;
    match source {
      Some((_, permissions)) => whole_with_permissions(&path, &bytes, permissions).run(files),
      None => whole_without_overwriting(&path, &bytes).run(files),
    }
    .map_err(io::Error::other)
  }
}
