use super::*;
use crate::protocol::{HandleRequest, RequestContext};
use console_core_arithmetic::WithinLimitsDivide;
use console_operating_system::wayland::protocols::wp::viewporter::server::{
  wp_viewport, wp_viewporter,
};
use console_operating_system::wayland::server::DisplayHandle;

#[derive(Clone, Copy, Default, PartialEq)]
pub(super) struct View {
  source: Option<Rectangle<f64>>,
  destination: Option<Size<i32>>,
}

enum Coordinates {
  Valid,
  Invalid,
}

impl From<bool> for Coordinates {
  fn from(valid: bool) -> Self {
    match valid {
      true => Self::Valid,
      false => Self::Invalid,
    }
  }
}

impl View {
  #[must_use]
  pub(super) fn is_identity(self) -> core::result::Result<Equality, console_core_never::Never> {
    Ok(Equality::from(matches!(
      (&self.source, &self.destination),
      (None, None)
    )))
  }

  #[must_use]
  pub(super) fn pixels(
    self,
    scale: u32,
  ) -> core::result::Result<Option<Rectangle<f64>>, console_core_never::Never> {
    let source = match self.source {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };
    let scale_2 = f64::from(scale);

    Ok(Some(Rectangle {
      origin: Point {
        x: source.origin.x * scale_2,
        y: source.origin.y * scale_2,
      },
      size: Size {
        width: source.size.width * scale_2,
        height: source.size.height * scale_2,
      },
    }))
  }

  #[must_use]
  pub(super) fn size(
    self,
    buffer: Size<u32>,
    scale: u32,
  ) -> core::result::Result<Size<i32>, console_core_never::Never> {
    match self.destination {
      Some(size) => {
        return Ok(size);
      }
      ::core::option::Option::None => {}
    }

    match self.source {
      Some(source) => {
        let Ok(width) = toward_zero_i32(source.size.width);
        let Ok(height) = toward_zero_i32(source.size.height);
        return Ok(Size { width, height });
      }
      ::core::option::Option::None => {}
    }

    let Ok(width) = fitted(buffer.width.within_limits_divide(scale.max(1)));
    let Ok(height) = fitted(buffer.height.within_limits_divide(scale.max(1)));

    Ok(Size { width, height })
  }

  pub(super) fn validate(
    self,
    buffer: Option<Size<u32>>,
    scale: u32,
  ) -> Result<(), wp_viewport::Error> {
    match (self.source, self.destination) {
      (Some(source), None) => {
        use core::num::FpCategory;

        let whole = matches!(
          (
            source.size.width.fract().classify(),
            source.size.height.fract().classify()
          ),
          (FpCategory::Zero, FpCategory::Zero)
        );

        match Coordinates::from(whole) {
          Coordinates::Valid => {}
          Coordinates::Invalid => return Err(wp_viewport::Error::BadSize),
        }
      }
      (None, _) | (_, Some(_)) => {}
    }

    let Ok(pixels) = self.pixels(scale);

    Self::validate_pixels(buffer, pixels)
  }

  fn validate_pixels(
    buffer: Option<Size<u32>>,
    pixels: Option<Rectangle<f64>>,
  ) -> Result<(), wp_viewport::Error> {
    match (pixels, buffer) {
      (Some(source), Some(buffer_2)) => {
        let Ok(end) = source.end();

        let inside = (
          end.x > f64::from(buffer_2.width),
          end.y > f64::from(buffer_2.height),
        ) == (false, false);

        match Coordinates::from(inside) {
          Coordinates::Valid => {}
          Coordinates::Invalid => return Err(wp_viewport::Error::OutOfBuffer),
        }
      }
      (::core::option::Option::None, _) | (_, ::core::option::Option::None) => {}
    }

    Ok(())
  }
}

pub fn register(display: &DisplayHandle) -> core::result::Result<(), console_core_never::Never> {
  {
    let _global = display.create_global::<Desktop, wp_viewporter::WpViewporter, ()>(1, ());
  };

  Ok(())
}

impl crate::protocol::SimpleGlobal for wp_viewporter::WpViewporter {}

