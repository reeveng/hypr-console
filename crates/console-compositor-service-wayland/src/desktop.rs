//! Window state for the output. A role becomes eligible for tiling on
//! its first commit, and a client can attach pixels after it acknowledges the
//! initial configure. At most one configure per window is in flight.

use crate::desktop::session_lock::LockStatus;

#[cfg(all(test, feature = "kms"))]
mod retained_scanout_tests;
use crate::buffers::{Buffer, Frame};
use crate::clipboard::Clipboard;
use crate::configuration::{MAX_PENDING_SCRIPTS, ScriptId};
use crate::layer_shell::LayerSurface;
use crate::popup::{Grab, Popup, Positioning, PositioningMode, Shell};
use crate::region::{Region, Regions};
use crate::seat::{AbsoluteMotion, Cancel, EventStamp, PointerTarget, Seat};
use crate::subsurface::{Order, Placement, Relation, Role, Stack, Synchronization};
use crate::workspace_spec::WorkspaceReference;
use console_compositor_core::floating::{self, Drag};
use console_compositor_core::input::{
  Chord, FocusPolicy, Input, KeyUse, Modifier, Modifiers, PointerFocus, PointerUpdate, Press,
  ShortcutEffect, Shortcuts, Touch,
};
use console_compositor_core::output::{OutputGeometry, OutputId, nearest_point};
use console_compositor_core::popup;
pub use console_compositor_core::rendering::Border;
use console_compositor_core::rendering::{Draw, Image};
use console_compositor_core::{
  Activation, Configure, Effect, Phase, Request, Toplevel, WindowMode, WindowState,
};
use console_compositor_layout::workspaces::{self, Visibility, Visit, WorkspaceId, Workspaces};
use console_compositor_layout::{BranchChange, RatioChange};
use console_core_computer_concepts::{ByteOrder, Equality};
use console_core_effect::portable;
use console_core_finite_numbers::FiniteF32;
use console_core_geometry::{Point, Rectangle, Size};
use console_core_never::Never;
use console_core_number_conversion::{fitted, fixed_index, toward_zero_i32};
use console_core_screen_orientation::PictureTransform;
use console_core_state_machine::SingleEffectMachine;
use console_core_time::{Duration, MonotonicClock};
use console_wayland::protocols::xdg::shell::server::{
  xdg_popup, xdg_surface, xdg_toplevel, xdg_wm_base,
};
use console_wayland::server::backend::{ClientId, ObjectId};
use console_wayland::server::protocol::{wl_buffer, wl_callback, wl_seat, wl_surface};
use console_wayland::server::{DisplayHandle, Resource};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

mod cursor;
pub use cursor::CursorImage;
use cursor::CursorRevision;
mod data_transfer;
mod floating_input;
pub mod foreign_toplevels;
pub mod frame_feedback;
mod keybindings;
mod layers;
mod scene_damage;
pub use layers::LayerSnapshot;
pub(crate) use scene_damage::SceneDamage;
pub mod output;
pub mod pointer_constraints;
mod popups;
pub mod session_lock;
pub mod touch;
pub mod viewport;
mod workspaces_control;
pub use keybindings::{Binding, Bindings, default_bindings, modifier_for};
use popups::subtract;
pub use workspaces_control::{ActionError, DesktopAction, Navigation, Target, WorkspaceSnapshot};

pub const OUTPUT: OutputMode = OutputMode {
  size: Size {
    width: 800,
    height: 480,
  },
  refresh_millihertz: 60_000,
  name: "Nested",
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct OutputMode {
  pub size: Size<u32>,
  pub refresh_millihertz: u32,
  pub name: &'static str,
}

const MAX_SURFACES: u64 = 128;
const MAX_COMPOSITION_STEPS: u64 = 2 * MAX_SURFACES;
const MAX_CALLBACKS: u64 = 32;

#[doc = "Wayland word arrays use the byte order of the local connection."]
#[cfg(target_endian = "little")]
const WAYLAND_ORDER: ByteOrder = ByteOrder::Little;

#[cfg(target_endian = "big")]
const WAYLAND_ORDER: ByteOrder = ByteOrder::Big;

#[derive(Default)]
pub enum Attachment {
  #[default]
  Unchanged,
  Buffer(wl_buffer::WlBuffer),
  Detach,
}

#[derive(Default)]
enum RegionUpdate {
  #[default]
  Unchanged,
  Set(Option<Region>),
}

enum BufferHistory {
  NeverAttached,
  Attached,
}

struct Surface {
  wire: wl_surface::WlSurface,
  role: Role,
  children: Stack,
  pending: Attachment,
  pending_offset: Point<i32>,
  buffer_history: BufferHistory,
  pending_scale: u32,
  pending_transform: PictureTransform,
  pending_input: RegionUpdate,
  cached_input: RegionUpdate,
  input_region: Option<Region>,
  viewport: Option<console_wayland::protocols::wp::viewporter::server::wp_viewport::WpViewport>,
  pending_view: viewport::View,
  cached_view: Option<ViewportCommit>,
  view: ViewportCommit,
  callbacks: Vec<wl_callback::WlCallback>,
  ready_callbacks: Vec<wl_callback::WlCallback>,
  cached: Content,
  cached_callbacks: Vec<wl_callback::WlCallback>,
  frame: Option<Frame>,
  revision: u64,
  pending_origin: Option<Point<i32>>,
  window_origin: Option<Point<i32>>,
}

#[derive(Clone, Copy)]
struct ViewportCommit {
  view: viewport::View,
  scale: u32,
  transform: PictureTransform,
}

impl Default for ViewportCommit {
  fn default() -> Self {
    Self {
      view: viewport::View::default(),
      scale: 1,
      transform: PictureTransform::NORMAL,
    }
  }
}

impl ViewportCommit {
  #[must_use]
  fn size(self, frame: &Frame) -> core::result::Result<Size<i32>, console_core_never::Never> {
    let Ok(upright) = self.transform.picture_size(frame.size);
    let Ok(size) = self.view.size(upright, self.scale);

    Ok(size)
  }
}

#[derive(Default)]
enum Content {
  #[default]
  Unchanged,
  Pixels(Frame),
  Unmap,
}

#[derive(Clone, Copy)]
pub struct Picture<'desktop> {
  pub area: Rectangle<i32>,
  pub frame: &'desktop Frame,
  pub transform: PictureTransform,
  pub source: Option<Rectangle<f64>>,
  pub border: Option<Border>,
  surface: &'desktop wl_surface::WlSurface,
  revision: u64,
  root: PictureRoot<'desktop>,
}

#[derive(Clone, Copy)]
enum PictureRoot<'desktop> {
  Window(&'desktop Window),
  Surface(&'desktop wl_surface::WlSurface),
}

impl<'desktop> PictureRoot<'desktop> {
  fn surface(self) -> Result<&'desktop wl_surface::WlSurface, Never> {
    Ok(match self {
      Self::Window(window) => &window.surface,
      Self::Surface(surface) => surface,
    })
  }

  fn visibility(self, desktop: &Desktop) -> Result<Visibility, Never> {
    match self {
      Self::Window(window) => desktop.window_visibility(window.id),
      Self::Surface(_) => Ok(Visibility::Interactive),
    }
  }
}

