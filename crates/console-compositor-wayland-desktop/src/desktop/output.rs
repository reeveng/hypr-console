//! Publish logical geometry, display modes, and surface scale to Wayland clients.

use super::{Arrangement, Desktop, OutputMode, Role, SceneChange, session_lock::LockStatus};
use crate::protocol::{HandleRequest, RequestContext, unsupported_request};
use console_compositor_core::output::{
  DisplayScale, OutputGeometry, OutputId, Placement, PositionConflict, place_outputs,
};
use console_compositor_layout::workspaces::WorkspaceId;
use console_core_arithmetic::{
  WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply, WithinLimitsSubtract,
};
use console_core_computer_concepts::Equality;
use console_core_geometry::{Containment, Point, Rectangle, Size};
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_number_conversion::{fitted, toward_zero_i32};
use console_core_screen_orientation::Transform;
use console_core_state_machine::batch::Batch;
use console_core_time::Duration;
use console_core_time::DurationArithmetic;
use console_operating_system::wayland::protocols::wp::fractional_scale::v1::server::{
  wp_fractional_scale_manager_v1, wp_fractional_scale_v1,
};
use console_operating_system::wayland::protocols::xdg::xdg_output::zv1::server::{
  zxdg_output_manager_v1, zxdg_output_v1,
};
use console_operating_system::wayland::server::backend::{ClientId, GlobalId, ObjectId};
use console_operating_system::wayland::server::protocol::{wl_output, wl_surface};
use console_operating_system::wayland::server::{
  Client, DataInit, DisplayHandle, GlobalDispatch, New, Resource,
};
use serde::Serialize;
#[cfg(any(feature = "kms", test))]
use std::collections::BTreeMap;
use std::collections::{HashMap, hash_map::Entry};
use std::io;

use wl_output::WlOutput;
use wl_surface::WlSurface;
use wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1;
use wp_fractional_scale_v1::WpFractionalScaleV1;
use zxdg_output_manager_v1::ZxdgOutputManagerV1;
use zxdg_output_v1::ZxdgOutputV1;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Display {
  pub id: OutputId,
  pub origin: Point<i32>,
  pub geometry: OutputGeometry,
  pub panel_size: Size<u32>,
  pub transform: Transform,
  pub scale: DisplayScale,
  connector: Option<ConnectorLabel>,
  refresh: u32,
  description: &'static str,
}

