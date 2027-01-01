//! Popup lifecycle and stacking within the compositor's desktop.

use super::*;
use crate::popup::{PopupChildren, PopupContainment};
use console_compositor_wayland_seat::SelectionAccess;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_computer_concepts::Bit;

impl Desktop {
  #[must_use]
  pub fn popup_parent(
    &self,
    parent: &xdg_surface::XdgSurface,
  ) -> core::result::Result<Option<(ObjectId, ObjectId)>, console_core_never::Never> {
    match self
      .windows
      .iter()
      .find(|window| matches!(&window.protocol,window::Protocol::Xdg{shell,..} if shell==parent))
    {
      Some(window) => {
        let id = window.surface.id();
        return Ok(Some((id.clone(), id)));
      }
      ::core::option::Option::None => {}
    }

    Ok(
      self
        .popups
        .iter()
        .reject(|popup| popup.shell != *parent)
        .reject(|popup| popup.parent == popup.surface.id())
        .find(|popup| popup.phase != popup::Phase::Dismissed)
        .map(|popup| (popup.surface.id(), popup.root.clone())),
    )
  }

  pub fn add_popup(
    &mut self,
    surface: wl_surface::WlSurface,
    shell: xdg_surface::XdgSurface,
    wire: xdg_popup::XdgPopup,
    parent: ObjectId,
    root: ObjectId,
    positioner: Positioning,
  ) -> Result<(), Rejected> {
    let slot = self.surface(surface.id())?;
    slot.role = Role::Popup;
    let Ok(initial) = popup::Popup::initialize(&(), None);
    self.popups.push(Popup {
      surface,
      shell,
      wire,
      parent,
      root,
      positioner,
      reposition: None,
      phase: initial.state,
      grab: Grab::Passive,
    });

    Ok(())
  }

  pub fn window_geometry(
    &mut self,
    surface: &wl_surface::WlSurface,
    origin: Point<i32>,
  ) -> Result<(), Never> {
    let Ok(found) = self.surface_mut(&surface.id());

    match found {
      Some(slot) => slot.pending_origin = Some(origin),
      None => {}
    }

    Ok(())
  }

  pub(super) fn commit_popup(
    &mut self,
    surface: &wl_surface::WlSurface,
    pending: Attachment,
    damage: Option<PixelRegions>,
  ) -> Result<(), Never> {
    let id = surface.id();

    let popup = {
      let optional_popup = self.popups.iter().find(|popup| popup.surface == *surface);

      match optional_popup {
        Some(matched_popup) => matched_popup,
        ::core::option::Option::None => return release(pending),
      }
    };

    match console_core_computer_concepts::Equality::from(popup.parent == id) {
      console_core_computer_concepts::Equality::Equal => {
        popup
          .wire
          .post_error(0_u32, "popup must have a parent before its initial commit");
        return release(pending);
      }
      console_core_computer_concepts::Equality::Unequal => {}
    }

    let request = match &pending {
      Attachment::Unchanged => popup::Request::Commit,
      Attachment::Buffer(_) => {
        let Ok(mapping) = self.parent_mapping(&popup.parent);

        match mapping {
          ParentMapping::Mapped => popup::Request::Attach,
          ParentMapping::Unmapped => {
            let Ok(()) = self.dismiss_popup(&id);
            return release(pending);
          }
        }
      }
      Attachment::Detach => popup::Request::Detach,
    };

    let Ok(effect) = self.advance_popup(&id, request, &pending, damage);

    match effect {
      Some(popup::Effect::Unmap) => {
        let Ok(()) = self.dismiss_popup_children(&id);
      }
      Some(
        popup::Effect::Configure(_)
        | popup::Effect::ReadBuffer
        | popup::Effect::Close
        | popup::Effect::InvalidSerial
        | popup::Effect::UnconfiguredBuffer,
      )
      | None => {}
    }

    release(pending)
  }

  pub fn request_popup_reposition(
    &mut self,
    wire: &xdg_popup::XdgPopup,
    positioning: Positioning,
    token: u32,
  ) -> Result<(), Never> {
    let active = self
      .popups
      .iter_mut()
      .reject(|popup| popup.wire != *wire)
      .find(|popup| matches!(popup.phase.committed_area(), Ok(Some(_))));

    match active {
      Some(popup) => {
        popup.positioner = positioning;
        popup.reposition = Some(token);
      }
      None => {}
    }

    Ok(())
  }

