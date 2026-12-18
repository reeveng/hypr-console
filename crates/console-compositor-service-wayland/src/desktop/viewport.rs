use super::*;
use console_wayland::protocols::wp::viewporter::server::{wp_viewport, wp_viewporter};
use console_wayland::server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New};

#[derive(Clone, Copy, Default)]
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
    Ok(Equality::from(
      self.source.is_none() && self.destination.is_none(),
    ))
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

    let Ok(width) = fitted(buffer.width.saturating_div(scale.max(1)));
    let Ok(height) = fitted(buffer.height.saturating_div(scale.max(1)));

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

        let whole = matches!(source.size.width.fract().classify(), FpCategory::Zero)
          && matches!(source.size.height.fract().classify(), FpCategory::Zero);

        match Coordinates::from(whole) {
          Coordinates::Valid => {}
          Coordinates::Invalid => return Err(wp_viewport::Error::BadSize),
        }
      }
      (None, _) | (_, Some(_)) => {}
    }

    let Ok(pixels) = self.pixels(scale);

    match (pixels, buffer) {
      (Some(source), Some(buffer_2)) => {
        let Ok(end) = source.end();

        let inside = !(end.x > f64::from(buffer_2.width) || end.y > f64::from(buffer_2.height));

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

impl GlobalDispatch<wp_viewporter::WpViewporter, ()> for Desktop {
  fn bind(
    _: &mut Self,
    _: &DisplayHandle,
    _: &Client,
    resource: New<wp_viewporter::WpViewporter>,
    _: &(),
    data: &mut DataInit<'_, Self>,
  ) {
    let _bound = data.init(resource, ());
  }
}

impl Dispatch<wp_viewporter::WpViewporter, ()> for Desktop {
  #[cfg_attr(
    dylint_lib = "explicit016_no_wildcard_arm",
    expect(
      explicit016_no_wildcard_arm,
      reason = "the non-exhaustive viewporter protocol only creates a viewport in the GetViewport case"
    )
  )]
  fn request(
    desktop: &mut Self,
    _: &Client,
    manager: &wp_viewporter::WpViewporter,
    request: wp_viewporter::Request,
    _: &(),
    _: &DisplayHandle,
    data: &mut DataInit<'_, Self>,
  ) {
    let (id, surface) = match request {
      wp_viewporter::Request::GetViewport { id, surface } => (id, surface),
      _ => return,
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
  }
}

impl Dispatch<wp_viewport::WpViewport, ObjectId> for Desktop {
  #[cfg_attr(
    dylint_lib = "explicit016_no_wildcard_arm",
    allow(
      explicit016_no_wildcard_arm,
      reason = "the non-exhaustive viewport protocol requires an explicit fallback for any unrecognized request"
    )
  )]
  fn request(
    desktop: &mut Self,
    _: &Client,
    wire: &wp_viewport::WpViewport,
    request: wp_viewport::Request,
    surface: &ObjectId,
    _: &DisplayHandle,
    _: &mut DataInit<'_, Self>,
  ) {
    match request {
      wp_viewport::Request::Destroy => return,
      _ => {}
    }

    let slot = match desktop.surface(surface.clone()) {
      Ok(resolved_slot) => resolved_slot,
      Err(_missing_surface) => {
        wire.post_error(
          wp_viewport::Error::NoSurface,
          "viewport surface was destroyed",
        );
        return;
      }
    };

    match request {
      wp_viewport::Request::SetSource {
        x: -1.0,
        y: -1.0,
        width: -1.0,
        height: -1.0,
      } => {
        slot.pending_view.source = None;
      }
      wp_viewport::Request::SetSource {
        x,
        y,
        width,
        height,
      } => match Coordinates::from(x >= 0.0 && y >= 0.0 && width > 0.0 && height > 0.0) {
        Coordinates::Valid => {
          slot.pending_view.source = Some(Rectangle {
            origin: Point { x, y },
            size: Size { width, height },
          });
        }
        Coordinates::Invalid => {
          wire.post_error(wp_viewport::Error::BadValue, "invalid viewport coordinates")
        }
      },
      wp_viewport::Request::SetDestination {
        width: -1,
        height: -1,
      } => {
        slot.pending_view.destination = None;
      }
      wp_viewport::Request::SetDestination {
        width: width @ 1..,
        height: height @ 1..,
      } => {
        slot.pending_view.destination = Some(Size { width, height });
      }
      _ => wire.post_error(wp_viewport::Error::BadValue, "invalid viewport coordinates"),
    }
  }

  fn destroyed(
    desktop: &mut Self,
    _: ClientId,
    wire: &wp_viewport::WpViewport,
    surface: &ObjectId,
  ) {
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
  }
}
