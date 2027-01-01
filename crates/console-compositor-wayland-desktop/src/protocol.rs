//! Wayland globals and dispatch. Geometry and configure policy belong to the
//! desktop state and the toplevel machine.

use crate::desktop::Desktop;
use crate::popup::Shell;
use console_compositor_core::WindowMode;
use console_compositor_wayland_buffers::{
  Buffer, BufferError, BufferSpec, PixelFormat, Pool, PoolResource,
};
use console_core_geometry::{Point, Rectangle, Size};
use console_core_never::Never;
use console_core_screen_orientation::{PictureTransform, Reflection, Transform};
use console_operating_system::wayland::protocols::xdg::shell::server::{
  xdg_popup, xdg_positioner, xdg_surface, xdg_toplevel, xdg_wm_base,
};
use console_operating_system::wayland::server::backend::ClientId;
use console_operating_system::wayland::server::protocol::{
  wl_buffer, wl_callback, wl_compositor, wl_output, wl_shm, wl_shm_pool, wl_surface,
};
use console_operating_system::wayland::server::{
  Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
};

pub fn unsupported_request<Wire: Resource>(wire: &Wire, opcode: u16) -> Result<(), Never> {
  console_core_logging::warn!(
    "compositor: unsupported {} request {opcode} for version {}",
    Wire::interface().name,
    wire.version()
  );

  Ok(())
}

/// Keep the authenticated peer and its connection together for the client's lifetime.
pub fn connect(
  display: &mut DisplayHandle,
  stream: std::os::unix::net::UnixStream,
) -> std::io::Result<()> {
  let pid = console_operating_system::sockets::peer_process(&stream)?;
  let connection = stream.try_clone()?;
  let metadata: Box<dyn console_operating_system::wayland::server::backend::ClientData> =
    Box::new(crate::Peer { pid, connection });
  let _client = display.insert_client(stream, From::from(metadata))?;
  Ok(())
}

pub fn globals(display: &DisplayHandle) -> Result<(), Never> {
  let Ok(()) = crate::subsurface::register(display);
  let Ok(()) = crate::clipboard::register(display);
  let Ok(()) = crate::layer_shell::register(display);
  let Ok(()) = crate::idle::register(display);
  let Ok(()) = crate::screencopy::register(display);
  let Ok(()) = crate::desktop::session_lock::register(display);
  let Ok(()) = crate::desktop::viewport::register(display);
  let Ok(()) = crate::image_capture::register(display);
  let Ok(()) = crate::desktop::foreign_toplevels::register(display);
  let Ok(()) = crate::seat::register(display);
  let _compositor = display.create_global::<Desktop, wl_compositor::WlCompositor, ()>(4, ());
  let _memory = display.create_global::<Desktop, wl_shm::WlShm, ()>(1, ());
  let Ok(()) = crate::desktop::output::register(display);
  let _shell = display.create_global::<Desktop, xdg_wm_base::XdgWmBase, ()>(3, ());

  crate::desktop::color::register(display)
}

pub(crate) struct RequestContext<'a, 'init> {
  pub client: &'a Client,
  pub display: &'a DisplayHandle,
  pub init: &'a mut DataInit<'init, Desktop>,
}

pub(crate) trait HandleRequest<Wire: Resource, Data> {
  fn request(
    desktop: &mut Self,
    wire: &Wire,
    request: Wire::Request,
    data: &Data,
    context: RequestContext<'_, '_>,
  ) -> Result<(), Never>;

  fn destroyed(_: &mut Self, _: ClientId, _: &Wire, _: &Data) -> Result<(), Never> {
    Ok(())
  }
}

impl<Wire: Resource, Data> Dispatch<Wire, Data> for Desktop
where
  Desktop: HandleRequest<Wire, Data>,
{
  fn request(
    desktop: &mut Self,
    client: &Client,
    wire: &Wire,
    request: Wire::Request,
    data: &Data,
    display: &DisplayHandle,
    init: &mut DataInit<'_, Self>,
  ) {
    let context = RequestContext {
      client,
      display,
      init,
    };
    let Ok(()) = HandleRequest::request(desktop, wire, request, data, context);
  }

  fn destroyed(desktop: &mut Self, client: ClientId, wire: &Wire, data: &Data) {
    let Ok(()) = HandleRequest::destroyed(desktop, client, wire, data);
  }
}

pub(crate) trait SimpleGlobal: Resource {}

