//! Consume timeline points once per commit. The final reader signals release.
use crate::Attachment;
use console_core_computer_concepts::Equality;
use console_core_never::Never;
use console_operating_system::kms::Timeline;
use console_operating_system::wayland::protocols::wp::linux_drm_syncobj::v1::server::{
  wp_linux_drm_syncobj_surface_v1::{self, WpLinuxDrmSyncobjSurfaceV1},
  wp_linux_drm_syncobj_timeline_v1::WpLinuxDrmSyncobjTimelineV1,
};
use console_operating_system::wayland::server::Resource;
use std::cmp::Ordering;
use std::io;

pub struct Synchronization {
  wire: WpLinuxDrmSyncobjSurfaceV1,
  acquire: Option<Point>,
  release: Option<Point>,
}

struct Point {
  resource: WpLinuxDrmSyncobjTimelineV1,
  value: u64,
}

impl Point {
  fn timeline(&self) -> io::Result<&Timeline> {
    self
      .resource
      .data::<Timeline>()
      .ok_or(io::Error::from(io::ErrorKind::InvalidData))
  }
}

pub struct Release(Point);

pub enum SyncError {
  Protocol,
  Wait(io::Error),
}

impl Drop for Release {
  fn drop(&mut self) {
    let signaled = self
      .0
      .timeline()
      .and_then(|timeline| timeline.signal(self.0.value));

    match signaled {
      Ok(()) => {}
      Err(fault) => console_core_logging::warn!("could not signal release point: {fault}"),
    }
  }
}

impl Synchronization {
  pub fn new(wire: WpLinuxDrmSyncobjSurfaceV1) -> Result<Self, Never> {
    Ok(Self {
      wire,
      acquire: None,
      release: None,
    })
  }

  pub fn set(
    &mut self,
    kind: PointKind,
    resource: WpLinuxDrmSyncobjTimelineV1,
    hi: u32,
    lo: u32,
  ) -> Result<(), Never> {
    let target = match kind {
      PointKind::Acquire => &mut self.acquire,
      PointKind::Release => &mut self.release,
    };

    match resource.data::<Timeline>() {
      Some(_) => {
        *target = Some(Point {
          resource,
          value: u64::from(hi).wrapping_shl(32) | u64::from(lo),
        })
      }
      None => self.wire.post_error(
        wp_linux_drm_syncobj_surface_v1::Error::NoSurface,
        "invalid synchronization object",
      ),
    }

    Ok(())
  }

  pub fn acquire(&mut self, pending: &Attachment) -> Result<Option<Release>, SyncError> {
    use wp_linux_drm_syncobj_surface_v1::Error;
    let (acquire, release) = match (pending, self.acquire.take(), self.release.take()) {
      (Attachment::Unchanged | Attachment::Detach, None, None) => return Ok(None),
      (Attachment::Unchanged | Attachment::Detach, _, _) => {
        return self.reject(Error::NoBuffer, "sync points without an attached buffer");
      }
      (Attachment::Buffer(_), None, _) => {
        return self.reject(Error::NoAcquirePoint, "missing acquire point");
      }
      (Attachment::Buffer(_), Some(_), None) => {
        return self.reject(Error::NoReleasePoint, "missing release point");
      }
      (Attachment::Buffer(buffer), Some(acquire), Some(release)) => {
        match crate::graphics::size(buffer) {
          Ok(Some(_)) => (acquire, release),
          Ok(None) => return self.reject(Error::UnsupportedBuffer, "expected a DMA buffer"),
        }
      }
    };
    let same_timeline = Equality::from(acquire.resource == release.resource);

    match (same_timeline, acquire.value.cmp(&release.value)) {
      (Equality::Equal, Ordering::Equal | Ordering::Greater) => {
        return self.reject(Error::ConflictingPoints, "release must follow acquire");
      }
      (Equality::Equal, Ordering::Less) | (Equality::Unequal, _) => {}
    }

    let release_token = Release(release);
    let ready = acquire
      .timeline()
      .and_then(|timeline| timeline.wait(acquire.value));

    match ready {
      Ok(()) => Ok(Some(release_token)),
      Err(fault) => Err(SyncError::Wait(fault)),
    }
  }

  fn reject(
    &self,
    error: wp_linux_drm_syncobj_surface_v1::Error,
    message: &'static str,
  ) -> Result<Option<Release>, SyncError> {
    self.wire.post_error(error, message);
    Err(SyncError::Protocol)
  }
}

pub enum PointKind {
  Acquire,
  Release,
}