pub use console_core_display_modes::{
  AvailableMode, ConnectorLabel, HardwareSettings, OutputChange, OutputPreference,
  OutputSettings, SignalSettings,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct OutputSpec {
  pub id: OutputId,
  pub mode: OutputMode,
  pub connector: Option<ConnectorLabel>,
}

impl OutputSpec {
  fn preview_size(mut self, size: Size<u32>) -> Result<Self, Never> {
    self.mode.size = size;

    Ok(self)
  }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub struct OutputBinding {
  pub id: OutputId,
  generation: u64,
}

const GLOBAL_REMOVAL_GRACE: Duration = Duration::from_secs(3);

struct PublishedOutput {
  binding: OutputBinding,
  global: GlobalId,
}

struct RetiredGlobal {
  global: GlobalId,
  deadline: Option<Duration>,
}

enum Announcement {
  Unchanged,
  NewMode,
  Retire,
}

struct OutputMove {
  previous: Point<i32>,
  current: Point<i32>,
}

impl Display {
  pub(super) fn new(spec: OutputSpec, settings: &OutputSettings) -> Result<Self, Never> {
    let Ok((display, _placement)) = Self::planned(spec, settings);

    Ok(display)
  }

  fn planned(spec: OutputSpec, settings: &OutputSettings) -> Result<(Self, Placement), Never> {
    let Ok(name) = output_name(spec.id, spec.connector);
    let preference = settings.per_output.get(&name);
    let scale = match preference.and_then(|rule| rule.scale) {
      Some(configured) => configured,
      None => settings.default_scale,
    };
    let transform = preference.map_or(Transform::Normal, |rule| rule.transform);
    let position = preference.and_then(|rule| rule.position);
    let origin = match position {
      Some(configured) => configured,
      None => Point::default(),
    };
    let Ok(pixels) = transform.picture_size(spec.mode.size);
    let Ok(geometry) = OutputGeometry::scaled(pixels, scale);

    let display = Self {
      id: spec.id,
      origin,
      geometry,
      panel_size: spec.mode.size,
      transform,
      scale,
      connector: spec.connector,
      refresh: spec.mode.refresh_millihertz,
      description: spec.mode.name,
    };
    let placement = Placement {
      size: geometry.logical,
      position,
    };

    Ok((display, placement))
  }

  fn spec(self) -> Result<OutputSpec, Never> {
    Ok(OutputSpec {
      id: self.id,
      connector: self.connector,
      mode: OutputMode {
        size: self.panel_size,
        refresh_millihertz: self.refresh,
        name: self.description,
      },
    })
  }

  fn active_mode(self) -> Result<AvailableMode, Never> {
    Ok(AvailableMode {
      width: self.panel_size.width,
      height: self.panel_size.height,
      refresh_millihertz: self.refresh,
    })
  }

  fn announcement(
    self,
    installed: Option<Display>,
    lock: LockStatus,
  ) -> Result<Announcement, Never> {
    let surviving = installed
      .reject(|current| self.connector != current.connector)
      .reject(|current| {
        matches!(
          (lock, self.geometry.logical == current.geometry.logical),
          (LockStatus::Locked, false)
        )
      });
    let current = match surviving {
      Some(output) => output,
      None => return Ok(Announcement::Retire),
    };
    let same_mode = Equality::from(
      (&self.panel_size, &self.refresh) == (&current.panel_size, &current.refresh),
    );

    Self::announcement_with_same_mode(same_mode)
  }

  fn announcement_with_same_mode(same_mode: Equality) -> Result<Announcement, Never> {
    Ok(match same_mode {
      Equality::Equal => Announcement::Unchanged,
      Equality::Unequal => Announcement::NewMode,
    })
  }

  pub(super) fn name(self) -> Result<String, Never> {
    output_name(self.id, self.connector)
  }

  pub fn area(self) -> Result<Rectangle<i32>, Never> {
    let Ok(width) = fitted(self.geometry.logical.width);
    let Ok(height) = fitted(self.geometry.logical.height);

    Ok(Rectangle {
      origin: self.origin,
      size: Size { width, height },
    })
  }

  pub fn local(self, origin: Point<i32>) -> Result<Point<i32>, Never> {
    Ok(Point {
      x: origin.x.within_limits_subtract(self.origin.x),
      y: origin.y.within_limits_subtract(self.origin.y),
    })
  }

  pub fn contains(self, point: Point<i32>) -> Result<Containment, Never> {
    let Ok(bounds) = self.area();

    bounds.contains(point)
  }

  pub fn fit(self, area: Rectangle<i32>) -> Result<Rectangle<i32>, Never> {
    let Ok(bounds) = self.area();
    let Ok(end) = bounds.end();
    let size = Size {
      width: area.size.width.clamp(1, bounds.size.width.max(1)),
      height: area.size.height.clamp(1, bounds.size.height.max(1)),
    };

    Ok(Rectangle {
      origin: Point {
        x: area.origin.x.clamp(
          bounds.origin.x,
          end
            .x
            .within_limits_subtract(size.width)
            .max(bounds.origin.x),
        ),
        y: area.origin.y.clamp(
          bounds.origin.y,
          end
            .y
            .within_limits_subtract(size.height)
            .max(bounds.origin.y),
        ),
      },
      size,
    })
  }
}

fn output_name(id: OutputId, connector: Option<ConnectorLabel>) -> Result<String, Never> {
  Ok(match connector {
    Some(name) => name.to_string(),
    None => format!("CONSOLE-{}", id.0),
  })
}

#[derive(PartialEq, Eq, Serialize)]
pub struct OutputSnapshot {
  id: u32,
  name: String,
  x: i32,
  y: i32,
  width: u32,
  height: u32,
  pixel_width: u32,
  pixel_height: u32,
  mode_width: u32,
  mode_height: u32,
  refresh_millihertz: u32,
  scale_percent: u16,
  transform: i64,
  focused: bool,
}

#[derive(Serialize)]
pub struct OutputConfigurationSnapshot {
  #[serde(flatten)]
  output: OutputSnapshot,
  #[serde(with = "console_compositor_commands::display")]
  available_modes: Vec<AvailableMode>,
}

pub enum OutputChangeError {
  DuplicateOutput,
  UnknownOutput,
  Locked,
  UnavailableMode,
  InvalidPosition,
}

#[derive(Default)]
pub(super) struct Announcements {
  globals: HashMap<OutputId, PublishedOutput>,
  retired: Vec<RetiredGlobal>,
  generation: u64,
  bindings: HashMap<OutputId, Vec<WlOutput>>,
  logical: HashMap<OutputId, Vec<LogicalOutput>>,
  fractional: HashMap<ObjectId, FractionalOutput>,
  visible: HashMap<OutputId, HashMap<ObjectId, WlSurface>>,
}

struct LogicalOutput {
  wire: ZxdgOutputV1,
  output: WlOutput,
}

enum DoneVia {
  LogicalOutput,
  Output,
}

struct FractionalOutput {
  wire: WpFractionalScaleV1,
  output: OutputId,
  preferred: u32,
}

impl FractionalOutput {
  fn prefer(&mut self, display: Display) -> Result<(), Never> {
    let Ok(preferred) = fractional_scale(display.scale);
    self.output = display.id;

    match self.preferred.cmp(&preferred) {
      std::cmp::Ordering::Equal => {}
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
        self.preferred = preferred;
        self.wire.preferred_scale(preferred);
      }
    }

    Ok(())
  }
}

pub fn register(display: &DisplayHandle) -> Result<(), Never> {
  let _logical = display.create_global::<Desktop, ZxdgOutputManagerV1, ()>(3, ());
  let _fractional = display.create_global::<Desktop, WpFractionalScaleManagerV1, ()>(1, ());

  Ok(())
}

impl Desktop {
  pub(super) fn send_presentation_output(
    &self,
    output: OutputId,
    feedback: &console_operating_system::wayland::protocols::wp::presentation_time::server::wp_presentation_feedback::WpPresentationFeedback,
  ) -> Result<(), Never> {
    let client = feedback.id();
    let bindings = self
      .output_events
      .bindings
      .get(&output)
      .into_iter()
      .flatten();

    for screen in bindings
      .reject(|screen| !screen.is_alive())
      .reject(|screen| !client.same_client_as(&screen.id()))
    {
      feedback.sync_output(screen);
    }

    Ok(())
  }

  pub fn register_outputs(&mut self, wayland: &DisplayHandle) -> io::Result<()> {
    for output in &self.outputs {
      self.output_events.publish_global(wayland, output.id)?;
    }

    Ok(())
  }

  pub fn virtual_specs(&self, sizes: &[Size<u32>]) -> Result<Vec<OutputSpec>, Never> {
    let primary = OutputSpec {
      id: OutputId::PRIMARY,
      mode: self.output,
      connector: None,
    };
    let additional = (2..).zip(sizes).map(|(number, size)| OutputSpec {
      id: OutputId(number),
      mode: OutputMode {
        size: *size,
        refresh_millihertz: primary.mode.refresh_millihertz,
        name: "Virtual",
      },
      connector: None,
    });

    let mut specs: Vec<_> = core::iter::once(primary).chain(additional).collect();
    let hardware = &self.output_settings.hardware;

    match hardware.mirrors.first_key_value() {
      None => {}
      Some(_link) => {
        let names = specs
          .iter()
          .map(|spec| {
            let Ok(name) = output_name(spec.id, spec.connector);
            (name, spec.id)
          })
          .collect();
        let Ok(mirrors) = hardware.mirror_links(&names);
        specs.retain(|spec| !mirrors.contains_key(&spec.id));
      }
    }

    Ok(specs)
  }

  pub fn set_outputs(&mut self, specs: &[OutputSpec]) -> io::Result<()> {
    let _previous = self.replace_outputs(specs)?;

    Ok(())
  }

  fn replace_outputs(&mut self, specs: &[OutputSpec]) -> io::Result<Option<Vec<Display>>> {
    let active = self.outputs.iter().map(|output| {
      let Ok(spec) = output.spec();
      spec
    });

    match Equality::from(active.eq(specs.iter().copied())) {
      Equality::Equal => return Ok(None),
      Equality::Unequal => {}
    }

    let Ok(desired) = resolved_displays(specs.iter().copied(), &self.output_settings);

    match Equality::from(self.outputs == desired) {
      Equality::Equal => return Ok(None),
      Equality::Unequal => {}
    }

    let Ok(next) = display_index(&desired);

    let previous = self.replace_outputs_display_index(&desired, &next)?;

    self.replace_outputs_with_desired(desired, &next, &previous)
  }

  fn replace_outputs_display_index(
    &mut self,
    desired: &[Display],
    next: &HashMap<OutputId, Display>,
  ) -> io::Result<HashMap<OutputId, Display>> {
    match next.len().cmp(&desired.len()) {
      std::cmp::Ordering::Equal => {}
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
        return Err(io::Error::new(
          io::ErrorKind::InvalidInput,
          "duplicate display output ID",
        ));
      }
    }

    let Ok(previous) = display_index(&self.outputs);

    for output in self
      .outputs
      .iter()
      .reject(|output| next.contains_key(&output.id))
    {
      self
        .workspaces
        .disconnect_output(output.id)
        .map_err(|fault| io::Error::other(format!("could not detach output: {fault:?}")))?;
    }

    Ok(previous)
  }

  fn replace_outputs_with_desired(
    &mut self,
    desired: Vec<Display>,
    next: &HashMap<OutputId, Display>,
    previous: &HashMap<OutputId, Display>,
  ) -> io::Result<Option<Vec<Display>>> {
    for output in desired
      .iter()
      .reject(|output| previous.contains_key(&output.id))
    {
      self
        .workspaces
        .connect_output(output.id)
        .map_err(|fault| io::Error::other(format!("could not attach output: {fault:?}")))?;
    }

    let cursor = self.seat.as_ref().map(|seat| {
      let Ok(at) = seat.position();
      let Ok(display) = self.display_at(at);
      (at, display)
    });
    let Ok(()) = self.relocate_floating_origins(next);
    let old = core::mem::replace(&mut self.outputs, desired);
    let Ok(()) = self.cancel_touch(console_compositor_wayland_seat::Cancel::All);

    match cursor {
      Some((at, pointer_output)) => {
        let Ok(()) = self.rebase_cursor(at, pointer_output);
      }
      None => {}
    }

    let Ok(_release) = self
      .floating_drag
      .handle(console_compositor_core::floating::Request::Cancel);
    let Ok(()) = self.clipboard.cancel_drag();
    let Ok(()) = self.change_visibility(None);
    self.arrangement = Arrangement::Pending;
    let Ok(()) = self.request_repaint();

    Ok(Some(old))
  }

  pub fn reconcile_outputs(
    &mut self,
    wayland: &DisplayHandle,
    specs: &[OutputSpec],
  ) -> io::Result<()> {
    let Ok(lock) = self.lock_status();
    let replaced = self.replace_outputs(specs)?;
    let previous = match replaced {
      Some(outputs) => outputs,
      None => return Ok(()),
    };
    self.reconcile_outputs_with_lock(wayland, lock, previous)
  }

  fn reconcile_outputs_with_lock(
    &mut self,
    wayland: &DisplayHandle,
    lock: LockStatus,
    previous: Vec<Display>,
  ) -> io::Result<()> {
    let Ok(current) = display_index(&self.outputs);

    for output in previous {
      let Ok(announcement) = output.announcement(current.get(&output.id).copied(), lock);

      match announcement {
        Announcement::Unchanged => {}
        Announcement::NewMode => {
          let Ok(()) = self.output_events.withdraw_mode(output);
        }
        Announcement::Retire => {
          let Ok(()) = self.retire_output(wayland, output.id);
        }
      }
    }

    self.register_outputs(wayland)?;
    let Ok(displays) = self.displays();
    let Ok(()) = self.output_events.reconfigured(displays);

    Ok(())
  }

  fn retire_output(&mut self, wayland: &DisplayHandle, id: OutputId) -> Result<(), Never> {
    let Ok(()) = self.output_events.retire(wayland, id);
    let Ok(()) = self.close_output_layers(id);
    let Ok(()) = self.forget_output_lock(id);
    let Ok(()) = self.captures.retire(id);
    let Ok(()) = self.image_sessions.retire(id);
    let _work_area = self.layer_work_areas.remove(&id);
    let _captured = self.captured_scenes.remove(&id);

    Ok(())
  }

  pub fn reap_output_globals(
    &mut self,
    wayland: &DisplayHandle,
    now: Duration,
  ) -> Result<Option<Duration>, Never> {
    self.output_events.reap(wayland, now)
  }

  pub fn output_binding(&self, wire: &WlOutput) -> Result<Option<OutputBinding>, Never> {
    let binding = wire.data::<OutputBinding>().copied();

    Ok(binding.reject(|binding_2| !matches!(self.bound_display(*binding_2), Ok(Some(_)))))
  }

  pub fn bound_display(&self, binding: OutputBinding) -> Result<Option<Display>, Never> {
    let live = self
      .output_events
      .globals
      .get(&binding.id)
      .reject(|published| published.binding != binding);

    match live {
      Some(published) => self.display(published.binding.id),
      None => Ok(None),
    }
  }

  pub fn primary_display(&self) -> Result<Display, Never> {
    match self.outputs.first() {
      Some(primary) => Ok(*primary),
      None => {
        let Ok(fallback) = Display::new(
          OutputSpec {
            id: OutputId::PRIMARY,
            mode: self.output,
            connector: None,
          },
          &self.output_settings,
        );
        Ok(fallback)
      }
    }
  }

  pub fn displays(&self) -> Result<impl Iterator<Item = Display> + '_, Never> {
    Ok(self.outputs.iter().copied())
  }

  pub fn display(&self, output: OutputId) -> Result<Option<Display>, Never> {
    let Ok(mut displays) = self.displays();

    Ok(displays.find(|entry| entry.id == output))
  }

  pub fn display_at(&self, position: Point<i32>) -> Result<Option<Display>, Never> {
    let Ok(mut outputs) = self.displays();

    Ok(outputs.find(|output| matches!(output.contains(position), Ok(Containment::Inside))))
  }

  pub const fn selected_output(&self) -> Result<Option<OutputId>, Never> {
    self.workspaces.selected_output()
  }

  pub fn selected_display(&self) -> Result<Display, Never> {
    let Ok(id) = self.selected_output();

    self.display_or_primary(id)
  }

  pub fn workspace_display(&self, workspace: &WorkspaceId) -> Result<Display, Never> {
    let Ok(id) = self.workspaces.workspace_output(workspace);

    self.display_or_primary(id)
  }

  fn display_or_primary(&self, id: Option<OutputId>) -> Result<Display, Never> {
    let output = match id {
      Some(assigned) => assigned,
      None => OutputId::PRIMARY,
    };
    let Ok(display) = self.display(output);

    match display {
      Some(target) => Ok(target),
      None => self.primary_display(),
    }
  }

  pub fn window_display(&self, window: u64) -> Result<Display, Never> {
    let Ok(workspace) = self.workspaces.workspace_of(window);

    match workspace {
      Some(workspace_2) => self.workspace_display(workspace_2),
      None => self.selected_display(),
    }
  }

  pub fn output_snapshots(&self) -> Result<Vec<OutputSnapshot>, Never> {
    let Ok(selected) = self.selected_output();
    let Ok(outputs) = self.displays();

    Ok(
      outputs
        .map(|output| {
          let Ok(name) = output.name();
          let Ok(scale_percent) = output.scale.percent();
          let Ok(transform) = output.transform.number();

          OutputSnapshot {
            id: output.id.0,
            name,
            x: output.origin.x,
            y: output.origin.y,
            width: output.geometry.logical.width,
            height: output.geometry.logical.height,
            pixel_width: output.geometry.pixels.width,
            pixel_height: output.geometry.pixels.height,
            mode_width: output.panel_size.width,
            mode_height: output.panel_size.height,
            refresh_millihertz: output.refresh,
            scale_percent,
            transform,
            focused: Some(output.id) == selected,
          }
        })
        .collect(),
    )
  }

  pub fn output_configurations(&self) -> Result<Vec<OutputConfigurationSnapshot>, Never> {
    let Ok(outputs) = self.output_snapshots();
    Ok(
      outputs
        .into_iter()
        .map(|output| {
          let active = AvailableMode {
            width: output.mode_width,
            height: output.mode_height,
            refresh_millihertz: output.refresh_millihertz,
          };
          let existing = self
            .available_output_modes
            .get(&OutputId(output.id))
            .map(Vec::as_slice);
          let Ok(available_modes) = active.include_in(existing);

          OutputConfigurationSnapshot {
            output,
            available_modes,
          }
        })
        .collect(),
    )
  }

  #[cfg(feature = "kms")]
  pub fn publish_output_modes(
    &mut self,
    modes: BTreeMap<OutputId, Vec<AvailableMode>>,
  ) -> Result<(), Never> {
    self.available_output_modes = modes;
    Ok(())
  }

  pub fn configure_output(&mut self, change: OutputChange<'_>) -> Result<(), OutputChangeError> {
    self.configure_outputs(&[change])
  }

  #[doc = "Validate one candidate layout against the same snapshot of connected outputs."]
  #[doc = "Multi-output layouts fix every supplied origin. A single edit can keep automatic placement."]
  pub fn configure_outputs(
    &mut self,
    changes: &[OutputChange<'_>],
  ) -> Result<(), OutputChangeError> {
    match self.lock_status() {
      Ok(LockStatus::Unlocked) => {}
      Ok(LockStatus::Locked) => return Err(OutputChangeError::Locked),
    }

    let mut settings = self.requested_output_settings.clone();
    let sizes = self.stage_outputs(changes, &mut settings)?;
    self.configure_output_with_settings(&sizes, settings)
  }

  fn stage_outputs(
    &self,
    changes: &[OutputChange<'_>],
    settings: &mut OutputSettings,
  ) -> Result<HashMap<OutputId, Size<u32>>, OutputChangeError> {
    let mut sizes = HashMap::new();

    for change in changes {
      let Ok(size) = change.mode.size();

      match sizes.entry(change.output) {
        Entry::Occupied(_) => return Err(OutputChangeError::DuplicateOutput),
        Entry::Vacant(slot) => {
          slot.insert(size);
        }
      }

      let preference = self.stage_output(change, settings)?;

      match changes {
        [_, _, ..] => preference.position = Some(change.position),
        [] | [_] => {}
      }
    }

    Ok(sizes)
  }

  fn stage_output<'a>(
    &self,
    change: &OutputChange<'_>,
    settings: &'a mut OutputSettings,
  ) -> Result<&'a mut OutputPreference, OutputChangeError> {
    let Ok(output) = self.display(change.output);
    let current = output.ok_or(OutputChangeError::UnknownOutput)?;
    let Ok(name) = current.name();
    let active = self.configure_output_active(change, current, &name)?;
    let preference = settings.per_output.entry(name).or_default();
    let Ok(()) = preference.apply_change(current.origin, active, change);
    Ok(preference)
  }

  fn configure_output_active(
    &self,
    change: &OutputChange<'_>,
    current: Display,
    name: &str,
  ) -> Result<AvailableMode, OutputChangeError> {
    match Equality::from(name == change.connector) {
      Equality::Equal => {}
      Equality::Unequal => return Err(OutputChangeError::UnknownOutput),
    }

    let Ok(active) = current.active_mode();
    let supported = match Equality::from(active == change.mode) {
      Equality::Equal => true,
      Equality::Unequal => self
        .available_output_modes
        .get(&change.output)
        .is_some_and(|modes| modes.contains(&change.mode)),
    };

    match Equality::from(supported) {
      Equality::Equal => {}
      Equality::Unequal => return Err(OutputChangeError::UnavailableMode),
    }

    Ok(active)
  }

  fn configure_output_with_settings(
    &mut self,
    sizes: &HashMap<OutputId, Size<u32>>,
    settings: OutputSettings,
  ) -> Result<(), OutputChangeError> {
    let specs = self.outputs.iter().map(|display| {
      let Ok(spec) = display.spec();
      let Ok(preview) = match sizes.get(&display.id) {
        Some(size) => spec.preview_size(*size),
        None => Ok(spec),
      };

      preview
    });
    let Ok(plan) = plan_displays(specs, &settings);
    let invalid = plan
      .iter()
      .find_map(|(_, conflict)| conflict.map(|_| OutputChangeError::InvalidPosition));

    match invalid {
      Some(fault) => return Err(fault),
      None => {}
    }

    let Ok(()) = self.request_output_settings(settings);
    Ok(())
  }

  pub fn cursor_on(&self, display: Display) -> Result<Option<Point<i32>>, Never> {
    let Ok(cursor) = self.cursor();

    Ok(cursor.and_then(|at| {
      let Ok(local) = display.local(at);

      match (u32::try_from(local.x), u32::try_from(local.y)) {
        (Ok(x), Ok(y)) => [
          (x, display.geometry.logical.width),
          (y, display.geometry.logical.height),
        ]
        .into_iter()
        .all(|(lower, upper)| lower < upper)
        .then_some(local),
        (Err(_left_of_display), _) => None,
        (Ok(_x), Err(_above_display)) => None,
      }
    }))
  }

  fn rebase_cursor(&mut self, at: Point<i32>, previous: Option<Display>) -> Result<(), Never> {
    let surviving = previous.and_then(|previous_2| {
      let Ok(current) = self.display(previous_2.id);
      current.map(|current_2| (previous_2, current_2))
    });
    let position = match surviving {
      Some((previous_3, current)) => {
        let Ok(local) = previous_3.local(at);
        let share = Point {
          x: (f64::from(local.x) + 0.5) / f64::from(previous_3.geometry.logical.width.max(1)),
          y: (f64::from(local.y) + 0.5) / f64::from(previous_3.geometry.logical.height.max(1)),
        };
        let Ok(panel) = previous_3.transform.onto_panel(share);
        let Ok(picture) = current.transform.onto_picture(panel);
        let Ok(x) = toward_zero_i32(picture.x * f64::from(current.geometry.logical.width));
        let Ok(y) = toward_zero_i32(picture.y * f64::from(current.geometry.logical.height));
        let Ok(area) = current.area();
        Some(Point {
          x: current
            .origin
            .x
            .within_limits_add(x.clamp(0, area.size.width.within_limits_subtract(1).max(0))),
          y: current
            .origin
            .y
            .within_limits_add(y.clamp(0, area.size.height.within_limits_subtract(1).max(0))),
        })
      }
      None => {
        let Ok(displays) = self.displays();
        let Ok(nearest) = console_compositor_core::output::nearest_point(
          at,
          displays.map(|display| {
            let Ok(area) = display.area();
            area
          }),
        );
        nearest
      }
    };

    match (&mut self.seat, position) {
      (Some(seat), Some(position_2)) => {
        let Ok(()) = seat.relocate(position_2);
      }
      (::core::option::Option::None, _) | (_, ::core::option::Option::None) => {}
    }

    Ok(())
  }

  pub fn request_output_settings(&mut self, settings: OutputSettings) -> Result<(), Never> {
    self.requested_output_settings = settings;
    self.apply_output_settings()
  }

  pub fn apply_output_settings(&mut self) -> Result<(), Never> {
    let Ok(lock) = self.lock_status();

    match (lock, self.output_settings == self.requested_output_settings) {
      (LockStatus::Unlocked, false) => {}
      (LockStatus::Unlocked, true) | (LockStatus::Locked, _) => return Ok(()),
    }

    let pointer = self.seat.as_ref().and_then(|seat| {
      let Ok(at) = seat.position();
      let Ok(display) = self.display_at(at);

      display.map(|display_2| (at, display_2))
    });
    self
      .output_settings
      .clone_from(&self.requested_output_settings);
    let Ok(()) = self.cancel_touch(console_compositor_wayland_seat::Cancel::All);
    let specs = self.outputs.iter().map(|output| {
      let Ok(spec) = output.spec();
      spec
    });
    let Ok(displays) = resolved_displays(specs, &self.output_settings);
    let Ok(next) = display_index(&displays);
    let Ok(()) = self.relocate_floating_origins(&next);
    self.outputs = displays;

    match pointer {
      Some((at, previous)) => {
        let Ok(()) = self.rebase_cursor(at, Some(previous));
      }
      ::core::option::Option::None => {}
    }

    self.arrangement = Arrangement::Pending;
    let Ok(()) = self.request_repaint();
    let Ok(outputs) = self.displays();

    self.output_events.reconfigured(outputs)
  }

  #[cfg(feature = "kms")]
  pub fn output_settings(&self) -> Result<&OutputSettings, Never> {
    Ok(&self.output_settings)
  }

  fn relocate_floating_origins(
    &mut self,
    desired: &HashMap<OutputId, Display>,
  ) -> Result<(), Never> {
    let moving: HashMap<_, _> = self
      .outputs
      .iter()
      .flat_map(|previous| {
        let current = desired.get(&previous.id)?;

        (previous.origin != current.origin).then_some((
          previous.id,
          OutputMove {
            previous: previous.origin,
            current: current.origin,
          },
        ))
      })
      .collect();

    match moving.len() {
      0 => return Ok(()),
      1.. => {}
    }

    for window in &self.windows {
      let Ok(floating) = self.workspaces.floating(window.managed.id);
      let area = match floating {
        Some(placement) => placement,
        None => continue,
      };
      let Ok(owner) = self.workspaces.workspace_of(window.managed.id);
      let workspace = match owner {
        Some(owner_workspace) => owner_workspace,
        None => continue,
      };
      let Ok(output) = self.workspaces.workspace_output(workspace);
      let movement = match output.and_then(|id| moving.get(&id)) {
        Some(changed) => changed,
        None => continue,
      };
      let local_x = area.origin.x.within_limits_subtract(movement.previous.x);
      let local_y = area.origin.y.within_limits_subtract(movement.previous.y);
      let relocated = Rectangle {
        origin: Point {
          x: movement.current.x.within_limits_add(local_x),
          y: movement.current.y.within_limits_add(local_y),
        },
        size: area.size,
      };
      let _changed = self.workspaces.request(
        console_compositor_layout::workspaces::Request::SetPlacement {
          window: window.managed.id,
          placement: console_compositor_layout::workspaces::WindowPlacement::Floating(relocated),
        },
      );
    }

    Ok(())
  }

  pub fn refresh_output_surfaces(&mut self) -> Result<(), Never> {
    match self.change {
      Batch::Empty | Batch::Pending(SceneChange::Pixels) => return Ok(()),
      Batch::Pending(SceneChange::Visibility) => {
        self.focus_refresh = super::FocusRefresh::Pending;
        self.change = Batch::Pending(SceneChange::Pixels);
      }
    }

    for display in &self.outputs {
      let Ok(pictures) = self.pictures_on(display.id);
      let Ok(cursor) = self.cursor_image_on(*display);
      let cursor_surface = match cursor {
        super::CursorImage::Surface(picture) => {
          let Ok(region) = display.geometry.pixel_region(picture.area);
          region.map(|_| (picture.surface.id(), picture.surface.clone()))
        }
        super::CursorImage::Hidden
        | super::CursorImage::Default(_)
        | super::CursorImage::Themed(..) => None,
      };
      let visible = pictures
        .iter()
        .copied()
        .flat_map(|picture| {
          let Ok(origin) = display.local(picture.area.origin);
          let bounds = Rectangle {
            origin,
            size: picture.area.size,
          };
          let Ok(area) = display.geometry.pixel_region(bounds);

          area.map(|_| (picture.surface.id(), picture.surface.clone()))
        })
        .chain(cursor_surface)
        .collect();
      let Ok(()) = self.output_events.update_visibility(display.id, visible);
    }

    self.finish_fractional()
  }

  fn finish_fractional(&mut self) -> Result<(), Never> {
    match self.output_events.fractional.len() {
      0 => Ok(()),
      1.. => {
        let Ok(fallback) = self.selected_display();

        self
          .output_events
          .refresh_fractional(&self.outputs, fallback)
      }
    }
  }

  pub(super) fn prefer_surface_output(
    &mut self,
    surface: &ObjectId,
    output: OutputId,
  ) -> Result<(), Never> {
    let Ok(display) = self.display(output);

    match (display, self.output_events.fractional.get_mut(surface)) {
      (Some(target), Some(subscription)) => subscription.prefer(target),
      (None, _) | (_, None) => Ok(()),
    }
  }

  fn assigned_surface_output(&self, surface: &ObjectId) -> Result<Option<Display>, Never> {
    let Ok(slot) = self.surface_ref(surface);
    let Ok(output) = match slot.map(|entry| &entry.role) {
      Some(Role::Layer) => Ok(
        self
          .layers
          .iter()
          .find(|layer| layer.surface.id() == *surface)
          .map(|layer| layer.output),
      ),
      Some(Role::Lock) => self.lock_surface_output(surface),
      Some(
        Role::Unassigned
        | Role::Toplevel
        | Role::Popup
        | Role::Cursor(_)
        | Role::DragIcon(_)
        | Role::Subsurface(_),
      )
      | None => Ok(None),
    };

    match output {
      Some(id) => self.display(id),
      None => Ok(None),
    }
  }
}