  pub(super) fn refresh_popup_positions(&mut self) -> Result<(), Never> {
    let changes: Vec<_> = self
      .popups
      .iter()
      .flat_map(|popup| {
        let Ok(candidate) = self.popup_reconfiguration(popup);

        candidate.map(|area| (popup.surface.id(), area))
      })
      .collect();

    for (surface, area) in changes {
      let Ok(serial) = self.next_serial();
      let Ok(_configure) = self.advance_popup(
        &surface,
        popup::Request::OfferConfigure(popup::Configure { area, serial }),
        &Attachment::Unchanged,
        None,
      );
    }

    Ok(())
  }

  fn popup_reconfiguration(&self, popup: &Popup) -> Result<Option<Rectangle<i32>>, Never> {
    match popup.phase {
      popup::Phase::NeedsConfigure => return self.place_popup(popup),
      popup::Phase::Initial
      | popup::Phase::Awaiting(_)
      | popup::Phase::Ready(_)
      | popup::Phase::Dismissed => {}
    }

    self.popup_reconfiguration_reconfigure_from(popup)
  }

  fn popup_reconfiguration_reconfigure_from(
    &self,
    popup: &Popup,
  ) -> Result<Option<Rectangle<i32>>, Never> {
    match (popup.reposition, popup.positioner.mode) {
      (None, PositioningMode::Fixed) => return Ok(None),
      (None, PositioningMode::Reactive) | (Some(_), _) => {}
    }

    let Ok(configured) = popup.phase.reconfigure_from();
    Ok(configured.and_then(|previous| {
      let Ok(surface) = self.surface_ref(&popup.surface.id());
      let mapped = surface.and_then(|slot| slot.frame.as_ref()).is_some();
      let Ok(candidate) = self.place_popup(popup);

      candidate
        .reject(|_| !mapped)
        .reject(|area| (popup.reposition.is_none(), *area) == (true, previous))
    }))
  }

  fn place_popup(&self, popup: &Popup) -> Result<Option<Rectangle<i32>>, Never> {
    let Ok(location) = self.popup_origin(&popup.parent);
    Ok(location.map(|parent| {
      let display = match self
        .windows
        .iter()
        .find(|window| window.surface.id() == popup.root)
      {
        Some(window) => {
          let Ok(found) = self.window_display(window.managed.id);
          found
        }
        None => {
          let Ok(selected) = self.selected_display();
          let found = self
            .layers
            .iter()
            .find(|layer| layer.surface.id() == popup.root)
            .and_then(|layer| {
              let Ok(display) = self.display(layer.output);
              display
            });

          match found {
            Some(display) => display,
            None => selected,
          }
        }
      };
      let Ok(bounds) = display.area();
      let Ok(origin) = subtract(bounds.origin, parent);
      let Ok(area) = popup.positioner.rules.place(Rectangle {
        origin,
        size: bounds.size,
      });

      area
    }))
  }

  pub(super) fn advance_popup(
    &mut self,
    id: &ObjectId,
    request: popup::Request,
    pending: &Attachment,
    damage: Option<PixelRegions>,
  ) -> Result<Option<popup::Effect>, Never> {
    let popup = match self
      .popups
      .iter_mut()
      .find(|popup| popup.surface.id() == *id)
    {
      Some(found) => found,
      None => return Ok(None),
    };

    let Ok(previous) = popup.phase.committed_area();
    let Ok(effect) = popup.advance(request);

    match effect {
      Some(popup::Effect::Configure(configure)) => {
        let notice = match previous {
          Some(_old_geometry) => popup.reposition.take(),
          None => None,
        };

        match notice {
          Some(token) => {
            popup.wire.repositioned(token);
          }
          None => {}
        }

        let area = configure.area;
        popup.wire.configure(
          area.origin.x,
          area.origin.y,
          area.size.width,
          area.size.height,
        );
        popup.shell.configure(configure.serial);
      }
      Some(popup::Effect::ReadBuffer) => match pending {
        Attachment::Buffer(buffer) => {
          let popup_surface = popup.surface.clone();
          let Ok(found) = self.surfaces.get_mut(id);

          match found {
            Some(slot) => {
              let Ok(update) = copy_surface_buffer_into(
                &popup_surface,
                buffer,
                &mut slot.frame,
                damage,
                &self.pixel_conversion,
              );

              let Ok(()) = slot.cache_update(update);
            }
            None => {}
          }
        }
        Attachment::Unchanged | Attachment::Detach => {}
      },
      Some(popup::Effect::Unmap) => {
        popup.grab = Grab::Passive;
        popup.reposition = None;
        let Ok(found) = self.surface_mut(id);

        match found {
          Some(slot) => slot.cached = Content::Unmap,
          None => {}
        }
      }
      Some(popup::Effect::Close) => {
        popup.wire.popup_done();
        popup.grab = Grab::Passive;
        popup.reposition = None;
        let Ok(()) = self.clear_popup(id);
      }
      Some(popup::Effect::InvalidSerial) => {
        popup.shell.post_error(
          xdg_surface::Error::InvalidSerial,
          "popup configure serial is not pending",
        );
      }
      Some(popup::Effect::UnconfiguredBuffer) => {
        popup.shell.post_error(
          xdg_surface::Error::UnconfiguredBuffer,
          "acknowledge the popup configure before attaching a buffer",
        );
      }
      None => {}
    }

    Ok(effect)
  }

