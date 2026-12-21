//! Consume acquire and release points once per surface commit. A release
//! stays with the client buffer until scanout or the snapshot reader retires it.

use super::{Attachment, Desktop, Presence};
use console_core_computer_concepts::Equality;
use console_core_never::Never;
use console_operating_system_linux::kms::{Timeline, Timelines};
use console_wayland::protocols::wp::linux_drm_syncobj::v1::server::{
  wp_linux_drm_syncobj_manager_v1::{self, WpLinuxDrmSyncobjManagerV1},
  wp_linux_drm_syncobj_surface_v1::{self, WpLinuxDrmSyncobjSurfaceV1},
  wp_linux_drm_syncobj_timeline_v1::{self, WpLinuxDrmSyncobjTimelineV1},
};
use console_wayland::server::backend::ObjectId;
use console_wayland::server::{
  Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
};
use std::cmp::Ordering;
use std::io;
use std::os::fd::AsFd;

pub(crate) fn register(
  desktop: &mut Desktop,
  display: &DisplayHandle,
  device: Timelines,
) -> Result<(), Never> {
  desktop.timelines = Some(device);
  let _global = display.create_global::<Desktop, WpLinuxDrmSyncobjManagerV1, _>(1, ());

  Ok(())
}

pub(super) struct Synchronization {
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

pub(crate) struct Release(Point);

pub(super) enum SyncError {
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
  pub(super) fn acquire(&mut self, pending: &Attachment) -> Result<Option<Release>, SyncError> {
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
        match crate::graphics_buffers::size(buffer) {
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

impl GlobalDispatch<WpLinuxDrmSyncobjManagerV1, ()> for Desktop {
  fn bind(
    _: &mut Self,
    _: &DisplayHandle,
    _: &Client,
    id: New<WpLinuxDrmSyncobjManagerV1>,
    _: &(),
    data: &mut DataInit<'_, Self>,
  ) {
    let _wire = data.init(id, ());
  }
}

impl Dispatch<WpLinuxDrmSyncobjManagerV1, ()> for Desktop {
  fn request(
    desktop: &mut Self,
    _: &Client,
    wire: &WpLinuxDrmSyncobjManagerV1,
    request: wp_linux_drm_syncobj_manager_v1::Request,
    _: &(),
    _: &DisplayHandle,
    data: &mut DataInit<'_, Self>,
  ) {
    use wp_linux_drm_syncobj_manager_v1::{
      REQ_DESTROY_SINCE, REQ_GET_SURFACE_SINCE, REQ_IMPORT_TIMELINE_SINCE, Request,
    };

    match (wire.version(), request) {
      (REQ_IMPORT_TIMELINE_SINCE.., Request::ImportTimeline { id, fd }) => {
        let device = match &desktop.timelines {
          Some(device) => device,
          None => {
            return wire.post_error(
              wp_linux_drm_syncobj_manager_v1::Error::InvalidTimeline,
              "DRM render node unavailable",
            );
          }
        };

        match device.import(fd.as_fd()) {
          Ok(timeline) => {
            let _wire = data.init(id, timeline);
          }
          Err(fault) => wire.post_error(
            wp_linux_drm_syncobj_manager_v1::Error::InvalidTimeline,
            fault.to_string(),
          ),
        }
      }
      (REQ_GET_SURFACE_SINCE.., Request::GetSurface { id, surface }) => {
        let Ok(found) = desktop.surface_mut(&surface.id());

        match found {
          Some(slot) => match Presence::from(slot.explicit_sync.is_some()) {
            Presence::Present => wire.post_error(
              wp_linux_drm_syncobj_manager_v1::Error::SurfaceExists,
              "duplicate synchronization",
            ),
            Presence::Absent => {
              slot.explicit_sync = Some(Synchronization {
                wire: data.init(id, surface.id()),
                acquire: None,
                release: None,
              })
            }
          },
          None => wire.post_error(
            wp_linux_drm_syncobj_manager_v1::Error::SurfaceExists,
            "unknown surface",
          ),
        }
      }
      (REQ_DESTROY_SINCE.., Request::Destroy) => {}
      (_, _) => {}
    }
  }
}

impl Dispatch<WpLinuxDrmSyncobjTimelineV1, Timeline> for Desktop {
  fn request(
    _: &mut Self,
    _: &Client,
    _: &WpLinuxDrmSyncobjTimelineV1,
    _: wp_linux_drm_syncobj_timeline_v1::Request,
    _: &Timeline,
    _: &DisplayHandle,
    _: &mut DataInit<'_, Self>,
  ) {
  }
}

impl Dispatch<WpLinuxDrmSyncobjSurfaceV1, ObjectId> for Desktop {
  fn request(
    desktop: &mut Self,
    _: &Client,
    wire: &WpLinuxDrmSyncobjSurfaceV1,
    request: wp_linux_drm_syncobj_surface_v1::Request,
    id: &ObjectId,
    _: &DisplayHandle,
    _: &mut DataInit<'_, Self>,
  ) {
    use wp_linux_drm_syncobj_surface_v1::{
      REQ_DESTROY_SINCE, REQ_SET_ACQUIRE_POINT_SINCE, REQ_SET_RELEASE_POINT_SINCE, Request,
    };

    let Ok(found) = desktop.surface_mut(id);
    let (kind, resource, hi, lo) = match (wire.version(), request) {
      (REQ_DESTROY_SINCE.., Request::Destroy) => {
        match found {
          Some(surface) => surface.explicit_sync = None,
          None => {}
        }

        return;
      }
      (
        REQ_SET_ACQUIRE_POINT_SINCE..,
        Request::SetAcquirePoint {
          timeline,
          point_hi,
          point_lo,
        },
      ) => (PointKind::Acquire, timeline, point_hi, point_lo),
      (
        REQ_SET_RELEASE_POINT_SINCE..,
        Request::SetReleasePoint {
          timeline,
          point_hi,
          point_lo,
        },
      ) => (PointKind::Release, timeline, point_hi, point_lo),
      (_, _) => return,
    };
    let pending = match found.and_then(|surface| surface.explicit_sync.as_mut()) {
      Some(pending) => pending,
      None => {
        return wire.post_error(
          wp_linux_drm_syncobj_surface_v1::Error::NoSurface,
          "surface destroyed",
        );
      }
    };
    let target = match kind {
      PointKind::Acquire => &mut pending.acquire,
      PointKind::Release => &mut pending.release,
    };

    match Presence::from(resource.data::<Timeline>().is_some()) {
      Presence::Present => {
        *target = Some(Point {
          resource,
          value: u64::from(hi).wrapping_shl(32) | u64::from(lo),
        })
      }
      Presence::Absent => wire.post_error(
        wp_linux_drm_syncobj_surface_v1::Error::NoSurface,
        "invalid synchronization object",
      ),
    }
  }
}

enum PointKind {
  Acquire,
  Release,
}