fn display_index(displays: &[Display]) -> Result<HashMap<OutputId, Display>, Never> {
  Ok(
    displays
      .iter()
      .map(|display| (display.id, *display))
      .collect(),
  )
}

fn resolved_displays(
  specs: impl Iterator<Item = OutputSpec>,
  settings: &OutputSettings,
) -> Result<Vec<Display>, Never> {
  let Ok(plan) = plan_displays(specs, settings);
  Ok(
    plan
      .into_iter()
      .map(|(display, conflict)| {
        match conflict {
          Some(fault) => {
            let Ok(name) = display.name();
            console_core_logging::warn!(
              "display {name} has an unusable position ({fault:?}); placed automatically"
            );
          }
          None => {}
        }

        display
      })
      .collect(),
  )
}

fn plan_displays(
  specs: impl Iterator<Item = OutputSpec>,
  settings: &OutputSettings,
) -> Result<Vec<(Display, Option<PositionConflict>)>, Never> {
  let (displays, requests): (Vec<_>, Vec<_>) = specs
    .map(|spec| {
      let Ok(planned) = Display::planned(spec, settings);
      planned
    })
    .unzip();
  let Ok(placed) = place_outputs(&requests);

  Ok(
    displays
      .into_iter()
      .zip(placed)
      .map(|(mut display, placement)| {
        display.origin = placement.origin;
        (display, placement.conflict)
      })
      .collect(),
  )
}

