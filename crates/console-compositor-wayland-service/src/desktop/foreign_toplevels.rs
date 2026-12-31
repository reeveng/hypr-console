//! Publish mapped windows to Wayland desktop clients.

use super::{CursorImage, CursorRevision, Desktop, Picture, PictureRevision, Window};
use crate::buffers::MAX_SIDE;
use crate::presentation::Cursor;
use crate::protocol::{HandleRequest, RequestContext};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply};
use console_core_geometry::Size;
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_operating_system::wayland::protocols::ext::foreign_toplevel_list::v1::server::{
  ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1,
  ext_foreign_toplevel_list_v1::{self, ExtForeignToplevelListV1},
};
use console_operating_system::wayland::server::backend::ClientId;
use console_operating_system::wayland::server::{
  Client, DataInit, DisplayHandle, GlobalDispatch, New, Resource,
};
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Mapping {
  pub(super) window: u64,
  generation: u64,
}

impl Mapping {
  pub fn identifier(self) -> Result<String, Never> {
    Ok(format!("console-{:016x}", self.generation))
  }
}

struct Listing {
  mapping: Mapping,
  handles: Vec<ExtForeignToplevelHandleV1>,
}

#[derive(Default)]
pub(super) struct Announcements {
  listeners: Vec<ExtForeignToplevelListV1>,
  windows: BTreeMap<u64, Listing>,
  generation: u64,
}

pub(super) enum Property<'a> {
  Title(&'a str),
  AppId(&'a str),
}

pub struct Capture<'desktop> {
  pub pictures: Vec<Picture<'desktop>>,
  pub logical: Size<u32>,
  pub pixels: Size<u32>,
  pub cursor: CursorImage<'desktop>,
}

#[derive(PartialEq)]
pub struct Revision {
  pictures: Vec<PictureRevision>,
  cursor: CursorRevision,
}

impl Capture<'_> {
  pub fn revision(&self) -> Result<Revision, Never> {
    let Ok(cursor) = self.cursor.revision();
    let pictures = self
      .pictures
      .iter()
      .map(|picture| PictureRevision {
        surface: picture.surface.id(),
        revision: picture.revision,
        area: picture.area,
        transform: picture.transform,
        source: picture.source,
        border: None,
        buffer_size: picture.frame.size,
        damage: None,
      })
      .collect();

    Ok(Revision { pictures, cursor })
  }
}

impl Desktop {
  pub fn window_capture(
    &self,
    mapping: Mapping,
    cursor: Cursor,
  ) -> Result<Option<Capture<'_>>, Never> {
    let Ok(live) = self.foreign_toplevels.mapping(mapping.window);

    let current = match live.reject(|current| *current != mapping) {
      Some(current) => current,
      None => return Ok(None),
    };
    let Ok(found) = self.window_by_id(current.window);
    let window = match found {
      Some(window) => window,
      None => return Ok(None),
    };

    let Ok(width) = fitted::<i32, u32>(window.managed.desired.area.size.width);
    let Ok(height) = fitted::<i32, u32>(window.managed.desired.area.size.height);
    let logical = Size { width, height };
    let Ok(output) = self.window_display(mapping.window);
    let Ok(percent) = output.scale.percent();
    let scaled = |length| {
      let numerator = u64::from(length)
        .within_limits_multiply(u64::from(percent))
        .within_limits_add(50);
      let Ok(pixels) = fitted::<u64, u32>(numerator.within_limits_divide(100));
      pixels.max(1)
    };
    let pixels = Size {
      width: scaled(width),
      height: scaled(height),
    };

    match (width, height, pixels.width, pixels.height) {
      (1.., 1.., ..=MAX_SIDE, ..=MAX_SIDE) => {}
      (_, _, _, _) => return Ok(None),
    }

    let origin = window.managed.desired.area.origin;
    let mut scene = super::Pictures::Empty;
    let Ok(()) = self.compose_window(window, &mut scene);
    let Ok(mut pictures) = scene.into_vec();

    for picture in &mut pictures {
      let Ok(local) = super::subtract(picture.area.origin, origin);
      picture.area.origin = local;
    }

    let Ok(pointer) = self.window_capture_pointer(cursor, window, origin);

    Ok(Some(Capture {
      pictures,
      logical,
      pixels,
      cursor: pointer,
    }))
  }

  fn window_capture_pointer(
    &self,
    cursor: Cursor,
    window: &Window,
    origin: console_core_geometry::Point<i32>,
  ) -> Result<CursorImage<'_>, Never> {
    let at = match cursor {
      Cursor::Hidden => None,
      Cursor::Visible => {
        let Ok(at) = self.cursor();
        at.and_then(|at_2| {
          let Ok(target) = self.pointer_target(at_2, None, None);
          let _window = target.reject(|target_2| target_2.root != window.surface)?;
          let Ok(local) = super::subtract(at_2, origin);
          Some(local)
        })
      }
    };

    match at {
      Some(position) => self.cursor_image(position),
      None => Ok(CursorImage::Hidden),
    }
  }
}

