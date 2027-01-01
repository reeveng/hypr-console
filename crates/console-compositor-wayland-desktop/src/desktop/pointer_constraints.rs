//! Wayland pointer constraints, committed with the surface they belong to.

use super::{Desktop, LockStatus, PointerTarget};
use crate::protocol::{HandleRequest, RequestContext, unsupported_request};
use crate::region::Region;
use console_compositor_core::input::pointer::constraint::{
  Area, Constraint, Effect, Lifetime, Phase, Request,
};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_computer_concepts::Equality;
use console_core_geometry::{Bounds, Containment, LineSegment, Point};
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_number_conversion::toward_zero_i32;
use console_operating_system::wayland::protocols::wp::pointer_constraints::zv1::server::{
  zwp_confined_pointer_v1, zwp_locked_pointer_v1, zwp_pointer_constraints_v1,
};
use console_operating_system::wayland::server::backend::{ClientId, ObjectId};
use console_operating_system::wayland::server::protocol::{
  wl_pointer::WlPointer, wl_region::WlRegion,
};
use console_operating_system::wayland::server::{DisplayHandle, New, Resource, WEnum};
use console_operating_system::wayland::surface::PointerCapture;
use std::collections::{HashMap, hash_map::Entry};
use zwp_confined_pointer_v1::ZwpConfinedPointerV1;
use zwp_locked_pointer_v1::ZwpLockedPointerV1;
use zwp_pointer_constraints_v1::ZwpPointerConstraintsV1;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
  Lock,
  Confine,
}

enum ConstraintResource {
  Lock(ZwpLockedPointerV1),
  Confine(ZwpConfinedPointerV1),
}

#[derive(Default)]
struct Buffered<T> {
  pending: Option<T>,
  cached: Option<T>,
  current: T,
}

impl<T> Buffered<T> {
  fn stage(&mut self, value: T) -> Result<(), Never> {
    self.pending = Some(value);

    Ok(())
  }

  fn commit(&mut self) -> Result<(), Never> {
    match self.pending.take() {
      Some(value) => self.cached = Some(value),
      None => {}
    }

    Ok(())
  }

  fn apply(&mut self) -> Result<(), Never> {
    match self.cached.take() {
      Some(value) => self.current = value,
      None => {}
    }

    Ok(())
  }
}

struct Binding {
  pointer: WlPointer,
  wire: ConstraintResource,
  lifetime: Constraint,
  region: Buffered<Option<Region>>,
  hint: Buffered<Option<Point<i32>>>,
}

impl Binding {
  fn mode(&self) -> Result<Mode, Never> {
    Ok(match self.wire {
      ConstraintResource::Lock(_) => Mode::Lock,
      ConstraintResource::Confine(_) => Mode::Confine,
    })
  }

  fn id(&self) -> Result<ObjectId, Never> {
    Ok(match &self.wire {
      ConstraintResource::Lock(wire) => wire.id(),
      ConstraintResource::Confine(wire) => wire.id(),
    })
  }

  fn request(&mut self, request: Request) -> Result<Option<Effect>, Never> {
    let Ok(effect) = self.lifetime.request(request);

    match (effect.as_ref(), &self.wire) {
      (Some(Effect::Activate), ConstraintResource::Lock(wire)) => wire.locked(),
      (Some(Effect::Deactivate), ConstraintResource::Lock(wire)) => wire.unlocked(),
      (Some(Effect::Activate), ConstraintResource::Confine(wire)) => wire.confined(),
      (Some(Effect::Deactivate), ConstraintResource::Confine(wire)) => wire.unconfined(),
      (None, _) => {}
    }

    Ok(effect)
  }
}

#[derive(Default)]
pub(super) struct Constraints {
  bindings: HashMap<ObjectId, Binding>,
  eligible: Option<ObjectId>,
  warp: Option<CursorHint>,
}

struct CursorHint {
  surface: ObjectId,
  pointer: WlPointer,
  local: Point<i32>,
}

impl Constraints {
  pub(super) fn focus_refresh(&self) -> Result<super::FocusRefresh, Never> {
    Ok(match (self.bindings.len(), &self.warp) {
      (0, None) => super::FocusRefresh::Current,
      (1.., _) | (0, Some(_)) => super::FocusRefresh::Pending,
    })
  }

  pub(super) fn commit(&mut self, surface: &ObjectId) -> Result<(), Never> {
    match self.bindings.get_mut(surface) {
      Some(binding) => {
        let Ok(()) = binding.region.commit();
        let Ok(()) = binding.hint.commit();
      }
      None => {}
    }

    Ok(())
  }