impl Announcements {
  pub(super) fn visible_surfaces(
    &self,
    output: OutputId,
  ) -> Result<impl Iterator<Item = &ObjectId>, Never> {
    Ok(
      self
        .visible
        .get(&output)
        .into_iter()
        .flat_map(|surfaces| surfaces.keys()),
    )
  }

  fn withdraw_mode(&self, previous: Display) -> Result<(), Never> {
    let Ok(width) = fitted(previous.panel_size.width);
    let Ok(height) = fitted(previous.panel_size.height);
    let Ok(refresh) = fitted(previous.refresh);

    for output in self.bindings.get(&previous.id).into_iter().flatten() {
      output.mode(wl_output::Mode::empty(), width, height, refresh);
    }

    Ok(())
  }

  fn publish_global(&mut self, display: &DisplayHandle, id: OutputId) -> io::Result<()> {
    match self.globals.entry(id) {
      Entry::Vacant(slot) => {
        let generation = self
          .generation
          .checked_add(1)
          .ok_or_else(|| io::Error::other("exhausted Wayland output generations"))?;
        self.generation = generation;
        let binding = OutputBinding { id, generation };
        let global = display.create_global::<Desktop, WlOutput, OutputBinding>(4, binding);
        let _published = slot.insert(PublishedOutput { binding, global });
      }
      Entry::Occupied(_) => {}
    }

    Ok(())
  }

