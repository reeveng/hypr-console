use super::*;
use crate::layer_shell::{self, Commit, FRONT_TO_BACK};
use console_operating_system::wayland::protocols_wlr::layer_shell::v1::server::{
  zwlr_layer_shell_v1::Layer,
  zwlr_layer_surface_v1::{Error, KeyboardInteractivity},
};

#[derive(PartialEq, Eq, Serialize)]
pub struct LayerSnapshot {
  namespace: String,
  x: i32,
  y: i32,
  width: i32,
  height: i32,
}

impl Desktop {
  pub fn layer_snapshots(&self) -> Result<Vec<LayerSnapshot>, Never> {
    Ok(
      self
        .layers
        .iter()
        .flat_map(|layer| {
          let Ok(settings) = layer.settings();
          let Ok(visibility) = self.layer_visibility_on(layer, settings.layer);

          match visibility {
            Visibility::Interactive => Some(LayerSnapshot {
              namespace: layer.namespace.clone(),
              x: layer.area.origin.x,
              y: layer.area.origin.y,
              width: layer.area.size.width,
              height: layer.area.size.height,
            }),
            Visibility::Hidden | Visibility::BehindSpecial => None,
          }
        })
        .collect(),
    )
  }

  pub(super) fn close_output_layers(&mut self, output: OutputId) -> Result<(), Never> {
    let departing: Vec<_> = self
      .layers
      .extract_if(.., |layer| layer.output == output)
      .collect();

    for layer in departing {
      layer.wire.closed();
      let Ok(()) = self.unlink_layer(&layer.surface.id());
    }

    Ok(())
  }

  pub fn validate_shell_surface(&self, surface: &wl_surface::WlSurface) -> Result<(), Rejected> {
    self.room_for_window(surface)?;
    let Ok(surface_ref) = self.surface_ref(&surface.id());
    let slot = surface_ref.ok_or(Rejected::UnknownSurface)?;

    match (&slot.buffer_history, &slot.pending) {
      (BufferHistory::Attached, _) | (BufferHistory::NeverAttached, Attachment::Buffer(_)) => {
        Err(Rejected::Constructed)
      }
      (BufferHistory::NeverAttached, Attachment::Unchanged | Attachment::Detach) => Ok(()),
    }
  }

  pub fn add_layer(&mut self, layer: LayerSurface) -> Result<(), Rejected> {
    let surface = layer.surface.id();
    let slot = self.surface(surface.clone())?;
    slot.role = Role::Layer;
    let Ok(()) = self.prefer_surface_output(&surface, layer.output);
    self.layers.push(layer);
    Ok(())
  }

  pub fn layer_mut(
    &mut self,
    id: &ObjectId,
  ) -> core::result::Result<Option<&mut LayerSurface>, console_core_never::Never> {
    Ok(self.layers.iter_mut().find(|layer| layer.wire.id() == *id))
  }

  pub fn forget_layer(&mut self, id: &ObjectId) -> Result<(), Never> {
    let removed = self
      .layers
      .extract_if(.., |layer| layer.wire.id() == *id)
      .next();

    match removed {
      Some(layer) => self.unlink_layer(&layer.surface.id()),
      None => Ok(()),
    }
  }

  fn unlink_layer(&mut self, surface: &ObjectId) -> Result<(), Never> {
    let Ok(()) = self.dismiss_popup_children(surface);
    let Ok(found) = self.surface_mut(surface);

    match found {
      Some(slot) => {
        slot.frame = None;
        slot.cached = Content::Unmap;
      }
      None => {}
    }

    let Ok(()) = self.request_repaint();
    self.arrangement = Arrangement::Pending;

    Ok(())
  }

  pub(super) fn forget_layer_surface(&mut self, id: &ObjectId) -> Result<(), Never> {
    match self.layers.iter().find(|layer| layer.surface.id() == *id) {
      Some(layer) => {
        let wire = layer.wire.id();
        layer.wire.closed();
        return self.forget_layer(&wire);
      }
      ::core::option::Option::None => {}
    }

    Ok(())
  }