  pub(super) fn apply(&mut self, surface: &ObjectId) -> Result<(), Never> {
    match self.bindings.get_mut(surface) {
      Some(binding) => {
        let Ok(()) = binding.region.apply();
        let Ok(()) = binding.hint.apply();
      }
      None => {}
    }

    Ok(())
  }

  fn active(&self) -> Result<Option<&Binding>, Never> {
    Ok(
      self
        .eligible
        .as_ref()
        .and_then(|surface| self.bindings.get(surface))
        .reject(|binding| !matches!(binding.lifetime.phase(), Ok(Phase::Active))),
    )
  }

  pub(super) fn mode(&self) -> Result<Option<Mode>, Never> {
    let Ok(active) = self.active();
    Ok(active.map(|binding| {
      let Ok(mode) = binding.mode();
      mode
    }))
  }

  fn select(&mut self, next: Option<ObjectId>) -> Result<Option<Effect>, Never> {
    match Equality::from(self.eligible == next) {
      Equality::Equal => return Ok(None),
      Equality::Unequal => {}
    }

    match core::mem::replace(&mut self.eligible, next) {
      Some(previous) => self.transition(previous, Request::Outside),
      None => Ok(None),
    }
  }

  fn activate(&mut self) -> Result<Option<Effect>, Never> {
    match self.eligible.clone() {
      Some(surface) => self.transition(surface, Request::Inside),
      None => Ok(None),
    }
  }

  pub(super) fn release(&mut self) -> Result<Option<Effect>, Never> {
    match self.eligible.clone() {
      Some(surface) => self.transition(surface, Request::Release),
      None => Ok(None),
    }
  }

  fn transition(&mut self, surface: ObjectId, request: Request) -> Result<Option<Effect>, Never> {
    let mut entry = match self.bindings.entry(surface) {
      Entry::Occupied(found) => found,
      Entry::Vacant(_) => return Ok(None),
    };
    let binding = entry.get_mut();
    let Ok(effect) = binding.request(request);
    let Ok(phase) = binding.lifetime.phase();

    match phase {
      Phase::Finished => {
        let (retired, _finished) = entry.remove_entry();
        let _selected = self.eligible.take_if(|selected| *selected == retired);
      }
      Phase::Waiting | Phase::Active | Phase::Released => {}
    }

    Ok(effect)
  }

  fn forget(&mut self, surface: &ObjectId) -> Result<Option<Binding>, Never> {
    let _selected = self.eligible.take_if(|selected| selected == surface);

    Ok(self.bindings.remove(surface))
  }

  fn forget_resource(
    &mut self,
    surface: &ObjectId,
    resource: &ObjectId,
  ) -> Result<Option<Binding>, Never> {
    let registered = self.bindings.get(surface).map(|binding| {
      let Ok(id) = binding.id();

      id
    });

    match Equality::from(registered.as_ref() == Some(resource)) {
      Equality::Equal => self.forget(surface),
      Equality::Unequal => Ok(None),
    }
  }

  pub(super) fn discard_hint(&mut self) -> Result<(), Never> {
    self.warp = None;

    Ok(())
  }

  fn binding(
    &mut self,
    surface: &ObjectId,
    resource: &ObjectId,
  ) -> Result<Option<&mut Binding>, Never> {
    Ok(self.bindings.get_mut(surface).reject(|binding| {
      let Ok(id) = binding.id();

      id != *resource
    }))
  }
}

impl Desktop {
  fn stage_constraint_region(
    &mut self,
    surface: &ObjectId,
    resource: &ObjectId,
    region: Option<&WlRegion>,
  ) -> Result<(), Never> {
    let Ok(existing) = self.constraints.binding(surface, resource);

    match existing {
      Some(binding) => {
        let Ok(next) = self.regions.snapshot(region);
        binding.region.stage(next)
      }
      None => Ok(()),
    }
  }

  pub(crate) fn pointer_capture(&self) -> Result<PointerCapture, Never> {
    let Ok(mode) = self.constraints.mode();
    Ok(match mode {
      Some(Mode::Lock) => PointerCapture::Locked,
      Some(Mode::Confine) => PointerCapture::Confined,
      None => PointerCapture::Free,
    })
  }

  pub(crate) fn release_pointer_capture(&mut self) -> Result<(), Never> {
    let Ok(changed) = self.constraints.release();
    self.repaint_constraint(changed)
  }

