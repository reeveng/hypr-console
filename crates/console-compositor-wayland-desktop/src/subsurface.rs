//! Wayland subsurface relationships and the parent-owned stacking state.

use crate::desktop::Desktop;
use crate::protocol::{HandleRequest, RequestContext, unsupported_request};
use console_core_arithmetic::WithinLimitsAdd;
use console_core_geometry::Point;
use console_core_never::Never;
use console_core_number_conversion::{fixed_index, index};
use console_operating_system::wayland::server::backend::{ClientId, ObjectId};
use console_operating_system::wayland::server::protocol::{wl_subcompositor, wl_subsurface};
use console_operating_system::wayland::server::{DisplayHandle, Resource};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Synchronization {
  Synchronized,
  Independent,
}

pub enum Role {
  Unassigned,
  Toplevel,
  Popup,
  Layer,
  Lock,
  Cursor(Point<i32>),
  DragIcon(Point<i32>),
  Subsurface(Option<Relation>),
}

pub struct Relation {
  pub parent: ObjectId,
  pub resource: ObjectId,
  pub synchronization: Synchronization,
}

#[derive(Clone)]
pub struct Placement {
  pub surface: ObjectId,
  pub offset: Point<i32>,
}

#[derive(Clone, Copy)]
pub enum Order {
  Above,
  Below,
}

#[derive(Default)]
pub struct Stack {
  visible: Vec<Placement>,
  committed: Option<Vec<Placement>>,
  pending: Option<Vec<Placement>>,
}

impl Stack {
  pub fn add(&mut self, parent: ObjectId, child: ObjectId) -> Result<(), Never> {
    let Ok(pending) = self.staged();
    let origin = Point { x: 0, y: 0 };

    match pending.as_slice() {
      [] => pending.push(Placement {
        surface: parent,
        offset: origin,
      }),
      [_parent_or_child, ..] => {}
    }

    pending.push(Placement {
      surface: child,
      offset: origin,
    });

    Ok(())
  }

  pub fn remove(&mut self, surface: &ObjectId) -> Result<(), Never> {
    self.visible.retain(|entry| entry.surface != *surface);

    for entries in [&mut self.committed, &mut self.pending]
      .into_iter()
      .flatten()
    {
      entries.retain(|entry| entry.surface != *surface);
    }

    Ok(())
  }

  pub fn position(&mut self, surface: &ObjectId, offset: Point<i32>) -> Result<(), Never> {
    let Ok(entries) = self.staged();

    match entries.iter_mut().find(|entry| entry.surface == *surface) {
      Some(entry) => {
        entry.offset = offset;
      }
      ::core::option::Option::None => {}
    }

    Ok(())
  }

  pub fn restack(
    &mut self,
    child: &ObjectId,
    sibling: &ObjectId,
    order: Order,
  ) -> Result<(), ()> {
    let Ok(entries) = self.staged();
    let (beginning, end) = Self::restack_beginning(child, sibling, order, entries)?;

    let Ok(beginning_index) = index(beginning);
    let Ok(end_index) = index(end);

    match beginning.cmp(&end) {
      std::cmp::Ordering::Less => {
        let downward = entries.get_mut(beginning_index..end_index).ok_or(())?;
        downward.rotate_left(1);
      }
      std::cmp::Ordering::Greater => {
        let upward = entries.get_mut(end_index..=beginning_index).ok_or(())?;
        upward.rotate_right(1);
      }
      std::cmp::Ordering::Equal => {}
    }

    Ok(())
  }

  fn restack_beginning(
    child: &ObjectId,
    sibling: &ObjectId,
    order: Order,
    entries: &mut Vec<Placement>,
  ) -> Result<(u64, u64), ()> {
    let moving = entries
      .iter()
      .position(|entry| entry.surface == *child)
      .map(fixed_index)
      .ok_or(())?;
    let neighbor = entries
      .iter()
      .position(|entry| entry.surface == *sibling)
      .map(fixed_index)
      .ok_or(())?;
    let Ok(source) = moving;
    let Ok(target) = neighbor;
    Ok(match order {
      Order::Above => (source, target.within_limits_add(1)),
      Order::Below => (source, target),
    })
  }

  pub fn commit(&mut self) -> Result<(), Never> {
    match self.pending.take() {
      Some(entries) => {
        self.committed = Some(entries);
      }
      ::core::option::Option::None => {}
    }

    Ok(())
  }

  pub fn apply(&mut self) -> Result<(), Never> {
    match self.committed.take() {
      Some(entries) => {
        self.visible = entries;
      }
      ::core::option::Option::None => {}
    }

    Ok(())
  }