  fn retire(&mut self, display: &DisplayHandle, output: OutputId) -> Result<(), Never> {
    let Ok(()) = self.update_visibility(output, HashMap::new());
    let _previous = self.visible.remove(&output);
    let _bindings = self.bindings.remove(&output);
    let _logical = self.logical.remove(&output);

    match self.globals.remove(&output) {
      Some(published) => {
        display.disable_global::<Desktop>(published.global.clone());
        self.retired.push(RetiredGlobal {
          global: published.global,
          deadline: None,
        });
      }
      ::core::option::Option::None => {}
    }

    Ok(())
  }

  fn reap(&mut self, display: &DisplayHandle, now: Duration) -> Result<Option<Duration>, Never> {
    for retired in &mut self.retired {
      let _deadline = retired
        .deadline
        .get_or_insert(now.within_limits_add(GLOBAL_REMOVAL_GRACE));
    }

    for retired in self.retired.extract_if(.., |entry| {
      entry.deadline.is_some_and(|deadline| deadline <= now)
    }) {
      display.remove_global::<Desktop>(retired.global);
    }

    Ok(
      self
        .retired
        .iter()
        .flat_map(|entry| {
          entry
            .deadline
            .map(|deadline| deadline.within_limits_subtract(now))
        })
        .min(),
    )
  }