  #[must_use]
  pub(crate) fn popup_children(&self, id: &ObjectId) -> Result<PopupChildren, Never> {
    Ok(PopupChildren::from(self.popups.iter().any(|popup| {
      (popup.parent == *id, popup.surface.id() == *id) == (true, false)
    })))
  }

  pub fn forget_popup(&mut self, id: ObjectId) -> Result<(), Never> {
    let removed = self
      .popups
      .extract_if(.., |popup| popup.wire.id() == id)
      .next();

    let popup = match removed {
      Some(popup) => popup,
      None => return Ok(()),
    };
    let surface = popup.surface.id();
    let Ok(()) = self.dismiss_popup_children(&surface);
    let Ok(()) = self.clear_popup(&surface);
    let focused = self.seat.as_ref().and_then(|seat| {
      let Ok(keyboard_focus) = seat.keyboard_focus();
      keyboard_focus
    });

    match console_core_computer_concepts::Equality::from(focused == Some(&popup.surface)) {
      console_core_computer_concepts::Equality::Equal => {}
      console_core_computer_concepts::Equality::Unequal => return Ok(()),
    }

    let Ok(grabbed) = self.grabbed_popup();
    let parent = grabbed
      .reject(|parent| {
        !matches!(
          self.parent_mapping(&parent.surface.id()),
          Ok(ParentMapping::Mapped)
        )
      })
      .map(|parent| parent.surface.clone())
      .or_else(|| {
        self
          .windows
          .iter()
          .reject(|window| window.frame.is_none())
          .find(|window| window.surface.id() == popup.root)
          .map(|window| window.surface.clone())
      });
    let Ok(serial) = self.next_serial();

    match self.seat.as_mut() {
      Some(seat) => {
        let Ok(()) = seat.focus_keyboard(parent, serial);
      }
      None => {}
    }

    Ok(())
  }

  pub(super) fn dismiss_popup_children(&mut self, parent: &ObjectId) -> Result<(), Never> {
    let mut ancestors = HashSet::from([parent.clone()]);
    let mut descendants = Vec::new();

    for popup in &self.popups {
      let id = popup.surface.id();
      let child = ancestors
        .contains(&popup.parent)
        .then_some(id)
        .reject(|candidate| candidate == parent);

      match (child, popup.phase) {
        (
          Some(descendant),
          popup::Phase::Initial
          | popup::Phase::NeedsConfigure
          | popup::Phase::Awaiting(_)
          | popup::Phase::Ready(_),
        ) => {
          let _known = ancestors.insert(descendant.clone());
          descendants.push(descendant);
        }
        (None, _) | (Some(_), popup::Phase::Dismissed) => {}
      }
    }

    for child in descendants.into_iter().rev() {
      let Ok(_closed) =
        self.advance_popup(&child, popup::Request::Close, &Attachment::Unchanged, None);
    }

    Ok(())
  }

  fn dismiss_popup(&mut self, id: &ObjectId) -> Result<(), Never> {
    let Ok(()) = self.dismiss_popup_children(id);
    let Ok(_closed) = self.advance_popup(id, popup::Request::Close, &Attachment::Unchanged, None);

    Ok(())
  }

  fn clear_popup(&mut self, id: &ObjectId) -> Result<(), Never> {
    let Ok(found) = self.surface_mut(id);

    match found {
      Some(slot) => {
        slot.frame = None;
        slot.cached = Content::Unchanged;
      }
      None => {}
    }

    let Ok(()) = self.request_repaint();

    Ok(())
  }