impl Announcements {
  pub fn mapped(&mut self, display: &DisplayHandle, window: &Window) -> Result<(), Never> {
    let generation = {
      let optional_generation = self.generation.checked_add(1);

      match optional_generation {
        Some(matched_generation) => matched_generation,
        ::core::option::Option::None => return Ok(()),
      }
    };

    self.generation = generation;
    let mut listing = Listing {
      mapping: Mapping {
        window: window.managed.id,
        generation,
      },
      handles: Vec::new(),
    };

    for listener in &self.listeners {
      let Ok(()) = listing.announce(display, listener, window);
    }

    let _previous = self.windows.insert(window.managed.id, listing);

    Ok(())
  }

  pub fn unmapped(&mut self, window: u64) -> Result<Option<Mapping>, Never> {
    let listing = {
      let optional_listing = self.windows.remove(&window);

      match optional_listing {
        Some(matched_listing) => matched_listing,
        ::core::option::Option::None => return Ok(None),
      }
    };

    for handle in listing.handles {
      handle.closed();
    }

    Ok(Some(listing.mapping))
  }

  pub fn property_changed(&self, window: u64, change: Property<'_>) -> Result<(), Never> {
    let listing = match self.windows.get(&window) {
      Some(listing) => listing,
      None => return Ok(()),
    };

    for handle in &listing.handles {
      match change {
        Property::Title(title) => handle.title(title.to_owned()),
        Property::AppId(app_id) => handle.app_id(app_id.to_owned()),
      }

      handle.done();
    }

    Ok(())
  }

  pub fn mapping(&self, window: u64) -> Result<Option<Mapping>, Never> {
    Ok(self.windows.get(&window).map(|listing| listing.mapping))
  }
}

impl Listing {
  fn announce(
    &mut self,
    display: &DisplayHandle,
    listener: &ExtForeignToplevelListV1,
    window: &Window,
  ) -> Result<(), Never> {
    let client = match listener.client() {
      Some(client) => client,
      None => return Ok(()),
    };

    let handle = match client.create_resource::<ExtForeignToplevelHandleV1, Mapping, Desktop>(
      display,
      1,
      self.mapping,
    ) {
      Ok(handle) => handle,
      Err(_client_disconnected) => return Ok(()),
    };

    let Ok(identifier) = self.mapping.identifier();
    listener.toplevel(&handle);
    handle.identifier(identifier);
    handle.title(window.managed.identity.title.clone());
    handle.app_id(window.managed.identity.app_id.clone());
    handle.done();
    self.handles.push(handle);

    Ok(())
  }
}

pub fn register(display: &DisplayHandle) -> Result<(), Never> {
  let _global = display.create_global::<Desktop, ExtForeignToplevelListV1, ()>(1, ());

  Ok(())
}

impl GlobalDispatch<ExtForeignToplevelListV1, ()> for Desktop {
  fn bind(
    desktop: &mut Self,
    display: &DisplayHandle,
    _: &Client,
    resource: New<ExtForeignToplevelListV1>,
    _: &(),
    data: &mut DataInit<'_, Self>,
  ) {
    let listener = data.init(resource, ());

    for window in &desktop.windows {
      match desktop
        .foreign_toplevels
        .windows
        .get_mut(&window.managed.id)
      {
        Some(listing) => {
          let Ok(()) = listing.announce(display, &listener, window);
        }
        None => {}
      }
    }

    desktop.foreign_toplevels.listeners.push(listener);
  }
}

impl HandleRequest<ExtForeignToplevelListV1, ()> for Desktop {
  #[cfg_attr(
    dylint_lib = "explicit016_no_wildcard_arm",
    expect(
      explicit016_no_wildcard_arm,
      reason = "the non-exhaustive protocol request enum contains only Stop and Destroy at the advertised version"
    )
  )]
  fn request(
    desktop: &mut Self,
    listener: &ExtForeignToplevelListV1,
    request: ext_foreign_toplevel_list_v1::Request,
    _: &(),
    _: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use ext_foreign_toplevel_list_v1::Request;

    match request {
      Request::Stop => {
        let mut stopped = desktop
          .foreign_toplevels
          .listeners
          .extract_if(.., |wire| wire == listener);

        match stopped.next() {
          Some(wire) => wire.finished(),
          None => {}
        }
      }
      Request::Destroy => {}
      _ => {}
    }

    Ok(())
  }

  fn destroyed(
    desktop: &mut Self,
    _: ClientId,
    listener: &ExtForeignToplevelListV1,
    _: &(),
  ) -> Result<(), Never> {
    desktop
      .foreign_toplevels
      .listeners
      .retain(|wire| wire != listener);

    Ok(())
  }
}

impl HandleRequest<ExtForeignToplevelHandleV1, Mapping> for Desktop {
  fn request(
    _: &mut Self,
    _: &ExtForeignToplevelHandleV1,
    _: <ExtForeignToplevelHandleV1 as Resource>::Request,
    _: &Mapping,
    _: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    Ok(())
  }

  fn destroyed(
    desktop: &mut Self,
    _: ClientId,
    handle: &ExtForeignToplevelHandleV1,
    mapping: &Mapping,
  ) -> Result<(), Never> {
    let listing = desktop
      .foreign_toplevels
      .windows
      .get_mut(&mapping.window)
      .reject(|listing| listing.mapping != *mapping);

    match listing {
      Some(matching) => matching.handles.retain(|wire| wire != handle),
      None => {}
    }

    Ok(())
  }
}