impl<Wire: SimpleGlobal + 'static> GlobalDispatch<Wire, ()> for Desktop
where
  Desktop: Dispatch<Wire, ()>,
{
  fn bind(
    _: &mut Self,
    _: &DisplayHandle,
    _: &Client,
    resource: New<Wire>,
    _: &(),
    data: &mut DataInit<'_, Self>,
  ) {
    let _bound = data.init(resource, ());
  }
}

impl SimpleGlobal for wl_compositor::WlCompositor {}

impl SimpleGlobal for xdg_wm_base::XdgWmBase {}

impl GlobalDispatch<wl_shm::WlShm, ()> for Desktop {
  fn bind(
    _: &mut Self,
    _: &DisplayHandle,
    _: &Client,
    resource: New<wl_shm::WlShm>,
    _: &(),
    data: &mut DataInit<'_, Self>,
  ) {
    let bound = data.init(resource, ());
    bound.format(wl_shm::Format::Argb8888);
    bound.format(wl_shm::Format::Xrgb8888);
  }
}

impl HandleRequest<wl_compositor::WlCompositor, ()> for Desktop {
  fn request(
    state: &mut Self,
    compositor: &wl_compositor::WlCompositor,
    request: wl_compositor::Request,
    _: &(),
    RequestContext { init: data, .. }: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use wl_compositor::{REQ_CREATE_REGION_SINCE, REQ_CREATE_SURFACE_SINCE, Request};
    let opcode = request.opcode();

    match (compositor.version(), request) {
      (REQ_CREATE_SURFACE_SINCE.., Request::CreateSurface { id }) => {
        match state.room_for_surface() {
          Ok(()) => {
            let surface = data.init(id, crate::desktop::color::SurfaceColor::default());
            let Ok(()) = state.add_surface(&surface);
          }
          Err(fault) => compositor.post_error(0_u32, format!("surface unavailable: {fault:?}")),
        }
      }
      (REQ_CREATE_REGION_SINCE.., Request::CreateRegion { id }) => {
        let region = data.init(id, ());
        let Ok(()) = state.regions.register(&region);
      }
      (_, _) => {
        let Ok(()) = unsupported_request(compositor, opcode);
      }
    }

    Ok(())
  }
}

impl HandleRequest<wl_surface::WlSurface, crate::desktop::color::SurfaceColor> for Desktop {
  fn request(
    state: &mut Self,
    surface: &wl_surface::WlSurface,
    request: wl_surface::Request,
    _: &crate::desktop::color::SurfaceColor,
    RequestContext {
      display,
      init: data,
      ..
    }: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use wl_surface::{
      REQ_ATTACH_SINCE, REQ_COMMIT_SINCE, REQ_DAMAGE_BUFFER_SINCE, REQ_DAMAGE_SINCE,
      REQ_DESTROY_SINCE, REQ_FRAME_SINCE, REQ_SET_BUFFER_SCALE_SINCE,
      REQ_SET_BUFFER_TRANSFORM_SINCE, REQ_SET_INPUT_REGION_SINCE, REQ_SET_OPAQUE_REGION_SINCE,
      Request,
    };
    let opcode = request.opcode();
    let accepted = match (surface.version(), request) {
      (REQ_ATTACH_SINCE.., Request::Attach { buffer, x, y }) => {
        let offset = console_core_geometry::Point { x, y };

        state.attach(surface, buffer, offset)
      }
      (REQ_COMMIT_SINCE.., Request::Commit) => state.commit(surface, display),
      (REQ_FRAME_SINCE.., Request::Frame { callback }) => {
        let bound = data.init(callback, ());

        state.request_frame(surface, bound)
      }
      (REQ_SET_BUFFER_SCALE_SINCE.., Request::SetBufferScale { scale }) => {
        Self::request_scale(state, surface, scale)
      }
      (REQ_SET_INPUT_REGION_SINCE.., Request::SetInputRegion { region }) => {
        let Ok(input) = state.regions.snapshot(region.as_ref());
        state.input_region(surface, input)
      }
      (REQ_SET_BUFFER_TRANSFORM_SINCE.., Request::SetBufferTransform { transform }) => {
        let Ok(parsed) = buffer_transform(transform);

        Self::request_parsed(state, surface, parsed)
      }
      (
        REQ_DAMAGE_SINCE..,
        Request::Damage {
          x,
          y,
          width,
          height,
        },
      ) => state.damage_surface(
        surface,
        Rectangle {
          origin: Point { x, y },
          size: Size { width, height },
        },
      ),
      (
        REQ_DAMAGE_BUFFER_SINCE..,
        Request::DamageBuffer {
          x,
          y,
          width,
          height,
        },
      ) => state.damage_buffer(
        surface,
        Rectangle {
          origin: Point { x, y },
          size: Size { width, height },
        },
      ),
      (REQ_DESTROY_SINCE.., Request::Destroy)
      | (REQ_SET_OPAQUE_REGION_SINCE.., Request::SetOpaqueRegion { .. }) => Ok(()),
      (_, _) => {
        let Ok(()) = unsupported_request(surface, opcode);

        Ok(())
      }
    };

    Self::request_with_accepted(surface, accepted)
  }