enum Composition<'desktop> {
  Visit(Picture<'desktop>),
  Draw(Picture<'desktop>),
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TilingAppearance {
  inset: u8,
  border_width: u8,
  active_border: [u8; 3],
  inactive_border: [u8; 3],
}

impl Default for TilingAppearance {
  fn default() -> Self {
    Self {
      inset: 0,
      border_width: 0,
      active_border: [0xff, 0xc2, 0xe7],
      inactive_border: [0x8a, 0x7d, 0x8e],
    }
  }
}

struct Window {
  id: u64,
  surface: wl_surface::WlSurface,
  shell: xdg_surface::XdgSurface,
  toplevel: xdg_toplevel::XdgToplevel,
  phase: Phase,
  area: Rectangle<i32>,
  mode: WindowMode,
  activation: Activation,
  app_id: String,
  title: String,
  frame: Option<Frame>,
  revision: u64,
}

enum MappingChange {
  Mapped,
  Unmapped,
  Unchanged,
}

#[derive(Debug, PartialEq)]
pub(crate) struct SceneRevision {
  geometry: OutputGeometry,
  origin: Point<i32>,
  protection: LockStatus,
  pictures: Vec<PictureRevision>,
  cursor: CursorRevision,
}

impl SceneRevision {
  pub(crate) fn same_content(&self, before: &Self) -> Result<Equality, Never> {
    let Ok(output) = self.same_output(before);

    Ok(Equality::from(
      output == Equality::Equal && self.pictures == before.pictures,
    ))
  }

  fn same_output(&self, before: &Self) -> Result<Equality, Never> {
    Ok(Equality::from(
      self.geometry == before.geometry
        && self.origin == before.origin
        && self.protection == before.protection,
    ))
  }

  pub(crate) fn damage(&self, before: &Self) -> Result<Option<crate::screencopy::Damage>, Never> {
    use crate::screencopy::Damage;

    let Ok(content) = self.same_content(before);

    Ok(
      match (content, Equality::from(self.cursor == before.cursor)) {
        (Equality::Unequal, _) => Some(Damage::Scene),
        (Equality::Equal, Equality::Unequal) => Some(Damage::Cursor),
        (Equality::Equal, Equality::Equal) => None,
      },
    )
  }
}

#[derive(Debug, PartialEq)]
struct PictureRevision {
  surface: ObjectId,
  revision: u64,
  area: Rectangle<i32>,
  transform: PictureTransform,
  source: Option<Rectangle<f64>>,
  border: Option<Border>,
}

#[derive(Debug, Serialize)]
pub struct WindowSnapshot<'window> {
  id: u64,
  app_id: &'window str,
  title: &'window str,
  identifier: Option<String>,
  workspace: WorkspaceReference<'window>,
  floating: SnapshotPlacement,
  x: i32,
  y: i32,
  width: i32,
  height: i32,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(into = "bool")]
enum SnapshotPlacement {
  Floating,
  Tiled,
}

impl From<SnapshotPlacement> for bool {
  fn from(placement: SnapshotPlacement) -> Self {
    match placement {
      SnapshotPlacement::Floating => true,
      SnapshotPlacement::Tiled => false,
    }
  }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Paint {
  Pending,
  Current,
}

enum Arrangement {
  Pending,
  Current,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Presence {
  Present,
  Absent,
}

enum ButtonDown {
  Handled,
  Forward(crate::seat::ClickFocus),
}

enum Dismissal {
  Handled,
  Forward,
}

impl From<bool> for Presence {
  fn from(present: bool) -> Self {
    match present {
      true => Self::Present,
      false => Self::Absent,
    }
  }
}

pub struct Desktop {
  output: OutputMode,
  outputs: Vec<output::Display>,
  tiling_appearance: TilingAppearance,
  output_settings: output::OutputSettings,
  requested_output_settings: output::OutputSettings,
  available_output_modes: BTreeMap<OutputId, Vec<output::AvailableMode>>,
  touchscreens: BTreeMap<String, touch::TouchscreenRoute>,
  output_events: output::Announcements,
  feedback: frame_feedback::Feedbacks,
  pub(crate) graphics_buffer_importer: Option<Box<dyn crate::graphics_buffers::Importer>>,
  pub(crate) graphics_buffer_parameters: crate::graphics_buffers::Parameters,
  surfaces: Vec<(ObjectId, Surface)>,
  pub(crate) regions: Regions,
  windows: Vec<Window>,
  foreign_toplevels: foreign_toplevels::Announcements,
  popups: Vec<Popup>,
  pub(crate) positioners: crate::popup::Positioners,
  layers: Vec<LayerSurface>,
  layer_work_areas: HashMap<OutputId, Rectangle<i32>>,
  layer_focus: Option<ObjectId>,
  session: session_lock::Session,
  recovery_client: Option<ClientId>,
  lock_supported: Presence,
  dismissed_buttons: BTreeSet<u16>,
  keyboard: Presence,
  pointer: Presence,
  constraints: pointer_constraints::Constraints,
  focus_policy: FocusPolicy,
  workspaces: Workspaces,
  shortcuts: Shortcuts<u16, Binding>,
  pending_scripts: Vec<ScriptId>,
  floating_drag: Drag<u16>,
  arrangement: Arrangement,
  serial: u32,
  next_window: u64,
  paint: Paint,
  pub seat: Option<Seat>,
  pub clipboard: Clipboard,
  pub captures: crate::screencopy::Captures,
  captured_scenes: HashMap<OutputId, SceneRevision>,
  pub image_sessions: crate::image_capture::Sessions,
  pub idle: crate::idle::Idle,
}

#[derive(Debug)]
pub enum Rejected {
  SurfaceLimit,
  UnknownSurface,
  UnknownWindow,
  Role,
  Constructed,
  Parent,
  Sibling,
  CallbackLimit,
}

impl Desktop {
  pub fn new(output: OutputMode) -> Result<Self, Never> {
    let Ok(workspaces) = Workspaces::new();
    let Ok(bindings) = default_bindings();
    let Ok(shortcuts) = Shortcuts::new(bindings);
    let Ok(primary) = output::Display::new(
      output::OutputSpec {
        id: OutputId::PRIMARY,
        mode: output,
        connector: None,
      },
      &output::OutputSettings::default(),
    );

    Ok(Self {
      output,
      outputs: vec![primary],
      tiling_appearance: TilingAppearance::default(),
      output_settings: output::OutputSettings::default(),
      requested_output_settings: output::OutputSettings::default(),
      available_output_modes: BTreeMap::new(),
      touchscreens: BTreeMap::new(),
      output_events: output::Announcements::default(),
      feedback: frame_feedback::Feedbacks::default(),
      graphics_buffer_importer: None,
      graphics_buffer_parameters: crate::graphics_buffers::Parameters::default(),
      surfaces: Vec::new(),
      regions: Regions::default(),
      windows: Vec::new(),
      foreign_toplevels: foreign_toplevels::Announcements::default(),
      popups: Vec::new(),
      positioners: crate::popup::Positioners::default(),
      layers: Vec::new(),
      layer_work_areas: HashMap::new(),
      layer_focus: None,
      session: session_lock::Session::default(),
      recovery_client: None,
      lock_supported: Presence::Present,
      dismissed_buttons: BTreeSet::new(),
      keyboard: Presence::Present,
      pointer: Presence::Present,
      constraints: pointer_constraints::Constraints::default(),
      focus_policy: FocusPolicy::default(),
      workspaces,
      shortcuts,
      pending_scripts: Vec::new(),
      floating_drag: Drag::Idle,
      arrangement: Arrangement::Current,
      serial: 0,
      next_window: 0,
      paint: Paint::Pending,
      seat: None,
      clipboard: Clipboard::default(),
      captures: crate::screencopy::Captures::default(),
      captured_scenes: HashMap::new(),
      image_sessions: crate::image_capture::Sessions::default(),
      idle: crate::idle::Idle::default(),
    })
  }

  pub fn configure_tiling(&mut self, appearance: TilingAppearance) -> Result<(), Never> {
    match Equality::from(self.tiling_appearance == appearance) {
      Equality::Equal => {}
      Equality::Unequal => {
        self.tiling_appearance = appearance;
        self.arrangement = Arrangement::Pending;
        self.paint = Paint::Pending;
      }
    }

    Ok(())
  }

  pub fn configure_focus(&mut self, policy: FocusPolicy) -> Result<(), Never> {
    self.focus_policy = policy;

    Ok(())
  }

  pub fn add_surface(&mut self, surface: &wl_surface::WlSurface) -> Result<(), Never> {
    self.surfaces.push((
      surface.id(),
      Surface {
        wire: surface.clone(),
        role: Role::Unassigned,
        children: Stack::default(),
        pending: Attachment::Unchanged,
        pending_offset: Point::default(),
        buffer_history: BufferHistory::NeverAttached,
        pending_scale: 1,
        pending_transform: PictureTransform::NORMAL,
        pending_input: RegionUpdate::Unchanged,
        cached_input: RegionUpdate::Unchanged,
        input_region: None,
        viewport: None,
        pending_view: viewport::View::default(),
        cached_view: None,
        view: ViewportCommit::default(),
        callbacks: Vec::new(),
        ready_callbacks: Vec::new(),
        cached: Content::Unchanged,
        cached_callbacks: Vec::new(),
        frame: None,
        revision: 0,
        pending_origin: None,
        window_origin: None,
      },
    ));

    Ok(())
  }

  pub fn room_for_surface(&self) -> Result<(), Rejected> {
    let Ok(count) = fixed_index(self.surfaces.len());
    (count < MAX_SURFACES)
      .then_some(())
      .ok_or(Rejected::SurfaceLimit)
  }

  pub fn room_for_window(&self, surface: &wl_surface::WlSurface) -> Result<(), Rejected> {
    let Ok(surface_ref) = self.surface_ref(&surface.id());
    let slot = surface_ref.ok_or(Rejected::UnknownSurface)?;

    match slot.role {
      Role::Unassigned => Ok(()),
      Role::Toplevel
      | Role::Popup
      | Role::Layer
      | Role::Lock
      | Role::Cursor(_)
      | Role::DragIcon(_)
      | Role::Subsurface(_) => Err(Rejected::Role),
    }
  }

  pub fn add_window(
    &mut self,
    surface: wl_surface::WlSurface,
    shell: xdg_surface::XdgSurface,
    toplevel: xdg_toplevel::XdgToplevel,
  ) -> Result<(), Rejected> {
    let slot = self.surface(surface.id())?;
    slot.role = Role::Toplevel;
    self.next_window = self.next_window.saturating_add(1);
    let Ok(initial) = Toplevel::initialize(&(), None);
    let mut window = Window {
      id: self.next_window,
      surface,
      shell,
      toplevel,
      phase: initial.state,
      area: Rectangle::default(),
      mode: WindowMode::Tiled,
      activation: Activation::Inactive,
      app_id: String::new(),
      title: String::new(),
      frame: None,
      revision: 0,
    };
    let Ok(()) = window.perform(initial.effect, None);
    self.windows.push(window);

    Ok(())
  }

  pub fn forget_surface(&mut self, id: ObjectId) -> Result<(), Never> {
    let Ok(()) = self.feedback.forget(&id);
    let Ok(()) = self.remove_surface_constraint(&id);
    let Ok(()) = self.cancel_touch(Cancel::Surface(&id));
    let Ok(()) = self.output_events.forget_surface(&id);
    let Ok(()) = self.clipboard.drag_surface_destroyed(&id);
    let Ok(()) = self.dismiss_popup_children(&id);
    self.popups.retain(|popup| popup.surface.id() != id);
    let Ok(()) = self.forget_layer_surface(&id);
    let Ok(()) = self.forget_lock_surface(&id);
    let Ok(()) = self.idle.forget_surface(&id);

    for (_, slot) in &mut self.surfaces {
      let Ok(()) = slot.children.remove(&id);
    }

    self.surfaces.retain(|(key, _)| *key != id);

    let removed = self
      .windows
      .extract_if(.., |window| window.surface.id() == id)
      .next();

    match removed {
      Some(window) => {
        let Ok(()) = self.end_window_mapping(window.id);
        let _removed = self.workspace_request(workspaces::Request::Remove { window: window.id });
      }
      ::core::option::Option::None => {}
    }

    self.paint = Paint::Pending;

    Ok(())
  }

  pub fn forget_window(&mut self, id: ObjectId) -> Result<(), Never> {
    match self
      .windows
      .iter()
      .find(|window| window.toplevel.id() == id)
    {
      Some(window) => {
        let surface = window.surface.id();
        let Ok(()) = self.cancel_touch(Cancel::Surface(&surface));
        let Ok(()) = self.clipboard.drag_surface_unmapped(&surface);
        let Ok(()) = self.dismiss_popup_children(&surface);
      }
      ::core::option::Option::None => {}
    }

    let removed = self
      .windows
      .extract_if(.., |window| window.toplevel.id() == id)
      .next();

    match removed {
      Some(window) => {
        let Ok(()) = self.end_window_mapping(window.id);
        let _removed = self.workspace_request(workspaces::Request::Remove { window: window.id });
      }
      ::core::option::Option::None => {}
    }

    self.paint = Paint::Pending;

    Ok(())
  }

  pub fn validate_subsurface(
    &self,
    child: &wl_surface::WlSurface,
    parent: &wl_surface::WlSurface,
  ) -> Result<(), Rejected> {
    let child_id = child.id();
    let Ok(surface_ref) = self.surface_ref(&child_id);
    let slot = surface_ref.ok_or(Rejected::UnknownSurface)?;

    match slot.role {
      Role::Unassigned | Role::Subsurface(None) => {}
      Role::Toplevel
      | Role::Popup
      | Role::Layer
      | Role::Lock
      | Role::Cursor(_)
      | Role::DragIcon(_)
      | Role::Subsurface(Some(_)) => {
        return Err(Rejected::Role);
      }
    }

    let parent_id = parent.id();
    let mut ancestors = Some(parent_id);

    for _ in 0..MAX_SURFACES {
      let ancestor = match ancestors {
        Some(ancestor) => ancestor,
        None => return Ok(()),
      };

      match Equality::from(ancestor == child_id) {
        Equality::Equal => return Err(Rejected::Parent),
        Equality::Unequal => {}
      }

      let Ok(own_surface_ref) = self.surface_ref(&ancestor);
      let slot_2 = own_surface_ref.ok_or(Rejected::Parent)?;
      ancestors = match &slot_2.role {
        Role::Subsurface(Some(link)) => Some(link.parent.clone()),
        Role::Unassigned
        | Role::Toplevel
        | Role::Popup
        | Role::Layer
        | Role::Lock
        | Role::Cursor(_)
        | Role::DragIcon(_)
        | Role::Subsurface(None) => None,
      };
    }

    Err(Rejected::Parent)
  }

  pub fn add_subsurface(
    &mut self,
    child: ObjectId,
    parent: ObjectId,
    resource: ObjectId,
  ) -> Result<(), Rejected> {
    let parent_surface = self.surface(parent.clone())?;
    let Ok(()) = parent_surface.children.add(parent.clone(), child.clone());
    let child_surface = self.surface(child)?;
    child_surface.role = Role::Subsurface(Some(Relation {
      parent,
      resource,
      synchronization: Synchronization::Synchronized,
    }));

    Ok(())
  }

  pub fn remove_subsurface(
    &mut self,
    child: &ObjectId,
    resource: &ObjectId,
  ) -> Result<(), Never> {
    let Ok(found) = self.surface_mut(child);
    let slot = match found {
      Some(slot) => slot,
      None => return Ok(()),
    };

    let parent = match &slot.role {
      Role::Subsurface(Some(link)) => match Equality::from(link.resource == *resource) {
        Equality::Equal => link.parent.clone(),
        Equality::Unequal => return Ok(()),
      },
      Role::Unassigned
      | Role::Toplevel
      | Role::Popup
      | Role::Layer
      | Role::Lock
      | Role::Cursor(_)
      | Role::DragIcon(_)
      | Role::Subsurface(None) => return Ok(()),
    };
    slot.role = Role::Subsurface(None);
    slot.frame = None;
    slot.cached = Content::Unchanged;
    slot.ready_callbacks.append(&mut slot.cached_callbacks);

    let Ok(parent_surface) = self.surface_mut(&parent);

    match parent_surface {
      Some(slot_2) => {
        let Ok(()) = slot_2.children.remove(child);
      }
      None => {}
    }

    self.paint = Paint::Pending;

    Ok(())
  }

  pub fn position_subsurface(
    &mut self,
    child: &ObjectId,
    at: Point<i32>,
  ) -> Result<(), Rejected> {
    let parent = self.parent(child)?;
    let Ok(found) = self.surface_mut(&parent);

    match found {
      Some(slot) => {
        let Ok(()) = slot.children.position(child, at);
      }
      None => {}
    }

    Ok(())
  }

  pub fn restack_subsurface(
    &mut self,
    child: &ObjectId,
    sibling: &ObjectId,
    order: Order,
  ) -> Result<(), Rejected> {
    match Equality::from(child == sibling) {
      Equality::Equal => return Err(Rejected::Sibling),
      Equality::Unequal => {}
    }

    let parent = self.parent(child)?;
    let slot = self.surface(parent)?;
    slot
      .children
      .restack(child, sibling, order)
      .map_err(|()| Rejected::Sibling)
  }

  pub fn synchronize_subsurface(
    &mut self,
    child: &ObjectId,
    synchronization: Synchronization,
  ) -> Result<(), Rejected> {
    let slot = self.surface(child.clone())?;

    let link = match &mut slot.role {
      Role::Subsurface(Some(attached_link)) => attached_link,
      Role::Unassigned
      | Role::Toplevel
      | Role::Popup
      | Role::Layer
      | Role::Lock
      | Role::Cursor(_)
      | Role::DragIcon(_)
      | Role::Subsurface(None) => {
        return Err(Rejected::Role);
      }
    };

    link.synchronization = synchronization;

    let Ok(own_synchronization) = self.synchronization(child);

    match own_synchronization {
      Synchronization::Independent => {
        let Ok(()) = self.apply_surface(child, Synchronization::Independent);
      }
      Synchronization::Synchronized => {}
    }

    Ok(())
  }

  fn parent(&self, child: &ObjectId) -> Result<ObjectId, Rejected> {
    let Ok(surface_ref) = self.surface_ref(child);
    let slot = surface_ref.ok_or(Rejected::UnknownSurface)?;

    match &slot.role {
      Role::Subsurface(Some(link)) => Ok(link.parent.clone()),
      Role::Unassigned
      | Role::Toplevel
      | Role::Popup
      | Role::Layer
      | Role::Lock
      | Role::Cursor(_)
      | Role::DragIcon(_)
      | Role::Subsurface(None) => Err(Rejected::Role),
    }
  }

  #[must_use]
  fn synchronization(
    &self,
    child: &ObjectId,
  ) -> core::result::Result<Synchronization, console_core_never::Never> {
    let mut current = Some(child.clone());

    for _ in 0..MAX_SURFACES {
      let candidate = match current {
        Some(candidate) => candidate,
        None => return Ok(Synchronization::Independent),
      };
      let Ok(surface_ref) = self.surface_ref(&candidate);
      current = match surface_ref.map(|surface| &surface.role) {
        Some(Role::Subsurface(Some(link))) => match link.synchronization {
          Synchronization::Synchronized => return Ok(Synchronization::Synchronized),
          Synchronization::Independent => Some(link.parent.clone()),
        },
        Some(
          Role::Unassigned
          | Role::Toplevel
          | Role::Popup
          | Role::Layer
          | Role::Lock
          | Role::Cursor(_)
          | Role::DragIcon(_)
          | Role::Subsurface(None),
        )
        | None => None,
      };
    }

    Ok(Synchronization::Independent)
  }

  pub fn attach(
    &mut self,
    surface: &wl_surface::WlSurface,
    buffer: Option<wl_buffer::WlBuffer>,
    offset: Point<i32>,
  ) -> Result<(), Rejected> {
    let slot = self.surface(surface.id())?;
    slot.pending = match buffer {
      Some(attached) => Attachment::Buffer(attached),
      None => Attachment::Detach,
    };
    slot.pending_offset = offset;

    Ok(())
  }

  pub fn input_region(
    &mut self,
    surface: &wl_surface::WlSurface,
    region: Option<Region>,
  ) -> Result<(), Rejected> {
    let slot = self.surface(surface.id())?;
    slot.pending_input = RegionUpdate::Set(region);

    Ok(())
  }

  pub fn buffer_scale(
    &mut self,
    surface: &wl_surface::WlSurface,
    scale: u32,
  ) -> Result<(), Rejected> {
    let slot = self.surface(surface.id())?;
    slot.pending_scale = scale;

    Ok(())
  }

  pub fn request_frame(
    &mut self,
    surface: &wl_surface::WlSurface,
    callback: wl_callback::WlCallback,
  ) -> Result<(), Rejected> {
    let slot = self.surface(surface.id())?;
    let Ok(pending) = fixed_index(slot.callbacks.len());
    let Ok(ready) = fixed_index(slot.ready_callbacks.len());
    let Ok(cached) = fixed_index(slot.cached_callbacks.len());
    let outstanding = pending.saturating_add(ready).saturating_add(cached);
    (outstanding < MAX_CALLBACKS)
      .then_some(())
      .ok_or(Rejected::CallbackLimit)?;
    slot.callbacks.push(callback);

    Ok(())
  }

  pub fn buffer_transform(
    &mut self,
    surface: &wl_surface::WlSurface,
    transform: PictureTransform,
  ) -> Result<(), Rejected> {
    let slot = self.surface(surface.id())?;
    slot.pending_transform = transform;

    Ok(())
  }

  pub fn commit(
    &mut self,
    surface: &wl_surface::WlSurface,
    display: &DisplayHandle,
  ) -> Result<(), Rejected> {
    let id = surface.id();
    let old_buffer = self
      .windows
      .iter()
      .find(|window| window.surface == *surface)
      .and_then(|window| window.frame.as_ref())
      .map(|frame| frame.size);
    let slot = self.surface(id.clone())?;
    let pending = core::mem::take(&mut slot.pending);
    let pending_offset = core::mem::take(&mut slot.pending_offset);
    let dimensions = match &pending {
      Attachment::Buffer(buffer) => {
        let Ok(graphics_size) = crate::graphics_buffers::size(buffer);

        graphics_size.or_else(|| {
          buffer.data::<Buffer>().map(|attached| {
            let Ok(size) = Buffer::size(attached);

            size
          })
        })
      }
      Attachment::Detach => None,
      Attachment::Unchanged => match &slot.cached {
        Content::Pixels(frame) => Some(frame.size),
        Content::Unmap => None,
        Content::Unchanged => slot.frame.as_ref().map(|frame| frame.size).or(old_buffer),
      },
    };

    let upright = dimensions.map(|size| {
      let Ok(mapped) = slot.pending_transform.picture_size(size);
      mapped
    });

    match &slot.viewport {
      Some(viewport) => match slot.pending_view.validate(upright, slot.pending_scale) {
        Ok(()) => {}
        Err(error) => {
          viewport.post_error(error, format!("invalid viewport on commit: {error:?}"));
          let Ok(()) = release(pending);

          return Ok(());
        }
      },
      None => {}
    }

    slot.cached_view = Some(ViewportCommit {
      view: slot.pending_view,
      scale: slot.pending_scale,
      transform: slot.pending_transform,
    });

    match pending {
      Attachment::Buffer(_) => slot.buffer_history = BufferHistory::Attached,
      Attachment::Unchanged | Attachment::Detach => {}
    }

    match core::mem::take(&mut slot.pending_input) {
      RegionUpdate::Set(region) => slot.cached_input = RegionUpdate::Set(region),
      RegionUpdate::Unchanged => {}
    }

    let Ok(()) = slot.children.commit();
    slot.cached_callbacks.append(&mut slot.callbacks);

    match slot.pending_origin.take() {
      Some(origin) => {
        slot.window_origin = Some(origin);
      }
      ::core::option::Option::None => {}
    }

    match (&mut slot.role, &pending) {
      (Role::DragIcon(offset), Attachment::Buffer(_)) => {
        offset.x = offset.x.saturating_add(pending_offset.x);
        offset.y = offset.y.saturating_add(pending_offset.y);
      }
      (Role::Cursor(hotspot), _) => {
        let Ok(at) = subtract(*hotspot, pending_offset);
        *hotspot = at;
      }
      (Role::DragIcon(_), Attachment::Unchanged | Attachment::Detach)
      | (
        Role::Unassigned
        | Role::Toplevel
        | Role::Popup
        | Role::Layer
        | Role::Lock
        | Role::Subsurface(_),
        _,
      ) => {}
    }

    match &slot.role {
      Role::Unassigned | Role::Subsurface(Some(_)) | Role::Cursor(_) | Role::DragIcon(_) => {
        let copied = match &pending {
          Attachment::Unchanged => Content::Unchanged,
          Attachment::Buffer(buffer) => {
            let Ok(frame) = copy_surface_buffer(surface, buffer);

            match frame {
              Some(frame_2) => Content::Pixels(frame_2),
              None => Content::Unchanged,
            }
          }
          Attachment::Detach => Content::Unmap,
        };

        match copied {
          Content::Unchanged => {}
          content @ (Content::Pixels(_) | Content::Unmap) => slot.cached = content,
        }

        let Ok(()) = release(pending);
      }
      Role::Toplevel => {
        let Ok(()) = self.commit_window(surface, pending, display);
      }
      Role::Popup => {
        let Ok(()) = self.commit_popup(surface, pending);
      }
      Role::Layer => {
        let Ok(()) = self.commit_layer(surface, pending);
      }
      Role::Lock => {
        let Ok(()) = self.commit_lock_surface(surface, pending);
      }
      Role::Subsurface(None) => {
        let Ok(()) = release(pending);
      }
    }

    let Ok(()) = self.feedback.committed(&id);
    let Ok(()) = self.constraints.commit(&id);
    let Ok(synchronization) = self.synchronization(&id);

    match synchronization {
      Synchronization::Independent => {
        let Ok(()) = self.apply_surface(&id, Synchronization::Independent);
      }
      Synchronization::Synchronized => {}
    }

    Ok(())
  }

  fn commit_window(
    &mut self,
    surface: &wl_surface::WlSurface,
    pending: Attachment,
    display: &DisplayHandle,
  ) -> Result<(), Never> {
    let window = match self
      .windows
      .iter_mut()
      .find(|window| window.surface == *surface)
    {
      Some(window) => window,
      None => return release(pending),
    };

    let previous = window.phase;
    let Ok(mapping) = window.commit(pending);
    let id = window.id;

    match mapping {
      MappingChange::Mapped => {
        let Ok(()) = self.foreign_toplevels.mapped(display, window);
      }
      MappingChange::Unmapped | MappingChange::Unchanged => {}
    }

    match (previous, window.phase) {
      (Phase::WaitingForCommit, Phase::WaitingForCommit) => {}
      (Phase::WaitingForCommit, _) => {
        let mode = window.mode;
        let _added = self.workspace_request(workspaces::Request::Add { window: id, mode });
      }
      (_, Phase::WaitingForCommit) => {
        let _removed = self.workspace_request(workspaces::Request::Remove { window: id });
      }
      _ => {}
    }

    match mapping {
      MappingChange::Unmapped => {
        let Ok(()) = self.end_window_mapping(id);
        let detached = surface.id();
        let Ok(()) = self.cancel_touch(Cancel::Surface(&detached));
        let Ok(()) = self.clipboard.drag_surface_unmapped(&detached);
        let Ok(()) = self.dismiss_popup_children(&detached);
      }
      MappingChange::Mapped => {
        let Ok(visibility) = self.window_visibility(id);

        match visibility {
          Visibility::Interactive => {
            let _focused = self.workspace_request(workspaces::Request::Focus {
              window: id,
              visit: Visit::Stay,
            });
          }
          Visibility::Hidden | Visibility::BehindSpecial => {}
        }
      }
      MappingChange::Unchanged => {}
    }

    Ok(())
  }

  fn end_window_mapping(&mut self, id: u64) -> Result<(), Never> {
    let Ok(mapping) = self.foreign_toplevels.unmapped(id);

    match mapping {
      Some(mapping_2) => {
        let Ok(()) = self.image_sessions.retire_window(mapping_2);
      }
      ::core::option::Option::None => {}
    }

    Ok(())
  }

  fn apply_surface(
    &mut self,
    id: &ObjectId,
    synchronization: Synchronization,
  ) -> Result<(), Never> {
    let Ok(children) = self.apply_surface_state(id);
    let mut pending: Vec<_> = children
      .into_iter()
      .rev()
      .map(|child| (child, synchronization))
      .collect();

    for _ in 0..MAX_SURFACES {
      let (child, inherited) = match pending.pop() {
        Some(entry) => entry,
        None => break,
      };
      let Ok(surface_ref) = self.surface_ref(&child);
      let state = match surface_ref.map(|slot| &slot.role) {
        Some(Role::Subsurface(Some(link))) => link.synchronization,
        Some(
          Role::Unassigned
          | Role::Toplevel
          | Role::Popup
          | Role::Layer
          | Role::Lock
          | Role::Cursor(_)
          | Role::DragIcon(_)
          | Role::Subsurface(None),
        )
        | None => continue,
      };

      match (state, inherited) {
        (Synchronization::Independent, Synchronization::Independent) => {}
        (Synchronization::Synchronized, _) | (_, Synchronization::Synchronized) => {
          let Ok(descendants) = self.apply_surface_state(&child);
          pending.extend(
            descendants
              .into_iter()
              .rev()
              .map(|next| (next, Synchronization::Synchronized)),
          );
        }
      }
    }

    Ok(())
  }

  fn apply_surface_state(&mut self, id: &ObjectId) -> Result<Vec<ObjectId>, Never> {
    let Ok(()) = self.feedback.applied(id);
    let Ok(()) = self.constraints.apply(id);
    let Ok(found) = self.surface_mut(id);
    let (children, lost_buffer) = match found {
      Some(slot) => {
        let lost_buffer = match core::mem::take(&mut slot.cached) {
          Content::Pixels(frame) => {
            slot.frame = Some(frame);
            slot.revision = slot.revision.wrapping_add(1);

            Presence::Absent
          }
          Content::Unmap => Presence::from(slot.frame.take().is_some()),
          Content::Unchanged => Presence::Absent,
        };

        match core::mem::take(&mut slot.cached_input) {
          RegionUpdate::Set(region) => slot.input_region = region,
          RegionUpdate::Unchanged => {}
        }

        match slot.cached_view.take() {
          Some(view) => {
            slot.view = view;
          }
          ::core::option::Option::None => {}
        }

        slot.ready_callbacks.append(&mut slot.cached_callbacks);
        let Ok(()) = slot.children.apply();
        let Ok(placed) = slot.children.visible();

        let children = placed
          .iter()
          .filter(|entry| entry.surface != *id)
          .map(|entry| entry.surface.clone())
          .collect();

        (children, lost_buffer)
      }
      None => return Ok(Vec::new()),
    };
    self.paint = Paint::Pending;

    match lost_buffer {
      Presence::Present => {
        let Ok(()) = self.clipboard.drag_surface_unmapped(id);
      }
      Presence::Absent => {}
    }

    Ok(children)
  }

  pub fn acknowledge(
    &mut self,
    shell: &xdg_surface::XdgSurface,
    serial: u32,
  ) -> Result<(), Never> {
    match self.popups.iter().find(|popup| popup.shell == *shell) {
      Some(popup) => {
        let id = popup.surface.id();
        let Ok(_acknowledged) = self.advance_popup(
          &id,
          popup::Request::Acknowledge(serial),
          &Attachment::Unchanged,
        );
        return Ok(());
      }
      ::core::option::Option::None => {}
    }

    match self
      .windows
      .iter_mut()
      .find(|window| window.shell == *shell)
    {
      Some(window) => {
        let Ok(()) = window.acknowledge(serial);
        let state = WindowState {
          area: window.area,
          mode: window.mode,
          activation: window.activation,
        };
        let Ok(()) = window.configure(state, &mut self.serial);
      }
      None => shell.post_error(
        xdg_surface::Error::NotConstructed,
        "no toplevel to acknowledge",
      ),
    }

    Ok(())
  }

  pub fn app_id(
    &mut self,
    toplevel: &xdg_toplevel::XdgToplevel,
    app_id: String,
  ) -> Result<(), Never> {
    match self
      .windows
      .iter_mut()
      .find(|window| window.toplevel == *toplevel)
    {
      Some(window) => {
        let shortened: String = app_id.chars().take(128).collect();

        match Equality::from(window.app_id == shortened) {
          Equality::Equal => {}
          Equality::Unequal => {
            window.app_id = shortened;
            let Ok(()) = self.foreign_toplevels.property_changed(
              window.id,
              foreign_toplevels::Property::AppId(&window.app_id),
            );
          }
        }
      }
      None => {}
    }

    Ok(())
  }

  pub fn title(
    &mut self,
    toplevel: &xdg_toplevel::XdgToplevel,
    title: String,
  ) -> Result<(), Never> {
    match self
      .windows
      .iter_mut()
      .find(|window| window.toplevel == *toplevel)
    {
      Some(window) => {
        let shortened: String = title.chars().take(512).collect();

        match Equality::from(window.title == shortened) {
          Equality::Equal => {}
          Equality::Unequal => {
            window.title = shortened;
            let Ok(()) = self
              .foreign_toplevels
              .property_changed(window.id, foreign_toplevels::Property::Title(&window.title));
          }
        }
      }
      None => {}
    }

    Ok(())
  }

  pub fn arranged(&mut self) -> Result<(), Never> {
    let Ok(()) = self.arrange_layers();
    let Ok(()) = self.arrange_windows();

    self.refresh_popup_positions()
  }

  fn arrange_windows(&mut self) -> Result<(), Never> {
    match self.arrangement {
      Arrangement::Current => return Ok(()),
      Arrangement::Pending => {}
    }

    let Ok(lock) = self.lock_status();
    let active = match (self.keyboard, lock) {
      (Presence::Present, LockStatus::Unlocked) => {
        let Ok(layer_focus) = self.layer_keyboard_focus();

        match layer_focus {
          Some(_layer) => None,
          None => {
            let Ok(focused) = self.focused_window();

            focused
          }
        }
      }
      (Presence::Present, LockStatus::Locked) | (Presence::Absent, _) => None,
    };

    let positions = self.workspaces.arrange_outputs(|workspace| {
      let Ok(display) = self.workspace_display(workspace);
      let Ok(bounds) = display.area();
      let full = Rectangle {
        origin: Point {
          x: f64::from(bounds.origin.x),
          y: f64::from(bounds.origin.y),
        },
        size: Size {
          width: f64::from(bounds.size.width),
          height: f64::from(bounds.size.height),
        },
      };
      let Ok(work_area) = self.work_area_on(display);

      workspaces::OutputAreas {
        work: work_area,
        full,
      }
    });

    match positions {
      Ok(tiles) => {
        for tile in tiles {
          let Ok(()) = self.configure_placed_window(tile, active);
        }
      }
      Err(fault) => {
        console_core_logging::warn!("compositor: could not tile the output: {fault:?}")
      }
    }

    self.arrangement = Arrangement::Current;

    Ok(())
  }

  fn configure_placed_window(
    &mut self,
    tile: workspaces::Placement,
    active: Option<u64>,
  ) -> Result<(), Never> {
    let Ok(target) = integer_rectangle(tile.area);
    let Ok(floating) = self.workspaces.floating(tile.window);
    let Ok(area) = match (tile.mode, floating) {
      (WindowMode::Tiled, Some(_floating)) => {
        let Ok(display) = self.window_display(tile.window);

        display.fit(target)
      }
      (WindowMode::Tiled, None) => {
        console_compositor_layout::inset_tile(target, self.tiling_appearance.inset)
      }
      (WindowMode::Fullscreen, _) => Ok(target),
    };
    let window = match self
      .windows
      .binary_search_by_key(&tile.window, |window| window.id)
    {
      Ok(index) => self.windows.get_mut(index),
      Err(_insertion_index) => None,
    };
    let activation = match Equality::from(active == Some(tile.window)) {
      Equality::Equal => Activation::Active,
      Equality::Unequal => Activation::Inactive,
    };

    match window {
      Some(toplevel) => toplevel.configure(
        WindowState {
          area,
          mode: tile.mode,
          activation,
        },
        &mut self.serial,
      ),
      None => Ok(()),
    }
  }

  fn work_area(&self) -> Result<Rectangle<f64>, Never> {
    let Ok(selected) = self.selected_display();

    self.work_area_on(selected)
  }

  fn work_area_on(&self, display: output::Display) -> Result<Rectangle<f64>, Never> {
    let Ok(bounds) = display.area();
    let work = match self.layer_work_areas.get(&display.id).copied() {
      ::core::option::Option::Some(option_value) => option_value,
      ::core::option::Option::None => bounds,
    };
    Ok(Rectangle {
      origin: Point {
        x: f64::from(work.origin.x),
        y: f64::from(work.origin.y),
      },
      size: Size {
        width: f64::from(work.size.width),
        height: f64::from(work.size.height),
      },
    })
  }

  pub fn resize_split(&mut self, ratio: FiniteF32) -> Result<(), Never> {
    self.adjust_branch(BranchChange::Resize(RatioChange::To(ratio)))
  }

  pub fn toggle_split(&mut self) -> Result<(), Never> {
    self.adjust_branch(BranchChange::Toggle)
  }

  pub fn request_window_mode(
    &mut self,
    resource: &xdg_toplevel::XdgToplevel,
    mode: WindowMode,
  ) -> Result<(), Rejected> {
    let window = self
      .windows
      .iter()
      .find(|window| window.toplevel == *resource)
      .ok_or(Rejected::UnknownWindow)?;
    self.window_mode(window.id, mode)
  }

  pub fn window_mode(&mut self, id: u64, mode: WindowMode) -> Result<(), Rejected> {
    let Ok(location) = self.workspaces.workspace_of(id);

    match location {
      Some(_workspace) => self
        .workspace_request(workspaces::Request::SetMode { window: id, mode })
        .map_err(|_| Rejected::UnknownWindow),
      None => {
        let window = self
          .windows
          .iter_mut()
          .find(|window| window.id == id)
          .ok_or(Rejected::UnknownWindow)?;
        let Ok(()) = window.remember_mode(mode);

        Ok(())
      }
    }
  }

  fn visible_fullscreen(&self, output: OutputId) -> Result<Option<&Window>, Never> {
    let view = {
      let outcome_view = self.workspaces.output_view(output);

      match outcome_view {
        Ok(Some(matched_view)) => matched_view,
        ::core::result::Result::Ok(::core::option::Option::None)
        | ::core::result::Result::Err(_) => return Ok(None),
      }
    };

    let Ok(active) = view.active();
    let Ok(special) = view.special();

    Ok(special.into_iter().chain([active]).find_map(|workspace| {
      let Ok(fullscreen) = self.workspace_fullscreen(workspace);

      fullscreen
    }))
  }

  fn workspace_fullscreen(&self, workspace: &WorkspaceId) -> Result<Option<&Window>, Never> {
    let Ok(fullscreen) = self.workspaces.fullscreen(workspace);

    let mapped = fullscreen.and_then(|id| {
      let Ok(window) = self.window_by_id(id);

      window.filter(|candidate| candidate.frame.is_some())
    });

    Ok(mapped)
  }

  fn adjust_branch(&mut self, change: BranchChange) -> Result<(), Never> {
    let Ok(area) = self.work_area();
    let Ok(focused) = self.focused_window();

    match self.workspaces.adjust(focused, change, area) {
      Err(fault) => {
        console_core_logging::warn!("compositor: could not adjust a split: {fault:?}");
      }
      ::core::result::Result::Ok(_) => {}
    }

    self.arrangement = Arrangement::Pending;
    self.paint = Paint::Pending;

    self.arranged()
  }

  fn focused_window(&self) -> Result<Option<u64>, Never> {
    let Ok(foreground) = self.workspaces.foreground();
    let Ok(window) = self.workspace_focus(foreground);

    Ok(window.map(|window_2| window_2.id))
  }

  pub fn refresh_clipboard(
    &mut self,
    display: &console_wayland::server::DisplayHandle,
  ) -> Result<(), Never> {
    let Ok(focus) = self.clipboard_client();

    self.clipboard.refresh(display, focus)
  }

  pub fn clipboard_client(&self) -> Result<Option<ClientId>, Never> {
    match self.lock_status() {
      Ok(LockStatus::Locked) => {
        return Ok(None);
      }
      Ok(LockStatus::Unlocked) => {}
    }

    let Ok(foreground) = self.workspaces.foreground();
    let Ok(focused) = self.workspace_focus(foreground);
    let surface = match &self.seat {
      Some(seat) => {
        let Ok(keyboard_focus) = seat.keyboard_focus();

        keyboard_focus
      }
      None => focused.map(|window| &window.surface),
    };

    Ok(surface.and_then(Resource::client).map(|client| client.id()))
  }

  pub fn snapshots(&self) -> Result<Vec<WindowSnapshot<'_>>, Never> {
    Ok(
      self
        .windows
        .iter()
        .filter_map(|window| {
          window.frame.as_ref()?;
          let Ok(location) = self.workspaces.workspace_of(window.id);
          let workspace = location?;
          let Ok(floating) = self.workspaces.floating(window.id);
          let Ok(mapping) = self.foreign_toplevels.mapping(window.id);
          Some(WindowSnapshot {
            id: window.id,
            app_id: &window.app_id,
            title: &window.title,
            identifier: mapping.map(|mapping_2| {
              let Ok(identifier) = mapping_2.identifier();
              identifier
            }),
            workspace: WorkspaceReference(workspace),
            floating: match floating {
              Some(_placement) => SnapshotPlacement::Floating,
              None => SnapshotPlacement::Tiled,
            },
            x: window.area.origin.x,
            y: window.area.origin.y,
            width: window.area.size.width,
            height: window.area.size.height,
          })
        })
        .collect(),
    )
  }

  pub fn pictures(&self) -> Result<Vec<Picture<'_>>, Never> {
    let Ok(outputs) = self.displays();
    let mut scene = Vec::new();

    for output in outputs {
      let Ok(pictures) = self.pictures_on(output.id);
      scene.extend(pictures);
    }

    Ok(scene)
  }

  pub fn pictures_on(&self, output: OutputId) -> Result<Vec<Picture<'_>>, Never> {
    use console_wayland::protocols_wlr::layer_shell::v1::server::zwlr_layer_shell_v1::Layer;
    let mut scene = Vec::new();

    match self.lock_status() {
      Ok(LockStatus::Locked) => {
        let Ok(lock_picture) = self.lock_picture_on(output);

        match lock_picture {
          Some(lock) => {
            let Ok(()) = self.compose(lock, &mut scene);
          }
          ::core::option::Option::None => {}
        }

        return Ok(scene);
      }
      Ok(LockStatus::Unlocked) => {}
    }

    let Ok(()) = self.compose_layer(output, Layer::Background, &mut scene);
    let Ok(()) = self.compose_layer(output, Layer::Bottom, &mut scene);

    let Ok(output_view) = self.workspaces.output_view(output);
    let view = match output_view {
      Some(attached) => attached,
      None => return Ok(scene),
    };

    let Ok(active) = view.active();
    let Ok(special) = view.special();

    let window_roots: HashMap<_, _> = match self.popups.as_slice() {
      [] => HashMap::new(),
      [_, ..] => self
        .windows
        .iter()
        .map(|window| (window.surface.id(), window))
        .collect(),
    };

    for workspace in [active].into_iter().chain(special) {
      let Ok(()) = self.compose_workspace(workspace, &window_roots, &mut scene);
    }

    let Ok(fullscreen) = self.visible_fullscreen(output);

    match Presence::from(fullscreen.is_some()) {
      Presence::Absent => {
        let Ok(()) = self.compose_layer(output, Layer::Top, &mut scene);
      }
      Presence::Present => {}
    }

    let Ok(()) = self.compose_layer(output, Layer::Overlay, &mut scene);
    let Ok(icon) = self.drag_icon_picture();

    let Ok(display) = self.display(output);
    let visible_icon = icon.zip(display).filter(|(picture, target)| {
      let Ok(origin) = target.local(picture.area.origin);
      let area = Rectangle {
        origin,
        size: picture.area.size,
      };

      matches!(target.geometry.pixel_region(area), Ok(Some(_)))
    });

    match visible_icon {
      Some((picture, _)) => {
        let Ok(()) = self.compose(picture, &mut scene);
      }
      None => {}
    }

    Ok(scene)
  }

  pub fn render_commands(
    &self,
    display: output::Display,
  ) -> Result<impl Iterator<Item = Draw<&Frame>> + '_, Never> {
    let background = match self.lock_status() {
      Ok(LockStatus::Locked) => [0, 0, 0],
      Ok(LockStatus::Unlocked) => [0x11, 0x0b, 0x12],
    };
    let Ok(windows) = self.pictures_on(display.id);
    let commands = windows.into_iter().flat_map(move |picture| {
      let Ok(origin) = display.local(picture.area.origin);
      let image = Draw::Image(Image {
        resource: picture.frame,
        area: Rectangle {
          origin,
          ..picture.area
        },
        crop: picture.source,
        transform: picture.transform,
      });
      let border = picture.border.map(|border| {
        let Ok(at) = display.local(border.area.origin);

        Draw::Border(Border {
          area: Rectangle {
            origin: at,
            ..border.area
          },
          ..border
        })
      });

      [image].into_iter().chain(border)
    });

    Ok([Draw::Clear(background)].into_iter().chain(commands))
  }

  fn compose_workspace<'desktop>(
    &'desktop self,
    workspace: &WorkspaceId,
    window_roots: &HashMap<ObjectId, &'desktop Window>,
    scene: &mut Vec<Picture<'desktop>>,
  ) -> Result<(), Never> {
    let Ok(fullscreen) = self.workspace_fullscreen(workspace);
    let visible = |window: &Window| {
      let Ok(location) = self.workspaces.workspace_of(window.id);

      location == Some(workspace) && fullscreen.is_none_or(|active| active.id == window.id)
    };
    let tiled = self.windows.iter().filter(|window| {
      let Ok(floating) = self.workspaces.floating(window.id);
      floating.is_none()
    });
    let Ok(stack) = self.workspaces.floating_stack(workspace);
    let floating = stack.filter_map(|id| {
      let Ok(window) = self.window_by_id(id);

      window
    });

    for window in tiled.chain(floating).filter(|window| visible(window)) {
      let Ok(()) = self.compose_window(window, scene);
    }

    for popup in &self.popups {
      let root = window_roots
        .get(&popup.root)
        .copied()
        .filter(|window| visible(window));
      let window = match root {
        Some(found) => found,
        None => continue,
      };
      let Ok(picture) = self.popup_picture(popup, PictureRoot::Window(window));

      match picture {
        Some(popup_picture) => {
          let Ok(()) = self.compose(popup_picture, scene);
        }
        None => {}
      }
    }

    Ok(())
  }

  fn window_by_id(&self, id: u64) -> Result<Option<&Window>, Never> {
    Ok(
      match self.windows.binary_search_by_key(&id, |window| window.id) {
        Ok(index) => self.windows.get(index),
        Err(_insertion_index) => None,
      },
    )
  }

  fn compose_window<'desktop>(
    &'desktop self,
    window: &'desktop Window,
    scene: &mut Vec<Picture<'desktop>>,
  ) -> Result<(), Never> {
    let frame = match &window.frame {
      Some(mapped) => mapped,
      None => return Ok(()),
    };
    let Ok(surface) = self.surface_ref(&window.surface.id());
    let geometry = surface.and_then(|slot| slot.window_origin.map(|origin| (slot, origin)));
    let area = match geometry {
      Some((slot, origin)) => {
        let Ok(at) = subtract(window.area.origin, origin);
        let Ok(size) = slot.view.size(frame);

        Rectangle { origin: at, size }
      }
      None => window.area,
    };
    let style = self.tiling_appearance;
    let border = match (window.mode, style.border_width.min(style.inset)) {
      (WindowMode::Tiled, width @ 1..=u8::MAX) => {
        let Ok(floating) = self.workspaces.floating(window.id);
        let color = match window.activation {
          Activation::Active => style.active_border,
          Activation::Inactive => style.inactive_border,
        };
        floating.is_none().then_some(Border {
          area: window.area,
          width,
          color,
        })
      }
      (WindowMode::Tiled, 0) | (WindowMode::Fullscreen, _) => None,
    };
    let picture = Picture {
      area,
      frame,
      transform: PictureTransform::NORMAL,
      source: None,
      border,
      surface: &window.surface,
      revision: window.revision,
      root: PictureRoot::Window(window),
    };

    self.compose(picture, scene)
  }

  fn compose<'desktop>(
    &'desktop self,
    parent: Picture<'desktop>,
    scene: &mut Vec<Picture<'desktop>>,
  ) -> Result<(), Never> {
    let mut pending = Vec::new();
    let Ok(()) = self.stage_picture(parent, &mut pending, scene);

    for _ in 0..MAX_COMPOSITION_STEPS {
      match pending.pop() {
        Some(Composition::Visit(picture)) => {
          let Ok(()) = self.stage_picture(picture, &mut pending, scene);
        }
        Some(Composition::Draw(picture)) => scene.push(picture),
        None => break,
      }
    }

    Ok(())
  }

  fn stage_picture<'desktop>(
    &'desktop self,
    picture: Picture<'desktop>,
    pending: &mut Vec<Composition<'desktop>>,
    scene: &mut Vec<Picture<'desktop>>,
  ) -> Result<(), Never> {
    let id = picture.surface.id();
    let Ok(found) = self.surface_ref(&id);
    let slot = match found {
      Some(slot) => slot,
      None => return Ok(()),
    };
    let Ok(source) = slot.view.view.pixels(slot.view.scale);
    let parent = Picture {
      source,
      transform: slot.view.transform,
      ..picture
    };
    let Ok(children) = slot.children.visible();

    match children {
      [] => scene.push(parent),
      [_, ..] => {}
    }

    for entry in children.iter().rev() {
      match Equality::from(entry.surface == id) {
        Equality::Equal => pending.push(Composition::Draw(parent)),
        Equality::Unequal => {
          let Ok(child) = self.subsurface_picture(parent, entry);

          match child {
            Some(child_picture) => pending.push(Composition::Visit(child_picture)),
            None => {}
          }
        }
      }
    }

    Ok(())
  }

  fn subsurface_picture<'desktop>(
    &'desktop self,
    parent: Picture<'desktop>,
    entry: &Placement,
  ) -> Result<Option<Picture<'desktop>>, Never> {
    let Ok(found) = self.surface_ref(&entry.surface);
    let child = match found {
      Some(child) => child,
      None => return Ok(None),
    };
    let frame = match &child.frame {
      Some(frame) => frame,
      None => return Ok(None),
    };
    let Ok(size) = child.view.size(frame);
    let area = Rectangle {
      origin: Point {
        x: parent.area.origin.x.saturating_add(entry.offset.x),
        y: parent.area.origin.y.saturating_add(entry.offset.y),
      },
      size,
    };

    Ok(Some(Picture {
      area,
      frame,
      transform: child.view.transform,
      source: None,
      border: None,
      surface: &child.wire,
      revision: child.revision,
      root: parent.root,
    }))
  }

  pub const fn paint(&self) -> Result<Paint, Never> {
    Ok(self.paint)
  }

  #[cfg(feature = "kms")]
  pub fn request_repaint(&mut self) -> Result<(), Never> {
    self.paint = Paint::Pending;

    Ok(())
  }

  pub fn next_serial(&mut self) -> Result<u32, Never> {
    self.serial = self.serial.wrapping_add(1);
    Ok(self.serial)
  }

  pub fn use_host_seat(&mut self) -> Result<(), Never> {
    self.pointer = Presence::Absent;
    self.keyboard = Presence::Absent;
    let Ok(nested) = Seat::nested(Point::default());
    self.seat = Some(nested);

    Ok(())
  }

  #[must_use]
  pub fn cursor(&self) -> core::result::Result<Option<Point<i32>>, console_core_never::Never> {
    Ok(match (self.pointer, self.seat.as_ref()) {
      (Presence::Present, Some(seat)) => {
        let Ok(position) = seat.position();

        Some(position)
      }
      (Presence::Absent, _) | (Presence::Present, None) => None,
    })
  }

  fn host_pointer_left(&mut self, time: u32) -> Result<(), Never> {
    let Ok(()) = self.constraints.discard_hint();
    let Ok(()) = self.select_constraint(Point::default(), None);
    let Ok(()) = self.clipboard.cancel_drag();
    let Ok(_release) = self.floating_drag.handle(floating::Request::Cancel);
    self.pointer = Presence::Absent;
    self.paint = Paint::Pending;
    self.dismissed_buttons.clear();
    let Ok(serial) = self.next_serial();

    match self.seat.as_mut() {
      Some(seat) => {
        let Ok(()) = seat.host_pointer_left(EventStamp { time, serial });
      }
      ::core::option::Option::None => {}
    }

    Ok(())
  }

  fn host_keyboard_left(&mut self) -> Result<(), Never> {
    self.keyboard = Presence::Absent;
    self.arrangement = Arrangement::Pending;
    let Ok(()) = self.shortcuts.reset();
    let Ok(()) = self.dismiss_grabs();
    let Ok(serial) = self.next_serial();

    match self.seat.as_mut() {
      Some(seat) => {
        let Ok(()) = seat.host_keyboard_left(serial);
      }
      ::core::option::Option::None => {}
    }

    Ok(())
  }

  fn host_keyboard_entered(&mut self, time: u32) -> Result<(), Never> {
    self.keyboard = Presence::Present;
    self.arrangement = Arrangement::Pending;

    self.refresh_focus(time)
  }

  pub fn input(&mut self, input: Input<u16, u16>, time: u32) -> Result<(), Never> {
    match input {
      Input::PointerAt(_)
      | Input::PointerBy(_)
      | Input::RelativeMotion(_)
      | Input::Key { .. }
      | Input::Button { .. }
      | Input::Touch(Touch::Down { .. } | Touch::Motion { .. } | Touch::Up(_))
      | Input::Scroll(_) => {
        let Ok(activity) = self.idle.activity();

        activity
      }
      Input::PointerLeft
      | Input::KeyboardEntered
      | Input::KeyboardLeft
      | Input::Touch(Touch::Frame | Touch::Cancel { .. }) => {}
    }

    match input {
      Input::PointerAt(at) => self.pointer_at(at, time),
      Input::PointerBy(delta) => self.pointer_motion(delta, time),
      Input::RelativeMotion(motion) => match self.seat.as_ref() {
        Some(seat) => seat.relative_motion(motion),
        None => Ok(()),
      },
      Input::PointerLeft => self.host_pointer_left(time),
      Input::KeyboardEntered => self.host_keyboard_entered(time),
      Input::KeyboardLeft => self.host_keyboard_left(),
      Input::Key {
        code,
        press,
        action,
      } => self.key(code, press, action, time),
      Input::Button { code, press } => self.pointer_button(code, press, time),
      Input::Touch(touch) => self.touch(touch, time),
      Input::Scroll(scroll) => match self.seat.as_ref() {
        Some(seat) => seat.scroll(scroll, time),
        None => Ok(()),
      },
    }
  }

  fn pointer_motion(&mut self, movement: Point<i32>, time: u32) -> Result<(), Never> {
    let seat = {
      let optional_seat = self.seat.as_ref();

      match optional_seat {
        Some(matched_seat) => matched_seat,
        ::core::option::Option::None => return Ok(()),
      }
    };

    let Ok(current) = seat.position();
    self.pointer_at(
      Point {
        x: current.x.saturating_add(movement.x),
        y: current.y.saturating_add(movement.y),
      },
      time,
    )
  }

  fn pointer_at(&mut self, at: Point<i32>, time: u32) -> Result<(), Never> {
    let Ok(()) = self.constraints.discard_hint();
    let Ok(displays) = self.displays();
    let Ok(position) = nearest_point(
      at,
      displays.map(|display| {
        let Ok(area) = display.area();
        area
      }),
    );

    let Ok(position_2) = match position {
      Some(matched_position) => self.constrain_pointer(matched_position),
      ::core::option::Option::None => return Ok(()),
    };

    let Ok(cursor) = self.cursor();

    let update = match Equality::from(cursor == Some(position_2)) {
      Equality::Equal => PointerUpdate::Refresh,
      Equality::Unequal => {
        self.paint = Paint::Pending;
        PointerUpdate::Motion
      }
    };

    self.pointer = Presence::Present;
    let Ok(effect) = self
      .floating_drag
      .handle(floating::Request::Motion(position_2));

    match effect {
      floating::Effect::Place { window, area } => {
        let _placed = self.act(DesktopAction::PlaceFloating {
          target: Target::Window(window),
          area,
        });
      }
      floating::Effect::None | floating::Effect::Capture | floating::Effect::Release => {}
    }

    self.update_pointer(position_2, time, update)
  }

  fn update_pointer(
    &mut self,
    position: Point<i32>,
    time: u32,
    update: PointerUpdate,
  ) -> Result<(), Never> {
    let Ok(dragging) = self.clipboard.dragging();

    match dragging {
      Some(_active) => {
        let Ok(target) = self.pointer_target(position, None, None);
        let Ok(serial) = self.next_serial();
        let stamp = EventStamp { time, serial };
        let Ok(()) = self.clipboard.drag_motion(target, stamp);

        return self.move_seat(position, None, stamp);
      }
      None => {}
    }

    match self.floating_drag {
      Drag::Active(_) => {
        let Ok(serial) = self.next_serial();

        return self.move_seat(position, None, EventStamp { time, serial });
      }
      Drag::Idle => {}
    }

    let Ok(grabbed_popup) = self.grabbed_popup();
    let popup_client = grabbed_popup.map(|popup| popup.surface.id());
    let grab = self
      .seat
      .as_ref()
      .filter(|_| popup_client.is_none())
      .and_then(|seat| {
        let Ok(pointer_grab) = seat.pointer_grab();

        pointer_grab
      });
    let grabbed = match (grab, popup_client.as_ref()) {
      (None, None) => Presence::Absent,
      (Some(_), _) | (_, Some(_)) => Presence::Present,
    };
    let Ok(target) = self.pointer_target(position, grab, popup_client);
    let Ok(serial) = self.next_serial();
    let Ok(()) = self.move_seat(position, target, EventStamp { time, serial });
    let Ok(focus) = self.focus_policy.after_pointer(update, || match grabbed {
      Presence::Present => Ok(PointerFocus::Reserved),
      Presence::Absent => self.pointer_window(),
    });

    match focus {
      Some(window) => self.focus_hovered_window(window),
      None => Ok(()),
    }
  }

  fn pointer_window(&self) -> Result<PointerFocus<u64>, Never> {
    let Ok(layer) = self.layer_keyboard_focus();

    match (self.lock_status(), layer) {
      (Ok(LockStatus::Unlocked), None) => {}
      (Ok(LockStatus::Locked), _) | (Ok(LockStatus::Unlocked), Some(_)) => {
        return Ok(PointerFocus::Reserved);
      }
    }

    let root = self.seat.as_ref().and_then(|seat| {
      let Ok(root) = seat.pointer_root();
      root
    });
    let hovered = match self
      .windows
      .iter()
      .find(|window| root == Some(&window.surface))
    {
      Some(window) => window.id,
      None => return Ok(PointerFocus::OutsideWindow),
    };
    let Ok(focused) = self.focused_window();

    Ok(PointerFocus::Window { hovered, focused })
  }

  fn focus_hovered_window(&mut self, id: u64) -> Result<(), Never> {
    let Ok(hovered) = self.window_by_id(id);
    let surface = match hovered {
      Some(window) => window.surface.clone(),
      None => return Ok(()),
    };

    match self.workspace_request(workspaces::Request::Focus {
      window: id,
      visit: Visit::Stay,
    }) {
      Ok(()) => {}
      Err(_not_interactive) => return Ok(()),
    }

    let Ok(serial) = self.next_serial();

    match (&mut self.seat, self.keyboard) {
      (Some(seat), Presence::Present) => seat.focus_keyboard(Some(surface), serial),
      (None, _) | (Some(_), Presence::Absent) => Ok(()),
    }
  }

  fn pointer_target(
    &self,
    position: Point<i32>,
    grab: Option<&wl_surface::WlSurface>,
    popup_client: Option<ObjectId>,
  ) -> Result<Option<PointerTarget>, Never> {
    let Ok(pictures) = match Presence::from(grab.is_some()) {
      Presence::Present => self.pictures(),
      Presence::Absent => {
        let Ok(display) = self.display_at(position);

        match display {
          Some(output) => self.pictures_on(output.id),
          None => return Ok(None),
        }
      }
    };
    let Ok(icon) = self.clipboard.drag_icon();
    let mut candidates = pictures.into_iter().rev().filter(|picture| {
      let Ok(root) = picture.root.surface();
      icon != Some(root)
        && popup_client
          .as_ref()
          .is_none_or(|client| picture.surface.id().same_client_as(client))
    });
    let target = candidates.find_map(|picture| {
      let Ok(target) = self.pointer_picture(picture, position, grab);

      target
    });

    Ok(target)
  }

  fn pointer_picture(
    &self,
    picture: Picture<'_>,
    position: Point<i32>,
    grab: Option<&wl_surface::WlSurface>,
  ) -> Result<Option<PointerTarget>, Never> {
    let origin = picture.area.origin;
    let local = Point {
      x: position.x.saturating_sub(origin.x),
      y: position.y.saturating_sub(origin.y),
    };
    let eligible = match grab {
      Some(surface) => picture.surface == surface,
      None => {
        let Ok(end) = picture.area.end();
        let within_bounds =
          (origin.x..end.x).contains(&position.x) && (origin.y..end.y).contains(&position.y);
        within_bounds && {
          let Ok(slot) = self.surface_ref(&picture.surface.id());
          slot
            .and_then(|surface| surface.input_region.as_ref())
            .is_none_or(|region| {
              matches!(
                region.contains(local),
                Ok(console_core_geometry::Containment::Inside)
              )
            })
        }
      }
    };
    let target = eligible
      .then_some(picture)
      .filter(|candidate| matches!(candidate.root.visibility(self), Ok(Visibility::Interactive)))
      .map(|candidate| {
        let Ok(root) = candidate.root.surface();
        PointerTarget {
          surface: picture.surface.clone(),
          root: root.clone(),
          local,
          area: picture.area,
        }
      });

    Ok(target)
  }

  fn move_seat(
    &mut self,
    position: Point<i32>,
    target: Option<PointerTarget>,
    stamp: EventStamp,
  ) -> Result<(), Never> {
    let Ok(()) = self.select_constraint(position, target.as_ref());
    let Ok(mode) = self.constraints.mode();
    let delivery = match mode {
      Some(pointer_constraints::Mode::Lock) => AbsoluteMotion::Suppress,
      Some(pointer_constraints::Mode::Confine) | None => AbsoluteMotion::Deliver,
    };

    match &mut self.seat {
      Some(seat) => {
        let Ok(()) = seat.motion(position, target, stamp, delivery);
      }
      None => {}
    }

    self.activate_constraint()
  }

  pub fn refresh_focus(&mut self, time: u32) -> Result<(), Never> {
    let Ok(()) = self.restore_cursor_hint(time);
    let Ok(()) = self.reconcile_grabs();
    let Ok(position) = self.pointer_position_after_grab_validation();
    let at = match position {
      Some(known) => known,
      None => return Ok(()),
    };
    let Ok(preferred) = match self.keyboard {
      Presence::Present => self.refresh_keyboard_target(),
      Presence::Absent => Ok(None),
    };

    match self.pointer {
      Presence::Present => {
        let Ok(()) = self.update_pointer(at, time, PointerUpdate::Refresh);
      }
      Presence::Absent => {}
    }

    let Ok(serial) = self.next_serial();

    match (&mut self.seat, self.keyboard) {
      (Some(seat), Presence::Present) => seat.focus_keyboard(preferred, serial),
      (None, _) | (Some(_), Presence::Absent) => Ok(()),
    }
  }

  fn reconcile_grabs(&mut self) -> Result<(), Never> {
    match self.floating_drag {
      Drag::Active(grab) => {
        let Ok(placement) = self.workspaces.floating(grab.window);
        let Ok(foreground) = self.workspaces.foreground();
        let Ok(fullscreen) = self.workspace_fullscreen(foreground);
        let Ok(visibility) = self.window_visibility(grab.window);

        match (visibility, placement, fullscreen) {
          (Visibility::Interactive, Some(_), None) => {}
          (Visibility::Hidden | Visibility::BehindSpecial, _, _)
          | (_, None, _)
          | (_, _, Some(_)) => {
            let Ok(_release) = self.floating_drag.handle(floating::Request::Cancel);
          }
        }
      }
      Drag::Idle => {}
    }

    let Ok(grabbed_popup) = self.grabbed_popup();
    let hidden = grabbed_popup.is_some_and(|popup| {
      matches!(self.lock_status(), Ok(LockStatus::Locked))
        || !matches!(
          self.root_visibility(&popup.root),
          Ok(Visibility::Interactive)
        )
    });

    match Presence::from(hidden) {
      Presence::Present => self.dismiss_grabs(),
      Presence::Absent => Ok(()),
    }
  }

  fn root_visibility(&self, root: &ObjectId) -> Result<Visibility, Never> {
    match self
      .windows
      .iter()
      .find(|window| window.surface.id() == *root)
    {
      Some(window) => self.window_visibility(window.id),
      None => self.layer_visibility(root),
    }
  }

  fn pointer_position_after_grab_validation(&mut self) -> Result<Option<Point<i32>>, Never> {
    let seat = match self.seat.as_ref() {
      Some(active) => active,
      None => return Ok(None),
    };
    let Ok(root) = seat.pointer_root();
    let hidden = root.is_some_and(|pointer_root| match self.lock_status() {
      Ok(LockStatus::Locked) => {
        let Ok(lock_picture) = self.lock_picture();

        lock_picture.is_none_or(|picture| picture.surface != pointer_root)
      }
      Ok(LockStatus::Unlocked) => !matches!(
        self.root_visibility(&pointer_root.id()),
        Ok(Visibility::Interactive)
      ),
    });
    let Ok(position) = seat.position();

    match (&mut self.seat, Presence::from(hidden)) {
      (Some(active), Presence::Present) => {
        let Ok(cancelled) = active.cancel_pointer_grab();
        self.dismissed_buttons.extend(cancelled);
      }
      (None, _) | (Some(_), Presence::Absent) => {}
    }

    Ok(Some(position))
  }

  fn refresh_keyboard_target(&self) -> Result<Option<wl_surface::WlSurface>, Never> {
    match self.lock_status() {
      Ok(LockStatus::Locked) => {
        let Ok(lock_picture) = self.lock_picture();

        return Ok(lock_picture.map(|picture| picture.surface.clone()));
      }
      Ok(LockStatus::Unlocked) => {}
    }

    let Ok(grabbed) = self.grabbed_popup();
    let mapped = grabbed.filter(|popup| {
      let Ok(slot) = self.surface_ref(&popup.surface.id());

      slot.is_some_and(|surface| surface.frame.is_some())
    });
    let preferred = mapped
      .map(|popup| popup.surface.clone())
      .or_else(|| {
        let Ok(layer) = self.layer_keyboard_focus();
        layer
      })
      .or_else(|| {
        let Ok(output) = self.selected_output();
        let _selected = output?;
        let Ok(foreground) = self.workspaces.foreground();
        let Ok(window) = self.workspace_focus(foreground);
        window.map(|focused| focused.surface.clone())
      });

    Ok(preferred)
  }

  fn pointer_button(&mut self, code: u16, press: Press, time: u32) -> Result<(), Never> {
    let Ok(dragging) = self.clipboard.dragging();

    match Presence::from(dragging.is_some()) {
      Presence::Present => return self.drag_button(code, press, time),
      Presence::Absent => {}
    }

    let focus = match (press, self.floating_drag) {
      (Press::Up, _) => match Presence::from(self.dismissed_buttons.remove(&code)) {
        Presence::Present => {
          let Ok(effect) = self.floating_drag.handle(floating::Request::Release(code));
          return match effect {
            floating::Effect::Release => self.refresh_focus(time),
            floating::Effect::None
            | floating::Effect::Capture
            | floating::Effect::Place { .. } => Ok(()),
          };
        }
        Presence::Absent => crate::seat::ClickFocus::Keep,
      },
      (Press::Down, Drag::Active(_)) => {
        let _pressed = self.dismissed_buttons.insert(code);
        return Ok(());
      }
      (Press::Down, Drag::Idle) => {
        let Ok(next) = self.pointer_button_pressed(code, time);

        match next {
          ButtonDown::Handled => return Ok(()),
          ButtonDown::Forward(focus) => focus,
        }
      }
    };
    let Ok(serial) = self.next_serial();

    match self.seat.as_mut() {
      Some(seat) => seat.button(code, press, EventStamp { time, serial }, focus),
      None => Ok(()),
    }
  }

  fn pointer_button_pressed(&mut self, code: u16, time: u32) -> Result<ButtonDown, Never> {
    let Ok(lock) = self.lock_status();
    let Ok(grabbed) = self.grabbed_popup();

    match (lock, Presence::from(grabbed.is_some())) {
      (LockStatus::Unlocked, Presence::Absent) => {
        let Ok(()) = self.select_output_under_pointer();
      }
      (LockStatus::Locked, _) | (LockStatus::Unlocked, Presence::Present) => {}
    }

    let Ok(popup) = self.grabbed_popup();

    match popup {
      Some(grab) => {
        let target = self.seat.as_ref().and_then(|seat| {
          let Ok(surface) = seat.pointer_surface();
          surface
        });
        let outside = target.is_none_or(|surface| {
          let Ok(containment) = self.popup_containment(&grab.root, surface.id());
          containment == crate::popup::PopupContainment::Outside
        });

        match Presence::from(outside) {
          Presence::Present => {
            let _new_button = self.dismissed_buttons.insert(code);
            let Ok(()) = self.dismiss_grabs();
            let Ok(()) = self.refresh_focus(time);
            return Ok(ButtonDown::Handled);
          }
          Presence::Absent => return Ok(ButtonDown::Forward(crate::seat::ClickFocus::Keep)),
        }
      }
      None => {}
    }

    match (lock, self.keyboard) {
      (LockStatus::Unlocked, Presence::Present) => {}
      (LockStatus::Locked, _) | (LockStatus::Unlocked, Presence::Absent) => {
        return Ok(ButtonDown::Forward(crate::seat::ClickFocus::Keep));
      }
    }

    let Ok(exclusive) = self.exclusive_layer();

    match Presence::from(exclusive.is_some()) {
      Presence::Present => return Ok(ButtonDown::Forward(crate::seat::ClickFocus::Keep)),
      Presence::Absent => {}
    }

    let Ok(drag) = self.begin_floating_drag(code);

    match drag {
      floating::Effect::Capture => {
        let _pressed = self.dismissed_buttons.insert(code);
        let Ok(()) = self.refresh_focus(time);
        Ok(ButtonDown::Handled)
      }
      floating::Effect::None | floating::Effect::Place { .. } | floating::Effect::Release => {
        let Ok(focus) = self.focus_clicked_root();
        Ok(ButtonDown::Forward(focus))
      }
    }
  }

  fn select_output_under_pointer(&mut self) -> Result<(), Never> {
    let grab = self.seat.as_ref().and_then(|seat| {
      let Ok(active) = seat.pointer_grab();
      active
    });

    match Presence::from(grab.is_some()) {
      Presence::Present => return Ok(()),
      Presence::Absent => {}
    }

    let Ok(cursor) = self.cursor();
    let output = cursor.and_then(|position| {
      let Ok(display) = self.display_at(position);
      display
    });

    match output {
      Some(display) => {
        let _selected = self.workspace_request(workspaces::Request::SelectOutput(display.id));
      }
      None => {}
    }

    Ok(())
  }

  fn focus_clicked_root(&mut self) -> Result<crate::seat::ClickFocus, Never> {
    let root = self.seat.as_ref().and_then(|seat| {
      let Ok(surface) = seat.pointer_root();
      surface
    });
    let clicked = match root {
      Some(surface) => surface,
      None => return Ok(crate::seat::ClickFocus::Keep),
    };
    let window = self
      .windows
      .iter()
      .find(|window| window.surface == *clicked)
      .map(|window| window.id);
    let Ok(layer) = self.on_demand_layer(&clicked.id());

    match (window, layer.as_ref()) {
      (None, None) => return Ok(crate::seat::ClickFocus::Keep),
      (Some(_), _) | (None, Some(_)) => {}
    }

    self.layer_focus = layer;
    self.arrangement = Arrangement::Pending;

    match window {
      Some(id) => {
        let _focused = self.workspace_request(workspaces::Request::Focus {
          window: id,
          visit: Visit::Stay,
        });
      }
      None => {}
    }

    Ok(crate::seat::ClickFocus::ClickedWindow)
  }

  fn key(&mut self, code: u16, press: Press, action: KeyUse, time: u32) -> Result<(), Never> {
    match (action, press) {
      (KeyUse::DismissPopup, Press::Down) => {
        let Ok(dismissal) = self.dismiss_interaction(time);

        match dismissal {
          Dismissal::Handled => return Ok(()),
          Dismissal::Forward => {}
        }
      }
      (KeyUse::Client, _) | (KeyUse::DismissPopup, Press::Up) => {}
    }

    match self.seat.as_ref().filter(|_| {
      self.keyboard == Presence::Present
        && matches!(self.lock_status(), Ok(LockStatus::Unlocked))
        && {
          let Ok(exclusive) = self.exclusive_layer();
          exclusive.is_none()
        }
    }) {
      Some(seat) => {
        let Ok(modifiers) = seat.shortcut_modifiers();
        let Ok(effect) = self.shortcuts.key(
          Chord {
            key: code,
            modifiers,
          },
          press,
        );

        match effect {
          ShortcutEffect::Forward => {}
          ShortcutEffect::Consume => return Ok(()),
          ShortcutEffect::Dispatch(Binding::Desktop(command)) => {
            let _handled = self.act(command);
            return self.refresh_focus(time);
          }
          ShortcutEffect::Dispatch(Binding::Script(script)) => return self.queue_script(script),
        }
      }
      None => {}
    }

    let Ok(serial) = self.next_serial();

    match self.seat.as_mut() {
      Some(seat) => seat.key(code, press, EventStamp { time, serial }),
      None => Ok(()),
    }
  }

  fn dismiss_interaction(&mut self, time: u32) -> Result<Dismissal, Never> {
    let Ok(dragging) = self.clipboard.dragging();

    match Presence::from(dragging.is_some()) {
      Presence::Present => {
        let Ok(()) = self.clipboard.cancel_drag();
        self.paint = Paint::Pending;
        let Ok(()) = self.refresh_focus(time);
        return Ok(Dismissal::Handled);
      }
      Presence::Absent => {}
    }

    let Ok(grabbed) = self.grabbed_popup();

    match (Presence::from(grabbed.is_some()), self.floating_drag) {
      (Presence::Present, _) => {
        let Ok(()) = self.dismiss_grabs();
      }
      (Presence::Absent, Drag::Active(_)) => {
        let Ok(_release) = self.floating_drag.handle(floating::Request::Cancel);
      }
      (Presence::Absent, Drag::Idle) => return self.dismiss_pointer_constraint(),
    }

    let Ok(()) = self.refresh_focus(time);

    Ok(Dismissal::Handled)
  }

  fn dismiss_pointer_constraint(&mut self) -> Result<Dismissal, Never> {
    let held = match &self.seat {
      Some(seat) => {
        let Ok(modifiers) = seat.shortcut_modifiers();
        modifiers
      }
      None => return Ok(Dismissal::Forward),
    };
    let Ok(escape) = Modifiers::held([Modifier::Super]);

    match held.cmp(&escape) {
      core::cmp::Ordering::Equal => {}
      core::cmp::Ordering::Less | core::cmp::Ordering::Greater => return Ok(Dismissal::Forward),
    }

    let Ok(effect) = self.constraints.release();

    match effect {
      Some(released) => {
        let Ok(()) = self.repaint_constraint(Some(released));
        Ok(Dismissal::Handled)
      }
      None => Ok(Dismissal::Forward),
    }
  }

  pub fn replace_bindings(&mut self, bindings: Bindings) -> Result<(), Never> {
    self.shortcuts.replace(bindings)
  }

  pub fn queue_script(&mut self, script: ScriptId) -> Result<(), Never> {
    let Ok(count) = fixed_index(self.pending_scripts.len());

    match count {
      ..MAX_PENDING_SCRIPTS => self.pending_scripts.push(script),
      MAX_PENDING_SCRIPTS.. => console_core_logging::warn!("compositor: script queue is full"),
    }

    Ok(())
  }

  pub fn take_scripts(&mut self) -> Result<Vec<ScriptId>, Never> {
    Ok(std::mem::take(&mut self.pending_scripts))
  }

  pub fn advance_idle(
    &mut self,
    now: console_core_time::Duration,
  ) -> core::result::Result<Option<console_core_time::Duration>, console_core_never::Never> {
    use crate::idle::Inhibition;

    let Ok(registered) = self.idle.registered_inhibition();
    let inhibition = match registered {
      Inhibition::Inhibited => {
        let Ok(scene) = self.pictures();
        Inhibition::from(scene.iter().any(|picture| {
          let Ok(inhibition) = self.idle.inhibition_for(&picture.surface.id());
          inhibition == Inhibition::Inhibited
        }))
      }
      Inhibition::Clear => Inhibition::Clear,
    };
    let Ok(advance) = self.idle.advance(now, inhibition);

    Ok(advance)
  }

  pub fn fulfill_captures<'clock, TimeSource: MonotonicClock<Instant = Duration>>(
    &mut self,
    now: Duration,
  ) -> core::result::Result<
    impl portable::Effect<(), Never, &'clock TimeSource>,
    console_core_never::Never,
  > {
    Ok(move |clock: &mut &'clock TimeSource| {
      let mut captures = core::mem::take(&mut self.captures);
      let Ok(()) = captures.fulfill(self, now);
      self.captures = captures;
      let mut image_sessions = core::mem::take(&mut self.image_sessions);
      let Ok(()) = image_sessions.fulfill(self, *clock);
      self.image_sessions = image_sessions;

      Ok(())
    })
  }

  pub fn presented(&mut self) -> Result<Vec<wl_callback::WlCallback>, Never> {
    self.paint = Paint::Current;

    for &display in &self.outputs {
      let Ok(cursor) = self.cursor_image_on(display);
      let Ok(captured) = self.scene_revision(display, cursor);

      let damage = match self.captured_scenes.get(&display.id) {
        Some(before) => {
          let Ok(damage) = captured.damage(before);

          damage
        }
        None => Some(crate::screencopy::Damage::Scene),
      };

      match damage {
        Some(changed) => {
          let _earlier = self.captured_scenes.insert(display.id, captured);
          let Ok(()) = self.captures.changed(display.id, changed);
        }
        None => {}
      }
    }

    let callbacks_ready = self
      .surfaces
      .iter()
      .any(|(_, slot)| !slot.ready_callbacks.is_empty());

    match Presence::from(callbacks_ready) {
      Presence::Absent => return Ok(Vec::new()),
      Presence::Present => {}
    }

    let visible: HashSet<_> = self
      .captured_scenes
      .values()
      .flat_map(|scene| {
        let Ok(cursor) = scene.cursor.surface();

        scene
          .pictures
          .iter()
          .map(|picture| &picture.surface)
          .chain(cursor)
      })
      .cloned()
      .collect();

    Ok(
      self
        .surfaces
        .iter_mut()
        .filter(|(surface, _)| visible.contains(surface))
        .flat_map(|(_, slot)| slot.ready_callbacks.drain(..))
        .collect(),
    )
  }

  pub fn submit_presentation_feedback(&mut self) -> Result<frame_feedback::Submitted, Never> {
    self.feedback.submit(
      &self.output_events,
      self.outputs.iter().map(|display| display.id),
    )
  }

  #[cfg(feature = "kms")]
  pub fn discard_presentation_feedback(&mut self) -> Result<(), Never> {
    self.feedback.discard_unsubmitted()
  }

  pub(crate) fn scene_revision(
    &self,
    display: output::Display,
    cursor: CursorImage<'_>,
  ) -> Result<SceneRevision, Never> {
    let Ok(scene) = self.pictures_on(display.id);
    let Ok(protection) = self.lock_status();
    let Ok(cursor_revision) = cursor.revision();

    Ok(SceneRevision {
      geometry: display.geometry,
      origin: display.origin,
      protection,
      pictures: scene
        .into_iter()
        .map(|picture| PictureRevision {
          surface: picture.surface.id(),
          revision: picture.revision,
          area: picture.area,
          transform: picture.transform,
          source: picture.source,
          border: picture.border,
        })
        .collect(),
      cursor: cursor_revision,
    })
  }

  fn surface(&mut self, id: ObjectId) -> Result<&mut Surface, Rejected> {
    let Ok(found) = self.surface_mut(&id);

    found.ok_or(Rejected::UnknownSurface)
  }

  fn surface_mut(&mut self, id: &ObjectId) -> Result<Option<&mut Surface>, Never> {
    Ok(
      self
        .surfaces
        .iter_mut()
        .find(|(key, _)| key == id)
        .map(|(_, slot)| slot),
    )
  }

  #[must_use]
  fn surface_ref(
    &self,
    id: &ObjectId,
  ) -> core::result::Result<Option<&Surface>, console_core_never::Never> {
    Ok(
      self
        .surfaces
        .iter()
        .find(|(key, _)| key == id)
        .map(|(_, slot)| slot),
    )
  }
}