  pub(super) fn commit_layer(
    &mut self,
    surface: &wl_surface::WlSurface,
    attachment: Attachment,
    damage: Option<PixelRegions>,
  ) -> Result<(), Never> {
    let layer = match self
      .layers
      .iter_mut()
      .find(|layer| layer.surface == *surface)
    {
      Some(layer) => layer,
      None => return release(attachment),
    };

    let Ok(commit) = Self::commit_layer_attachment(&attachment);
    let Ok(previous) = layer.settings();
    let committed = layer.commit(commit);
    let Ok(current) = layer.settings();
    let Ok(backing) = self.surfaces.get(&surface.id());
    let mapped = backing.and_then(|slot| slot.frame.as_ref());

    match (mapped, commit, Equality::from(previous == current)) {
      (Some(_), Commit::Empty | Commit::Buffer, Equality::Equal) => {}
      (None, _, _) | (_, Commit::Detach, _) | (_, _, Equality::Unequal) => {
        self.arrangement = Arrangement::Pending;
      }
    }

    match committed {
      Ok(layer_shell::Content::Retain) => {}
      Ok(layer_shell::Content::Unmap) => {
        let id = surface.id();
        let Ok(found) = self.surface_mut(&id);

        match found {
          Some(slot) => slot.cached = Content::Unmap,
          None => {}
        }

        let Ok(()) = self.dismiss_popup_children(&id);
      }
      Ok(layer_shell::Content::Read) => {
        let Ok(()) = self.read_layer_buffer(surface, &attachment, damage);
      }
      Err(error) => layer
        .wire
        .post_error(error, format!("invalid layer commit: {error:?}")),
    }

    release(attachment)
  }

  fn commit_layer_attachment(attachment: &Attachment) -> Result<Commit, Never> {
    Ok(match attachment {
      Attachment::Unchanged => Commit::Empty,
      Attachment::Detach => Commit::Detach,
      Attachment::Buffer(_) => Commit::Buffer,
    })
  }

  fn read_layer_buffer(
    &mut self,
    surface: &wl_surface::WlSurface,
    attachment: &Attachment,
    damage: Option<PixelRegions>,
  ) -> Result<(), Never> {
    let buffer = match attachment {
      Attachment::Buffer(buffer) => buffer,
      Attachment::Unchanged | Attachment::Detach => return Ok(()),
    };
    let Ok(found) = self.surfaces.get_mut(&surface.id());

    match found {
      Some(slot) => {
        let Ok(update) = copy_surface_buffer_into(
          surface,
          buffer,
          &mut slot.frame,
          damage,
          &self.pixel_conversion,
        );

        let Ok(()) = slot.cache_update(update);
      }
      None => {}
    }

    Ok(())
  }

  pub(super) fn arrange_layers(&mut self) -> Result<(), Never> {
    // A configure can have been acknowledged after a second resize. In that
    // case place the layer again even if the workspace already fits.
    match self.arrangement {
      Arrangement::Current
        if self
          .layers
          .iter()
          .all(|layer| layer.placement_current() == Ok(Equality::Equal)) =>
      {
        return Ok(());
      }
      Arrangement::Current | Arrangement::Pending => {}
    }

    match self.layers.as_slice() {
      [] => {
        for display in &self.outputs {
          let Ok(full) = display.area();

          match Equality::from(self.layer_work_areas.get(&display.id) == Some(&full)) {
            Equality::Equal => {}
            Equality::Unequal => {
              let _previous = self.layer_work_areas.insert(display.id, full);
              self.arrangement = Arrangement::Pending;
            }
          }
        }

        return Ok(());
      }
      [_, ..] => {}
    }

    self.arrange_mapped_layers()
  }

  fn arrange_mapped_layers(&mut self) -> Result<(), Never> {
    let Ok(outputs) = self.displays();
    let displays: Vec<_> = outputs.collect();
    let mapped = self
      .surfaces
      .entries
      .iter()
      .flat_map(|(id, slot)| slot.frame.as_ref().map(|_| id.clone()))
      .collect();

    for display in displays {
      let Ok(()) = self.arrange_output_layers(display, &mapped);
    }

    Ok(())
  }