  fn destroyed(
    state: &mut Self,
    _: ClientId,
    surface: &wl_surface::WlSurface,
    _: &crate::desktop::color::SurfaceColor,
  ) -> Result<(), Never> {
    let Ok(()) = state.forget_surface(surface.id());

    Ok(())
  }
}

impl Desktop {
  fn request_scale(
    state: &mut Self,
    surface: &wl_surface::WlSurface,
    scale: i32,
  ) -> core::result::Result<(), crate::desktop::Rejected> {
    match scale {
      1.. => state.buffer_scale(surface, scale.cast_unsigned()),
      ..=0 => {
        surface.post_error(
          wl_surface::Error::InvalidScale,
          "buffer scale must be positive",
        );
        Ok(())
      }
    }
  }

  fn request_parsed(
    state: &mut Self,
    surface: &wl_surface::WlSurface,
    parsed: Option<PictureTransform>,
  ) -> core::result::Result<(), crate::desktop::Rejected> {
    match parsed {
      Some(orientation) => state.buffer_transform(surface, orientation),
      None => {
        surface.post_error(
          wl_surface::Error::InvalidTransform,
          "unknown buffer transform",
        );
        Ok(())
      }
    }
  }

  fn request_with_accepted(
    surface: &wl_surface::WlSurface,
    accepted: core::result::Result<(), crate::desktop::Rejected>,
  ) -> Result<(), Never> {
    match accepted {
      Ok(()) => {}
      Err(fault) => surface.post_error(
        wl_surface::Error::InvalidSize,
        format!("surface request rejected: {fault:?}"),
      ),
    }

    Ok(())
  }
}

fn buffer_transform(
  transform: WEnum<wl_output::Transform>,
) -> Result<Option<PictureTransform>, Never> {
  let (rotation, reflection) = match transform {
    WEnum::Value(wl_output::Transform::Normal) => (Transform::Normal, Reflection::None),
    WEnum::Value(wl_output::Transform::_90) => (Transform::Degrees90, Reflection::None),
    WEnum::Value(wl_output::Transform::_180) => (Transform::Degrees180, Reflection::None),
    WEnum::Value(wl_output::Transform::_270) => (Transform::Degrees270, Reflection::None),
    WEnum::Value(wl_output::Transform::Flipped) => {
      (Transform::Normal, Reflection::AcrossVerticalAxis)
    }
    WEnum::Value(wl_output::Transform::Flipped90) => {
      (Transform::Degrees90, Reflection::AcrossVerticalAxis)
    }
    WEnum::Value(wl_output::Transform::Flipped180) => {
      (Transform::Degrees180, Reflection::AcrossVerticalAxis)
    }
    WEnum::Value(wl_output::Transform::Flipped270) => {
      (Transform::Degrees270, Reflection::AcrossVerticalAxis)
    }
    WEnum::Unknown(_) | WEnum::Value(_) => return Ok(None),
  };

  Ok(Some(PictureTransform {
    rotation,
    reflection,
  }))
}

impl HandleRequest<wl_shm::WlShm, ()> for Desktop {
  fn request(
    _: &mut Self,
    memory: &wl_shm::WlShm,
    request: wl_shm::Request,
    _: &(),
    RequestContext { init: data, .. }: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use wl_shm::{REQ_CREATE_POOL_SINCE, Request};
    let opcode = request.opcode();

    match (memory.version(), request) {
      (REQ_CREATE_POOL_SINCE.., Request::CreatePool { id, fd, size }) => {
        match Pool::new(fd, size) {
          Ok(pool) => {
            let _pool = data.init(id, pool);
          }
          Err(fault) => {
            let Ok((code, message)) = buffer_error(fault);
            memory.post_error(code, message);
          }
        }
      }
      (_, _) => {
        let Ok(()) = unsupported_request(memory, opcode);
      }
    }

    Ok(())
  }
}