impl HandleRequest<wp_viewporter::WpViewporter, ()> for Desktop {
  fn request(
    desktop: &mut Self,
    manager: &wp_viewporter::WpViewporter,
    request: wp_viewporter::Request,
    _: &(),
    RequestContext { init: data, .. }: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    let Ok(heard) = console_operating_system::wayland::heard_server::viewporter(request);
    let (id, surface) = match heard {
      console_operating_system::wayland::heard_server::Viewporter::GetViewport {
        id,
        surface,
      } => (id, surface),
      console_operating_system::wayland::heard_server::Viewporter::Other => return Ok(()),
    };

    match desktop.surface(surface.id()) {
      Ok(slot) => match Presence::from(slot.viewport.is_some()) {
        Presence::Absent => slot.viewport = Some(data.init(id, surface.id())),
        Presence::Present => manager.post_error(
          wp_viewporter::Error::ViewportExists,
          "surface already has a viewport",
        ),
      },
      Err(fault) => manager.post_error(
        wp_viewporter::Error::ViewportExists,
        format!("surface unavailable for a viewport: {fault:?}"),
      ),
    }

    Ok(())
  }
}

impl HandleRequest<wp_viewport::WpViewport, ObjectId> for Desktop {
  fn request(
    desktop: &mut Self,
    wire: &wp_viewport::WpViewport,
    request: wp_viewport::Request,
    surface: &ObjectId,
    _: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    let Ok(heard) = console_operating_system::wayland::heard_server::viewport(request);

    match heard {
      console_operating_system::wayland::heard_server::Viewport::Destroy => return Ok(()),
      console_operating_system::wayland::heard_server::Viewport::SetSource { .. }
      | console_operating_system::wayland::heard_server::Viewport::SetDestination { .. }
      | console_operating_system::wayland::heard_server::Viewport::Other => {}
    }

    let slot = match desktop.surface(surface.clone()) {
      Ok(resolved_slot) => resolved_slot,
      Err(_missing_surface) => {
        wire.post_error(
          wp_viewport::Error::NoSurface,
          "viewport surface was destroyed",
        );
        return Ok(());
      }
    };

    match heard {
      console_operating_system::wayland::heard_server::Viewport::SetSource {
        x: -1.0,
        y: -1.0,
        width: -1.0,
        height: -1.0,
      } => {
        slot.pending_view.source = None;
      }
      console_operating_system::wayland::heard_server::Viewport::SetSource {
        x,
        y,
        width,
        height,
      } => {
        let request_coordinates = match Coordinates::from(x >= 0.0) {
          Coordinates::Valid => match Coordinates::from(y >= 0.0) {
            Coordinates::Valid => match Coordinates::from(width > 0.0) {
              Coordinates::Valid => Coordinates::from(height > 0.0),
              Coordinates::Invalid => Coordinates::Invalid,
            },
            Coordinates::Invalid => Coordinates::Invalid,
          },
          Coordinates::Invalid => Coordinates::Invalid,
        };

        match request_coordinates {
          Coordinates::Valid => {
            slot.pending_view.source = Some(Rectangle {
              origin: Point { x, y },
              size: Size { width, height },
            });
          }
          Coordinates::Invalid => {
            wire.post_error(wp_viewport::Error::BadValue, "invalid viewport coordinates")
          }
        }
      }
      console_operating_system::wayland::heard_server::Viewport::SetDestination {
        width: -1,
        height: -1,
      } => {
        slot.pending_view.destination = None;
      }
      console_operating_system::wayland::heard_server::Viewport::SetDestination {
        width: width @ 1..,
        height: height @ 1..,
      } => {
        slot.pending_view.destination = Some(Size { width, height });
      }
      console_operating_system::wayland::heard_server::Viewport::Destroy
      | console_operating_system::wayland::heard_server::Viewport::SetDestination { .. }
      | console_operating_system::wayland::heard_server::Viewport::Other => {
        wire.post_error(wp_viewport::Error::BadValue, "invalid viewport coordinates")
      }
    }

    Ok(())
  }

  fn destroyed(
    desktop: &mut Self,
    _: ClientId,
    wire: &wp_viewport::WpViewport,
    surface: &ObjectId,
  ) -> Result<(), Never> {
    let Ok(parent) = desktop.surface_mut(surface);

    match parent {
      Some(slot) => match Equality::from(slot.viewport.as_ref() == Some(wire)) {
        Equality::Equal => {
          slot.viewport = None;
          slot.pending_view = View::default();
        }
        Equality::Unequal => {}
      },
      None => {}
    }

    Ok(())
  }
}