  #[must_use]
  fn popup_origin(&self, surface: &ObjectId) -> Result<Option<Point<i32>>, Never> {
    let root_origin = self
      .windows
      .iter()
      .find(|window| window.surface.id() == *surface)
      .map(|window| window.managed.desired.area.origin)
      .or_else(|| {
        let Ok(layer) = self.layer_origin(surface);
        layer
      });

    match root_origin {
      Some(origin) => return Ok(Some(origin)),
      None => {}
    }

    let positions: HashMap<_, _> = self
      .layers
      .iter()
      .rev()
      .map(|layer| (layer.surface.id(), layer.area.origin))
      .chain(
        self
          .windows
          .iter()
          .rev()
          .map(|window| (window.surface.id(), window.managed.desired.area.origin)),
      )
      .collect();
    let popups: HashMap<_, _> = self
      .popups
      .iter()
      .rev()
      .map(|popup| (popup.surface.id(), popup))
      .collect();
    let mut surface_id = surface;
    let mut offsets = Vec::new();
    let Ok(limit) = fixed_index(self.popups.len());

    for _ in 0..=limit {
      match positions.get(surface_id) {
        Some(&base) => {
          let origin =
            offsets
              .into_iter()
              .rev()
              .fold(base, |parent: Point<i32>, offset: Point<i32>| Point {
                x: parent.x.within_limits_add(offset.x),
                y: parent.y.within_limits_add(offset.y),
              });
          return Ok(Some(origin));
        }
        None => {}
      }

      let popup = match popups.get(surface_id) {
        Some(popup) => popup,
        None => return Ok(None),
      };
      let Ok(committed) = popup.phase.committed_area();
      let area = match committed {
        Some(area) => area,
        None => return Ok(None),
      };
      offsets.push(area.origin);
      surface_id = &popup.parent;
    }

    Ok(None)
  }

  #[must_use]
  fn parent_mapping(&self, id: &ObjectId) -> Result<ParentMapping, Never> {
    match self
      .windows
      .iter()
      .find(|window| window.surface.id() == *id)
    {
      Some(window) => return Ok(ParentMapping::from(window.frame.is_some())),
      None => {}
    }

    let Ok(found) = self.surface_ref(id);
    Ok(ParentMapping::from(
      found.is_some_and(|surface| surface.frame.is_some()),
    ))
  }