  fn arrange_output_layers(
    &mut self,
    display: output::Display,
    mapped: &HashSet<ObjectId>,
  ) -> Result<(), Never> {
    let Ok(full) = display.area();
    let mut available = full;

    for level in FRONT_TO_BACK {
      'layer: for layer in self
        .layers
        .iter_mut()
        .reject(|layer| layer.output != display.id)
      {
        let Ok(settings) = layer.settings();
        let on_level = match (settings.layer == level).then_some(settings) {
          Some(current) => current,
          None => continue 'layer,
        };
        let Ok(reservation) = on_level.reservation();

        let reserved = match reservation {
          Some(reserved_area) => reserved_area,
          None => continue 'layer,
        };

        let Ok(()) = layer.place(full, available, &mut self.serial);

        match mapped.contains(&layer.surface.id()).then_some(reserved) {
          Some(active) => {
            let Ok(()) = active.apply(&mut available);
          }
          None => {}
        }
      }
    }

    self.arrange_output_layers_with_available(display, full, available)
  }

  fn arrange_output_layers_with_available(
    &mut self,
    display: output::Display,
    full: Rectangle<i32>,
    available: Rectangle<i32>,
  ) -> Result<(), Never> {
    for layer in self
      .layers
      .iter_mut()
      .reject(|layer| layer.output != display.id)
    {
      let Ok(layer_settings) = layer.settings();
      let Ok(reservation) = layer_settings.reservation();

      match reservation.is_none().then_some(layer) {
        Some(unreserved) => {
          let Ok(()) = unreserved.place(full, available, &mut self.serial);
        }
        None => {}
      }
    }

    let previous = self.layer_work_areas.insert(display.id, available);

    match previous.map(|area| Equality::from(area == available)) {
      Some(Equality::Equal) => {}
      Some(Equality::Unequal) | None => self.arrangement = Arrangement::Pending,
    }

    Ok(())
  }