impl Window {
  fn remember_mode(&mut self, mode: WindowMode) -> Result<(), Never> {
    self.mode = mode;

    Ok(())
  }

  fn request_close(&mut self) -> Result<(), Never> {
    let Ok(result) = Toplevel::handle(self.phase, Request::Close);
    self.phase = result.state;

    self.perform(result.effect, None)
  }

  fn commit(&mut self, pending: Attachment) -> Result<MappingChange, Never> {
    let before = Presence::from(self.frame.is_some());
    let request = match &pending {
      Attachment::Unchanged => Request::Commit,
      Attachment::Detach => Request::Detach,
      Attachment::Buffer(_) => Request::Attach,
    };
    let Ok(result) = Toplevel::handle(self.phase, request);
    self.phase = result.state;
    let buffer = match &pending {
      Attachment::Buffer(attached) => Some(attached),
      Attachment::Detach | Attachment::Unchanged => None,
    };
    let Ok(()) = self.perform(result.effect, buffer);

    let Ok(()) = release(pending);
    let after = Presence::from(self.frame.is_some());

    Ok(match (before, after) {
      (Presence::Absent, Presence::Present) => MappingChange::Mapped,
      (Presence::Present, Presence::Absent) => MappingChange::Unmapped,
      (Presence::Absent, Presence::Absent) | (Presence::Present, Presence::Present) => {
        MappingChange::Unchanged
      }
    })
  }

