//! Deliver touch sequences to the Wayland resources that saw each down.

use super::{EventStamp, Seat};
use crate::desktop::Desktop;
use crate::protocol::{HandleRequest, RequestContext};
use console_compositor_core::input::TouchId;
use console_core_arithmetic::WithinLimitsAdd;
use console_core_computer_concepts::Equality;
use console_core_geometry::Point;
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_operating_system::wayland::server::Resource;
use console_operating_system::wayland::server::backend::{ClientId, ObjectId};
use console_operating_system::wayland::server::protocol::{
  wl_surface::WlSurface,
  wl_touch::{self, WlTouch},
};
use std::collections::{BTreeMap, HashSet};

struct Contact {
  id: i32,
  root: ObjectId,
  surface: ObjectId,
  resources: Vec<WlTouch>,
}

pub enum Cancel<'a, Surface = ObjectId> {
  All,
  Device(u64),
  Surface(&'a Surface),
}

impl<Surface: Eq> Cancel<'_, Surface> {
  fn targets(&self, id: TouchId, surface: &Surface, root: &Surface) -> Result<Equality, Never> {
    Ok(match self {
      Self::All => Equality::Equal,
      Self::Device(device) => Equality::from(id.device == *device),
      Self::Surface(destroyed) => Equality::from([&surface, &root].contains(&&(*destroyed))),
    })
  }
}

#[cfg(kani)]
#[path = "../../proofs/touch_routing.rs"]
mod laws;

#[derive(Default)]
pub(super) struct Touches {
  resources: Vec<WlTouch>,
  active: BTreeMap<TouchId, Contact>,
  frame: HashSet<WlTouch>,
  last_id: i32,
}

impl Touches {
  pub(super) fn touch_down(
    &mut self,
    contact: TouchId,
    surface: &WlSurface,
    root: ObjectId,
    at: Point<f64>,
    EventStamp { time, serial }: EventStamp,
  ) -> Result<Option<ObjectId>, Never> {
    let target = surface.id();
    let resources: Vec<_> = self
      .resources
      .iter()
      .reject(|wire| !wire.is_alive())
      .reject(|wire| !wire.id().same_client_as(&target))
      .cloned()
      .collect();

    match (self.active.get(&contact), resources.as_slice()) {
      (None, [_, ..]) => {}
      (Some(_), _) | (None, []) => return Ok(None),
    }

    let Ok(free) = self.next_id();
    let id = match free {
      Some(free_id) => free_id,
      None => return Ok(None),
    };
    self.last_id = id;

    for wire in &resources {
      wire.down(serial, time, surface, id, at.x, at.y);
    }

    self.frame.extend(resources.iter().cloned());
    let _previous = self.active.insert(
      contact,
      Contact {
        id,
        surface: target.clone(),
        root,
        resources,
      },
    );

    Ok(Some(target))
  }

  fn next_id(&self) -> Result<Option<i32>, Never> {
    let first = self.last_id.wrapping_add(1);
    let collision = Equality::from(self.active.values().any(|contact| contact.id == first));

    Ok(match collision {
      Equality::Equal => {
        let used: HashSet<_> = self.active.values().map(|contact| contact.id).collect();
        let mut candidates = (first..=i32::MAX)
          .chain(i32::MIN..first)
          .take(used.len().within_limits_add(1));

        candidates.find(|id| !used.contains(id))
      }
      Equality::Unequal => Some(first),
    })
  }

  pub(super) fn target(&self, id: TouchId) -> Result<Option<&ObjectId>, Never> {
    Ok(self.active.get(&id).map(|contact| &contact.surface))
  }

  pub(super) fn motion(&mut self, id: TouchId, at: Point<f64>, time: u32) -> Result<(), Never> {
    match self.active.get(&id) {
      Some(contact) => {
        for wire in &contact.resources {
          wire.motion(time, contact.id, at.x, at.y);
        }

        self.frame.extend(contact.resources.iter().cloned());
      }
      ::core::option::Option::None => {}
    }

    Ok(())
  }

