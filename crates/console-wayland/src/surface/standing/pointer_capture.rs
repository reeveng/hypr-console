//! Relay pointer capture for a surface that hosts a nested desktop.

use super::{Bound, SeatEvent};
use crate::client::{EventResult, HandleEvent, QueueEvents, delegate_dispatch};
use console_core_never::Never;
use wayland_client::globals::{BindError, GlobalList};
use wayland_client::protocol::{wl_pointer::WlPointer, wl_surface::WlSurface};
use wayland_client::{QueueHandle, delegate_noop};
use wayland_protocols::wp::pointer_constraints::zv1::client::{
  zwp_confined_pointer_v1, zwp_locked_pointer_v1, zwp_pointer_constraints_v1,
};
use zwp_confined_pointer_v1::ZwpConfinedPointerV1;
use zwp_locked_pointer_v1::ZwpLockedPointerV1;
use zwp_pointer_constraints_v1::{Lifetime, ZwpPointerConstraintsV1};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PointerCapture {
  Free,
  Locked,
  Confined,
}

enum Request {
  Lock(ZwpLockedPointerV1),
  Confine(ZwpConfinedPointerV1),
}

pub(super) enum Release {
  Ended,
  Inactive,
}

pub(super) struct Capture {
  manager: ZwpPointerConstraintsV1,
  requested: Option<Request>,
}

impl Capture {
  pub(super) fn listen(
    globals: &GlobalList,
    hand: &QueueHandle<Bound>,
  ) -> Result<Option<Self>, Never> {
    Ok(match globals.bind(hand, 1..=1, ()) {
      Ok(manager) => Some(Self {
        manager,
        requested: None,
      }),
      Err(BindError::NotPresent | BindError::UnsupportedVersion) => None,
    })
  }

  pub(super) fn release(&mut self) -> Result<Release, Never> {
    Self::destroy(self.requested.take())
  }

  fn release_matching(&mut self, owns: impl FnOnce(&Request) -> bool) -> Result<Release, Never> {
    Self::destroy(self.requested.take_if(|request| owns(request)))
  }

  fn destroy(request: Option<Request>) -> Result<Release, Never> {
    match request {
      Some(Request::Lock(locked)) => locked.destroy(),
      Some(Request::Confine(confined)) => confined.destroy(),
      None => return Ok(Release::Inactive),
    }

    Ok(Release::Ended)
  }

  pub(super) fn update(
    &mut self,
    capture: PointerCapture,
    surface: &WlSurface,
    pointer: &WlPointer,
    hand: &QueueHandle<Bound>,
  ) -> Result<(), Never> {
    match (&self.requested, capture) {
      (Some(Request::Lock(_)), PointerCapture::Locked)
      | (Some(Request::Confine(_)), PointerCapture::Confined)
      | (None, PointerCapture::Free) => return Ok(()),
      _ => {}
    }

    let Ok(_previous) = self.release();
    self.requested = match capture {
      PointerCapture::Locked => Some(Request::Lock(self.manager.lock_pointer(
        surface,
        pointer,
        None,
        Lifetime::Persistent,
        hand,
        (),
      ))),
      PointerCapture::Confined => Some(Request::Confine(self.manager.confine_pointer(
        surface,
        pointer,
        None,
        Lifetime::Persistent,
        hand,
        (),
      ))),
      PointerCapture::Free => None,
    };

    Ok(())
  }
}

impl Bound {
  pub(super) fn capture_released(&mut self, release: Release) -> Result<(), Never> {
    match (release, &mut self.seat_events) {
      (Release::Ended, Some(events)) => events.push(SeatEvent::PointerCaptureEnded),
      (Release::Inactive, _) | (Release::Ended, None) => {}
    }

    Ok(())
  }
}

delegate_noop!(Bound: ignore ZwpPointerConstraintsV1);

delegate_dispatch!(Bound: [ZwpLockedPointerV1: ()] => QueueEvents);

impl HandleEvent<ZwpLockedPointerV1, ()> for Bound {
  fn event(
    bound: &mut Self,
    locked: &ZwpLockedPointerV1,
    event: zwp_locked_pointer_v1::Event,
    _: &(),
    _: &QueueHandle<Self>,
  ) -> EventResult {
    let released = match (event.opcode(), bound.pointer.capture.as_mut()) {
      (zwp_locked_pointer_v1::EVT_UNLOCKED_OPCODE, Some(capture)) => {
        let Ok(released) = capture.release_matching(
          |request| matches!(request, Request::Lock(resource) if resource == locked),
        );

        released
      }
      (_, _) => Release::Inactive,
    };
    let Ok(()) = bound.capture_released(released);

    Ok(())
  }
}

delegate_dispatch!(Bound: [ZwpConfinedPointerV1: ()] => QueueEvents);

impl HandleEvent<ZwpConfinedPointerV1, ()> for Bound {
  fn event(
    bound: &mut Self,
    confined: &ZwpConfinedPointerV1,
    event: zwp_confined_pointer_v1::Event,
    _: &(),
    _: &QueueHandle<Self>,
  ) -> EventResult {
    let released = match (event.opcode(), bound.pointer.capture.as_mut()) {
      (zwp_confined_pointer_v1::EVT_UNCONFINED_OPCODE, Some(capture)) => {
        let Ok(released) = capture.release_matching(
          |request| matches!(request, Request::Confine(resource) if resource == confined),
        );

        released
      }
      (_, _) => Release::Inactive,
    };
    let Ok(()) = bound.capture_released(released);

    Ok(())
  }
}
