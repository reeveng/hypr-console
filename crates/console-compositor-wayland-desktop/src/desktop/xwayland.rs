//! Pair the two asynchronously arriving halves of a rootless X11 window.
//! Only the Wayland connection inherited by our X server can see this global.

use super::*;
use crate::protocol::{HandleRequest, RequestContext};
use console_compositor_core::window::{Identity, ManagedWindow};
use console_core_arithmetic::WithinLimitsAdd;
use console_operating_system::wayland::protocols::xwayland::shell::v1::server::{
  xwayland_shell_v1::{self, XwaylandShellV1},
  xwayland_surface_v1::{self, XwaylandSurfaceV1},
};
use console_operating_system::wayland::server::{Client, DataInit, GlobalDispatch, New};

pub enum Close {
  Request,
  Disconnect,
}

#[derive(Clone, Copy)]
pub enum Placement {
  Managed(Option<Rectangle<i32>>),
  OverrideRedirect(Rectangle<i32>),
}

pub(super) struct PendingFloating {
  pub(super) workspace: WorkspaceId,
  pub(super) area: Rectangle<i32>,
}

pub(super) enum Association {
  Waiting,
  Pending(u64),
  Committed(u64, wl_surface::WlSurface),
  Paired,
}

impl GlobalDispatch<XwaylandShellV1, ClientId> for Desktop {
  fn can_view(client: Client, owner: &ClientId) -> bool {
    client.id() == *owner
  }

  fn bind(
    _: &mut Self,
    _: &DisplayHandle,
    client: &Client,
    id: New<XwaylandShellV1>,
    owner: &ClientId,
    data: &mut DataInit<'_, Self>,
  ) {
    match Equality::from(client.id() == *owner) {
      Equality::Equal => {
        let _wire = data.init(id, ());
      }
      Equality::Unequal => data.post_error(id, 0_u32, "private Xwayland connection"),
    }
  }
}

pub fn register(display: &DisplayHandle, owner: ClientId) -> Result<(), Never> {
  let _global = display.create_global::<Desktop, XwaylandShellV1, _>(1, owner);
  Ok(())
}

impl HandleRequest<XwaylandShellV1, ()> for Desktop {
  fn request(
    desktop: &mut Self,
    shell: &XwaylandShellV1,
    request: xwayland_shell_v1::Request,
    _: &(),
    RequestContext { init: data, .. }: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    match request {
      xwayland_shell_v1::Request::GetXwaylandSurface { id, surface } => {
        match (
          desktop.room_for_window(&surface),
          desktop.x11_surfaces.contains_key(&surface.id()),
        ) {
          (Ok(()), false) => {
            let _old = desktop
              .x11_surfaces
              .insert(surface.id(), Association::Waiting);
            let _wire = data.init(id, surface);
          }
          _ => shell.post_error(xwayland_shell_v1::Error::Role, "surface already has a role"),
        }
      }
      _ => {}
    }

    Ok(())
  }
}

impl HandleRequest<XwaylandSurfaceV1, wl_surface::WlSurface> for Desktop {
  fn request(
    desktop: &mut Self,
    wire: &XwaylandSurfaceV1,
    request: xwayland_surface_v1::Request,
    surface: &wl_surface::WlSurface,
    _: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use xwayland_surface_v1::Error;

    match request {
      xwayland_surface_v1::Request::SetSerial {
        serial_lo,
        serial_hi,
      } => {
        let serial = u64::from(serial_lo) | u64::from(serial_hi).wrapping_shl(32);

        match (desktop.x11_surfaces.get_mut(&surface.id()), serial) {
          (_, 0) => wire.post_error(Error::InvalidSerial, "zero association serial"),
          (Some(state @ Association::Waiting), _) => *state = Association::Pending(serial),
          _ => wire.post_error(Error::AlreadyAssociated, "surface already associated"),
        }
      }
      _ => {}
    }

    Ok(())
  }
}

impl Desktop {
  pub(super) fn commit_x11_serial(
    &mut self,
    id: &ObjectId,
    surface: &wl_surface::WlSurface,
  ) -> Result<(), Never> {
    match self.x11_surfaces.get_mut(id) {
      Some(state) => match *state {
        Association::Pending(serial) => *state = Association::Committed(serial, surface.clone()),
        Association::Waiting | Association::Paired | Association::Committed(..) => {}
      },
      None => {}
    }

    Ok(())
  }