  fn copy(&mut self, buffer: &wl_buffer::WlBuffer) -> Result<(), Never> {
    let Ok(frame) = copy_surface_buffer(&self.surface, buffer);

    match frame {
      Some(pixels) => {
        self.frame = Some(pixels);
        self.revision = self.revision.wrapping_add(1);
      }
      ::core::option::Option::None => {}
    }

    Ok(())
  }

  fn acknowledge(&mut self, serial: u32) -> Result<(), Never> {
    let Ok(result) = Toplevel::handle(self.phase, Request::Acknowledge(serial));
    self.phase = result.state;

    self.perform(result.effect, None)
  }

  fn configure(&mut self, state: WindowState, serial: &mut u32) -> Result<(), Never> {
    self.area = state.area;
    self.mode = state.mode;
    self.activation = state.activation;
    let configure = Configure {
      serial: serial.wrapping_add(1),
      window: state,
    };
    let Ok(result) = Toplevel::handle(self.phase, Request::OfferConfigure(configure));
    self.phase = result.state;

    match result.effect {
      Some(Effect::Configure(issued)) => *serial = issued.serial,
      Some(
        Effect::ReadBuffer
        | Effect::Unmap
        | Effect::UnconfiguredBuffer
        | Effect::InvalidSerial
        | Effect::Close,
      )
      | None => {}
    }

    self.perform(result.effect, None)
  }