  fn add_binding(&mut self, id: OutputId, output: WlOutput) -> Result<(), Never> {
    let wire = output.id();
    let visible = self
      .visible
      .get(&id)
      .into_iter()
      .flatten()
      .reject(|(surface, _)| !surface.same_client_as(&wire));

    for (_, surface) in visible {
      surface.enter(&output);
    }

    self.bindings.entry(id).or_default().push(output);

    Ok(())
  }

  fn forget_binding(&mut self, id: OutputId, output: &WlOutput) -> Result<(), Never> {
    match self.bindings.get_mut(&id) {
      Some(resources) => resources.retain(|bound| bound != output),
      None => {}
    }

    match self.logical.get_mut(&id) {
      Some(resources) => resources.retain(|logical| {
        !matches!(
          (logical.output == *output, logical.wire.version()),
          (true, 3..)
        )
      }),
      None => {}
    }

    Ok(())
  }

  fn update_visibility(
    &mut self,
    display: OutputId,
    current: HashMap<ObjectId, WlSurface>,
  ) -> Result<(), Never> {
    let previous = self.visible.entry(display).or_default();
    let bindings = self.bindings.get(&display).into_iter().flatten();

    for (id, surface) in previous.iter().reject(|(id, _)| current.contains_key(*id)) {
      for output in bindings
        .clone()
        .reject(|output| !id.same_client_as(&output.id()))
      {
        surface.leave(output);
      }
    }

    for (id, surface) in current.iter().reject(|(id, _)| previous.contains_key(*id)) {
      for output in bindings
        .clone()
        .reject(|output| !id.same_client_as(&output.id()))
      {
        surface.enter(output);
      }
    }

    *previous = current;

    Ok(())
  }

  pub(super) fn forget_surface(&mut self, id: &ObjectId) -> Result<(), Never> {
    #[allow(
      clippy::iter_over_hash_type,
      reason = "removing the same surface from each independent output set is order independent"
    )]
    for output in self.visible.values_mut() {
      let _removed = output.remove(id);
    }

    let _fraction = self.fractional.remove(id);

    Ok(())
  }

  fn reconfigured(&self, displays: impl Iterator<Item = Display>) -> Result<(), Never> {
    for display in displays {
      let Ok(whole) = legacy_scale(display.scale);

      for logical in self.logical.get(&display.id).into_iter().flatten() {
        let Ok(()) = logical.publish(display);
      }

      for output in self.bindings.get(&display.id).into_iter().flatten() {
        let Ok(()) = publish_physical(output, display);
        let Ok(()) = publish_scale(output, whole);
      }
    }

    Ok(())
  }

  fn refresh_fractional(&mut self, displays: &[Display], fallback: Display) -> Result<(), Never> {
    #[allow(
      clippy::iter_over_hash_type,
      reason = "each surface receives its own scale from the ordered display list, independently of other surfaces"
    )]
    for (surface, subscription) in &mut self.fractional {
      let Ok(visible) = preferred_display(&self.visible, displays.iter().copied(), surface);
      let preferred = match visible.or_else(|| {
        displays
          .iter()
          .copied()
          .find(|display| display.id == subscription.output)
      }) {
        Some(available) => available,
        None => fallback,
      };
      let Ok(()) = subscription.prefer(preferred);
    }

    Ok(())
  }
}

fn preferred_display(
  visible: &HashMap<OutputId, HashMap<ObjectId, WlSurface>>,
  displays: impl Iterator<Item = Display>,
  surface: &ObjectId,
) -> Result<Option<Display>, Never> {
  Ok(
    displays
      .reject(|output| {
        !visible
          .get(&output.id)
          .is_some_and(|surfaces| surfaces.contains_key(surface))
      })
      .max_by_key(|output| {
        let Ok(scale) = fractional_scale(output.scale);
        scale
      }),
  )
}