impl HandleRequest<wl_shm_pool::WlShmPool, Pool> for Desktop {
  fn request(
    _: &mut Self,
    pool: &wl_shm_pool::WlShmPool,
    request: wl_shm_pool::Request,
    backing: &Pool,
    RequestContext { init: data, .. }: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use wl_shm_pool::{REQ_CREATE_BUFFER_SINCE, REQ_DESTROY_SINCE, REQ_RESIZE_SINCE, Request};
    let opcode = request.opcode();

    match (pool.version(), request) {
      (
        REQ_CREATE_BUFFER_SINCE..,
        Request::CreateBuffer {
          id,
          offset,
          width,
          height,
          stride,
          format,
        },
      ) => {
        let created = pixel_format(format).and_then(|format_2| {
          Buffer::new(
            PoolResource(pool.clone()),
            BufferSpec {
              offset,
              width,
              height,
              stride,
              format: format_2,
            },
          )
        });

        match created {
          Ok(buffer) => {
            let _buffer = data.init(id, buffer);
          }
          Err(fault) => {
            let Ok((code, message)) = buffer_error(fault);
            pool.post_error(code, message);
          }
        }
      }
      (REQ_RESIZE_SINCE.., Request::Resize { size }) => match backing.resize(size) {
        Ok(()) => {}
        Err(fault) => {
          let Ok((code, message)) = buffer_error(fault);
          pool.post_error(code, message);
        }
      },
      (REQ_DESTROY_SINCE.., Request::Destroy) => {}
      (_, _) => {
        let Ok(()) = unsupported_request(pool, opcode);
      }
    }

    Ok(())
  }
}

fn pixel_format(format: WEnum<wl_shm::Format>) -> Result<PixelFormat, BufferError> {
  match format {
    WEnum::Value(wl_shm::Format::Argb8888) => Ok(PixelFormat::Premultiplied),
    WEnum::Value(wl_shm::Format::Xrgb8888) => Ok(PixelFormat::Opaque),
    WEnum::Value(_) | WEnum::Unknown(_) => Err(BufferError::Format),
  }
}

fn buffer_error(error: BufferError) -> Result<(wl_shm::Error, String), Never> {
  Ok(match error {
    BufferError::Format => (
      wl_shm::Error::InvalidFormat,
      "only ARGB8888 and XRGB8888 are supported".to_owned(),
    ),
    BufferError::Bounds => (
      wl_shm::Error::InvalidStride,
      "shared memory dimensions or offsets are out of range".to_owned(),
    ),
    BufferError::File(fault) => (
      wl_shm::Error::InvalidFd,
      format!("invalid shared memory file: {fault}"),
    ),
  })
}

impl HandleRequest<xdg_wm_base::XdgWmBase, ()> for Desktop {
  fn request(
    state: &mut Self,
    base: &xdg_wm_base::XdgWmBase,
    request: xdg_wm_base::Request,
    _: &(),
    RequestContext { init: data, .. }: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use xdg_wm_base::{
      REQ_CREATE_POSITIONER_SINCE, REQ_DESTROY_SINCE, REQ_GET_XDG_SURFACE_SINCE, REQ_PONG_SINCE,
      Request,
    };
    let opcode = request.opcode();

    match (base.version(), request) {
      (REQ_GET_XDG_SURFACE_SINCE.., Request::GetXdgSurface { id, surface }) => {
        let _shell = data.init(
          id,
          Shell {
            surface,
            base: base.clone(),
          },
        );
      }
      (REQ_CREATE_POSITIONER_SINCE.., Request::CreatePositioner { id }) => {
        let positioner = data.init(id, ());
        let Ok(()) = state.positioners.register(&positioner);
      }
      (REQ_DESTROY_SINCE.., Request::Destroy) | (REQ_PONG_SINCE.., Request::Pong { .. }) => {}
      (_, _) => {
        let Ok(()) = unsupported_request(base, opcode);
      }
    }

    Ok(())
  }
}