  fn perform(
    &mut self,
    effect: Option<Effect>,
    buffer: Option<&wl_buffer::WlBuffer>,
  ) -> Result<(), Never> {
    match effect {
      Some(Effect::Configure(configure)) => {
        let fullscreen = match configure.window.mode {
          WindowMode::Tiled => None,
          WindowMode::Fullscreen => Some(xdg_toplevel::State::Fullscreen),
        };
        let active = match configure.window.activation {
          Activation::Active => Some(xdg_toplevel::State::Activated),
          Activation::Inactive => None,
        };
        let states = fullscreen
          .into_iter()
          .chain(active)
          .flat_map(|state| {
            let word = u32::from(state);

            match WAYLAND_ORDER {
              ByteOrder::Little => word.to_le_bytes(),
              ByteOrder::Big => word.to_be_bytes(),
            }
          })
          .collect();

        self.toplevel.configure(
          configure.window.area.size.width,
          configure.window.area.size.height,
          states,
        );
        self.shell.configure(configure.serial);
      }
      Some(Effect::ReadBuffer) => match buffer {
        Some(attached) => return self.copy(attached),
        None => {
          console_core_logging::warn!("compositor: buffer read requested without an attachment")
        }
      },
      Some(Effect::Unmap) => {
        self.frame = None;
        self.mode = WindowMode::Tiled;
      }
      Some(Effect::UnconfiguredBuffer) => self.shell.post_error(
        xdg_surface::Error::UnconfiguredBuffer,
        "acknowledge the initial configure before attaching a buffer",
      ),
      Some(Effect::InvalidSerial) => self.shell.post_error(
        xdg_surface::Error::InvalidSerial,
        "configure serial is not outstanding",
      ),
      Some(Effect::Close) => self.toplevel.close(),
      None => {}
    }

    Ok(())
  }
}