  #[must_use]
  pub(super) fn popup_picture<'desktop>(
    &'desktop self,
    popup: &'desktop Popup,
    root: PictureRoot<'desktop>,
  ) -> core::result::Result<Option<Picture<'desktop>>, console_core_never::Never> {
    let Ok(mapping) = self.parent_mapping(&popup.parent);

    match mapping {
      ParentMapping::Mapped => {}
      ParentMapping::Unmapped => return Ok(None),
    }

    self.popup_picture_surface_ref(popup, root)
  }

  fn popup_picture_surface_ref<'desktop>(
    &'desktop self,
    popup: &'desktop Popup,
    root: PictureRoot<'desktop>,
  ) -> core::result::Result<Option<Picture<'desktop>>, console_core_never::Never> {
    let Ok(surface_ref) = self.surface_ref(&popup.surface.id());
    Ok(surface_ref.and_then(|slot| {
      let frame = slot.frame.as_ref()?;
      let Ok(popup_origin) = self.popup_origin(&popup.surface.id());
      let origin = popup_origin?;
      let window_origin = match slot.window_origin {
        Some(known) => known,
        None => Point { x: 0, y: 0 },
      };
      let Ok(origin_2) = subtract(origin, window_origin);
      let Ok(size) = slot.view.size(frame);

      Some(Picture {
        area: Rectangle {
          origin: origin_2,
          size,
        },
        frame,
        transform: slot.view.transform,
        source: None,
        border: None,
        surface: &popup.surface,
        revision: slot.revision,
        root,
      })
    }))
  }

  pub fn grab_popup(
    &mut self,
    wire: &xdg_popup::XdgPopup,
    shell: &Shell,
    seat_resource: &wl_seat::WlSeat,
    serial: u32,
  ) -> Result<(), Never> {
    let popup = {
      let optional_popup = self.popups.iter().find(|popup| popup.wire == *wire);

      match optional_popup {
        Some(matched_popup) => matched_popup,
        ::core::option::Option::None => return Ok(()),
      }
    };

    match popup.phase {
      popup::Phase::Initial => {}
      popup::Phase::Dismissed => return Ok(()),
      popup::Phase::NeedsConfigure | popup::Phase::Awaiting(_) | popup::Phase::Ready(_) => {
        wire.post_error(
          xdg_popup::Error::InvalidGrab,
          "grab the popup before the initial commit",
        );
        return Ok(());
      }
    }

    let id = popup.surface.id();

    let withdrawn = self
      .popups
      .iter()
      .find(|parent| {
        (parent.surface.id(), parent.phase) == (popup.parent.clone(), popup::Phase::Dismissed)
      })
      .map(|_| id.clone());

    match withdrawn {
      Some(child) => return self.dismiss_popup(&child),
      None => {}
    }

    let Ok(current) = self.grabbed_popup();

    let topmost_parent = current.is_some_and(|parent| parent.surface.id() == popup.parent);

    match (popup.parent == popup.root, topmost_parent) {
      (false, false) => {
        shell.base.post_error(
          xdg_wm_base::Error::InvalidPopupParent,
          "an explicit grab needs the topmost grabbing popup as parent",
        );
        return Ok(());
      }
      _ => {}
    }

    let Ok(lock) = self.lock_status();
    let access = match &self.seat {
      Some(seat) => {
        let Ok(access) = seat.popup_access(seat_resource, serial);
        access
      }
      None => SelectionAccess::Denied,
    };

    match (
      lock,
      access,
      match Bit::from(current.is_none()) {
        Bit::One => Bit::One,
        Bit::Zero => Bit::from(topmost_parent),
      },
    ) {
      (LockStatus::Unlocked, SelectionAccess::Granted, Bit::One) => {}
      (LockStatus::Locked, _, _) | (_, SelectionAccess::Denied, _) | (_, _, Bit::Zero) => {
        return self.dismiss_popup(&id);
      }
    }

    match self
      .popups
      .iter_mut()
      .find(|popup_2| popup_2.surface.id() == id)
    {
      Some(popup_3) => {
        popup_3.grab = Grab::Active;
      }
      ::core::option::Option::None => {}
    }

    Ok(())
  }

  #[must_use]
  pub(super) fn grabbed_popup(
    &self,
  ) -> core::result::Result<Option<&Popup>, console_core_never::Never> {
    Ok(
      self
        .popups
        .iter()
        .rev()
        .find(|popup| popup.grab == Grab::Active),
    )
  }

  #[must_use]
  pub(super) fn popup_containment(
    &self,
    root: &ObjectId,
    surface: ObjectId,
  ) -> Result<PopupContainment, Never> {
    let Ok(links) = self.popup_containment_links();
    let Ok(limit) = fixed_index(links.len());
    let mut surface_id = &surface;
    let mut terminal = None;

    for _ in 0..=limit {
      match links.get(surface_id) {
        Some(&parent) => surface_id = parent,
        None => {
          terminal = Some(surface_id);
          break;
        }
      }
    }

    Ok(PopupContainment::from(terminal.is_some_and(|id| {
      self
        .popups
        .iter()
        .any(|popup| (&popup.root, &popup.surface.id()) == (root, id))
    })))
  }

  fn popup_containment_links(&self) -> Result<HashMap<&ObjectId, &ObjectId>, Never> {
    let links: HashMap<_, _> = self
      .surfaces
      .entries
      .iter()
      .flat_map(|(id, surface_2)| match &surface_2.role {
        Role::Subsurface(Some(link)) => Some((id, &link.parent)),
        Role::Unassigned
        | Role::Toplevel
        | Role::Popup
        | Role::Layer
        | Role::Lock
        | Role::Cursor(_)
        | Role::DragIcon(_)
        | Role::Subsurface(None) => None,
      })
      .collect();
    Ok(links)
  }

  pub(super) fn dismiss_grabs(&mut self) -> Result<(), Never> {
    let Ok(limit) = fixed_index(self.popups.len());

    for _ in 0..limit {
      let Ok(current) = self.grabbed_popup();

      match current {
        Some(popup) => {
          let id = popup.surface.id();
          let Ok(()) = self.dismiss_popup(&id);
        }
        None => break,
      }
    }

    Ok(())
  }
}

enum ParentMapping {
  Mapped,
  Unmapped,
}

impl From<bool> for ParentMapping {
  fn from(mapped: bool) -> Self {
    match mapped {
      true => Self::Mapped,
      false => Self::Unmapped,
    }
  }
}

#[must_use]
pub(super) fn subtract(
  point: Point<i32>,
  offset: Point<i32>,
) -> core::result::Result<Point<i32>, console_core_never::Never> {
  Ok(Point {
    x: point.x.within_limits_subtract(offset.x),
    y: point.y.within_limits_subtract(offset.y),
  })
}