  #[doc = "Transfer pixels committed before the X event into the window model."]
  pub fn associate_x11(
    &mut self,
    display: &DisplayHandle,
    serial: u64,
    xid: u32,
    identity: &Identity,
    mode: WindowMode,
    placement: Placement,
  ) -> Result<Option<u64>, Never> {
    let candidate = self
      .x11_surfaces
      .iter_mut()
      .find_map(|(_, state)| match state {
        Association::Committed(number, surface) => match Equality::from(*number == serial) {
          Equality::Equal => {
            let paired = surface.clone();
            *state = Association::Paired;
            Some(paired)
          }
          Equality::Unequal => None,
        },
        Association::Waiting | Association::Paired | Association::Pending(_) => None,
      });
    let surface = match candidate {
      Some(surface) => surface,
      None => return Ok(None),
    };
    let slot = match self.surface(surface.id()) {
      Ok(entry) => entry,
      Err(_missing) => return Ok(None),
    };

    match Equality::from(matches!(slot.role, Role::Unassigned)) {
      Equality::Equal => slot.role = Role::Toplevel,
      Equality::Unequal => return Ok(None),
    }

    let frame = slot.frame.take();
    self.next_window = self.next_window.within_limits_add(1);
    let id = self.next_window;
    let Ok(mut managed) = ManagedWindow::new(id);
    managed.identity.clone_from(identity);
    let Ok(()) = managed.remember_mode(mode);
    let Ok((pending_floating, focus)) = self.initial_x11_placement(placement);
    let mut window = Window {
      #[cfg(feature = "kms")]
      content: window::Content::Available,
      pending_buffer: None,
      phase: Phase::Ready(managed.desired),
      managed,
      surface,
      protocol: window::Protocol::X11 {
        xid,
        close: None,
        focus,
        pending_floating,
      },
      frame,
      revision: 1,
      #[cfg(feature = "kms")]
      scanout: None,
    };
    let mapped = Presence::from(window.frame.is_some());

    match mapped {
      Presence::Present => {
        let Ok(()) = window.managed.mapped();
        let Ok(()) = self.foreign_toplevels.mapped(display, &window);
      }
      Presence::Absent => {}
    }

    let Ok(membership) = window.workspace_change(None);
    self.windows.push(window);
    let Ok(()) = self.update_workspace_membership(id, membership);

    self.associate_x11_request_repaint(id, mapped, focus)
  }

  fn associate_x11_request_repaint(
    &mut self,
    id: u64,
    mapped: Presence,
    focus: FocusOnMap,
  ) -> Result<Option<u64>, Never> {
    match mapped {
      Presence::Present => {
        let Ok(()) = self.activate_mapped_window(id, focus);
      }
      Presence::Absent => {}
    }

    let Ok(()) = self.request_repaint();
    Ok(Some(id))
  }

  fn initial_x11_placement(
    &self,
    placement: Placement,
  ) -> Result<(Option<PendingFloating>, FocusOnMap), Never> {
    let (area, focus) = match placement {
      Placement::Managed(None) => return Ok((None, FocusOnMap::Activate)),
      Placement::Managed(Some(area)) => (area, FocusOnMap::Activate),
      Placement::OverrideRedirect(area) => (area, FocusOnMap::Preserve),
    };
    let Ok(workspace) = self.workspaces.foreground();
    let Ok(display) = self.workspace_display(workspace);
    let Ok(fitted) = display.fit(area);
    let pending = PendingFloating {
      workspace: workspace.clone(),
      area: fitted,
    };
    Ok((Some(pending), focus))
  }

  pub fn x11_properties(&mut self, id: u64, identity: &Identity) -> Result<(), Never> {
    let window = match self.windows.iter_mut().find(|entry| entry.managed.id == id) {
      Some(window) => window,
      None => return Ok(()),
    };
    window.managed.identity.clone_from(identity);
    self.property_revision = self.property_revision.wrapping_add(1);
    let Ok(()) = self
      .foreign_toplevels
      .property_changed(id, foreign_toplevels::Property::AppId(&identity.app_id));
    self
      .foreign_toplevels
      .property_changed(id, foreign_toplevels::Property::Title(&identity.title))
  }

  pub fn x11_state(
    &mut self,
    id: u64,
    xid: u32,
  ) -> Result<Option<(WindowState, Option<Close>)>, Never> {
    let window = match self.windows.iter_mut().find(|entry| entry.managed.id == id) {
      Some(found) => found,
      None => return Ok(None),
    };
    Self::x11_state_with_window(xid, window)
  }

  fn x11_state_with_window(
    xid: u32,
    window: &mut Window,
  ) -> Result<Option<(WindowState, Option<Close>)>, Never> {
    Ok(match &mut window.protocol {
      window::Protocol::X11 {
        pending_floating: Some(_),
        ..
      } => None,
      window::Protocol::X11 {
        xid: current,
        close,
        pending_floating: None,
        ..
      } => match Equality::from(*current == xid) {
        Equality::Equal => Some((window.managed.desired, close.take())),
        Equality::Unequal => None,
      },
      window::Protocol::Xdg { .. } => None,
    })
  }

  pub fn unmap_x11(&mut self, id: u64) -> Result<(), Never> {
    let removed = self
      .windows
      .extract_if(.., |window| {
        matches!(
          (window.managed.id == id, &window.protocol),
          (true, window::Protocol::X11 { .. })
        )
      })
      .next();

    match removed {
      Some(window) => {
        let surface = window.surface.id();
        let Ok(()) = self.cancel_touch(Cancel::Surface(&surface));
        let Ok(()) = self.clipboard.drag_surface_unmapped(&surface);
        let Ok(()) = self.end_window_mapping(id);
        let _removed = self.workspace_request(workspaces::Request::Remove { window: id });
        let Ok(()) = self.request_repaint();
      }
      None => {}
    }

    Ok(())
  }
}