fn copy_surface_buffer(
  surface: &wl_surface::WlSurface,
  buffer: &wl_buffer::WlBuffer,
) -> Result<Option<Frame>, Never> {
  let Ok(graphics) = crate::graphics_buffers::snapshot(buffer);

  match graphics {
    crate::graphics_buffers::Snapshot::Frame(frame) => return Ok(Some(frame)),
    crate::graphics_buffers::Snapshot::Unavailable => return Ok(None),
    crate::graphics_buffers::Snapshot::OtherBuffer => {}
  }

  let supplied = buffer.data::<Buffer>().map(Buffer::read);

  match supplied {
    Some(Ok(frame)) => return Ok(Some(frame)),
    Some(Err(fault)) => {
      console_core_logging::warn!("compositor: could not read surface buffer: {fault}");
      surface.post_error(
        wl_surface::Error::InvalidSize,
        "could not read shared memory buffer",
      );
    }
    None => surface.post_error(
      wl_surface::Error::InvalidSize,
      "unsupported buffer resource",
    ),
  }

  Ok(None)
}

fn release(pending: Attachment) -> Result<(), Never> {
  match pending {
    Attachment::Buffer(buffer) => buffer.release(),
    Attachment::Unchanged | Attachment::Detach => {}
  }

  Ok(())
}

fn integer_rectangle(tile: Rectangle<f64>) -> Result<Rectangle<i32>, Never> {
  let Ok(end) = tile.end();
  let Ok(left) = toward_zero_i32(tile.origin.x.round());
  let Ok(top) = toward_zero_i32(tile.origin.y.round());
  let Ok(right) = toward_zero_i32(end.x.round());
  let Ok(bottom) = toward_zero_i32(end.y.round());

  Ok(Rectangle {
    origin: Point { x: left, y: top },
    size: Size {
      width: right.saturating_sub(left),
      height: bottom.saturating_sub(top),
    },
  })
}