  fn constraint_area<'a>(
    &'a self,
    position: Point<i32>,
    target: &PointerTarget,
    binding: &'a Binding,
  ) -> Result<Option<Area<'a>>, Never> {
    let Ok(found) = self.display_at(position);
    let display = match found {
      Some(output) => output,
      None => return Ok(None),
    };
    let Ok(screen) = display.area();
    let Ok(screen_end) = screen.end();
    let Ok(end) = target.area.end();
    let origin = target.area.origin;
    let bounds = Bounds {
      x0: screen
        .origin
        .x
        .max(origin.x)
        .within_limits_subtract(origin.x),
      y0: screen
        .origin
        .y
        .max(origin.y)
        .within_limits_subtract(origin.y),
      x1: screen_end.x.min(end.x).within_limits_subtract(origin.x),
      y1: screen_end.y.min(end.y).within_limits_subtract(origin.y),
    };
    let Ok(surface) = self.surface_ref(&target.surface.id());
    let geometry = |region: &'a Region| {
      let Ok(shape) = region.geometry();
      shape
    };
    Ok(Some(Area {
      bounds,
      input: surface
        .and_then(|slot| slot.input_region.as_ref())
        .map(geometry),
      constraint: binding.region.current.as_ref().map(geometry),
    }))
  }

  pub(super) fn constrain_pointer(&self, proposed: Point<i32>) -> Result<Point<i32>, Never> {
    let Ok(active) = self.constraints.active();
    let (seat, binding) = match (self.seat.as_ref(), active) {
      (Some(seat), Some(binding)) => (seat, binding),
      (None, _) | (_, None) => return Ok(proposed),
    };
    let Ok(current) = seat.position();
    let Ok(focused) = seat.pointer_target();
    let target = match focused {
      Some(focus) => focus,
      None => return Ok(proposed),
    };
    self.constrain_pointer_with_binding(proposed, binding, current, target)
  }

  fn constrain_pointer_with_binding(
    &self,
    proposed: Point<i32>,
    binding: &Binding,
    current: Point<i32>,
    target: &PointerTarget,
  ) -> Result<Point<i32>, Never> {
    let Ok(mode) = binding.mode();

    match mode {
      Mode::Lock => Ok(current),
      Mode::Confine => {
        let Ok(effective) = self.constraint_area(current, target, binding);
        let area = match effective {
          Some(available) => available,
          None => return Ok(proposed),
        };
        let origin = target.area.origin;
        let Ok(end) = super::subtract(proposed, origin);
        let Ok(local) = area.confine(LineSegment {
          start: target.local,
          end,
        });
        Ok(Point {
          x: origin.x.within_limits_add(local.x),
          y: origin.y.within_limits_add(local.y),
        })
      }
    }
  }

  pub(super) fn select_constraint(
    &mut self,
    position: Point<i32>,
    target: Option<&PointerTarget>,
  ) -> Result<(), Never> {
    let eligible = target
      .reject(|_| !matches!(self.lock_status(), Ok(LockStatus::Unlocked)))
      .and_then(|focus| {
        let surface = focus.surface.id();
        let binding = self.constraints.bindings.get(&surface)?;
        let Ok(effective) = self.constraint_area(position, focus, binding);
        let area = effective?;
        let seat = self.seat.as_ref()?;
        let Ok(available) = seat.available_pointer(&binding.pointer);

        match (area.contains(focus.local), available) {
          (Ok(Containment::Inside), Some(())) => Some(surface),
          (Ok(Containment::Outside), _) | (_, None) => None,
        }
      });
    let Ok(changed) = self.constraints.select(eligible);
    self.repaint_constraint(changed)
  }

  pub(super) fn activate_constraint(&mut self) -> Result<(), Never> {
    let Ok(changed) = self.constraints.activate();
    self.repaint_constraint(changed)
  }

  pub(super) fn repaint_constraint(&mut self, changed: Option<Effect>) -> Result<(), Never> {
    match changed {
      Some(Effect::Activate | Effect::Deactivate) => {
        let Ok(()) = self.request_repaint();
      }
      None => {}
    }

    Ok(())
  }

  pub(super) fn remove_surface_constraint(&mut self, surface: &ObjectId) -> Result<(), Never> {
    let _hint = self
      .constraints
      .warp
      .take_if(|queued| queued.surface == *surface);
    let Ok(binding) = self.constraints.forget(surface);

    match binding {
      Some(mut retiring) => {
        let Ok(changed) = retiring.request(Request::Outside);
        self.repaint_constraint(changed)
      }
      None => Ok(()),
    }
  }

  pub(crate) fn remove_pointer_constraints(&mut self, pointer: &WlPointer) -> Result<(), Never> {
    let _hint = self
      .constraints
      .warp
      .take_if(|queued| queued.pointer == *pointer);
    let retired = self
      .constraints
      .eligible
      .as_ref()
      .reject(|surface| {
        !self
          .constraints
          .bindings
          .get(*surface)
          .is_some_and(|binding| binding.pointer == *pointer)
      })
      .cloned();

    match retired {
      Some(surface) => {
        let Ok(()) = self.remove_surface_constraint(&surface);
      }
      None => {}
    }

    self
      .constraints
      .bindings
      .retain(|_, binding| binding.pointer != *pointer);

    Ok(())
  }

  fn destroy_constraint(
    &mut self,
    surface: &ObjectId,
    wire: &ObjectId,
    removal: Removal,
  ) -> Result<(), Never> {
    let Ok(removed) = self.constraints.forget_resource(surface, wire);
    let binding = match removed {
      Some(binding) => binding,
      None => return Ok(()),
    };
    let Ok(phase) = binding.lifetime.phase();
    let Ok(()) = self.request_repaint();

    match (removal, binding.wire, phase, binding.hint.current) {
      (Removal::Client, ConstraintResource::Lock(_), Phase::Active, Some(local)) => {
        self.constraints.warp = Some(CursorHint {
          surface: surface.clone(),
          pointer: binding.pointer,
          local,
        });
      }
      (_, _, _, _) => {}
    }

    Ok(())
  }

  pub(super) fn restore_cursor_hint(&mut self, time: u32) -> Result<(), Never> {
    let Ok(cursor) = self.cursor();
    let eligible = self.constraints.warp.take().reject(|hint| {
      !self
        .seat
        .as_ref()
        .is_some_and(|seat| matches!(seat.available_pointer(&hint.pointer), Ok(Some(()))))
    });
    let (position, hint) = match (cursor, eligible) {
      (Some(position), Some(hint)) => (position, hint),
      (None, _) | (_, None) => return Ok(()),
    };
    let Ok(focused) = self.pointer_target(position, None, None);
    let origin = match focused.reject(|target| target.surface.id() != hint.surface) {
      Some(target) => target.area.origin,
      None => return Ok(()),
    };

    let at = Point {
      x: origin.x.within_limits_add(hint.local.x),
      y: origin.y.within_limits_add(hint.local.y),
    };
    let Ok(destination) = self.pointer_target(at, None, None);

    let reached = destination.map(|target| target.surface.id());

    match Equality::from(reached == Some(hint.surface)) {
      Equality::Equal => self.pointer_at(at, time),
      Equality::Unequal => Ok(()),
    }
  }
}