fn publish_physical(output: &WlOutput, display: Display) -> Result<(), Never> {
  let Ok(width) = fitted(display.panel_size.width);
  let Ok(height) = fitted(display.panel_size.height);
  let Ok(refresh) = fitted(display.refresh);
  let transform = match display.transform {
    Transform::Normal => wl_output::Transform::Normal,
    Transform::Degrees90 => wl_output::Transform::_90,
    Transform::Degrees180 => wl_output::Transform::_180,
    Transform::Degrees270 => wl_output::Transform::_270,
  };
  output.geometry(
    display.origin.x,
    display.origin.y,
    0,
    0,
    wl_output::Subpixel::Unknown,
    "Console".to_owned(),
    display.description.to_owned(),
    transform,
  );
  output.mode(
    wl_output::Mode::Current | wl_output::Mode::Preferred,
    width,
    height,
    refresh,
  );

  Ok(())
}

fn publish_scale(output: &WlOutput, scale: i32) -> Result<(), Never> {
  match output.version() {
    2.. => {
      output.scale(scale);
      output.done();
    }
    ..=1 => {}
  }

  Ok(())
}

impl LogicalOutput {
  fn done_via(&self) -> Result<DoneVia, Never> {
    Ok(match (self.wire.version(), self.output.version()) {
      (3.., 2..) => DoneVia::Output,
      (..=2, _) | (_, ..=1) => DoneVia::LogicalOutput,
    })
  }

  fn publish(&self, display: Display) -> Result<(), Never> {
    let Ok(width) = fitted(display.geometry.logical.width);
    let Ok(height) = fitted(display.geometry.logical.height);
    self
      .wire
      .logical_position(display.origin.x, display.origin.y);
    self.wire.logical_size(width, height);

    let Ok(completion) = self.done_via();

    match completion {
      DoneVia::LogicalOutput => self.wire.done(),
      DoneVia::Output => {}
    }

    Ok(())
  }
}

fn legacy_scale(scale: DisplayScale) -> Result<i32, Never> {
  let Ok(percent) = scale.percent();

  Ok(i32::from(percent.div_ceil(100)))
}

fn fractional_scale(scale: DisplayScale) -> Result<u32, Never> {
  let Ok(percent) = scale.percent();
  let value = u32::from(percent)
    .within_limits_multiply(120)
    .within_limits_add(50);

  Ok(value.within_limits_divide(100))
}

impl GlobalDispatch<WlOutput, OutputBinding> for Desktop {
  fn bind(
    desktop: &mut Self,
    _: &DisplayHandle,
    _: &Client,
    resource: New<WlOutput>,
    binding: &OutputBinding,
    data: &mut DataInit<'_, Self>,
  ) {
    let output = data.init(resource, *binding);

    let Ok(bound) = desktop.bound_display(*binding);
    let display = match bound {
      Some(configured) => configured,
      None => return,
    };

    let Ok(()) = publish_physical(&output, display);

    match output.version() {
      4.. => {
        let Ok(name) = display.name();
        output.name(name);
        output.description(display.description.to_owned());
      }
      ..=3 => {}
    }

    let Ok(scale) = legacy_scale(display.scale);
    let Ok(()) = publish_scale(&output, scale);

    let Ok(()) = desktop.output_events.add_binding(binding.id, output);
  }
}

impl HandleRequest<WlOutput, OutputBinding> for Desktop {
  fn request(
    _: &mut Self,
    _: &WlOutput,
    _: wl_output::Request,
    _: &OutputBinding,
    _: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    Ok(())
  }

  fn destroyed(
    desktop: &mut Self,
    _: ClientId,
    output: &WlOutput,
    binding: &OutputBinding,
  ) -> Result<(), Never> {
    let Ok(()) = desktop.output_events.forget_binding(binding.id, output);

    Ok(())
  }
}

impl crate::protocol::SimpleGlobal for ZxdgOutputManagerV1 {}

impl HandleRequest<ZxdgOutputManagerV1, ()> for Desktop {
  fn request(
    desktop: &mut Self,
    manager: &ZxdgOutputManagerV1,
    request: zxdg_output_manager_v1::Request,
    _: &(),
    RequestContext { init: data, .. }: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use zxdg_output_manager_v1::{REQ_DESTROY_SINCE, REQ_GET_XDG_OUTPUT_SINCE, Request};

    let opcode = request.opcode();
    let (id, output) = match (manager.version(), request) {
      (REQ_GET_XDG_OUTPUT_SINCE.., Request::GetXdgOutput { id, output }) => (id, output),
      (REQ_DESTROY_SINCE.., Request::Destroy) => return Ok(()),
      (_, _) => {
        let Ok(()) = unsupported_request(manager, opcode);
        return Ok(());
      }
    };
    let wire = data.init(id, ());
    let Ok(bound) = desktop.output_binding(&output);
    let binding = match bound {
      Some(live) => live,
      None => return Ok(()),
    };
    let Ok(configured) = desktop.bound_display(binding);
    let display = match configured {
      Some(live) => live,
      None => return Ok(()),
    };

    let Ok(()) = Self::request_version(&wire, display);

    let logical = LogicalOutput { wire, output };
    let Ok(()) = logical.publish(display);
    let Ok(()) = Self::request_done_via(&logical);

    desktop
      .output_events
      .logical
      .entry(binding.id)
      .or_default()
      .push(logical);

    Ok(())
  }
}

impl Desktop {
  fn request_version(wire: &ZxdgOutputV1, display: Display) -> Result<(), Never> {
    match wire.version() {
      2.. => {
        let Ok(name) = display.name();
        wire.name(name);
        wire.description(display.description.to_owned());
      }
      ..=1 => {}
    }

    Ok(())
  }

  fn request_done_via(logical: &LogicalOutput) -> Result<(), Never> {
    let Ok(completion) = logical.done_via();

    match completion {
      DoneVia::Output => logical.output.done(),
      DoneVia::LogicalOutput => {}
    }

    Ok(())
  }
}

impl HandleRequest<ZxdgOutputV1, ()> for Desktop {
  fn request(
    _: &mut Self,
    _: &ZxdgOutputV1,
    _: zxdg_output_v1::Request,
    _: &(),
    _: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    Ok(())
  }

  fn destroyed(
    desktop: &mut Self,
    _: ClientId,
    wire: &ZxdgOutputV1,
    _: &(),
  ) -> Result<(), Never> {
    #[allow(
      clippy::iter_over_hash_type,
      reason = "the resource is removed independently from each binding list"
    )]
    for resources in desktop.output_events.logical.values_mut() {
      resources.retain(|logical| logical.wire != *wire);
    }

    Ok(())
  }
}

impl crate::protocol::SimpleGlobal for WpFractionalScaleManagerV1 {}