  pub(super) fn up(
    &mut self,
    id: TouchId,
    EventStamp { time, serial }: EventStamp,
  ) -> Result<(), Never> {
    match self.active.remove(&id) {
      Some(contact) => {
        for wire in &contact.resources {
          wire.up(serial, time, contact.id);
        }

        self.frame.extend(contact.resources);
      }
      ::core::option::Option::None => {}
    }

    Ok(())
  }

  pub(super) fn frame(&mut self) -> Result<(), Never> {
    #[allow(
      clippy::iter_over_hash_type,
      reason = "each touch resource receives exactly one frame after its own events"
    )]
    for wire in self.frame.drain() {
      wire.frame();
    }

    Ok(())
  }

  pub(super) fn cancel(&mut self, scope: Cancel<'_>) -> Result<(), Never> {
    let cancelled: HashSet<_> = self
      .active
      .iter()
      .reject(|(id, contact)| {
        let Ok(route) = scope.targets(**id, &contact.surface, &contact.root);

        route != Equality::Equal
      })
      .flat_map(|(_, contact)| contact.resources.iter().cloned())
      .collect();
    self.active.retain(|_, contact| {
      contact.resources.retain(|wire| !cancelled.contains(wire));
      !contact.resources.is_empty()
    });

    #[allow(
      clippy::iter_over_hash_type,
      reason = "cancellation is independent for each distinct touch resource"
    )]
    for wire in cancelled {
      let _pending = self.frame.remove(&wire);
      wire.cancel();
    }

    Ok(())
  }

  pub(super) fn bind(&mut self, wire: WlTouch) -> Result<(), Never> {
    self.resources.push(wire);

    Ok(())
  }

  fn forget(&mut self, wire: &WlTouch) -> Result<(), Never> {
    self.resources.retain(|bound| bound != wire);
    let _pending = self.frame.remove(wire);
    self.active.retain(|_, contact| {
      contact.resources.retain(|bound| bound != wire);
      !contact.resources.is_empty()
    });

    Ok(())
  }
}

impl Seat {
  pub fn touch_target(&self, id: TouchId) -> Result<Option<&ObjectId>, Never> {
    self.touches.target(id)
  }

  pub fn touch_down(
    &mut self,
    id: TouchId,
    target: super::PointerTarget,
    at: Point<f64>,
    stamp: EventStamp,
  ) -> Result<(), Never> {
    let serial = stamp.serial;
    let Ok(sent) = self
      .touches
      .touch_down(id, &target.surface, target.root.id(), at, stamp);

    match sent {
      Some(surface) => {
        let Ok(()) = self.record_input(surface.clone(), serial);
        let Ok(()) = self.record_press(surface, serial);
      }
      ::core::option::Option::None => {}
    }

    Ok(())
  }

  pub fn touch_motion(&mut self, id: TouchId, at: Point<f64>, time: u32) -> Result<(), Never> {
    self.touches.motion(id, at, time)
  }

  pub fn touch_up(&mut self, id: TouchId, stamp: EventStamp) -> Result<(), Never> {
    self.touches.up(id, stamp)
  }

  pub fn touch_frame(&mut self) -> Result<(), Never> {
    self.touches.frame()
  }

  pub fn cancel_touch(&mut self, scope: Cancel<'_>) -> Result<(), Never> {
    self.touches.cancel(scope)
  }
}

impl HandleRequest<WlTouch, ()> for Desktop {
  fn request(
    _: &mut Self,
    _: &WlTouch,
    _: wl_touch::Request,
    _: &(),
    _: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    Ok(())
  }

  fn destroyed(desktop: &mut Self, _: ClientId, wire: &WlTouch, _: &()) -> Result<(), Never> {
    match desktop.seat.as_mut() {
      Some(seat) => {
        let Ok(()) = seat.touches.forget(wire);
      }
      ::core::option::Option::None => {}
    }

    Ok(())
  }
}