  pub(super) fn compose_layer<'desktop>(
    &'desktop self,
    output: OutputId,
    level: Layer,
    scene: &mut Pictures<Picture<'desktop>>,
  ) -> Result<(), Never> {
    for layer in self.layers.iter().reject(|layer| {
      let Ok(settings) = layer.settings();

      (&settings.layer, &layer.output) != (&level, &output)
    }) {
      let id = layer.surface.id();

      let Ok(surface_ref) = self.surface_ref(&id);

      let picture = surface_ref.and_then(|slot| {
        slot.frame.as_ref().map(|frame| Picture {
          area: layer.area,
          frame,
          transform: slot.view.transform,
          source: None,
          border: None,
          surface: &layer.surface,
          revision: slot.revision,
          root: PictureRoot::Surface(&layer.surface),
        })
      });

      match picture {
        Some(visible) => {
          let Ok(()) = self.compose(visible, scene);
        }
        None => continue,
      }

      for popup in self.popups.iter().reject(|popup| popup.root != id) {
        let Ok(popup_picture) = self.popup_picture(popup, PictureRoot::Surface(&layer.surface));

        match popup_picture {
          Some(visible) => {
            let Ok(()) = self.compose(visible, scene);
          }
          None => {}
        }
      }
    }

    Ok(())
  }

  #[must_use]
  pub(super) fn layer_origin(
    &self,
    id: &ObjectId,
  ) -> core::result::Result<Option<Point<i32>>, console_core_never::Never> {
    Ok(
      self
        .layers
        .iter()
        .find(|layer| layer.surface.id() == *id)
        .map(|layer| layer.area.origin),
    )
  }

  #[must_use]
  pub(super) fn layer_visibility(&self, id: &ObjectId) -> Result<Visibility, Never> {
    match self.layers.iter().find(|layer| layer.surface.id() == *id) {
      Some(layer) => {
        let Ok(settings) = layer.settings();

        self.layer_visibility_on(layer, settings.layer)
      }
      None => Ok(Visibility::Hidden),
    }
  }

  fn layer_visibility_on(&self, layer: &LayerSurface, level: Layer) -> Result<Visibility, Never> {
    match (level == Layer::Top).then_some(layer.output) {
      Some(output) => {
        let Ok(fullscreen) = self.visible_fullscreen(output);

        match fullscreen.map(|_| Visibility::Hidden) {
          Some(covered) => return Ok(covered),
          None => {}
        }
      }
      None => {}
    }

    let Ok(surface) = self.surface_ref(&layer.surface.id());
    let drawn = surface
      .and_then(|backing| backing.frame.as_ref())
      .map(|_| Visibility::Interactive);

    Self::layer_visibility_on_with_drawn(drawn)
  }

  fn layer_visibility_on_with_drawn(drawn: Option<Visibility>) -> Result<Visibility, Never> {
    Ok(match drawn {
      Some(visible) => visible,
      None => Visibility::Hidden,
    })
  }

  pub(super) fn layer_focus_refresh(&self) -> Result<FocusRefresh, Never> {
    for layer in &self.layers {
      let Ok(settings) = layer.settings();
      if settings.keyboard != KeyboardInteractivity::None {
        return Ok(FocusRefresh::Pending);
      }
    }
    Ok(FocusRefresh::Current)
  }

  #[must_use]
  pub(super) fn exclusive_layer(
    &self,
  ) -> core::result::Result<Option<&LayerSurface>, console_core_never::Never> {
    let Ok(output) = self.selected_output();
    Ok(FRONT_TO_BACK.into_iter().find_map(|level| {
      self.layers.iter().rev().find(|layer| {
        let Ok(settings) = layer.settings();

        match (
          Some(layer.output) == output,
          settings.layer == level,
          settings.keyboard,
        ) {
          (true, true, KeyboardInteractivity::Exclusive) => matches!(
            self.layer_visibility_on(layer, level),
            Ok(Visibility::Interactive)
          ),
          _ => false,
        }
      })
    }))
  }

  #[must_use]
  pub(super) fn on_demand_layer(
    &self,
    id: &ObjectId,
  ) -> core::result::Result<Option<ObjectId>, console_core_never::Never> {
    let found = self.layers.iter().find(|layer| layer.surface.id() == *id);

    Ok(found.and_then(|layer| {
      let Ok(settings) = layer.settings();
      matches!(
        (
          settings.keyboard,
          self.layer_visibility_on(layer, settings.layer)
        ),
        (KeyboardInteractivity::OnDemand, Ok(Visibility::Interactive))
      )
      .then(|| id.clone())
    }))
  }

  #[must_use]
  pub(super) fn layer_keyboard_focus(
    &self,
  ) -> core::result::Result<Option<wl_surface::WlSurface>, console_core_never::Never> {
    let Ok(exclusive_layer) = self.exclusive_layer();

    Ok(
      exclusive_layer
        .map(|layer| layer.surface.clone())
        .or_else(|| {
          let id = self.layer_focus.as_ref()?;
          let Ok(on_demand_layer) = self.on_demand_layer(id);
          let id_2 = on_demand_layer?;
          let Ok(surface_ref) = self.surface_ref(&id_2);

          surface_ref.map(|surface| surface.wire.clone())
        }),
    )
  }

  pub fn parent_layer_popup(
    &mut self,
    id: &ObjectId,
    wire: &xdg_popup::XdgPopup,
  ) -> Result<(), Error> {
    let Ok(layer_mut) = self.layer_mut(id);
    let layer = layer_mut.ok_or(Error::InvalidSurfaceState)?;
    let root = layer.surface.id();
    let popup = self
      .popups
      .iter_mut()
      .find(|popup| popup.wire == *wire)
      .ok_or(Error::InvalidSurfaceState)?;

    let pending = matches!(
      (popup.parent == popup.surface.id(), popup.phase),
      (true, popup::Phase::Initial)
    )
    .then_some(popup);
    let child = pending.ok_or(Error::InvalidSurfaceState)?;

    child.parent = root.clone();
    child.root = root;
    Ok(())
  }
}