enum Removal {
  Client,
  Disconnected,
}

pub fn register(display: &DisplayHandle) -> Result<(), Never> {
  let _global = display.create_global::<Desktop, ZwpPointerConstraintsV1, ()>(1, ());
  Ok(())
}

impl crate::protocol::SimpleGlobal for ZwpPointerConstraintsV1 {}

enum NewConstraint {
  Lock(New<ZwpLockedPointerV1>),
  Confine(New<ZwpConfinedPointerV1>),
}

impl HandleRequest<ZwpPointerConstraintsV1, ()> for Desktop {
  fn request(
    desktop: &mut Self,
    manager: &ZwpPointerConstraintsV1,
    request: zwp_pointer_constraints_v1::Request,
    _: &(),
    RequestContext { init: data, .. }: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use zwp_pointer_constraints_v1::{
      REQ_CONFINE_POINTER_SINCE, REQ_DESTROY_SINCE, REQ_LOCK_POINTER_SINCE, Request,
    };

    let opcode = request.opcode();
    let (new, surface, pointer, region, requested) = match (manager.version(), request) {
      (
        REQ_LOCK_POINTER_SINCE..,
        Request::LockPointer {
          id,
          surface,
          pointer,
          region,
          lifetime,
        },
      ) => (NewConstraint::Lock(id), surface, pointer, region, lifetime),
      (
        REQ_CONFINE_POINTER_SINCE..,
        Request::ConfinePointer {
          id,
          surface,
          pointer,
          region,
          lifetime,
        },
      ) => (
        NewConstraint::Confine(id),
        surface,
        pointer,
        region,
        lifetime,
      ),
      (REQ_DESTROY_SINCE.., Request::Destroy) => return Ok(()),
      (_, _) => {
        let Ok(()) = unsupported_request(manager, opcode);
        return Ok(());
      }
    };
    let surface_id = surface.id();
    let wire = match new {
      NewConstraint::Lock(resource) => {
        ConstraintResource::Lock(data.init(resource, surface_id.clone()))
      }
      NewConstraint::Confine(resource) => {
        ConstraintResource::Confine(data.init(resource, surface_id.clone()))
      }
    };
    let lifetime = match (manager.version(), requested) {
      (REQ_LOCK_POINTER_SINCE.., WEnum::Value(zwp_pointer_constraints_v1::Lifetime::Oneshot)) => {
        Lifetime::Oneshot
      }
      (
        REQ_LOCK_POINTER_SINCE..,
        WEnum::Value(zwp_pointer_constraints_v1::Lifetime::Persistent),
      ) => Lifetime::Reusable,
      (_, _) => return Ok(()),
    };
    let known = desktop.seat.as_ref().and_then(|seat| {
      let Ok(available) = seat.known_pointer(&pointer);

      available
    });
    let entry = desktop.constraints.bindings.entry(surface_id);

    match (entry, known) {
      (Entry::Vacant(slot), Some(())) => {
        let Ok(machine) = Constraint::new(lifetime);
        let Ok(initial) = desktop.regions.snapshot(region.as_ref());
        let _registered = slot.insert(Binding {
          pointer,
          wire,
          lifetime: machine,
          region: Buffered {
            current: initial,
            ..Buffered::default()
          },
          hint: Buffered::default(),
        });
      }
      (Entry::Occupied(_), Some(())) => {
        manager.post_error(
          zwp_pointer_constraints_v1::Error::AlreadyConstrained,
          "surface already has a pointer constraint on this seat",
        );
      }
      (_, None) => {}
    }

    Ok(())
  }
}