impl HandleRequest<xdg_surface::XdgSurface, Shell> for Desktop {
  fn request(
    state: &mut Self,
    shell: &xdg_surface::XdgSurface,
    request: xdg_surface::Request,
    role: &Shell,
    RequestContext { init: data, .. }: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use xdg_surface::{
      REQ_ACK_CONFIGURE_SINCE, REQ_DESTROY_SINCE, REQ_GET_POPUP_SINCE, REQ_GET_TOPLEVEL_SINCE,
      REQ_SET_WINDOW_GEOMETRY_SINCE, Request,
    };

    let surface = &role.surface;
    let opcode = request.opcode();

    match (shell.version(), request) {
      (REQ_GET_TOPLEVEL_SINCE.., Request::GetToplevel { id }) => {
        let Ok(()) = create_toplevel(state, shell, surface, id, data);
      }
      (
        REQ_GET_POPUP_SINCE..,
        Request::GetPopup {
          id,
          parent,
          positioner,
        },
      ) => {
        let Ok(()) = create_popup(
          state,
          shell,
          role,
          PopupCreation {
            id,
            parent,
            positioner,
          },
          data,
        );
      }
      (REQ_ACK_CONFIGURE_SINCE.., Request::AckConfigure { serial }) => {
        let Ok(()) = state.acknowledge(shell, serial);
      }
      (
        REQ_SET_WINDOW_GEOMETRY_SINCE..,
        Request::SetWindowGeometry {
          x,
          y,
          width: 1..,
          height: 1..,
        },
      ) => {
        let Ok(()) = state.window_geometry(surface, console_core_geometry::Point { x, y });
      }
      (REQ_SET_WINDOW_GEOMETRY_SINCE.., Request::SetWindowGeometry { .. }) => {
        shell.post_error(
          xdg_surface::Error::InvalidSize,
          "window geometry must be positive",
        );
      }
      (REQ_DESTROY_SINCE.., Request::Destroy) => {}
      (_, _) => {
        let Ok(()) = unsupported_request(shell, opcode);
      }
    }

    Ok(())
  }
}

fn create_toplevel(
  desktop: &mut Desktop,
  shell: &xdg_surface::XdgSurface,
  surface: &wl_surface::WlSurface,
  id: New<xdg_toplevel::XdgToplevel>,
  data: &mut DataInit<'_, Desktop>,
) -> Result<(), Never> {
  let created = match desktop.room_for_window(surface) {
    Ok(()) => {
      let window = data.init(id, ());

      desktop.add_window(surface.clone(), shell.clone(), window)
    }
    Err(fault) => Err(fault),
  };

  match created {
    Ok(()) => {}
    Err(fault) => shell.post_error(
      xdg_surface::Error::AlreadyConstructed,
      format!("toplevel unavailable: {fault:?}"),
    ),
  }

  Ok(())
}

struct PopupCreation {
  id: New<xdg_popup::XdgPopup>,
  parent: Option<xdg_surface::XdgSurface>,
  positioner: xdg_positioner::XdgPositioner,
}

fn create_popup(
  desktop: &mut Desktop,
  shell: &xdg_surface::XdgSurface,
  role: &Shell,
  request: PopupCreation,
  data: &mut DataInit<'_, Desktop>,
) -> Result<(), Never> {
  match desktop.room_for_window(&role.surface) {
    Ok(()) => {}
    Err(fault) => {
      shell.post_error(
        xdg_surface::Error::AlreadyConstructed,
        format!("popup surface unavailable: {fault:?}"),
      );

      return Ok(());
    }
  }

  let positioning = match desktop.positioners.positioning(&request.positioner) {
    Ok(positioning) => positioning,
    Err(crate::popup::DraftError::Incomplete | crate::popup::DraftError::Unavailable) => {
      role.base.post_error(
        xdg_wm_base::Error::InvalidPositioner,
        "popup positioner is incomplete",
      );

      return Ok(());
    }
  };
  let (parent, root) = match request.parent {
    Some(parent) => {
      let Ok(found) = desktop.popup_parent(&parent);

      match found {
        Some(pair) => pair,
        None => {
          role.base.post_error(
            xdg_wm_base::Error::InvalidPopupParent,
            "unknown popup parent",
          );

          return Ok(());
        }
      }
    }
    None => (role.surface.id(), role.surface.id()),
  };
  let wire = data.init(
    request.id,
    Shell {
      surface: role.surface.clone(),
      base: role.base.clone(),
    },
  );

  match desktop.add_popup(
    role.surface.clone(),
    shell.clone(),
    wire,
    parent,
    root,
    positioning,
  ) {
    Ok(()) => {}
    Err(fault) => {
      shell.post_error(
        xdg_surface::Error::AlreadyConstructed,
        format!("popup unavailable: {fault:?}"),
      );
    }
  }

  Ok(())
}

