//! DRM syncobj timelines belong to a render node. They remain valid when
//! the display master is dropped on a seat change or a connector reprobe.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply};
use console_operating_system_files_local::transactions::open_read_write;
use drm::control::{Device, syncobj};
use drm::node::{DrmNode, NodeType};
use rustix::time::{ClockId, clock_gettime};
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};

pub struct Timelines(OwnedFd);

impl AsFd for Timelines {
  fn as_fd(&self) -> BorrowedFd<'_> {
    self.0.as_fd()
  }
}

impl drm::Device for Timelines {}

impl Device for Timelines {}

pub struct Timeline {
  device: Timelines,
  handle: syncobj::Handle,
}

impl Timelines {
  pub fn open(card: impl AsFd) -> io::Result<Self> {
    let node = DrmNode::from_file(card).map_err(io::Error::other)?;
    let file = Self::open_file(node)?;
    let device = Self(OwnedFd::from(file));
    let supported =
      drm::Device::get_driver_capability(&device, drm::DriverCapability::TimelineSyncObj)?;

    match supported {
      0 => Err(io::Error::from(io::ErrorKind::Unsupported)),
      _ => Ok(device),
    }
  }

  fn open_file(node: DrmNode) -> io::Result<std::fs::File> {
    let path = node
      .dev_path_with_type(NodeType::Render)
      .ok_or_else(|| io::Error::other("no DRM render node"))?;
    let file = open_read_write(&path)?;
    Ok(file)
  }

  pub fn import(&self, fd: BorrowedFd<'_>) -> io::Result<Timeline> {
    let render_node = self.0.try_clone()?;
    let device = Self(render_node);
    let handle = device.fd_to_syncobj(fd, false)?;

    Ok(Timeline { device, handle })
  }
}

impl Timeline {
  pub fn wait(&self, point: u64) -> io::Result<()> {
    let now = clock_gettime(ClockId::Monotonic);
    let deadline = now
      .tv_sec
      .within_limits_multiply(1_000_000_000)
      .within_limits_add(now.tv_nsec)
      .within_limits_add(100_000_000);
    let _ready =
      self
        .device
        .syncobj_timeline_wait(&[self.handle], &[point], deadline, true, true, false)?;
    Ok(())
  }

  pub fn signal(&self, point: u64) -> io::Result<()> {
    self
      .device
      .syncobj_timeline_signal(&[self.handle], &[point])
  }
}

impl Drop for Timeline {
  fn drop(&mut self) {
    match self.device.destroy_syncobj(self.handle) {
      Ok(()) => {}
      Err(fault) => {
        console_core_logging::warn!("could not destroy synchronization object: {fault}")
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_places::{LocalPlaces, Locations};
  use console_operating_system_files_local::open_read_only;
  use std::path::Path;

  #[test]
  #[ignore = "requires a DRM render node in CONSOLE_TEST_RENDER_NODE"]
  fn a_timeline_survives_export_import_and_release() -> io::Result<()> {
    let Ok(configured) = LocalPlaces.variable("CONSOLE_TEST_RENDER_NODE");
    let path = configured.ok_or(io::ErrorKind::NotFound)?;
    let file = open_read_only(Path::new(&path))?;
    let device = Timelines::open(file)?;
    let render_node = device.0.try_clone()?;
    let handle = device.create_syncobj(false)?;
    let original = Timeline {
      device: Timelines(render_node),
      handle,
    };
    let fd = device.syncobj_to_fd(original.handle, false)?;
    let imported = device.import(fd.as_fd())?;
    drop(device);
    check_imported(&original, &imported)
  }

  #[cfg(test)]
  fn check_imported(original: &Timeline, imported: &Timeline) -> io::Result<()> {
    original.signal(7)?;
    imported.wait(7)?;
    imported.signal(9)?;
    original.wait(9)
  }
}