impl HandleRequest<ZwpLockedPointerV1, ObjectId> for Desktop {
  fn request(
    desktop: &mut Self,
    wire: &ZwpLockedPointerV1,
    request: zwp_locked_pointer_v1::Request,
    surface: &ObjectId,
    _: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use zwp_locked_pointer_v1::{
      REQ_DESTROY_SINCE, REQ_SET_CURSOR_POSITION_HINT_SINCE, REQ_SET_REGION_SINCE, Request,
    };

    let opcode = request.opcode();
    let id = wire.id();

    match (wire.version(), request) {
      (REQ_DESTROY_SINCE.., Request::Destroy) => {
        let Ok(()) = desktop.destroy_constraint(surface, &id, Removal::Client);
      }
      (REQ_SET_REGION_SINCE.., Request::SetRegion { region }) => {
        let Ok(()) = desktop.stage_constraint_region(surface, &id, region.as_ref());
      }
      (
        REQ_SET_CURSOR_POSITION_HINT_SINCE..,
        Request::SetCursorPositionHint {
          surface_x,
          surface_y,
        },
      ) => {
        let Ok(existing) = desktop.constraints.binding(surface, &id);

        match existing {
          Some(binding) => {
            let Ok(x) = toward_zero_i32(surface_x.floor());
            let Ok(y) = toward_zero_i32(surface_y.floor());
            let Ok(()) = binding.hint.stage(Some(Point { x, y }));
          }
          None => {}
        }
      }
      (_, _) => {
        let Ok(()) = unsupported_request(wire, opcode);
      }
    }

    Ok(())
  }

  fn destroyed(
    desktop: &mut Self,
    _: ClientId,
    wire: &ZwpLockedPointerV1,
    surface: &ObjectId,
  ) -> Result<(), Never> {
    let Ok(()) = desktop.destroy_constraint(surface, &wire.id(), Removal::Disconnected);

    Ok(())
  }
}

impl HandleRequest<ZwpConfinedPointerV1, ObjectId> for Desktop {
  fn request(
    desktop: &mut Self,
    wire: &ZwpConfinedPointerV1,
    request: zwp_confined_pointer_v1::Request,
    surface: &ObjectId,
    _: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use zwp_confined_pointer_v1::{REQ_DESTROY_SINCE, REQ_SET_REGION_SINCE, Request};

    let opcode = request.opcode();

    match (wire.version(), request) {
      (REQ_DESTROY_SINCE.., Request::Destroy) => {
        let Ok(()) = desktop.destroy_constraint(surface, &wire.id(), Removal::Client);
      }
      (REQ_SET_REGION_SINCE.., Request::SetRegion { region }) => {
        let Ok(()) = desktop.stage_constraint_region(surface, &wire.id(), region.as_ref());
      }
      (_, _) => {
        let Ok(()) = unsupported_request(wire, opcode);
      }
    }

    Ok(())
  }

  fn destroyed(
    desktop: &mut Self,
    _: ClientId,
    wire: &ZwpConfinedPointerV1,
    surface: &ObjectId,
  ) -> Result<(), Never> {
    let Ok(()) = desktop.destroy_constraint(surface, &wire.id(), Removal::Disconnected);

    Ok(())
  }
}