impl HandleRequest<xdg_toplevel::XdgToplevel, ()> for Desktop {
  fn request(
    state: &mut Self,
    window: &xdg_toplevel::XdgToplevel,
    request: xdg_toplevel::Request,
    _: &(),
    _: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use xdg_toplevel::{
      REQ_DESTROY_SINCE, REQ_MOVE_SINCE, REQ_RESIZE_SINCE, REQ_SET_APP_ID_SINCE,
      REQ_SET_FULLSCREEN_SINCE, REQ_SET_MAX_SIZE_SINCE, REQ_SET_MAXIMIZED_SINCE,
      REQ_SET_MIN_SIZE_SINCE, REQ_SET_MINIMIZED_SINCE, REQ_SET_PARENT_SINCE, REQ_SET_TITLE_SINCE,
      REQ_SHOW_WINDOW_MENU_SINCE, REQ_UNSET_FULLSCREEN_SINCE, REQ_UNSET_MAXIMIZED_SINCE, Request,
    };
    let opcode = request.opcode();

    match (window.version(), request) {
      (REQ_SET_APP_ID_SINCE.., Request::SetAppId { app_id }) => {
        let Ok(()) = state.app_id(window, app_id);
      }
      (REQ_SET_TITLE_SINCE.., Request::SetTitle { title }) => {
        let Ok(()) = state.title(window, title);
      }
      (REQ_SET_FULLSCREEN_SINCE.., Request::SetFullscreen { .. }) => {
        let _changed = state.request_window_mode(window, WindowMode::Fullscreen);
      }
      (REQ_UNSET_FULLSCREEN_SINCE.., Request::UnsetFullscreen) => {
        let _changed = state.request_window_mode(window, WindowMode::Tiled);
      }
      (REQ_DESTROY_SINCE.., Request::Destroy)
      | (REQ_SET_PARENT_SINCE.., Request::SetParent { .. })
      | (REQ_SHOW_WINDOW_MENU_SINCE.., Request::ShowWindowMenu { .. })
      | (REQ_MOVE_SINCE.., Request::Move { .. })
      | (REQ_RESIZE_SINCE.., Request::Resize { .. })
      | (REQ_SET_MAX_SIZE_SINCE.., Request::SetMaxSize { .. })
      | (REQ_SET_MIN_SIZE_SINCE.., Request::SetMinSize { .. })
      | (REQ_SET_MAXIMIZED_SINCE.., Request::SetMaximized)
      | (REQ_UNSET_MAXIMIZED_SINCE.., Request::UnsetMaximized)
      | (REQ_SET_MINIMIZED_SINCE.., Request::SetMinimized) => {}
      (_, _) => {
        let Ok(()) = unsupported_request(window, opcode);
      }
    }

    Ok(())
  }

  fn destroyed(
    state: &mut Self,
    _: ClientId,
    window: &xdg_toplevel::XdgToplevel,
    _: &(),
  ) -> Result<(), Never> {
    let Ok(()) = state.forget_window(window.id());

    Ok(())
  }
}

impl HandleRequest<wl_buffer::WlBuffer, Buffer> for Desktop {
  fn request(
    _: &mut Self,
    _: &wl_buffer::WlBuffer,
    _: wl_buffer::Request,
    _: &Buffer,
    _: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    Ok(())
  }
}

impl HandleRequest<wl_callback::WlCallback, ()> for Desktop {
  fn request(
    _: &mut Self,
    _: &wl_callback::WlCallback,
    _: wl_callback::Request,
    _: &(),
    _: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn only_the_two_advertised_formats_reach_the_buffer_pool() {
    assert!(matches!(
      pixel_format(WEnum::Value(wl_shm::Format::Argb8888)),
      Ok(PixelFormat::Premultiplied)
    ));
    assert!(matches!(
      pixel_format(WEnum::Value(wl_shm::Format::Xrgb8888)),
      Ok(PixelFormat::Opaque)
    ));

    for other in [
      WEnum::Value(wl_shm::Format::Rgb565),
      WEnum::Unknown(u32::MAX),
    ] {
      assert!(matches!(pixel_format(other), Err(BufferError::Format)));
    }
  }
}