impl HandleRequest<WpFractionalScaleManagerV1, ()> for Desktop {
  fn request(
    desktop: &mut Self,
    manager: &WpFractionalScaleManagerV1,
    request: wp_fractional_scale_manager_v1::Request,
    _: &(),
    RequestContext { init: data, .. }: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use wp_fractional_scale_manager_v1::{
      REQ_DESTROY_SINCE, REQ_GET_FRACTIONAL_SCALE_SINCE, Request,
    };

    let opcode = request.opcode();
    let (id, surface) = match (manager.version(), request) {
      (REQ_GET_FRACTIONAL_SCALE_SINCE.., Request::GetFractionalScale { id, surface }) => {
        (id, surface)
      }
      (REQ_DESTROY_SINCE.., Request::Destroy) => return Ok(()),
      (_, _) => {
        let Ok(()) = unsupported_request(manager, opcode);
        return Ok(());
      }
    };
    let surface_id = surface.id();
    let Ok(target) = Self::request_preferred_display(desktop, &surface_id);
    let Ok(preferred) = fractional_scale(target.scale);

    match desktop.output_events.fractional.entry(surface_id.clone()) {
      Entry::Vacant(slot) => {
        let wire = data.init(id, surface_id);
        wire.preferred_scale(preferred);
        let _stored = slot.insert(FractionalOutput {
          wire,
          output: target.id,
          preferred,
        });
      }
      Entry::Occupied(_) => manager.post_error(
        wp_fractional_scale_manager_v1::Error::FractionalScaleExists,
        "surface already has a fractional scale object",
      ),
    }

    Ok(())
  }
}

impl Desktop {
  fn request_preferred_display(
    desktop: &mut Self,
    surface_id: &ObjectId,
  ) -> Result<Display, Never> {
    let Ok(displays) = desktop.displays();
    let Ok(visible) = preferred_display(&desktop.output_events.visible, displays, surface_id);

    match visible {
      Some(available) => Ok(available),
      None => {
        let Ok(assigned) = desktop.assigned_surface_output(surface_id);

        match assigned {
          Some(available) => Ok(available),
          None => desktop.selected_display(),
        }
      }
    }
  }
}

impl HandleRequest<WpFractionalScaleV1, ObjectId> for Desktop {
  fn request(
    _: &mut Self,
    _: &WpFractionalScaleV1,
    _: wp_fractional_scale_v1::Request,
    _: &ObjectId,
    _: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    Ok(())
  }

  fn destroyed(
    desktop: &mut Self,
    _: ClientId,
    wire: &WpFractionalScaleV1,
    surface: &ObjectId,
  ) -> Result<(), Never> {
    match desktop.output_events.fractional.entry(surface.clone()) {
      Entry::Occupied(entry) => match Equality::from(entry.get().wire == *wire) {
        Equality::Equal => {
          let _removed = entry.remove();
        }
        Equality::Unequal => {}
      },
      Entry::Vacant(_) => {}
    }

    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::desktop::OUTPUT;
  use console_compositor_core::input::{Input, Press};

  #[test]
  fn exhausted_output_generations_never_republish_an_old_binding() -> io::Result<()> {
    let server = console_operating_system::wayland::server::Display::<Desktop>::new()
      .map_err(io::Error::other)?;
    let handle = server.handle();
    let mut events = Announcements {
      generation: u64::MAX,
      ..Announcements::default()
    };
    let published = events.publish_global(&handle, OutputId::PRIMARY);
    assert!(matches!(published, Err(fault) if fault.kind() == io::ErrorKind::Other));
    assert!(events.globals.is_empty());
    assert_eq!(events.generation, u64::MAX);
    Ok(())
  }

  #[test]
  fn duplicate_output_ids_preserve_the_current_displays_and_workspaces() -> io::Result<()> {
    let Ok(mut desktop) = Desktop::new(OUTPUT);
    let Ok(specs) = desktop.virtual_specs(&[Size {
      width: 640,
      height: 360,
    }]);
    desktop.set_outputs(&specs)?;
    let secondary = specs
      .last()
      .copied()
      .ok_or_else(|| io::Error::other("secondary output is missing"))?;
    let Ok(before) = desktop.selected_output();

    match desktop.set_outputs(&[secondary, secondary]) {
      Err(fault) => assert_eq!(fault.kind(), io::ErrorKind::InvalidInput),
      Ok(()) => return Err(io::Error::other("duplicate outputs were accepted")),
    }

    let Ok(displays) = desktop.displays();
    assert!(
      displays
        .map(|display| display.id)
        .eq(specs.iter().map(|spec| spec.id))
    );
    assert_eq!(desktop.selected_output(), Ok(before));
    desktop.set_outputs(&[secondary])?;
    assert_eq!(desktop.selected_output(), Ok(Some(secondary.id)));

    Ok(())
  }

  #[test]
  fn rotating_a_display_keeps_the_pointer_at_the_same_panel_position() {
    let Ok(mut desktop) = Desktop::new(OUTPUT);
    let Ok(()) = desktop.use_host_seat();
    let at = Point { x: 120, y: 200 };
    let Ok(()) = desktop.input(Input::PointerAt(at), 0);
    let Ok(()) = desktop.request_output_settings(OutputSettings {
      per_output: BTreeMap::from([(
        "CONSOLE-1".to_owned(),
        OutputPreference {
          scale: None,
          transform: Transform::Degrees90,
          ..OutputPreference::default()
        },
      )]),
      ..OutputSettings::default()
    });
    assert_eq!(desktop.cursor(), Ok(Some(Point { x: 279, y: 120 })));
    let Ok(()) = desktop.request_output_settings(OutputSettings::default());
    assert_eq!(desktop.cursor(), Ok(Some(at)));
  }

  #[test]
  fn clicking_the_second_output_selects_it_and_scaling_rebases_the_pointer() -> io::Result<()> {
    let Ok(mut desktop) = Desktop::new(OUTPUT);
    let Ok(specs) = desktop.virtual_specs(&[Size {
      width: 640,
      height: 360,
    }]);
    desktop.set_outputs(&specs)?;
    let Ok(()) = desktop.use_host_seat();
    let position = Point { x: 830, y: 200 };
    let Ok(()) = desktop.input(Input::PointerAt(position), 0);
    assert_eq!(desktop.cursor(), Ok(Some(position)));
    let Ok(()) = desktop.input(
      Input::Button {
        code: 272,
        press: Press::Down,
      },
      0,
    );
    assert_eq!(desktop.selected_output(), Ok(Some(OutputId(2))));

    let scale =
      DisplayScale::from_percent(125).map_err(|fault| io::Error::other(format!("{fault:?}")))?;
    let Ok(()) = desktop.request_output_settings(OutputSettings {
      default_scale: scale,
      ..OutputSettings::default()
    });
    assert_eq!(desktop.cursor(), Ok(Some(Point { x: 664, y: 160 })));

    Ok(())
  }
}
