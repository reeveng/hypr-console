//! Double-buffered input regions for pointer hit testing.

use crate::desktop::Desktop;
use crate::protocol::{HandleRequest, RequestContext, unsupported_request};
use console_compositor_core::input::pointer::constraint::{self, Operation};
use console_core_geometry::{Containment, Point, Rectangle, Size};
use console_core_never::Never;
use console_core_number_conversion::fixed_index;
use console_operating_system::wayland::server::Resource;
use console_operating_system::wayland::server::backend::{ClientId, ObjectId};
use console_operating_system::wayland::server::protocol::wl_region::{
  REQ_ADD_SINCE, REQ_DESTROY_SINCE, REQ_SUBTRACT_SINCE, Request, WlRegion,
};
use std::cmp::Ordering;
use std::collections::HashMap;

#[derive(Clone, Default)]
pub struct Region(constraint::Region);

impl Region {
  #[must_use]
  pub fn contains(&self, point: Point<i32>) -> Result<Containment, Never> {
    self.0.contains(point)
  }

  pub fn geometry(&self) -> Result<&constraint::Region, Never> {
    Ok(&self.0)
  }
}

#[derive(Default)]
pub(crate) struct Regions(HashMap<ObjectId, Region>);

impl Regions {
  const MAX_OPERATIONS: u64 = 256;

  pub(crate) fn register(&mut self, wire: &WlRegion) -> Result<(), Never> {
    let _previous = self.0.insert(wire.id(), Region::default());

    Ok(())
  }

  pub(crate) fn snapshot(&self, wire: Option<&WlRegion>) -> Result<Option<Region>, Never> {
    Ok(wire.and_then(|region| self.0.get(&region.id())).cloned())
  }

  fn update(&mut self, wire: &WlRegion, operation: Operation) -> Result<(), Never> {
    let region = match self.0.get_mut(&wire.id()) {
      Some(region) => region,
      None => return Ok(()),
    };
    let Ok(operations) = region.0.operations();
    let Ok(count) = fixed_index(operations.len());

    match count.cmp(&Self::MAX_OPERATIONS) {
      Ordering::Less => region.0.update(operation),
      Ordering::Equal | Ordering::Greater => {
        wire.post_error(0_u32, "input region contains too many operations");

        Ok(())
      }
    }
  }

  fn forget(&mut self, wire: &WlRegion) -> Result<(), Never> {
    let _removed = self.0.remove(&wire.id());

    Ok(())
  }
}

impl HandleRequest<WlRegion, ()> for Desktop {
  fn request(
    desktop: &mut Self,
    wire: &WlRegion,
    request: Request,
    _: &(),
    _: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    let opcode = request.opcode();
    let operation = match (wire.version(), request) {
      (
        REQ_ADD_SINCE..,
        Request::Add {
          x,
          y,
          width,
          height,
        },
      ) => Operation::Add(Rectangle {
        origin: Point { x, y },
        size: Size { width, height },
      }),
      (
        REQ_SUBTRACT_SINCE..,
        Request::Subtract {
          x,
          y,
          width,
          height,
        },
      ) => Operation::Subtract(Rectangle {
        origin: Point { x, y },
        size: Size { width, height },
      }),
      (REQ_DESTROY_SINCE.., Request::Destroy) => return Ok(()),
      (_, _) => {
        let Ok(()) = unsupported_request(wire, opcode);
        return Ok(());
      }
    };

    let Ok(()) = desktop.regions.update(wire, operation);

    Ok(())
  }

  fn destroyed(desktop: &mut Self, _: ClientId, wire: &WlRegion, _: &()) -> Result<(), Never> {
    let Ok(()) = desktop.regions.forget(wire);

    Ok(())
  }
}