  pub fn visible(&self) -> Result<&[Placement], Never> {
    Ok(&self.visible)
  }

  fn staged(&mut self) -> Result<&mut Vec<Placement>, Never> {
    Ok(self.pending.get_or_insert_with(|| match &self.committed {
      Some(committed) => committed.clone(),
      None => self.visible.clone(),
    }))
  }
}

pub fn register(display: &DisplayHandle) -> Result<(), Never> {
  let _global = display.create_global::<Desktop, wl_subcompositor::WlSubcompositor, ()>(1, ());

  Ok(())
}

impl crate::protocol::SimpleGlobal for wl_subcompositor::WlSubcompositor {}

impl HandleRequest<wl_subcompositor::WlSubcompositor, ()> for Desktop {
  fn request(
    state: &mut Self,
    compositor: &wl_subcompositor::WlSubcompositor,
    request: wl_subcompositor::Request,
    _: &(),
    RequestContext { init: data, .. }: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use wl_subcompositor::{REQ_DESTROY_SINCE, REQ_GET_SUBSURFACE_SINCE, Request};
    let opcode = request.opcode();

    match (compositor.version(), request) {
      (REQ_DESTROY_SINCE.., Request::Destroy) => {}
      (
        REQ_GET_SUBSURFACE_SINCE..,
        Request::GetSubsurface {
          id,
          surface,
          parent,
        },
      ) => match state.validate_subsurface(&surface, &parent) {
        Ok(()) => {
          let wire = data.init(id, surface.id());
          let added = state.add_subsurface(surface.id(), parent.id(), wire.id());

          match added {
            Err(fault) => {
              wire.post_error(wl_subsurface::Error::BadSurface, format!("{fault:?}"));
            }
            ::core::result::Result::Ok(_) => {}
          }
        }
        Err(fault) => {
          compositor.post_error(wl_subcompositor::Error::BadSurface, format!("{fault:?}"))
        }
      },
      (_, _) => {
        let Ok(()) = unsupported_request(compositor, opcode);
      }
    }

    Ok(())
  }
}

impl HandleRequest<wl_subsurface::WlSubsurface, ObjectId> for Desktop {
  fn request(
    state: &mut Self,
    resource: &wl_subsurface::WlSubsurface,
    request: wl_subsurface::Request,
    child: &ObjectId,
    _: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use wl_subsurface::{
      REQ_DESTROY_SINCE, REQ_PLACE_ABOVE_SINCE, REQ_PLACE_BELOW_SINCE, REQ_SET_DESYNC_SINCE,
      REQ_SET_POSITION_SINCE, REQ_SET_SYNC_SINCE, Request,
    };
    let opcode = request.opcode();
    let changed = match (resource.version(), request) {
      (REQ_SET_POSITION_SINCE.., Request::SetPosition { x, y }) => {
        state.position_subsurface(child, Point { x, y })
      }
      (REQ_PLACE_ABOVE_SINCE.., Request::PlaceAbove { sibling }) => {
        state.restack_subsurface(child, &sibling.id(), Order::Above)
      }
      (REQ_PLACE_BELOW_SINCE.., Request::PlaceBelow { sibling }) => {
        state.restack_subsurface(child, &sibling.id(), Order::Below)
      }
      (REQ_SET_SYNC_SINCE.., Request::SetSync) => {
        state.synchronize_subsurface(child, Synchronization::Synchronized)
      }
      (REQ_SET_DESYNC_SINCE.., Request::SetDesync) => {
        state.synchronize_subsurface(child, Synchronization::Independent)
      }
      (REQ_DESTROY_SINCE.., Request::Destroy) => Ok(()),
      (_, _) => {
        let Ok(()) = unsupported_request(resource, opcode);

        Ok(())
      }
    };

    Self::request_with_changed(resource, changed)
  }

  fn destroyed(
    state: &mut Self,
    _: ClientId,
    resource: &wl_subsurface::WlSubsurface,
    child: &ObjectId,
  ) -> Result<(), Never> {
    let Ok(()) = state.remove_subsurface(child, &resource.id());

    Ok(())
  }
}

impl Desktop {
  fn request_with_changed(
    resource: &wl_subsurface::WlSubsurface,
    changed: Result<(), crate::desktop::Rejected>,
  ) -> Result<(), Never> {
    match changed {
      Err(fault) => {
        resource.post_error(wl_subsurface::Error::BadSurface, format!("{fault:?}"));
      }
      ::core::result::Result::Ok(_) => {}
    }

    Ok(())
  }
}
