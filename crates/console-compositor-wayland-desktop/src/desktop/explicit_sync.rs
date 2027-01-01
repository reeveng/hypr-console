//! Bind synchronization objects to live surfaces and import timelines on the active device.

use super::{Desktop, Presence};
use crate::protocol::{HandleRequest, RequestContext};
use console_compositor_wayland_buffers::synchronization::PointKind;
pub(super) use console_compositor_wayland_buffers::synchronization::{
  Release, SyncError, Synchronization,
};
use console_core_never::Never;
use console_operating_system::kms::{Timeline, Timelines};
use console_operating_system::wayland::protocols::wp::linux_drm_syncobj::v1::server::{
  wp_linux_drm_syncobj_manager_v1::{self, WpLinuxDrmSyncobjManagerV1},
  wp_linux_drm_syncobj_surface_v1::{self, WpLinuxDrmSyncobjSurfaceV1},
  wp_linux_drm_syncobj_timeline_v1::{self, WpLinuxDrmSyncobjTimelineV1},
};
use console_operating_system::wayland::server::backend::ObjectId;
use console_operating_system::wayland::server::{DisplayHandle, Resource};
use std::os::fd::AsFd;

pub fn register(
  desktop: &mut Desktop,
  display: &DisplayHandle,
  device: Timelines,
) -> Result<(), Never> {
  desktop.timelines = Some(device);
  let _global = display.create_global::<Desktop, WpLinuxDrmSyncobjManagerV1, _>(1, ());

  Ok(())
}

impl crate::protocol::SimpleGlobal for WpLinuxDrmSyncobjManagerV1 {}

impl HandleRequest<WpLinuxDrmSyncobjManagerV1, ()> for Desktop {
  fn request(
    desktop: &mut Self,
    wire: &WpLinuxDrmSyncobjManagerV1,
    request: wp_linux_drm_syncobj_manager_v1::Request,
    _: &(),
    RequestContext { init: data, .. }: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use wp_linux_drm_syncobj_manager_v1::{
      REQ_DESTROY_SINCE, REQ_GET_SURFACE_SINCE, REQ_IMPORT_TIMELINE_SINCE, Request,
    };

    match (wire.version(), request) {
      (REQ_IMPORT_TIMELINE_SINCE.., Request::ImportTimeline { id, fd }) => {
        let device = match &desktop.timelines {
          Some(device) => device,
          None => {
            wire.post_error(
              wp_linux_drm_syncobj_manager_v1::Error::InvalidTimeline,
              "DRM render node unavailable",
            );
            return Ok(());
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
              let Ok(sync) = Synchronization::new(data.init(id, surface.id()));
              slot.explicit_sync = Some(sync);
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

    Ok(())
  }
}

impl HandleRequest<WpLinuxDrmSyncobjTimelineV1, Timeline> for Desktop {
  fn request(
    _: &mut Self,
    _: &WpLinuxDrmSyncobjTimelineV1,
    _: wp_linux_drm_syncobj_timeline_v1::Request,
    _: &Timeline,
    _: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    Ok(())
  }
}

impl HandleRequest<WpLinuxDrmSyncobjSurfaceV1, ObjectId> for Desktop {
  fn request(
    desktop: &mut Self,
    wire: &WpLinuxDrmSyncobjSurfaceV1,
    request: wp_linux_drm_syncobj_surface_v1::Request,
    id: &ObjectId,
    _: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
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

        return Ok(());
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
      (_, _) => return Ok(()),
    };
    let pending = match found.and_then(|surface| surface.explicit_sync.as_mut()) {
      Some(pending) => pending,
      None => {
        wire.post_error(
          wp_linux_drm_syncobj_surface_v1::Error::NoSurface,
          "surface destroyed",
        );
        return Ok(());
      }
    };
    pending.set(kind, resource, hi, lo)
  }
}
