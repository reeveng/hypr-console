//! A layer surface, and the frame behind it.
//!
//! ## Why the buffer scale is always one
//!
//! The obvious way to draw at 2.5 is to hand the compositor a buffer two and a
//! half times the logical size and say so, and there is no way to say it:
//! `set_buffer_scale` takes an integer and always has. What `wp_viewporter`
//! adds is the other end of the same sentence. The buffer is whatever size we
//! cut it to, the buffer scale stays at one, and `set_destination` says how
//! large that buffer is to appear in logical pixels. The ratio between the two
//! is the fractional scale, expressed without either side having to name it.
//!
//! So [`Scale`] is asked of `wp_fractional_scale_v1` and spent in exactly one
//! place -- cutting the frame -- and everything above this crate goes on
//! measuring in points, which is what every number in this tree already is.
//!
//! ## A surface that reserves room takes it off the edge it is anchored to
//!
//! The exclusive zone is one number and the compositor reads it against the
//! anchor, so a bar along the top hands over its height and a strip down a side
//! would hand over its width. Getting that the wrong way round is a desktop
//! whose windows start a screen's width in, which is why the anchor decides it
//! here rather than at a call site.
//!
//! ## The first frame may be at the wrong scale, and that is not a fault
//!
//! `preferred_scale` is not part of the configure handshake and can arrive
//! after it. A surface that waited for one would hang on a compositor that
//! never sends it, which is every compositor without the staging protocol. So
//! the scale starts at one, the first frame is drawn at one if that is all we
//! have been told, and a scale arriving later makes the frame stale the same
//! way a resize does. What that looks like once is a card that is soft for a
//! frame; what waiting for it looks like is a desktop that does not come up.
//!
//! ## What a surface goes over, and what goes over it
//!
//! The layer shell has four of them and this desktop uses three. A card and a
//! panel are `Overlay`, which is over everything including a game someone has
//! put full screen. The bar is `Top`, which is over the windows and under the
//! overlay -- so the keyboard comes up over it and a panel covers it, which is
//! what happened when the bar was waybar's and is what anyone holding the
//! device already expects. The home screen is `Bottom`, which is over the
//! wallpaper and under everything else: it is the desktop rather than a thing
//! on top of it, so a window opened on the workspace covers it the way a
//! window covers a desktop. [`Under`] is that choice said as what may cover
//! this surface rather than as a number in someone else's protocol.
//!
//! ## A pointer that goes says so, and a finger that lifts does not
//!
//! A surface hears a pointer only while it is over it, so a highlight that
//! follows the pointer has no way to learn that it has gone: the last thing
//! said is a motion at the edge, and the highlight stays on a square nobody is
//! pointing at any more. `wl_pointer` has the other half of that, a leave, and
//! [`PointerEvent::Left`] is it, beside the presses rather than off to one
//! side in a state to be asked after -- where the pointer is is one story, and
//! a surface that reads it as one gets the order right for nothing. Touch
//! release produces an up. The compositor cancelling the touch or a second
//! finger joining it produces a [`PointerEvent::Cancelled`].
//! Dismissing a surface clears its contacts because its remaining releases
//! may never arrive. A queued press belongs only to the surface it names.
//!
//! [`Surface::pointer_position`] reports the actual pointer position in surface
//! coordinates from enter until leave. Hover feedback reads it independently
//! of the event queue, including when the layout changes under a resting pointer.
//! The event queue also carries translated touch gestures. Pointer motion at
//! the same coordinates as the last observation does not enqueue another move.
//!
//! ## A key arrives as a code and is read through the person's own keymap
//!
//! The compositor hands over the keymap it is driving and then keycodes
//! against it, and what a panel wants to know is which keysym a press means --
//! which is a question the keymap answers and a table here would get wrong for
//! anybody typing in a language this device was not set up in. The eight
//! between an evdev code and an xkb one is historical and never changes, and
//! `Keycode::from_evdev` is where it is written.
//!
//! The keymap is read by `console-input-keymaps`, which compiles the text the
//! compositor hands over into a table of what each key says under each
//! modifier and group. Which modifiers and group are held is the compositor's
//! to say, and it says it in every modifiers event, so the table is asked with
//! what it last said rather than with a state kept here and kept in step.
//! Navigation can also use the evdev code, and recording a shortcut can
//! inhibit compositor shortcuts while the surface holds keyboard focus.
//!
//! Whether the surface holds the keyboard is kept as well, from the enter and
//! leave the compositor sends, because a key pressed before the enter goes to
//! whoever held the keyboard before, and a check that presses the moment a
//! panel has drawn is pressing at a surface that may not be listening yet.
//!
//! The surface repeats held XKB keys at the cadence from `repeat_info`.
//! A release or loss of keyboard focus cancels the pending repeat.
//!
//! ## Every frame is timed to the glass
//!
//! Each commit asks `wp_presentation` for word of when it was shown, and
//! `console_response_times::frames` keeps the tally: how long the painting
//! took, how long the compositor took after it, whether the frame came a
//! refresh late, and whether it was painted into a buffer the compositor had
//! not handed back yet. A compositor without the protocol gets its frames
//! counted and not timed. The surface's namespace is who the lines are about,
//! and the tally is written down when the surface goes.
//!
//! ## Completion is presentation, rather than a successful commit
//!
//! `draw_notifying` registers feedback before committing the frame. A caller
//! receives Presented only when the compositor confirms it; Discarded keeps
//! the request pending for a replacement frame. Missing presentation support
//! reports Unavailable. Hiding or replacing the request reports Cancelled,
//! and feedback from that old request cannot complete its replacement.
//!
//! ## A frame is painted into a buffer the compositor has let go of
//!
//! There used to be one buffer per surface, painted over where it stood. A
//! commit hands the compositor the pixels and a `release` hands them back, and
//! in between it may be reading them: a frame painted in that window reaches
//! the screen cleared and half drawn, which on a list scrolled under a finger
//! was the whole menu blinking out. The tally below counted those frames on
//! every opening of the launcher. So the surface keeps the buffer on screen
//! and spares beside it, paints into a spare the compositor has released, and
//! cuts another when none is, which is as many as the compositor holds at once
//! and no more. Painting over part of a frame starts from a copy of the one on
//! the screen, because the spare holds an older one.
//!
//! ## A lock is the same surface with another role
//!
//! `ext-session-lock-v1` hands out a surface the compositor shows instead of
//! the whole desktop, and everything after it is sized, scaled and painted the
//! way a layer is -- so it is a second [`Role`] on the one surface rather than
//! a second surface type. What is its own is the order: the compositor sends
//! `locked` only once a frame is on every screen, `unlock_and_destroy` before
//! that is a protocol error, and so [`Surface::unlock`] answers
//! [`Unlocked::NotYet`] until [`Lock::Acquired`] rather than letting go of a lock
//! that was never held. A lock surface is sized by the compositor and nothing
//! else, which is why resizing one and giving it room are nothing.
//!
//! The lock is bound to the first screen only. A handheld has one, and an
//! output the lock has no surface on is painted a solid color by the
//! compositor rather than shown -- which is the right fault for a lock to have.
//!
//! ## A window is the same surface with a third role
//!
//! An app -- the books, the files, the pictures -- is somewhere a person stays,
//! and a layer over the whole screen was a place they could only leave by
//! putting it away: nothing could be opened beside it, and the settings opened
//! over it fought it for the top. `xdg_toplevel` is the role every other
//! program's window has, and the compositor places it, tiles it and puts it on
//! a workspace of its own the way it does theirs. Everything after the role is
//! a layer's: sized by the compositor, scaled and painted here.
//!
//! What is the window's own is that the compositor may leave its size to us. A
//! window is not on the screen until a buffer is, and a compositor that tiles
//! it says how large it is only once it is; so a size of nothing is drawn at
//! one pixel, which is enough to be placed, and the size the compositor gives
//! it next is a resize like any other. A window can be asked to close, and that
//! is [`Closed::Yes`], the same answer a layer gets when its screen goes.
//!
//! ## A closed socket is not quiet
//!
//! `poll` asked only about `POLLIN` returns immediately and forever on a
//! descriptor whose far end has gone, because the hangup is on `POLLHUP` and
//! nothing reads it. That is a program at a whole core drawing on a screen that
//! is not there. It is asked about by name here.
//!
//! Each recorded `KeyPress` includes the effective XKB modifiers at the
//! time of the press.
//!
//! Untargeted events continue an existing gesture. A targeted event must belong
//! to the current surface, including after the previous surface was replaced.

use crate::client::{EventResult, HandleEvent, QueueEvents, RegistryEvents, delegate_dispatch};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_atomic_writes::{LocalFiles, filesystem::FileSystem};
use console_core_computer_concepts::Equality;
use console_core_geometry::{Insets, Point, Size};
use console_core_iteration::reject::*;
use console_core_iteration::{Step, iterate};
use console_core_never::Never;
use console_core_number_conversion::{fitted, index, toward_zero_i32};
pub use console_core_pointer::{PointerCursor, PointerEvent};
use console_core_time::Duration;
use console_core_time::monotonic_time;
use console_waiting::clock::Instant;
use std::cmp::Ordering;
use std::io;
use std::os::fd::BorrowedFd;

use super::retained::{
  Area, Areas, BufferEvent, BufferRevision, Change, Commit, Geometry, OpaqueHistory, Ownership,
  Patch, Retained,
};
pub use crate::buffer::PreparedFrame;
use crate::buffer::{PaintScratch, PaintStart, ShmBuffer};
use crate::key_repeat::{self, Cadence, RepeatInfo};
use crate::registry;
use crate::waiting::{self, Flushed, WaitError};
use wayland_client::globals::{BindError, GlobalList, GlobalListContents};
use wayland_client::protocol::{
  wl_buffer, wl_callback, wl_compositor, wl_keyboard, wl_output, wl_pointer, wl_region,
  wl_registry, wl_seat, wl_shm, wl_shm_pool, wl_subcompositor, wl_subsurface, wl_surface,
  wl_touch,
};
use wayland_client::{Connection, EventQueue, Proxy, QueueHandle, delegate_noop};
use wayland_protocols::ext::session_lock::v1::client::{
  ext_session_lock_manager_v1, ext_session_lock_surface_v1, ext_session_lock_v1,
};
use wayland_protocols::wp::cursor_shape::v1::client::{
  wp_cursor_shape_device_v1, wp_cursor_shape_manager_v1,
};
use wayland_protocols::wp::fractional_scale::v1::client::{
  wp_fractional_scale_manager_v1, wp_fractional_scale_v1,
};
use wayland_protocols::wp::keyboard_shortcuts_inhibit::zv1::client::{
  zwp_keyboard_shortcuts_inhibit_manager_v1, zwp_keyboard_shortcuts_inhibitor_v1,
};
use wayland_protocols::wp::presentation_time::client::{
  wp_presentation, wp_presentation_feedback,
};
use wayland_protocols::wp::relative_pointer::zv1::client::{
  zwp_relative_pointer_manager_v1, zwp_relative_pointer_v1,
};
use wayland_protocols::wp::text_input::zv3::client::{
  zwp_text_input_manager_v3, zwp_text_input_v3,
};

use console_response_times::LocalTiming;
use console_response_times::frames::{Buffer, Committed, Frames, Presented};
use console_waiting::clock::SystemMonotonicClock;
use wayland_protocols::wp::viewporter::client::{wp_viewport, wp_viewporter};
use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};
use wayland_protocols_wlr::layer_shell::v1::client::{
  zwlr_layer_shell_v1, zwlr_layer_surface_v1,
};

use console_input_keymaps::{
  Components, Context, Diagnostic, GroupIndex, KeyRepeat, Keycode, LookupTable, ModifierMask,
  Severity,
};

pub use console_input_key_symbols::{KeyPress, KeyPressKind, Keysym};

use super::fingers::{Fingers, Touch};
use super::region::{self, Fit};
use super::text_input::{Input, TextFocus, TextInputChange, TextInputState};
use crate::scale::Scale;

mod dmabuf;
mod drawing;
pub use drawing::{Drawing, DrawingSender, DrawingStatus, drawing_notifications};
use drawing::{DrawingId, PendingDrawing, cancel_drawing, finish_drawing};
mod pointer_capture;
pub use dmabuf::{DmaBufSupport, DmaBufView};
pub use pointer_capture::PointerCapture;

const SECONDS_IN_THE_HIGH_WORD: u64 = 0x1_0000_0000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Anchor {
  Top,
  TopRight,
  Bottom,
  Left,
  Right,
  Whole,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Under {
  AWindow,
  Anything,
  None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keyboard {
  Takes,
  OnDemand,
  Declines,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyboardFocus {
  Here,
  Elsewhere,
}

pub type Margin = Insets<i32>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Room {
  Reserves,
  Over,
  Around,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {
  pub namespace: String,
  pub anchor: Anchor,
  pub size: Size<u32>,
  pub margin: Margin,
  pub keyboard: Keyboard,
  pub room: Room,
  pub under: Under,
}

impl Wanted {
  pub fn edge(namespace: &str, anchor: Anchor, height: u32, under: Under) -> Result<Self, Never> {
    Ok(Self {
      namespace: namespace.to_string(),
      anchor,
      size: Size { width: 0, height },
      margin: Margin::default(),
      keyboard: Keyboard::Declines,
      room: Room::Over,
      under,
    })
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Window {
  pub app_id: String,
  pub title: String,
}

struct PointerFocus {
  serial: u32,
  cursor: PointerCursor,
  at: (f64, f64),
  pressed: Option<u32>,
}

struct SeatPointer {
  proxy: Option<wl_pointer::WlPointer>,
  manager: Option<wp_cursor_shape_manager_v1::WpCursorShapeManagerV1>,
  shape: Option<wp_cursor_shape_device_v1::WpCursorShapeDeviceV1>,
  relative: Option<RelativePointer>,
  capture: Option<pointer_capture::Capture>,
  focus: Option<PointerFocus>,
}

struct RelativePointer {
  manager: zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1,
  device: Option<zwp_relative_pointer_v1::ZwpRelativePointerV1>,
}

impl SeatPointer {
  fn bind(globals: &GlobalList, hand: &QueueHandle<Bound>) -> Result<Self, Never> {
    let manager = match globals.bind(hand, 1..=1, ()) {
      Ok(manager) => Some(manager),
      Err(BindError::NotPresent) => None,
      Err(fault @ BindError::UnsupportedVersion) => {
        console_core_logging::debug!("Wayland cursor shapes are unavailable: {fault}");
        None
      }
    };

    Ok(Self {
      proxy: None,
      manager,
      shape: None,
      relative: None,
      capture: None,
      focus: None,
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyboardEvent {
  Down { key: Keysym },
}

pub enum SeatEvent {
  Capabilities(wl_seat::Capability),
  Keyboard(wl_keyboard::Event),
  Pointer(wl_pointer::Event),
  RelativePointer(zwp_relative_pointer_v1::Event),
  PointerCaptureEnded,
  Touch(wl_touch::Event),
}

#[derive(Clone, Copy)]
pub enum RelativePointerSupport {
  Available,
  Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PhysicalKeyPress {
  pub code: u32,
  pub depressed_modifiers: u32,
  pub translated: KeyPress,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShortcutPress {
  pub code: u32,
  pub key: Keysym,
  pub depressed_modifiers: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Inhibition {
  Active,
  Inactive,
}

struct ShortcutCapture {
  inhibitor: zwp_keyboard_shortcuts_inhibitor_v1::ZwpKeyboardShortcutsInhibitorV1,
  inhibition: Inhibition,
  presses: Vec<ShortcutPress>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lock {
  Waiting,
  Acquired,
  Denied,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unlocked {
  Yes,
  NotYet,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Closed {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowCloseRequest {
  Pending,
  Absent,
}

#[derive(Clone, Copy)]
enum Closure {
  Open,
  WindowRequested,
  Ended,
}

#[derive(Debug)]
pub enum SurfaceError {
  Compositor(io::Error),
  Global(&'static str),
  Went(io::Error),
  Hung,
  Memory(io::Error),
}

impl std::fmt::Display for SurfaceError {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      SurfaceError::Compositor(_) => write!(to, "no compositor answered on WAYLAND_DISPLAY"),
      SurfaceError::Global(what) => write!(to, "the compositor has no {what}"),
      SurfaceError::Went(why) => write!(to, "the compositor went away: {why}"),
      SurfaceError::Hung => write!(to, "the compositor closed the connection"),
      SurfaceError::Memory(why) => write!(to, "no memory for a frame: {why}"),
    }
  }
}

impl std::error::Error for SurfaceError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Part {
  pub at: Point<i32>,
  pub size: Size<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnimationFrame {
  Ready,
  Waiting,
}

struct AnimationCallback;

enum Upload<'pixels> {
  Retained(BufferRevision),
  Packed(&'pixels [u8]),
}

pub struct UploadedFrame(std::fs::File);

impl UploadedFrame {
  #[doc = "Read the last submitted pixels before submitting a replacement."]
  pub fn read(&self, pixels: &mut [u8]) -> io::Result<()> {
    use std::os::unix::fs::FileExt;

    self.0.read_exact_at(pixels, 0)
  }
}

pub enum OpaqueUpload {
  Submitted(UploadedFrame),
  Waiting,
  Unsupported,
}

enum FramePacing {
  Independent,
  RequestCallback,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Damage {
  pub at: Point<i32>,
  pub size: Size<i32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Visible {
  Yes,
  NotYet,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerSupport {
  Available,
  Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresentationFeedback {
  Available,
  Unavailable,
}

enum Dismissal {
  Deferred(Option<Frames>),
  Flushing(Option<Frames>, Result<Flushed, SurfaceError>),
}

enum Presence {
  Present,
  Absent,
}

enum Same {
  Yes,
  No,
}

impl From<bool> for Same {
  fn from(same: bool) -> Self {
    match same {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

impl From<wl_seat::Capability> for Presence {
  fn from(selected: wl_seat::Capability) -> Self {
    match selected.bits() {
      0 => Self::Absent,
      _ => Self::Present,
    }
  }
}

pub fn on_the_device(part: Part, logical: Size<u32>, device: Size<u32>) -> Result<Damage, Never> {
  let across = match logical.width {
    0 => 1.0,
    wide => f64::from(device.width) / f64::from(wide),
  };
  let down = match logical.height {
    0 => 1.0,
    tall => f64::from(device.height) / f64::from(tall),
  };
  let (left, top) = (f64::from(part.at.x), f64::from(part.at.y));
  let (right, bottom) = (
    left + f64::from(part.size.width),
    top + f64::from(part.size.height),
  );
  let Ok(left_2) = toward_zero_i32((left * across).floor());
  let Ok(top_2) = toward_zero_i32((top * down).floor());
  let Ok(right_2) = toward_zero_i32((right * across).ceil());
  let Ok(bottom_2) = toward_zero_i32((bottom * down).ceil());

  Ok(Damage {
    at: Point {
      x: left_2,
      y: top_2,
    },
    size: Size {
      width: right_2.within_limits_subtract(left_2),
      height: bottom_2.within_limits_subtract(top_2),
    },
  })
}

enum Role {
  Layer(zwlr_layer_surface_v1::ZwlrLayerSurfaceV1),
  Lock(ext_session_lock_surface_v1::ExtSessionLockSurfaceV1),
  Window(xdg_surface::XdgSurface, xdg_toplevel::XdgToplevel),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ready {
  No,
  Yes,
}

struct Up {
  surface: wl_surface::WlSurface,
  role: Role,
  viewport: wp_viewport::WpViewport,
  fraction: Option<wp_fractional_scale_v1::WpFractionalScaleV1>,
}

impl Up {
  fn destroy(self) -> Result<(), Never> {
    match self.fraction {
      Some(fraction) => fraction.destroy(),
      None => {}
    }

    self.viewport.destroy();

    match self.role {
      Role::Layer(layer) => layer.destroy(),
      Role::Lock(lock) => lock.destroy(),
      Role::Window(framed, toplevel) => {
        toplevel.destroy();
        framed.destroy();
      }
    }

    self.surface.destroy();
    Ok(())
  }
}

fn layer_keyboard(
  layer: &zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
  keyboard: Keyboard,
) -> Result<(), Never> {
  layer.set_keyboard_interactivity(match keyboard {
    Keyboard::Takes => zwlr_layer_surface_v1::KeyboardInteractivity::Exclusive,
    Keyboard::OnDemand => zwlr_layer_surface_v1::KeyboardInteractivity::OnDemand,
    Keyboard::Declines => zwlr_layer_surface_v1::KeyboardInteractivity::None,
  });
  Ok(())
}

struct Standby {
  wanted: Wanted,
  up: Up,
  logical: Option<Size<u32>>,
  scale: Option<Scale>,
}

struct RegionLayer {
  surface: wl_surface::WlSurface,
  role: wl_subsurface::WlSubsurface,
  viewport: wp_viewport::WpViewport,
  at: Option<Point<i32>>,
  shown: Option<Frame>,
  spare: Vec<Frame>,
  retained: Retained,
  retained_geometry: Option<(Part, Scale)>,
}

impl RegionLayer {
  fn create(
    compositor: &wl_compositor::WlCompositor,
    manager: &wl_subcompositor::WlSubcompositor,
    viewporter: &wp_viewporter::WpViewporter,
    parent: &wl_surface::WlSurface,
    hand: &QueueHandle<Bound>,
  ) -> Result<Self, Never> {
    let surface = compositor.create_surface(hand, ());
    let input = compositor.create_region(hand, ());
    surface.set_input_region(Some(&input));
    input.destroy();
    let role = manager.get_subsurface(&surface, parent, hand, ());
    let viewport = viewporter.get_viewport(&surface, hand, ());

    Ok(Self {
      surface,
      role,
      viewport,
      at: None,
      shown: None,
      spare: Vec::new(),
      retained: Retained::default(),
      retained_geometry: None,
    })
  }

  #[doc = "Wayland always applies set_position at the parent commit. Only a new"]
  #[doc = "child buffer needs synchronization to land together with that position."]
  fn position(&mut self, at: Point<i32>, pixels: ChildPixels) -> Result<RegionPosition, Never> {
    match Equality::from(self.at == Some(at)) {
      Equality::Equal => return Ok(RegionPosition::Unchanged),
      Equality::Unequal => {}
    }

    let position = match pixels {
      ChildPixels::Retained => RegionPosition::PositionOnly,
      ChildPixels::New => {
        self.role.set_sync();
        RegionPosition::Moved(self.role.clone())
      }
    };
    self.role.set_position(at.x, at.y);
    self.at = Some(at);
    Ok(position)
  }
}

enum ChildPixels {
  Retained,
  New,
}

enum RegionPosition {
  Moved(wl_subsurface::WlSubsurface),
  PositionOnly,
  Unchanged,
}

impl RegionPosition {
  fn commit(self, parent: &wl_surface::WlSurface) -> Result<(), Never> {
    match self {
      Self::Moved(role) => {
        parent.commit();
        role.set_desync();
      }
      Self::PositionOnly => parent.commit(),
      Self::Unchanged => {}
    }

    Ok(())
  }

  fn desync(self) -> Result<(), Never> {
    match self {
      Self::Moved(role) => role.set_desync(),
      Self::PositionOnly | Self::Unchanged => {}
    }

    Ok(())
  }
}

struct RegionUpdate {
  parent: wl_surface::WlSurface,
  position: RegionPosition,
}

impl Drop for RegionLayer {
  fn drop(&mut self) {
    self.role.destroy();
    self.viewport.destroy();
    self.surface.destroy();
  }
}

struct Frame {
  storage: ShmBuffer,
  size: Size<u32>,
  ownership: Ownership,
  opaque_revision: BufferRevision,
  reuse: Reuse,
}

#[derive(PartialEq, Eq)]
enum Reuse {
  Writable,
  Retained,
  Opaque,
}

enum Inheritance {
  Copied,
  Unchanged,
}

enum RegionPixels<'a> {
  Paint(PaintStart),
  Damage(Areas),
  Packed(&'a Patch),
  Prepare(&'a mut Option<PreparedFrame>),
}

struct RegionFrame {
  frame: Frame,
  revision: BufferRevision,
  damage: Change,
}

impl RegionFrame {
  #[must_use]
  fn full(frame: Frame, revision: BufferRevision) -> Result<Self, Never> {
    Ok(Self {
      frame,
      revision,
      damage: Change::Full,
    })
  }
}

impl Frame {
  fn draw_contents<State>(
    &mut self,
    (retained, scratch, geometry): (
      &mut Retained,
      &mut PaintScratch,
      &mut Option<(Size<u32>, Scale)>,
    ),
    (logical, scale, start): (Size<u32>, Scale, PaintStart),
    state: &mut State,
    paint: impl FnOnce(&mut State, &mut [u8], Size<u32>, Scale) -> Result<(), Never>,
  ) -> Result<BufferRevision, SurfaceError> {
    let device = self.size;
    let revision = match start {
      PaintStart::Overwrite => {
        let revision = self.repaint(retained, state, |pixels, state_2| {
          paint(state_2, pixels, device, scale)
        })?;
        *geometry = Some((logical, scale));

        revision
      }
      PaintStart::Blank | PaintStart::Previous => {
        let _buffer = self
          .storage
          .paint_using_with(scratch, start, state, |paint_state, pixels| {
            paint(paint_state, pixels, device, scale)
          })
          .map_err(SurfaceError::Memory)?;
        BufferRevision::default()
      }
    };

    Ok(revision)
  }

  fn inherit_scene(
    &mut self,
    scratch: &mut PaintScratch,
    retained: &mut Retained,
    device: Size<u32>,
  ) -> Result<Inheritance, SurfaceError> {
    let Ok(revision) = self.ownership.revision();

    match Equality::from(revision == BufferRevision::default()) {
      Equality::Unequal => return Ok(Inheritance::Unchanged),
      Equality::Equal => {}
    }

    let mut pixels = self
      .storage
      .take_pixels(scratch)
      .map_err(SurfaceError::Memory)?;
    let Ok(()) = self.restore_alpha(&mut pixels);
    let inherited = retained
      .inherit(device, pixels)
      .map_err(SurfaceError::Memory)?;
    let Ok(()) = self.ownership.request(BufferEvent::Inherit(inherited));
    Ok(Inheritance::Copied)
  }

  fn restore_alpha(&self, pixels: &mut [u8]) -> Result<(), Never> {
    match self.reuse {
      Reuse::Opaque => {
        for [_, _, _, alpha] in pixels.as_chunks_mut::<4>().0 {
          *alpha = 255;
        }
      }
      Reuse::Writable | Reuse::Retained => {}
    }

    Ok(())
  }

  fn copy_opaque(
    &mut self,
    source: BorrowedFd<'_>,
    offset: u64,
    change: Change,
  ) -> io::Result<std::fs::File> {
    let Ok(memory) = self.storage.retained_memory();
    let Ok(destination) = memory.descriptor();
    let stride = u64::from(self.size.width).within_limits_multiply(4);
    let full = Area {
      left: 0,
      top: 0,
      right: self.size.width,
      bottom: self.size.height,
    };
    let Ok(parts) = change.parts(&full);

    for area in parts {
      let start = stride.within_limits_multiply(u64::from(area.top));
      let end = stride.within_limits_multiply(u64::from(area.bottom));
      let length = end.within_limits_subtract(start);
      let limit = offset.checked_add(end).ok_or(io::ErrorKind::InvalidInput)?;
      let transfer = console_core_atomic_writes::filesystem::copy_range_at(
        offset.within_limits_add(start)..limit,
        start,
      );
      let written = crate::Effect::run(transfer, &mut (source, destination))?;

      match Equality::from(written == length) {
        Equality::Equal => {}
        Equality::Unequal => return Err(io::Error::from(io::ErrorKind::UnexpectedEof)),
      }
    }

    destination.try_clone_to_owned().map(std::fs::File::from)
  }

  fn new(
    shm: &wl_shm::WlShm,
    hand: &QueueHandle<Bound>,
    size: Size<u32>,
  ) -> Result<Frame, SurfaceError> {
    Self::allocate(shm, hand, size, Reuse::Writable)
  }

  fn allocate(
    shm: &wl_shm::WlShm,
    hand: &QueueHandle<Bound>,
    size: Size<u32>,
    reuse: Reuse,
  ) -> Result<Frame, SurfaceError> {
    let format = match reuse {
      Reuse::Opaque => wl_shm::Format::Xrgb8888,
      Reuse::Writable | Reuse::Retained => wl_shm::Format::Argb8888,
    };
    let storage = ShmBuffer::new(shm, hand, size, format).map_err(SurfaceError::Memory)?;

    Ok(Frame {
      storage,
      size,
      ownership: Ownership::default(),
      opaque_revision: BufferRevision::default(),
      reuse,
    })
  }

  fn repaint<Dependency>(
    &mut self,
    retained: &mut Retained,
    dependency: &mut Dependency,
    paint: impl FnOnce(&mut [u8], &mut Dependency) -> Result<(), Never>,
  ) -> Result<BufferRevision, SurfaceError> {
    retained
      .repaint_with(self.size, dependency, paint)
      .map_err(SurfaceError::Memory)?;
    let mut revision = BufferRevision::default();
    let Ok(memory) = self.storage.retained_memory();
    retained
      .copy_to(memory, &mut revision)
      .map_err(SurfaceError::Memory)?;
    let Ok(()) = self.storage.retained_written();

    Ok(revision)
  }
}

fn free(
  spare: &mut Vec<Frame>,
  shm: &wl_shm::WlShm,
  hand: &QueueHandle<Bound>,
  device: Size<u32>,
) -> Result<Frame, SurfaceError> {
  spare.retain(|frame| frame.reuse == Reuse::Writable);
  let Ok((taken, kept)) = pick_free(std::mem::take(spare), device, |frame| {
    let Ok(held) = frame.ownership.held();
    (frame.size, held)
  });

  *spare = kept;

  match taken {
    Some(frame) => Ok(frame),
    None => Frame::new(shm, hand, device),
  }
}

fn retained_frame(
  spare: &mut Vec<Frame>,
  shm: &wl_shm::WlShm,
  hand: &QueueHandle<Bound>,
  device: Size<u32>,
) -> Result<Option<Frame>, SurfaceError> {
  frame_for(spare, shm, hand, device, Reuse::Writable)
}

fn frame_for(
  spare: &mut Vec<Frame>,
  shm: &wl_shm::WlShm,
  hand: &QueueHandle<Bound>,
  device: Size<u32>,
  reuse: Reuse,
) -> Result<Option<Frame>, SurfaceError> {
  spare.retain(|frame| frame.size == device);

  match spare
    .iter()
    .rposition(|frame| (&frame.reuse, frame.ownership.held()) == (&reuse, Ok(Buffer::Released)))
  {
    Some(position) => {
      #[cfg_attr(
        dylint_lib = "explicit056_no_hidden_panic_api",
        expect(
          explicit056_no_hidden_panic_api,
          reason = "The index comes from rposition on this same vector with no mutation in between."
        )
      )]
      let frame = spare.swap_remove(position);
      Ok(Some(frame))
    }
    None => match spare.iter().reject(|frame| frame.reuse != reuse).count() {
      0..=1 => Frame::allocate(shm, hand, device, reuse).map(Some),
      _ => Ok(None),
    },
  }
}

fn submit_retained(
  up: &Up,
  frame: &Frame,
  logical: Size<u32>,
  change: Change,
) -> Result<(), Never> {
  let Ok(buffer) = frame.storage.buffer();
  let Ok(across) = fitted::<_, i32>(logical.width);
  let Ok(down) = fitted::<_, i32>(logical.height);

  up.surface.attach(Some(buffer), 0, 0);
  up.surface.set_buffer_scale(1);
  up.viewport.set_destination(across, down);

  damage_buffer(&up.surface, frame.size, change)
}

fn damage_buffer(
  surface: &wl_surface::WlSurface,
  size: Size<u32>,
  change: Change,
) -> Result<(), Never> {
  let full = Area {
    left: 0,
    top: 0,
    right: size.width,
    bottom: size.height,
  };
  let Ok(parts) = change.parts(&full);

  for area in parts {
    let Ok(width) = area.width();
    let Ok(height) = area.height();
    let Ok(x) = fitted::<_, i32>(area.left);
    let Ok(y) = fitted::<_, i32>(area.top);
    let Ok(wide) = fitted::<_, i32>(width);
    let Ok(tall) = fitted::<_, i32>(height);
    surface.damage_buffer(x, y, wide, tall);
  }

  Ok(())
}

struct RegionTarget<'a> {
  layer: &'a mut RegionLayer,
  scratch: &'a mut PaintScratch,
  shm: &'a wl_shm::WlShm,
  hand: &'a QueueHandle<Bound>,
  part: Part,
  device: Size<u32>,
  scale: Scale,
}

impl RegionTarget<'_> {
  fn render<State>(
    self,
    source: RegionPixels<'_>,
    state: &mut State,
    paint: impl FnOnce(&mut State, &mut [u8], Size<u32>, Scale) -> Result<(), Never>,
  ) -> Result<Option<RegionFrame>, SurfaceError> {
    match source {
      RegionPixels::Paint(PaintStart::Overwrite) => self.overwrite(state, paint),
      RegionPixels::Paint(start) => self.draw(start, None, state, paint),
      RegionPixels::Damage(area) => self.repair(area, state, paint),
      RegionPixels::Packed(patch) => self.packed(patch),
      RegionPixels::Prepare(held) => self.prepare(held, state, paint),
    }
  }

  fn overwrite<State>(
    self,
    state: &mut State,
    paint: impl FnOnce(&mut State, &mut [u8], Size<u32>, Scale) -> Result<(), Never>,
  ) -> Result<Option<RegionFrame>, SurfaceError> {
    let Self {
      layer,
      shm,
      hand,
      part,
      scale,
      device,
      ..
    } = self;
    let mut frame = free(&mut layer.spare, shm, hand, device)?;
    let revision = frame.repaint(&mut layer.retained, state, |pixels, state_2| {
      paint(state_2, pixels, device, scale)
    })?;
    layer.retained_geometry = Some((part, scale));

    let Ok(full) = RegionFrame::full(frame, revision);

    Ok(Some(full))
  }

  fn repair<State>(
    self,
    area: Areas,
    state: &mut State,
    paint: impl FnOnce(&mut State, &mut [u8], Size<u32>, Scale) -> Result<(), Never>,
  ) -> Result<Option<RegionFrame>, SurfaceError> {
    let shown = match self
      .layer
      .shown
      .as_ref()
      .reject(|_| self.layer.retained_geometry != Some((self.part, self.scale)))
    {
      Some(shown) => shown,
      None => return Ok(None),
    };
    let Ok(shown_revision) = shown.ownership.revision();
    self.repair_shown((shown_revision, area), state, paint)
  }

  fn repair_shown<State>(
    self,
    (shown_revision, area): (BufferRevision, Areas),
    state: &mut State,
    paint: impl FnOnce(&mut State, &mut [u8], Size<u32>, Scale) -> Result<(), Never>,
  ) -> Result<Option<RegionFrame>, SurfaceError> {
    let Self {
      layer,
      shm,
      hand,
      scale,
      device,
      ..
    } = self;
    let available = retained_frame(&mut layer.spare, shm, hand, device)?;
    let mut frame = match available {
      Some(frame) => frame,
      None => return Ok(None),
    };
    layer
      .retained
      .paint_with(area, state, |pixels, state_3| {
        paint(state_3, pixels, device, scale)
      })
      .map_err(SurfaceError::Memory)?;
    let Ok(mut revision) = frame.ownership.revision();
    let Ok(memory) = frame.storage.retained_memory();
    let damage = layer
      .retained
      .prepare(memory, &mut revision, shown_revision)
      .map_err(SurfaceError::Memory)?;
    let Ok(()) = frame.storage.retained_written();

    Ok(Some(RegionFrame {
      frame,
      revision,
      damage,
    }))
  }

  fn packed(self, patch: &Patch) -> Result<Option<RegionFrame>, SurfaceError> {
    let Self {
      layer,
      shm,
      hand,
      device,
      ..
    } = self;
    let packed = packed_frame(layer, shm, hand, device, patch)?;
    let region = match packed {
      Some(frame) => {
        let Ok(full) = RegionFrame::full(frame, BufferRevision::default());

        Some(full)
      }
      None => None,
    };

    Ok(region)
  }

  fn prepare<State>(
    self,
    held: &mut Option<PreparedFrame>,
    state: &mut State,
    paint: impl FnOnce(&mut State, &mut [u8], Size<u32>, Scale) -> Result<(), Never>,
  ) -> Result<Option<RegionFrame>, SurfaceError> {
    let Ok(imported) = import_prepared(self.shm, self.hand, self.device, held.as_ref());

    match imported {
      Some(ready) => {
        let Ok(full) = RegionFrame::full(ready, BufferRevision::default());

        Ok(Some(full))
      }
      None => self.draw(PaintStart::Previous, Some(held), state, paint),
    }
  }

  fn draw<State>(
    self,
    start: PaintStart,
    capture: Option<&mut Option<PreparedFrame>>,
    state: &mut State,
    paint: impl FnOnce(&mut State, &mut [u8], Size<u32>, Scale) -> Result<(), Never>,
  ) -> Result<Option<RegionFrame>, SurfaceError> {
    let Self {
      layer,
      scratch,
      shm,
      hand,
      device,
      scale,
      ..
    } = self;
    let mut frame = free(&mut layer.spare, shm, hand, device)?;
    let _painted = frame
      .storage
      .paint_using_with(scratch, start, state, |paint_state, pixels| {
        paint(paint_state, pixels, device, scale)
      })
      .map_err(SurfaceError::Memory)?;

    let Ok(()) = Self::capture(&mut frame, device, capture);
    let Ok(full) = RegionFrame::full(frame, BufferRevision::default());
    Ok(Some(full))
  }

  fn capture(
    frame: &mut Frame,
    device: Size<u32>,
    capture: Option<&mut Option<PreparedFrame>>,
  ) -> Result<(), Never> {
    match capture {
      Some(held) => match frame.storage.keep_painted(device) {
        Ok(kept) => {
          frame.reuse = Reuse::Retained;
          *held = Some(kept);
        }
        Err(fault) => {
          *held = None;
          console_core_logging::debug!("could not keep a prepared Wayland frame: {fault}");
        }
      },
      None => {}
    }

    Ok(())
  }
}

fn packed_frame(
  layer: &mut RegionLayer,
  shm: &wl_shm::WlShm,
  hand: &QueueHandle<Bound>,
  device: Size<u32>,
  patch: &Patch,
) -> Result<Option<Frame>, SurfaceError> {
  let Ok(size) = patch.tile_size();

  match Equality::from(size == device) {
    Equality::Equal => {}
    Equality::Unequal => return Ok(None),
  }

  let candidate = retained_frame(&mut layer.spare, shm, hand, device)?;
  packed_frame_with_candidate(patch, candidate)
}

fn packed_frame_with_candidate(
  patch: &Patch,
  candidate: Option<Frame>,
) -> Result<Option<Frame>, SurfaceError> {
  let mut frame = match candidate {
    Some(frame) => frame,
    None => return Ok(None),
  };

  let Ok(memory) = frame.storage.retained_memory();
  patch.write_tile(memory).map_err(SurfaceError::Memory)?;

  Ok(Some(frame))
}

fn import_prepared(
  shm: &wl_shm::WlShm,
  hand: &QueueHandle<Bound>,
  device: Size<u32>,
  cached: Option<&PreparedFrame>,
) -> Result<Option<Frame>, Never> {
  let prepared = match cached.reject(|frame| frame.size() != Ok(device)) {
    Some(prepared) => prepared,
    None => return Ok(None),
  };

  Ok(match ShmBuffer::prepared(shm, hand, prepared) {
    Ok(storage) => Some(Frame {
      storage,
      size: device,
      ownership: Ownership::default(),
      opaque_revision: BufferRevision::default(),
      reuse: Reuse::Retained,
    }),
    Err(fault) => {
      console_core_logging::debug!("could not attach a prepared Wayland frame: {fault}");

      None
    }
  })
}

fn pick_free<T>(
  spare: Vec<T>,
  device: Size<u32>,
  state: impl Fn(&T) -> (Size<u32>, Buffer),
) -> Result<(Option<T>, Vec<T>), Never> {
  let (mut free, mut busy): (Vec<T>, Vec<T>) = spare
    .into_iter()
    .reject(|frame| state(frame).0 != device)
    .partition(|frame| state(frame).1 == Buffer::Released);

  let taken = free.pop();

  busy.extend(free);

  Ok((taken, busy))
}

impl Bound {
  fn discard_standby(&mut self) -> Result<(), Never> {
    match self.standby.take() {
      Some(standby) => standby.up.destroy(),
      None => Ok(()),
    }
  }

  fn keyboard_capability(
    &mut self,
    seat: &wl_seat::WlSeat,
    capabilities: wl_seat::Capability,
    hand: &QueueHandle<Self>,
  ) -> Result<(), Never> {
    match (
      Presence::from(capabilities & wl_seat::Capability::Keyboard),
      self.keys.device.as_ref(),
    ) {
      (Presence::Present, None) => self.keys.device = Some(seat.get_keyboard(hand, ())),
      (Presence::Absent, Some(keyboard)) => {
        match keyboard.version() {
          0..=2 => {}
          _ => keyboard.release(),
        }

        self.keys = SeatKeys::default();
        self.focus = KeyboardFocus::Elsewhere;
      }
      (Presence::Present, Some(_)) | (Presence::Absent, None) => {}
    }

    Ok(())
  }

  fn key_down(&mut self, code: u32, now: Instant) -> Result<(), Never> {
    let Ok(press) = self.record_key(code, KeyPressKind::Initial);
    match (self.focus, self.shortcut_capture.as_ref()) {
      (KeyboardFocus::Here, None) => {}
      (KeyboardFocus::Here, Some(_)) | (KeyboardFocus::Elsewhere, Some(_) | None) => {
        return Ok(());
      }
    }

    let (typing, cadence) = match self.keys.typing.as_ref().zip(self.keys.cadence) {
      Some(repeating) => repeating,
      None => return Ok(()),
    };
    let Ok(keycode) = Keycode::from_evdev(code);
    let Ok(repeat) = typing.table.repeat(keycode);

    self.repeat_key(repeat, press, (code, cadence, now))
  }

  fn repeat_key(
    &mut self,
    repeat: KeyRepeat,
    press: Option<KeyPress>,
    (code, cadence, now): (u32, Cadence, Instant),
  ) -> Result<(), Never> {
    match repeat {
      KeyRepeat::Repeats => {
        let Ok(_pressed) = self.keys.repeat.pressed(code, code, cadence, now);
        const COMMANDS: u32 = KeyPress::CONTROL | (1 << 3) | (1 << 6);

        match press.map(|translated| (translated.key, translated.modifiers & COMMANDS)) {
          Some((Keysym::BackSpace | Keysym::Delete, 0)) => {
            let Ok(()) = self.keys.repeat.deleting();
          }
          Some(_) | None => {}
        }
      }
      KeyRepeat::DoesNotRepeat => {
        let Ok(()) = self.keys.repeat.steady();
      }
    }

    Ok(())
  }

  fn record_key(&mut self, code: u32, kind: KeyPressKind) -> Result<Option<KeyPress>, Never> {
    let typing = match self.keys.typing.as_ref() {
      Some(typing) => typing,
      None => return Ok(None),
    };
    let Ok(key) = typing.said(code);
    let depressed_modifiers = typing.held.mods_pressed.0;
    let translated = KeyPress {
      key,
      modifiers: typing.held.mods.0,
      kind,
    };

    match (&mut self.shortcut_capture, self.focus) {
      (
        Some(ShortcutCapture {
          inhibition: Inhibition::Active,
          presses,
          ..
        }),
        KeyboardFocus::Here,
      ) => presses.push(ShortcutPress {
        code,
        key,
        depressed_modifiers,
      }),
      (
        Some(ShortcutCapture {
          inhibition: Inhibition::Inactive,
          ..
        }),
        KeyboardFocus::Here,
      )
      | (Some(_), KeyboardFocus::Elsewhere) => {}
      (None, KeyboardFocus::Here | KeyboardFocus::Elsewhere) => {
        let Ok(()) = stamp_input(&mut self.key_pressed);
        self.keyboard_events.push(PhysicalKeyPress {
          code,
          depressed_modifiers,
          translated,
        })
      }
    }

    Ok(Some(translated))
  }

  fn cancel_drawing(&mut self) -> Result<(), Never> {
    cancel_drawing(&mut self.drawing)
  }

  fn present(&mut self, frame: Frame) -> Result<(), Never> {
    let before = self.shown.replace(frame);

    self.spare.extend(before);

    Ok(())
  }
}

#[derive(Default)]
struct SeatKeys {
  device: Option<wl_keyboard::WlKeyboard>,
  typing: Option<Typing>,
  cadence: Option<Cadence>,
  repeat: key_repeat::KeyRepeat<u32, u32>,
}

pub struct Bound {
  compositor: wl_compositor::WlCompositor,
  subcompositor: Option<wl_subcompositor::WlSubcompositor>,
  shm: wl_shm::WlShm,
  shell: Option<zwlr_layer_shell_v1::ZwlrLayerShellV1>,
  seat: Option<wl_seat::WlSeat>,
  windows: Option<xdg_wm_base::XdgWmBase>,
  locker: Option<ext_session_lock_manager_v1::ExtSessionLockManagerV1>,
  output: Option<wl_output::WlOutput>,
  session: Option<ext_session_lock_v1::ExtSessionLockV1>,
  lock: Lock,
  viewporter: wp_viewporter::WpViewporter,
  fractions: Option<wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1>,
  presentation: Option<wp_presentation::WpPresentation>,
  clock: Option<u32>,
  timing: Option<Frames>,
  deferred_dismissal: Option<Frames>,
  drawing: Option<PendingDrawing>,
  drawing_id: u64,
  animation: Option<wl_callback::WlCallback>,
  up: Option<Up>,
  standby: Option<Standby>,
  region: Option<RegionLayer>,
  dmabuf: Option<dmabuf::Import>,
  shown: Option<Frame>,
  spare: Vec<Frame>,
  scratch: PaintScratch,
  opaque_history: OpaqueHistory,
  retained: Retained,
  retained_geometry: Option<(Size<u32>, Scale)>,
  logical: Option<Size<u32>>,
  asked: Option<Size<u32>>,
  given: Size<u32>,
  anchor: Anchor,
  room: Room,
  scale: Scale,
  closed: Closure,
  pointer_pressed: Option<Duration>,
  key_pressed: Option<Duration>,
  pointer_events: Vec<PointerEvent>,
  seat_events: Option<Vec<SeatEvent>>,
  context_presses: Option<Vec<(f64, f64)>>,
  pointer: SeatPointer,
  touch: Option<wl_touch::WlTouch>,
  fingers: Fingers,
  keys: SeatKeys,
  text_input: Option<Input>,
  keyboard_events: Vec<PhysicalKeyPress>,
  shortcut_capture: Option<ShortcutCapture>,
  focus: KeyboardFocus,
}

pub struct Surface {
  connection: Connection,
  globals: GlobalList,
  queue: EventQueue<Bound>,
  bound: Bound,
}

struct Extensions {
  seat: Option<wl_seat::WlSeat>,
  windows: Option<xdg_wm_base::XdgWmBase>,
  locker: Option<ext_session_lock_manager_v1::ExtSessionLockManagerV1>,
  output: Option<wl_output::WlOutput>,
  fractions: Option<wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1>,
  presentation: Option<wp_presentation::WpPresentation>,
}

fn subcompositor_for(
  globals: &GlobalList,
  hand: &QueueHandle<Bound>,
) -> Result<Option<wl_subcompositor::WlSubcompositor>, Never> {
  Ok(
    match globals.bind::<wl_subcompositor::WlSubcompositor, _, _>(hand, 1..=1, ()) {
      Ok(manager) => Some(manager),
      Err(BindError::NotPresent) => None,
      Err(fault @ BindError::UnsupportedVersion) => {
        console_core_logging::warn!("Wayland surface layers are unavailable: {fault}");
        None
      }
    },
  )
}

fn extensions(globals: &GlobalList, hand: &QueueHandle<Bound>) -> Result<Extensions, Never> {
  let fractions = match globals
    .bind::<wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1, _, _>(hand, 1..=1, ())
  {
    Ok(manager) => Some(manager),
    Err(_not_offered) => {
      console_core_logging::warn!(
        "this compositor has no wp_fractional_scale_v1, so every surface here \
                   is drawn at whole pixels and a screen driven at a fraction will be soft"
      );

      None
    }
  };
  let presentation = match globals.bind::<wp_presentation::WpPresentation, _, _>(hand, 1..=1, ())
  {
    Ok(presentation) => Some(presentation),
    Err(_not_offered) => {
      console_core_logging::warn!(
        "this compositor has no wp_presentation, so every frame here is counted \
                   and none of them is timed"
      );

      None
    }
  };
  let seat =
    registry::seat(globals, hand, 1..=7).map_or_else(|_no_seat_has_been_offered| None, Some);
  let windows = globals
    .bind::<xdg_wm_base::XdgWmBase, _, _>(hand, 1..=6, ())
    .map_or_else(|_not_offered| None, Some);
  let locker = globals
    .bind::<ext_session_lock_manager_v1::ExtSessionLockManagerV1, _, _>(hand, 1..=1, ())
    .map_or_else(|_not_offered| None, Some);
  let output = registry::output(globals, hand, 1..=4).map_or_else(|_not_offered| None, Some);

  Ok(Extensions {
    seat,
    windows,
    locker,
    output,
    fractions,
    presentation,
  })
}

fn text_input_for(
  globals: &GlobalList,
  hand: &QueueHandle<Bound>,
  seat: Option<&wl_seat::WlSeat>,
) -> Result<Option<Input>, Never> {
  let input_seat = match seat {
    Some(available_seat) => available_seat,
    None => return Ok(None),
  };
  let manager =
    match globals.bind::<zwp_text_input_manager_v3::ZwpTextInputManagerV3, _, _>(hand, 1..=1, ())
    {
      Ok(manager) => manager,
      Err(BindError::NotPresent) => return Ok(None),
      Err(fault @ BindError::UnsupportedVersion) => {
        console_core_logging::warn!("Wayland text input is unavailable: {fault}");
        return Ok(None);
      }
    };
  let protocol = manager.get_text_input(input_seat, hand, ());
  manager.destroy();
  let Ok(input) = Input::new(protocol);

  Ok(Some(input))
}

fn layer_shell_for(
  globals: &GlobalList,
  hand: &QueueHandle<Bound>,
) -> Result<Option<zwlr_layer_shell_v1::ZwlrLayerShellV1>, Never> {
  Ok(
    match globals.bind::<zwlr_layer_shell_v1::ZwlrLayerShellV1, _, _>(hand, 1..=4, ()) {
      Ok(shell) => Some(shell),
      Err(_layer_shell_is_not_offered) => None,
    },
  )
}

impl Bound {
  fn bind(globals: &GlobalList, hand: &QueueHandle<Self>) -> Result<Self, SurfaceError> {
    let compositor =
      registry::compositor(globals, hand).map_err(|_| SurfaceError::Global("wl_compositor"))?;
    let Ok(subcompositor) = subcompositor_for(globals, hand);
    let shm =
      registry::shared_memory(globals, hand).map_err(|_| SurfaceError::Global("wl_shm"))?;
    let Ok(shell) = layer_shell_for(globals, hand);
    let viewporter = globals
      .bind::<wp_viewporter::WpViewporter, _, _>(hand, 1..=1, ())
      .map_err(|_| SurfaceError::Global("wp_viewporter, which is the whole of drawing at 2.5"))?;
    let Ok(extensions) = extensions(globals, hand);
    let Ok(text_input) = text_input_for(globals, hand, extensions.seat.as_ref());
    let Ok(dmabuf) = dmabuf::Import::bind(globals, hand);
    let Ok(pointer) = SeatPointer::bind(globals, hand);

    Ok(Self {
      compositor,
      subcompositor,
      shm,
      shell,
      seat: extensions.seat,
      windows: extensions.windows,
      locker: extensions.locker,
      output: extensions.output,
      session: None,
      lock: Lock::Waiting,
      viewporter,
      fractions: extensions.fractions,
      presentation: extensions.presentation,
      clock: None,
      timing: None,
      deferred_dismissal: None,
      drawing: None,
      drawing_id: 0,
      animation: None,
      up: None,
      standby: None,
      region: None,
      dmabuf,
      shown: None,
      spare: Vec::new(),
      scratch: PaintScratch::default(),
      opaque_history: OpaqueHistory::default(),
      retained: Retained::default(),
      retained_geometry: None,
      logical: None,
      asked: None,
      given: Size::default(),
      anchor: Anchor::Whole,
      room: Room::Over,
      scale: Scale::ONE,
      closed: Closure::Open,
      pointer_pressed: None,
      key_pressed: None,
      pointer_events: Vec::new(),
      seat_events: None,
      context_presses: None,
      pointer,
      touch: None,
      fingers: Fingers::default(),
      keys: SeatKeys::default(),
      text_input,
      keyboard_events: Vec::new(),
      shortcut_capture: None,
      focus: KeyboardFocus::Elsewhere,
    })
  }
}

pub trait SurfaceProvider {
  fn open_surface(&mut self) -> Result<Surface, SurfaceError>;
}

pub struct LocalSurfaces;

impl SurfaceProvider for LocalSurfaces {
  fn open_surface(&mut self) -> Result<Surface, SurfaceError> {
    crate::LocalWayland.open_surface()
  }
}

impl<Provider: crate::Connections> SurfaceProvider for Provider {
  fn open_surface(&mut self) -> Result<Surface, SurfaceError> {
    let connection = crate::Effect::run(crate::connect(), self)
      .map_err(|fault| SurfaceError::Compositor(io::Error::other(fault)))?;
    let (globals, queue) = registry::queue::<Bound>(&connection)
      .map_err(|_| SurfaceError::Global("a list of globals"))?;
    let hand = queue.handle();

    let bound = Bound::bind(&globals, &hand)?;

    Ok(Surface {
      connection,
      globals,
      queue,
      bound,
    })
  }
}

impl Surface {
  pub fn perform<Value, Failure>(
    &mut self,
    effect: impl crate::Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    crate::Effect::run(effect, self)
  }

  pub fn run<Value, Failure>(
    effect: impl crate::Effect<Value, Failure, LocalSurfaces>,
  ) -> Result<Value, Failure> {
    crate::Effect::run(effect, &mut LocalSurfaces)
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn connect<ConnectionService: SurfaceProvider>()
  -> impl crate::Effect<Surface, SurfaceError, ConnectionService> {
    ConnectionService::open_surface
  }

  #[doc = "Finish seat discovery and the resulting keyboard keymap on the"]
  #[doc = "background connection worker, before a layer needs to be configured."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn prepare_input() -> impl crate::Effect<(), SurfaceError, Self> {
    move |surface: &mut Self| {
      let _seat = surface
        .queue
        .roundtrip(&mut surface.bound)
        .map_err(|fault| SurfaceError::Went(io::Error::other(fault)))?;
      let _devices = surface
        .queue
        .roundtrip(&mut surface.bound)
        .map_err(|fault| SurfaceError::Went(io::Error::other(fault)))?;
      Ok(())
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn show(wanted: &Wanted) -> impl crate::Effect<(), SurfaceError, Self> {
    move |surface: &mut Self| {
      surface.show_layer(wanted)?;
      surface.finish_configure()
    }
  }

  #[doc = "Ask for the available room without mapping a buffer or recording a"]
  #[doc = "presentation. Use only on a fresh connection, before creating a role."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn layer_geometry(
    wanted: &Wanted,
  ) -> impl crate::Effect<Option<(Size<u32>, Scale)>, SurfaceError, Self> {
    move |surface: &mut Self| {
      match surface.bound.up {
        Some(_) => return Ok(None),
        None => {}
      }

      surface.show_layer(wanted)?;
      surface.bound.timing = None;
      let configured = surface.finish_configure();
      let geometry = surface
        .bound
        .logical
        .map(|size| (size, surface.bound.scale));
      let Ok(()) = surface.hide_surface();
      configured.map(|()| geometry)
    }
  }

  #[doc = "Send the initial commit so the compositor can configure the layer while"]
  #[doc = "the client prepares its contents. Call configured before drawing."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn request_layer(wanted: &Wanted) -> impl crate::Effect<(), SurfaceError, Self> {
    move |surface: &mut Self| {
      surface.show_layer(wanted)?;
      let _sent = surface.flush()?;
      Ok(())
    }
  }

  #[doc = "Configure an unmapped replacement alongside the swipe edge. Only the edge"]
  #[doc = "gets a buffer. Its replacement stays hidden until request_replacement and draw."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn show_edge(edge: &Wanted, overlay: Wanted) -> impl crate::Effect<(), SurfaceError, Self> {
    move |surface: &mut Self| {
      let Ok(()) = surface.hide_surface();
      surface.show_layer(edge)?;
      let up = surface.create_layer(&overlay, Keyboard::Declines)?;
      surface.bound.standby = Some(Standby {
        wanted: overlay,
        up,
        logical: None,
        scale: None,
      });
      surface.finish_configure()
    }
  }

  fn show_layer(&mut self, wanted: &Wanted) -> Result<(), SurfaceError> {
    match self.bound.up {
      Some(_) => return Ok(()),
      None => {}
    }

    let up = self.create_layer(wanted, wanted.keyboard)?;
    self.activate_layer(wanted, up, None)
  }

  fn create_layer(&self, wanted: &Wanted, keyboard: Keyboard) -> Result<Up, SurfaceError> {
    let shell = self
      .bound
      .shell
      .as_ref()
      .ok_or(SurfaceError::Global("zwlr_layer_shell_v1"))?;

    let hand = self.queue.handle();
    let surface = self.bound.compositor.create_surface(&hand, ());
    let viewport = self.bound.viewporter.get_viewport(&surface, &hand, ());
    let fraction = self
      .bound
      .fractions
      .as_ref()
      .map(|manager| manager.get_fractional_scale(&surface, &hand, ()));
    let Ok(among) = among(wanted.under);
    let layer =
      shell.get_layer_surface(&surface, None, among, wanted.namespace.clone(), &hand, ());
    let Ok(held) = exclusive_zone(wanted.anchor, wanted.size);
    let Ok(zone) = reserved_size(wanted.room, wanted.anchor, wanted.size);

    layer.set_size(held.width, held.height);
    layer.set_exclusive_zone(zone);
    let Ok(edges) = edges(wanted.anchor);

    layer.set_anchor(edges);
    layer.set_margin(
      wanted.margin.top,
      wanted.margin.right,
      wanted.margin.bottom,
      wanted.margin.left,
    );
    let Ok(()) = layer_keyboard(&layer, keyboard);
    surface.commit();

    Ok(Up {
      surface,
      role: Role::Layer(layer),
      viewport,
      fraction,
    })
  }

  fn activate_layer(
    &mut self,
    wanted: &Wanted,
    up: Up,
    logical: Option<Size<u32>>,
  ) -> Result<(), SurfaceError> {
    self.bound.logical = logical;
    self.bound.asked = Some(wanted.size);
    self.bound.anchor = wanted.anchor;
    self.bound.room = wanted.room;
    self.bound.up = Some(up);
    let Ok(timing) = LocalTiming::run(Frames::shown(&wanted.namespace));

    self.bound.timing = Some(timing);

    Ok(())
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn show_window(window: &Window) -> impl crate::Effect<(), SurfaceError, Self> {
    Self::show_window_sized(
      window,
      Size {
        width: 1,
        height: 1,
      },
    )
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn show_window_sized(
    window: &Window,
    size: Size<u32>,
  ) -> impl crate::Effect<(), SurfaceError, Self> {
    move |surface: &mut Self| {
      surface.show_sized_window(window, size)?;
      surface.finish_configure()
    }
  }

  #[doc = "Start the window handshake without waiting for the compositor's reply."]
  #[doc = "The surface stays unmapped until configured and drawn."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn request_window(window: &Window) -> impl crate::Effect<(), SurfaceError, Self> {
    Self::request_window_sized(
      window,
      Size {
        width: 1,
        height: 1,
      },
    )
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn request_window_sized(
    window: &Window,
    size: Size<u32>,
  ) -> impl crate::Effect<(), SurfaceError, Self> {
    move |surface: &mut Self| {
      surface.show_sized_window(window, size)?;
      let _sent = surface.flush()?;
      Ok(())
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn configured() -> impl crate::Effect<(), SurfaceError, Self> {
    Self::finish_configure
  }

  fn finish_configure(&mut self) -> Result<(), SurfaceError> {
    let _role = self
      .bound
      .up
      .as_ref()
      .ok_or(SurfaceError::Global("a surface role"))?;
    self.dispatched_until(|bound| match (bound.logical, bound.closed) {
      (None, Closure::Open) => Ready::No,
      (Some(_), Closure::Open | Closure::WindowRequested | Closure::Ended)
      | (None, Closure::WindowRequested | Closure::Ended) => Ready::Yes,
    })
  }

  fn show_sized_window(&mut self, window: &Window, size: Size<u32>) -> Result<(), SurfaceError> {
    match self.bound.up {
      Some(_) => return Ok(()),
      None => {}
    }

    let windows = match self.bound.windows.as_ref() {
      Some(windows) => windows,
      None => {
        return Err(SurfaceError::Global(
          "xdg_wm_base, which is what makes a surface a window",
        ));
      }
    };
    let hand = self.queue.handle();
    let surface = self.bound.compositor.create_surface(&hand, ());
    let viewport = self.bound.viewporter.get_viewport(&surface, &hand, ());
    let fraction = self
      .bound
      .fractions
      .as_ref()
      .map(|manager| manager.get_fractional_scale(&surface, &hand, ()));
    let framed = windows.get_xdg_surface(&surface, &hand, ());
    let toplevel = framed.get_toplevel(&hand, ());

    toplevel.set_app_id(window.app_id.clone());
    toplevel.set_title(window.title.clone());
    surface.commit();

    self.bound.logical = None;
    self.bound.asked = Some(size);
    self.bound.given = Size {
      width: 0,
      height: 0,
    };
    self.bound.up = Some(Up {
      surface,
      role: Role::Window(framed, toplevel),
      viewport,
      fraction,
    });
    let Ok(timing) = LocalTiming::run(Frames::shown(&window.app_id));

    self.bound.timing = Some(timing);

    Ok(())
  }

  fn dispatched_until(&mut self, settled: impl Fn(&Bound) -> Ready) -> Result<(), SurfaceError> {
    let dispatched = iterate(self, |this| {
      match settled(&this.bound) {
        Ready::Yes => return Ok(Step::Halt(Ok(()))),
        Ready::No => {}
      }

      Ok(match this.queue.blocking_dispatch(&mut this.bound) {
        Ok(_dispatched) => Step::Again(this),
        Err(fault) => Step::Halt(Err(SurfaceError::Went(io::Error::other(fault)))),
      })
    });

    let completed = dispatched.map_err(|fault| SurfaceError::Went(io::Error::other(fault)))?;

    completed
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn lock(namespace: &str) -> impl crate::Effect<Lock, SurfaceError, Self> {
    move |surface: &mut Self| surface.request_lock(namespace)
  }

  fn request_lock(&mut self, namespace: &str) -> Result<Lock, SurfaceError> {
    match self.bound.up {
      Some(_) => return Ok(self.bound.lock),
      None => {}
    }

    let locker = self.bound.locker.as_ref().ok_or(SurfaceError::Global(
      "ext_session_lock_manager_v1, which is what makes a lock screen a lock",
    ))?;
    let output = self.bound.output.as_ref().ok_or(SurfaceError::Global(
      "wl_output, which is the screen a lock is shown on",
    ))?;
    let hand = self.queue.handle();
    let session = locker.lock(&hand, ());
    let surface = self.bound.compositor.create_surface(&hand, ());
    let viewport = self.bound.viewporter.get_viewport(&surface, &hand, ());
    let fraction = self
      .bound
      .fractions
      .as_ref()
      .map(|manager| manager.get_fractional_scale(&surface, &hand, ()));
    let role = session.get_lock_surface(&surface, output, &hand, ());

    self.bound.logical = None;
    self.bound.asked = None;
    self.bound.lock = Lock::Waiting;
    self.bound.session = Some(session);
    self.bound.up = Some(Up {
      surface,
      role: Role::Lock(role),
      viewport,
      fraction,
    });
    let Ok(timing) = LocalTiming::run(Frames::shown(namespace));

    self.bound.timing = Some(timing);

    self.request_lock_dispatched_until()
  }

  fn request_lock_dispatched_until(&mut self) -> Result<Lock, SurfaceError> {
    self.dispatched_until(|bound| match (bound.logical, bound.lock) {
      (None, Lock::Waiting) => Ready::No,
      (Some(_), Lock::Waiting | Lock::Acquired | Lock::Denied)
      | (None, Lock::Acquired | Lock::Denied) => Ready::Yes,
    })?;

    Ok(self.bound.lock)
  }

  pub fn locked(&self) -> Result<Lock, Never> {
    Ok(self.bound.lock)
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn unlock() -> impl crate::Effect<Unlocked, SurfaceError, Self> {
    Self::release_lock
  }

  fn release_lock(&mut self) -> Result<Unlocked, SurfaceError> {
    match self.bound.lock {
      Lock::Acquired => {}
      Lock::Waiting | Lock::Denied => return Ok(Unlocked::NotYet),
    }

    let session = match self.bound.session.take() {
      Some(session) => session,
      None => return Ok(Unlocked::NotYet),
    };

    session.unlock_and_destroy();
    let Ok(()) = self.hide_surface();

    self.bound.lock = Lock::Waiting;
    self
      .queue
      .roundtrip(&mut self.bound)
      .map_err(|fault| SurfaceError::Went(io::Error::other(fault)))?;

    Ok(Unlocked::Yes)
  }

  pub fn resize(&mut self, size: Size<u32>) -> Result<(), Never> {
    let up = match self.bound.up.as_ref() {
      Some(up) => up,
      None => return Ok(()),
    };

    let layer = match &up.role {
      Role::Layer(layer) => layer,
      Role::Lock(_) | Role::Window(_, _) => return Ok(()),
    };

    match self.bound.asked.map(|asked| asked.cmp(&size)) {
      Some(Ordering::Equal) => return Ok(()),
      Some(Ordering::Less | Ordering::Greater) | None => {}
    }

    let Ok(held) = exclusive_zone(self.bound.anchor, size);

    layer.set_size(held.width, held.height);
    up.surface.commit();
    let _closed_if_the_flush_failed = self.flush();

    self.bound.asked = Some(size);

    Ok(())
  }

  fn room_size(&self) -> Result<Size<u32>, Never> {
    Ok(match self.bound.logical {
      Some(logical) => logical,
      None => Size {
        width: 1,
        height: 1,
      },
    })
  }

  pub fn room(&mut self, room: Room) -> Result<(), Never> {
    match (self.bound.room, room) {
      (Room::Reserves, Room::Reserves)
      | (Room::Over, Room::Over)
      | (Room::Around, Room::Around) => return Ok(()),
      (Room::Reserves, Room::Over | Room::Around)
      | (Room::Over, Room::Reserves | Room::Around)
      | (Room::Around, Room::Reserves | Room::Over) => {}
    }

    self.bound.room = room;
    let Ok(asked) = self.room_size();
    let (surface, layer) = match &self.bound.up {
      Some(Up {
        surface,
        role: Role::Layer(layer),
        ..
      }) => (surface, layer),
      Some(Up {
        role: Role::Lock(_) | Role::Window(_, _),
        ..
      })
      | None => return Ok(()),
    };
    let Ok(zone) = reserved_size(room, self.bound.anchor, asked);
    let anything = Size {
      width: 0,
      height: 0,
    };

    layer.set_exclusive_zone(zone);
    layer.set_size(anything.width, anything.height);
    surface.commit();
    self.bound.asked = Some(anything);
    self.bound.logical = None;
    let _closed_if_the_flush_failed = self.flush();

    Ok(())
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn hide() -> impl crate::Effect<(), Never, Self> {
    Self::hide_surface
  }

  #[doc = "Promote a matching standby layer or begin a fresh layer handshake."]
  #[doc = "A configured standby retires its edge in the first drawing flush."]
  #[doc = "Run configured before drawing the replacement."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn request_replacement(wanted: &Wanted) -> impl crate::Effect<(), SurfaceError, Self> {
    move |surface: &mut Self| surface.dismiss(Some(wanted))
  }

  fn hide_surface(&mut self) -> Result<(), Never> {
    match self.dismiss(None) {
      Ok(()) => {}
      Err(fault) => {
        console_core_logging::warn!("console-wayland: flushing before dismissal: {fault}")
      }
    }

    Ok(())
  }

  #[doc = "Queue child and parent destruction together before releasing their frame buffers."]
  fn dismiss(&mut self, replacement: Option<&Wanted>) -> Result<(), SurfaceError> {
    let Ok(()) = self.bound.cancel_drawing();
    let region_frames = self.bound.region.take().map(|mut region| {
      let frames = (
        region.shown.take(),
        std::mem::take(&mut region.spare),
        std::mem::take(&mut region.retained),
      );
      drop(region);
      frames
    });
    let Ok(()) = self.bound.keys.repeat.stop();
    self.bound.animation = None;
    self.bound.pointer_events.clear();
    self.bound.pointer_pressed = None;
    self.bound.fingers = Fingers::default();
    let Ok(()) = self.bound.pointer_left();

    let Ok(()) = self.dismiss_text_input();

    let up = match self.bound.up.take() {
      Some(up) => up,
      None => return self.replace_hidden_layer(replacement),
    };

    let Ok(()) = up.destroy();
    let Ok(previous) = self.reset_layer_focus();
    let requested = self.replace_destroyed_layer(replacement);

    let dismissal = match self.bound.logical {
      Some(_) => Dismissal::Deferred(previous),
      None => Dismissal::Flushing(previous, self.flush()),
    };

    drop(region_frames);
    self.bound.shown = None;
    self.bound.spare = Vec::new();
    self.bound.scratch = PaintScratch::default();
    self.bound.retained = Retained::default();
    self.bound.retained_geometry = None;
    self.complete_dismissal(dismissal)?;

    requested
  }

  fn replace_hidden_layer(&mut self, replacement: Option<&Wanted>) -> Result<(), SurfaceError> {
    match replacement {
      Some(wanted) => self.perform(Self::request_layer(wanted)),
      None => Ok(()),
    }
  }

  fn replace_destroyed_layer(
    &mut self,
    replacement: Option<&Wanted>,
  ) -> Result<(), SurfaceError> {
    let Ok(prepared) = self.take_matching_standby(replacement);

    match (prepared, replacement) {
      (Some(standby), _) => {
        let Ok(()) = self.configure_standby(&standby);

        self.activate_layer(&standby.wanted, standby.up, standby.logical)
      }
      (None, Some(wanted)) => self.show_layer(wanted),
      (None, None) => Ok(()),
    }
  }

  fn complete_dismissal(&mut self, operation: Dismissal) -> Result<(), SurfaceError> {
    match operation {
      Dismissal::Flushing(previous, result) => {
        let _released_buffers = self.flush();
        let sent = result?;
        let Ok(()) = finish_dismissal(previous, sent);
      }
      Dismissal::Deferred(previous) => self.bound.deferred_dismissal = previous,
    }

    Ok(())
  }

  fn dismiss_text_input(&mut self) -> Result<(), Never> {
    match self.bound.text_input.as_mut() {
      Some(input) => {
        let Ok(()) = input.focus(TextFocus::Left);
      }
      None => {}
    }

    match self.bound.shortcut_capture.take() {
      Some(capture) => capture.inhibitor.destroy(),
      None => {}
    }

    Ok(())
  }

  fn reset_layer_focus(&mut self) -> Result<Option<Frames>, Never> {
    self.bound.closed = match self.bound.closed {
      Closure::WindowRequested => Closure::Open,
      Closure::Open | Closure::Ended => self.bound.closed,
    };
    self.bound.focus = KeyboardFocus::Elsewhere;
    self.bound.keyboard_events.clear();
    self.bound.key_pressed = None;
    self.bound.logical = None;
    self.bound.asked = None;
    Ok(self.bound.timing.take())
  }

  fn take_matching_standby(
    &mut self,
    replacement: Option<&Wanted>,
  ) -> Result<Option<Standby>, Never> {
    Ok(match self.bound.standby.take() {
      Some(standby) => match Same::from(replacement == Some(&standby.wanted)) {
        Same::Yes => Some(standby),
        Same::No => {
          let Ok(()) = standby.up.destroy();
          None
        }
      },
      None => None,
    })
  }

  fn configure_standby(&mut self, standby: &Standby) -> Result<(), Never> {
    match &standby.up.role {
      Role::Layer(layer) => {
        let Ok(()) = layer_keyboard(layer, standby.wanted.keyboard);
      }
      Role::Lock(_) | Role::Window(_, _) => {}
    }

    match standby.scale {
      Some(scale) => self.bound.scale = scale,
      None => {}
    }

    Ok(())
  }

  pub fn logical(&self) -> Result<Option<Size<u32>>, Never> {
    Ok(self.bound.logical)
  }

  pub fn scale(&self) -> Result<Scale, Never> {
    Ok(self.bound.scale)
  }

  pub fn closed(&self) -> Result<Closed, Never> {
    Ok(match self.bound.closed {
      Closure::Open => Closed::No,
      Closure::WindowRequested | Closure::Ended => Closed::Yes,
    })
  }

  #[doc = "Consume an xdg-toplevel close request so the application can check for unsaved edits."]
  pub fn take_window_close_request(&mut self) -> Result<WindowCloseRequest, Never> {
    Ok(match self.bound.closed {
      Closure::WindowRequested => {
        self.bound.closed = Closure::Open;
        WindowCloseRequest::Pending
      }
      Closure::Open | Closure::Ended => WindowCloseRequest::Absent,
    })
  }

  pub fn keyboard_events(&mut self) -> Result<Vec<KeyboardEvent>, Never> {
    let Ok(presses) = self.physical_key_presses();
    Ok(
      presses
        .into_iter()
        .map(|press| KeyboardEvent::Down {
          key: press.translated.key,
        })
        .collect(),
    )
  }

  pub fn capture_seat_events(&mut self) -> Result<RelativePointerSupport, Never> {
    let _events = self.bound.seat_events.get_or_insert_with(Vec::new);

    match self.bound.pointer.relative {
      Some(_) => return Ok(RelativePointerSupport::Available),
      None => {}
    }

    let hand = self.queue.handle();
    let Ok(capture) = pointer_capture::Capture::listen(&self.globals, &hand);
    self.bound.pointer.capture = capture;
    let manager = match self
      .globals
      .bind::<zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1, _, _>(
        &hand,
        1..=1,
        (),
      ) {
      Ok(manager) => manager,
      Err(BindError::NotPresent | BindError::UnsupportedVersion) => {
        return Ok(RelativePointerSupport::Unavailable);
      }
    };
    let device = self
      .bound
      .pointer
      .proxy
      .as_ref()
      .map(|pointer| manager.get_relative_pointer(pointer, &hand, ()));
    self.bound.pointer.relative = Some(RelativePointer { manager, device });

    Ok(RelativePointerSupport::Available)
  }

  pub fn pointer_capture(&mut self, capture: PointerCapture) -> Result<(), Never> {
    match (
      self.bound.pointer.capture.as_mut(),
      self.bound.up.as_ref(),
      self.bound.pointer.proxy.as_ref(),
    ) {
      (Some(controller), Some(up), Some(pointer)) => {
        controller.update(capture, &up.surface, pointer, &self.queue.handle())
      }
      (Some(controller), _, _) => {
        let Ok(_release) = controller.release();

        Ok(())
      }
      (None, _, _) => Ok(()),
    }
  }

  pub fn seat_events(&mut self) -> Result<impl Iterator<Item = SeatEvent> + '_, Never> {
    Ok(
      self
        .bound
        .seat_events
        .iter_mut()
        .flat_map(|events| events.drain(..)),
    )
  }

  pub fn set_text_input(&mut self, state: Option<TextInputState>) -> Result<(), Never> {
    match self.bound.text_input.as_mut() {
      Some(input) => input.set(state),
      None => Ok(()),
    }
  }

  pub fn text_input_changes(&mut self) -> Result<Vec<TextInputChange>, Never> {
    let changes = match self.bound.text_input.as_mut() {
      Some(input) => {
        let Ok(received) = input.take();
        received
      }
      None => Vec::new(),
    };

    match changes.as_slice() {
      [] => {}
      [_, ..] => {
        let Ok(()) = self.handled_input(None);
      }
    }

    Ok(changes)
  }

  pub fn key_presses(&mut self) -> Result<Vec<KeyPress>, Never> {
    let Ok(presses) = self.physical_key_presses();

    Ok(presses.into_iter().map(|press| press.translated).collect())
  }

  pub fn physical_key_presses(&mut self) -> Result<Vec<PhysicalKeyPress>, Never> {
    let presses = std::mem::take(&mut self.bound.keyboard_events);

    match presses.as_slice() {
      [] => {}
      [_, ..] => {
        let received = self.bound.key_pressed.take();
        let Ok(()) = self.handled_input(received);
      }
    }

    Ok(presses)
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn capture_shortcuts() -> impl crate::Effect<(), SurfaceError, Self> {
    move |presentation: &mut Self| {
      match presentation.bound.shortcut_capture {
        Some(_) => return Ok(()),
        None => {}
      }

      let up = presentation.bound.up.as_ref().ok_or(SurfaceError::Global(
        "a surface for keyboard shortcut capture",
      ))?;
      let seat = presentation
        .bound
        .seat
        .as_ref()
        .ok_or(SurfaceError::Global("a keyboard seat"))?;
      let hand = presentation.queue.handle();
      let manager = presentation
        .globals
        .bind::<zwp_keyboard_shortcuts_inhibit_manager_v1::ZwpKeyboardShortcutsInhibitManagerV1, _, _>(
          &hand, 1..=1, (),
        )
        .map_err(|_| SurfaceError::Global("zwp_keyboard_shortcuts_inhibit_manager_v1"))?;
      let inhibitor = manager.inhibit_shortcuts(&up.surface, seat, &hand, ());

      manager.destroy();
      let Ok(()) = presentation.bound.keys.repeat.stop();
      presentation.bound.shortcut_capture = Some(ShortcutCapture {
        inhibitor,
        inhibition: Inhibition::Inactive,
        presses: Vec::new(),
      });

      Ok(())
    }
  }

  pub fn shortcut_presses(&mut self) -> Result<Vec<ShortcutPress>, Never> {
    Ok(match self.bound.shortcut_capture.as_mut() {
      Some(capture) => std::mem::take(&mut capture.presses),
      None => Vec::new(),
    })
  }

  pub fn set_window_title(&self, title: &str) -> Result<(), Never> {
    match self.bound.up.as_ref().map(|up| &up.role) {
      Some(Role::Window(_, toplevel)) => toplevel.set_title(title.to_owned()),
      Some(Role::Layer(_) | Role::Lock(_)) | None => {}
    }

    Ok(())
  }

  pub fn move_window(&mut self) -> Result<(), Never> {
    let pressed = self
      .bound
      .pointer
      .focus
      .as_mut()
      .and_then(|focus| focus.pressed.take());

    match (
      self.bound.up.as_ref().map(|up| &up.role),
      &self.bound.seat,
      pressed,
    ) {
      (Some(Role::Window(_, toplevel)), Some(seat), Some(serial)) => toplevel._move(seat, serial),
      (None | Some(Role::Layer(_) | Role::Lock(_)), _, _)
      | (Some(Role::Window(_, _)), None, _)
      | (Some(Role::Window(_, _)), Some(_), None) => {}
    }

    Ok(())
  }

  pub fn keyboard_focus(&self) -> Result<KeyboardFocus, Never> {
    Ok(self.bound.focus)
  }

  pub fn pointer_position(&self) -> Result<Option<Point<f64>>, Never> {
    Ok(
      self
        .bound
        .pointer
        .focus
        .as_ref()
        .map(|focus| Point::from(focus.at)),
    )
  }

  pub fn pointer_pixel(&self) -> Result<Option<Point<i32>>, Never> {
    let Ok(position) = self.pointer_position();

    Ok(position.map(|point| {
      let Ok(pixel) = point.map(|coordinate| {
        let Ok(whole) = console_core_number_conversion::toward_zero_i32(coordinate.floor());
        whole
      });

      pixel
    }))
  }

  pub fn set_pointer_cursor(&mut self, cursor: PointerCursor) -> Result<(), Never> {
    let pointer = &mut self.bound.pointer;
    let (device, focus) = match pointer.shape.as_ref().zip(pointer.focus.as_mut()) {
      Some(active) => active,
      None => return Ok(()),
    };

    match (focus.cursor, cursor) {
      (PointerCursor::Default, PointerCursor::Default)
      | (PointerCursor::Hand, PointerCursor::Hand)
      | (PointerCursor::Text, PointerCursor::Text) => return Ok(()),
      (PointerCursor::Default, PointerCursor::Hand | PointerCursor::Text)
      | (PointerCursor::Hand, PointerCursor::Default | PointerCursor::Text)
      | (PointerCursor::Text, PointerCursor::Default | PointerCursor::Hand) => {}
    }

    let Ok(shape) = Self::cursor_shape(cursor);
    device.set_shape(focus.serial, shape);
    focus.cursor = cursor;
    let _closed_if_the_flush_failed = self.flush();

    Ok(())
  }

  fn cursor_shape(cursor: PointerCursor) -> Result<wp_cursor_shape_device_v1::Shape, Never> {
    Ok(match cursor {
      PointerCursor::Default => wp_cursor_shape_device_v1::Shape::Default,
      PointerCursor::Hand => wp_cursor_shape_device_v1::Shape::Pointer,
      PointerCursor::Text => wp_cursor_shape_device_v1::Shape::Text,
    })
  }

  pub fn pointer_events(&mut self) -> Result<Vec<PointerEvent>, Never> {
    let events = std::mem::take(&mut self.bound.pointer_events);

    for event in &events {
      match event {
        PointerEvent::Down { .. }
        | PointerEvent::Up
        | PointerEvent::Scrolled { .. }
        | PointerEvent::Pinched { .. } => {
          let received = self.bound.pointer_pressed.take();
          let Ok(()) = self.handled_input(received);
          break;
        }
        PointerEvent::Moved { .. } | PointerEvent::Cancelled | PointerEvent::Left => {}
      }
    }

    Ok(events)
  }

  pub fn accept_context_presses(&mut self) -> Result<(), Never> {
    let _pending = self.bound.context_presses.get_or_insert_with(Vec::new);
    Ok(())
  }

  pub fn context_presses(&mut self) -> Result<Vec<(f64, f64)>, Never> {
    Ok(
      self
        .bound
        .context_presses
        .as_mut()
        .map_or_else(Vec::new, std::mem::take),
    )
  }

  #[doc = "Begin a turn received over an application channel such as Home's controller socket."]
  pub fn external_input(&mut self) -> Result<(), Never> {
    self.handled_input(None)
  }

  #[doc = "Earliest input observed for the current uncommitted turn, on CLOCK_MONOTONIC."]
  pub fn pending_input(&self) -> Result<Option<Duration>, Never> {
    match self.bound.timing.as_ref() {
      Some(timing) => timing.pending_input(),
      None => Ok(None),
    }
  }

  pub fn opening_from(&mut self, launch: console_response_times::Launch) -> Result<(), Never> {
    match self.bound.timing.as_mut() {
      Some(timing) => timing.opening(launch),
      None => Ok(()),
    }
  }

  pub fn targets_ready(&mut self) -> Result<(), Never> {
    match self.bound.timing.as_mut() {
      Some(timing) => LocalTiming::run(timing.targets_ready()),
      None => Ok(()),
    }
  }

  fn handled_input(&mut self, received: Option<Duration>) -> Result<(), Never> {
    match self.bound.timing.as_mut() {
      Some(timing) => {
        match received {
          Some(at) => {
            let Ok(()) = timing.received_at(at);
          }
          None => {}
        }

        let Ok(()) = LocalTiming::run(timing.handled_input());
      }
      ::core::option::Option::None => {}
    }

    Ok(())
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn draw(
    paint: impl FnOnce(&mut [u8], Size<u32>, Scale) -> Result<(), Never>,
  ) -> impl crate::Effect<(), SurfaceError, Self> {
    move |presentation: &mut Self| {
      presentation.perform(Self::draw_with(&mut (), |(), pixels, device, scale| {
        paint(pixels, device, scale)
      }))
    }
  }

  #[doc = "Paint a whole frame from transparent pixels in the surface's reusable workspace."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn redraw(
    paint: impl FnOnce(&mut [u8], Size<u32>, Scale) -> Result<(), Never>,
  ) -> impl crate::Effect<(), SurfaceError, Self> {
    move |presentation: &mut Self| {
      presentation.draw_from(PaintStart::Blank, &mut (), |(), pixels, device, scale| {
        paint(pixels, device, scale)
      })
    }
  }

  #[doc = "Replace the retained pixels for the entire surface and display them."]
  #[doc = "The painter is responsible for writing the entire frame."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn replace(
    finished: Option<DrawingSender>,
    paint: impl FnOnce(&mut [u8], Size<u32>, Scale) -> Result<(), Never>,
  ) -> impl crate::Effect<(), SurfaceError, Self> {
    move |surface: &mut Self| match finished {
      Some(report) => {
        let mut dependency = ();

        surface.draw_notifying_from(
          PaintStart::Overwrite,
          report,
          &mut dependency,
          |(), pixels, device, scale| paint(pixels, device, scale),
        )
      }
      None => surface.draw_from(
        PaintStart::Overwrite,
        &mut (),
        |(), pixels, device, scale| paint(pixels, device, scale),
      ),
    }
  }

  #[doc = "Replace the retained pixels using an explicitly supplied drawing dependency."]
  #[doc = "The painter is responsible for writing the entire frame."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn replace_with<'surface, 'drawing, Dependency>(
    finished: Option<DrawingSender>,
    paint: impl FnOnce(&mut Dependency, &mut [u8], Size<u32>, Scale) -> Result<(), Never>,
  ) -> impl crate::Effect<(), SurfaceError, (&'surface mut Self, &'drawing mut Dependency)> {
    move |(surface, dependency): &mut (&mut Self, &mut Dependency)| match finished {
      Some(report) => {
        surface.draw_notifying_from(PaintStart::Overwrite, report, *dependency, paint)
      }
      None => surface.draw_from(PaintStart::Overwrite, *dependency, paint),
    }
  }

  pub fn animation_frame(&self) -> Result<AnimationFrame, Never> {
    Ok(
      self
        .bound
        .animation
        .as_ref()
        .map_or(AnimationFrame::Ready, |_| AnimationFrame::Waiting),
    )
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn pace_animation() -> impl crate::Effect<(), SurfaceError, Self> {
    move |presentation: &mut Self| {
      match (&presentation.bound.up, &presentation.bound.animation) {
        (Some(up), None) => {
          let callback = up
            .surface
            .frame(&presentation.queue.handle(), AnimationCallback);
          presentation.bound.animation = Some(callback);
          up.surface.commit();
          let _flushed = presentation.flush()?;
        }
        (None, _) | (_, Some(_)) => {}
      }

      Ok(())
    }
  }

  #[must_use]
  pub fn layer_support(&self) -> Result<LayerSupport, Never> {
    Ok(
      self
        .bound
        .subcompositor
        .as_ref()
        .map_or(LayerSupport::Unavailable, |_| LayerSupport::Available),
    )
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn clear_layer() -> impl crate::Effect<(), Never, Self> {
    move |presentation: &mut Self| {
      match presentation.bound.region.take() {
        Some(region) => {
          drop(region);

          match presentation.flush() {
            Ok(_sent_or_pending) => {}
            Err(fault) => {
              console_core_logging::warn!("could not clear a Wayland surface layer: {fault}")
            }
          }
        }
        None => {}
      }

      Ok(())
    }
  }

  #[doc = "Unmap the child in the same commit as a complete replacement frame."]
  #[doc = "Keep the role and reusable buffers for the next gesture. The painter writes every pixel."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn replace_without_layer(
    paint: impl FnOnce(&mut [u8], Size<u32>, Scale) -> Result<(), Never>,
  ) -> impl crate::Effect<(), SurfaceError, Self> {
    move |surface: &mut Self| {
      match surface.bound.region.as_mut() {
        Some(layer) => match layer.shown.take() {
          Some(previous) => {
            layer.role.set_sync();
            layer.surface.attach(None, 0, 0);
            layer.surface.commit();
            layer.at = None;
            layer.retained_geometry = None;
            layer
              .spare
              .extend(Some(previous).reject(|frame| frame.reuse != Reuse::Writable));
          }
          None => {}
        },
        None => {}
      }

      surface.perform(Self::replace(None, paint))
    }
  }

  #[doc = "Lift a child and repaint the retained background in one parent commit."]
  #[doc = "Use replace_without_layer on NotYet to fall back to a flat frame."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn draw_layer_on_retained_with<'surface, 'drawing, Dependency>(
    part: Part,
    paint: impl FnOnce(&mut [u8], Size<u32>, Scale) -> Result<(), Never>,
    update: impl FnOnce(&mut Retained, Size<u32>, &mut Dependency) -> io::Result<()>,
  ) -> impl crate::Effect<Visible, SurfaceError, (&'surface mut Self, &'drawing mut Dependency)>
  {
    move |(surface, dependency): &mut (&mut Self, &mut Dependency)| {
      let drawn = surface.draw_region_with(
        part,
        RegionPixels::Paint(PaintStart::Blank),
        &mut (),
        |(), pixels, device, scale| paint(pixels, device, scale),
      )?;
      let child = match drawn {
        Some(child) => child,
        None => return Ok(Visible::NotYet),
      };

      surface.draw_retained_using(FramePacing::Independent, Some(child), *dependency, update)
    }
  }

  #[doc = "Move the existing child without attaching another buffer. Update the parent in the same commit."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn move_layer_with<'surface, 'drawing, Dependency>(
    part: Part,
    update: impl FnOnce(&mut Retained, Size<u32>, &mut Dependency) -> io::Result<()>,
  ) -> impl crate::Effect<Visible, SurfaceError, (&'surface mut Self, &'drawing mut Dependency)>
  {
    move |(surface, dependency): &mut (&mut Self, &mut Dependency)| {
      let (up, logical, layer) = match (
        surface.bound.up.as_ref(),
        surface.bound.logical,
        surface.bound.region.as_mut(),
      ) {
        (Some(up), Some(size), Some(layer)) => (up, size, layer),
        (None, _, _) | (_, None, _) | (_, _, None) => return Ok(Visible::NotYet),
      };
      let Ok(fit) = region::fit(logical, part);
      let Ok(device) = surface.bound.scale.device(part.size);

      match (
        fit,
        layer.shown.as_ref().reject(|frame| frame.size != device),
      ) {
        (Fit::Inside, Some(_)) => {}
        (Fit::Outside, _) | (_, None) => return Ok(Visible::NotYet),
      }

      let Ok(position) = layer.position(part.at, ChildPixels::Retained);
      let child = RegionUpdate {
        parent: up.surface.clone(),
        position,
      };

      surface.draw_retained_using(FramePacing::Independent, Some(child), *dependency, update)
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn draw_layer(
    part: Part,
    paint: impl FnOnce(&mut [u8], Size<u32>, Scale) -> Result<(), Never>,
  ) -> impl crate::Effect<Visible, SurfaceError, Self> {
    move |presentation: &mut Self| {
      presentation.perform(Self::draw_layer_with(
        part,
        &mut (),
        |(), pixels, device, scale| paint(pixels, device, scale),
      ))
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn draw_layer_with<State>(
    part: Part,
    state: &mut State,
    paint: impl FnOnce(&mut State, &mut [u8], Size<u32>, Scale) -> Result<(), Never>,
  ) -> impl crate::Effect<Visible, SurfaceError, Self> {
    move |presentation: &mut Self| {
      let drawn = presentation.draw_region_with(
        part,
        RegionPixels::Paint(PaintStart::Previous),
        state,
        paint,
      )?;
      presentation.commit_region(drawn)
    }
  }

  #[doc = "Present a packed device-pixel tile in a reusable child buffer."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn draw_packed_layer(
    part: Part,
    patch: &Patch,
  ) -> impl crate::Effect<Visible, SurfaceError, Self> {
    move |presentation: &mut Self| {
      let drawn = presentation.draw_region_with(
        part,
        RegionPixels::Packed(patch),
        &mut (),
        |(), _, _, _| Ok(()),
      )?;
      presentation.commit_region(drawn)
    }
  }

  fn commit_region(&mut self, drawn: Option<RegionUpdate>) -> Result<Visible, SurfaceError> {
    let update = match drawn {
      Some(update) => update,
      None => return Ok(Visible::NotYet),
    };
    let Ok(()) = update.position.commit(&update.parent);
    let _flushed = self.flush()?;

    Ok(Visible::Yes)
  }

  #[doc = "Present a region and its transparent input backdrop in one flush."]
  #[doc = "A region that cannot be drawn leaves the presentation request untouched."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn draw_layer_on_backdrop(
    part: Part,
    finished: &mut Option<DrawingSender>,
    paint: impl FnOnce(&mut [u8], Size<u32>, Scale) -> Result<(), Never>,
  ) -> impl crate::Effect<Visible, SurfaceError, Self> {
    Self::paint_layer_on_backdrop(part, finished, PaintStart::Previous, paint)
  }

  #[doc = "Replace every pixel of a child region and present it with its input backdrop."]
  #[doc = "The painter is responsible for writing the entire region."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn replace_layer_on_backdrop(
    part: Part,
    finished: &mut Option<DrawingSender>,
    paint: impl FnOnce(&mut [u8], Size<u32>, Scale) -> Result<(), Never>,
  ) -> impl crate::Effect<Visible, SurfaceError, Self> {
    Self::paint_layer_on_backdrop(part, finished, PaintStart::Overwrite, paint)
  }

  #[doc = "Replace a child region using an explicitly supplied drawing dependency."]
  #[doc = "The painter is responsible for writing every pixel of the region."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn replace_layer_on_backdrop_with<'surface, 'drawing, Dependency>(
    part: Part,
    finished: &mut Option<DrawingSender>,
    paint: impl FnOnce(&mut Dependency, &mut [u8], Size<u32>, Scale) -> Result<(), Never>,
  ) -> impl crate::Effect<Visible, SurfaceError, (&'surface mut Self, &'drawing mut Dependency)>
  {
    move |(presentation, dependency): &mut (&mut Self, &mut Dependency)| {
      let drawn = presentation.draw_region_with(
        part,
        RegionPixels::Paint(PaintStart::Overwrite),
        *dependency,
        paint,
      )?;
      presentation.commit_backdrop(drawn, finished)
    }
  }

  #[doc = "Repaint a device-pixel area of a child layer previously drawn with replace_layer_on_backdrop."]
  #[doc = "The painter receives the full layer and confines writes to the area."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn draw_layer_over(
    part: Part,
    area: Area,
    paint: impl FnOnce(&mut [u8]) -> Result<(), Never>,
  ) -> impl crate::Effect<Visible, SurfaceError, Self> {
    move |presentation: &mut Self| {
      let drawn = presentation.draw_region_with(
        part,
        RegionPixels::Damage(Areas::One(area)),
        &mut (),
        |(), pixels, _, _| paint(pixels),
      )?;
      presentation.commit_region(drawn)
    }
  }

  #[doc = "Repaint a device-pixel area of a child layer with an explicit drawing dependency."]
  #[doc = "The painter receives the full layer and confines writes to the area."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn draw_layer_over_with<'surface, 'drawing, Dependency>(
    part: Part,
    area: impl Into<Areas>,
    paint: impl FnOnce(&mut Dependency, &mut [u8]) -> Result<(), Never>,
  ) -> impl crate::Effect<Visible, SurfaceError, (&'surface mut Self, &'drawing mut Dependency)>
  {
    let areas = Into::<Areas>::into(area);
    move |(presentation, dependency): &mut (&mut Self, &mut Dependency)| {
      let drawn = presentation.draw_region_with(
        part,
        RegionPixels::Damage(areas),
        *dependency,
        |dependency_2, pixels, _, _| paint(dependency_2, pixels),
      )?;
      presentation.commit_region(drawn)
    }
  }

  fn paint_layer_on_backdrop(
    part: Part,
    finished: &mut Option<DrawingSender>,
    start: PaintStart,
    paint: impl FnOnce(&mut [u8], Size<u32>, Scale) -> Result<(), Never>,
  ) -> impl crate::Effect<Visible, SurfaceError, Self> {
    move |presentation: &mut Self| {
      let drawn = presentation.draw_region_with(
        part,
        RegionPixels::Paint(start),
        &mut (),
        |(), pixels, size, scale| paint(pixels, size, scale),
      )?;
      presentation.commit_backdrop(drawn, finished)
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn draw_prepared_layer<State>(
    part: Part,
    finished: &mut Option<DrawingSender>,
    (prepared, state): (&mut Option<PreparedFrame>, &mut State),
    paint: impl FnOnce(&mut State, &mut [u8], Size<u32>, Scale) -> Result<(), Never>,
  ) -> impl crate::Effect<Visible, SurfaceError, Self> {
    move |presentation: &mut Self| {
      let drawn =
        presentation.draw_region_with(part, RegionPixels::Prepare(prepared), state, paint)?;
      presentation.commit_backdrop(drawn, finished)
    }
  }

  fn commit_backdrop(
    &mut self,
    drawn: Option<RegionUpdate>,
    finished: &mut Option<DrawingSender>,
  ) -> Result<Visible, SurfaceError> {
    let update = match drawn {
      Some(update) => update,
      None => return Ok(Visible::NotYet),
    };

    self.prepare_backdrop(finished.take())?;
    update.parent.commit();
    let Ok(()) = update.position.desync();
    let _flushed = self.flush()?;

    Ok(Visible::Yes)
  }

  fn draw_region_with<State>(
    &mut self,
    part: Part,
    source: RegionPixels<'_>,
    state: &mut State,
    paint: impl FnOnce(&mut State, &mut [u8], Size<u32>, Scale) -> Result<(), Never>,
  ) -> Result<Option<RegionUpdate>, SurfaceError> {
    let (manager, up, logical) = match (
      self.bound.subcompositor.as_ref(),
      self.bound.up.as_ref(),
      self.bound.logical,
    ) {
      (Some(manager), Some(up), Some(logical)) => (manager, up, logical),
      (None, _, _) | (_, None, _) | (_, _, None) => return Ok(None),
    };
    let Ok(fit) = region::fit(logical, part);

    match fit {
      Fit::Inside => {}
      Fit::Outside => return Ok(None),
    }

    let hand = self.queue.handle();
    let scale = self.bound.scale;
    let Ok(device) = scale.device(part.size);
    let Ok(painting) = start_painting(self.bound.timing.as_ref());
    let parent = up.surface.clone();
    let layer = self.bound.region.get_or_insert_with(|| {
      let Ok(layer) = RegionLayer::create(
        &self.bound.compositor,
        manager,
        &self.bound.viewporter,
        &parent,
        &hand,
      );
      layer
    });
    let target = RegionTarget {
      layer,
      scratch: &mut self.bound.scratch,
      shm: &self.bound.shm,
      hand: &hand,
      part,
      device,
      scale,
    };
    let painted = target.render(source, state, paint)?;
    self.present_region(painted, (part, device), (parent, &hand), painting)
  }

  fn present_region(
    &mut self,
    painted: Option<RegionFrame>,
    (part, device): (Part, Size<u32>),
    (parent, hand): (wl_surface::WlSurface, &QueueHandle<Bound>),
    painting: Option<console_response_times::frames::Painting>,
  ) -> Result<Option<RegionUpdate>, SurfaceError> {
    let layer = match self.bound.region.as_mut() {
      Some(layer) => layer,
      None => return Ok(None),
    };
    let update = match painted {
      Some(update) => update,
      None => return Ok(None),
    };
    let Ok((child, position, held)) = Self::attach_region(layer, update, part, device);
    let Ok(()) = record_frame(Timing {
      bound: &mut self.bound,
      painting,
      held,
      hand,
      region: Some(&child),
    });
    child.commit();

    Ok(Some(RegionUpdate { parent, position }))
  }

  fn attach_region(
    layer: &mut RegionLayer,
    RegionFrame {
      mut frame,
      revision,
      damage,
    }: RegionFrame,
    part: Part,
    device: Size<u32>,
  ) -> Result<(wl_surface::WlSurface, RegionPosition, Buffer), Never> {
    let Ok(buffer) = frame.storage.buffer();
    let Ok(across) = fitted::<u32, i32>(part.size.width);
    let Ok(down) = fitted::<u32, i32>(part.size.height);
    let Ok(position) = layer.position(part.at, ChildPixels::New);

    layer.surface.attach(Some(buffer), 0, 0);
    layer.viewport.set_destination(across, down);
    let Ok(()) = damage_buffer(&layer.surface, device, damage);
    let Ok(held) = frame.ownership.held();
    let Ok(()) = frame.ownership.request(BufferEvent::Submit(revision));

    match Equality::from(revision == BufferRevision::default()) {
      Equality::Equal => layer.retained_geometry = None,
      Equality::Unequal => {}
    }

    let previous = layer.shown.replace(frame);
    layer
      .spare
      .extend(previous.reject(|former| former.reuse != Reuse::Writable));
    Ok((layer.surface.clone(), position, held))
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn draw_notifying(
    finished: DrawingSender,
    paint: impl FnOnce(&mut [u8], Size<u32>, Scale) -> Result<(), Never>,
  ) -> impl crate::Effect<(), SurfaceError, Self> {
    move |presentation: &mut Self| {
      let mut dependency = ();

      presentation.draw_notifying_from(
        PaintStart::Previous,
        finished,
        &mut dependency,
        |(), pixels, device, scale| paint(pixels, device, scale),
      )
    }
  }

  #[doc = "Paint a whole frame from transparent pixels and report its presentation."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn redraw_notifying(
    finished: DrawingSender,
    paint: impl FnOnce(&mut [u8], Size<u32>, Scale) -> Result<(), Never>,
  ) -> impl crate::Effect<(), SurfaceError, Self> {
    move |presentation: &mut Self| {
      let mut dependency = ();

      presentation.draw_notifying_from(
        PaintStart::Blank,
        finished,
        &mut dependency,
        |(), pixels, device, scale| paint(pixels, device, scale),
      )
    }
  }

  fn draw_notifying_from<Dependency>(
    &mut self,
    start: PaintStart,
    finished: DrawingSender,
    dependency: &mut Dependency,
    paint: impl FnOnce(&mut Dependency, &mut [u8], Size<u32>, Scale) -> Result<(), Never>,
  ) -> Result<(), SurfaceError> {
    self.track_drawing(finished)?;

    match self.draw_from(start, dependency, paint) {
      Ok(()) => Ok(()),
      Err(fault) => {
        self.bound.drawing = None;

        Err(fault)
      }
    }
  }

  pub fn presentation_feedback(&self) -> Result<PresentationFeedback, Never> {
    Ok(match self.bound.presentation {
      Some(_) => PresentationFeedback::Available,
      None => PresentationFeedback::Unavailable,
    })
  }

  pub fn drawing_status(&self) -> Result<DrawingStatus, Never> {
    PendingDrawing::status(self.bound.drawing.as_ref())
  }

  fn track_drawing(&mut self, finished: DrawingSender) -> Result<(), SurfaceError> {
    match self.bound.logical.zip(self.bound.up.as_ref()) {
      Some(_) => {}
      None => {
        return Err(SurfaceError::Global(
          "a configured surface for drawing completion",
        ));
      }
    }

    let Ok(()) = self.bound.cancel_drawing();

    let id = match self.bound.drawing_id.checked_add(1) {
      Some(id) => id,
      None => {
        let Ok(()) = finished.notify(Drawing::Unavailable);

        return Ok(());
      }
    };
    self.bound.drawing_id = id;
    let Ok(drawing) = PendingDrawing::new(DrawingId(id), finished);
    self.bound.drawing = Some(drawing);

    Ok(())
  }

  fn prepare_backdrop(&mut self, finished: Option<DrawingSender>) -> Result<(), SurfaceError> {
    let (logical, hand) = self.prepare_logical()?;

    match finished {
      Some(report) => self.track_drawing(report)?,
      None => {}
    }

    let Ok(()) = record_frame(Timing {
      bound: &mut self.bound,
      painting: None,
      held: Buffer::Acquired,
      hand: &hand,
      region: None,
    });
    let framed = self
      .bound
      .up
      .as_ref()
      .ok_or(SurfaceError::Global("a surface for the backdrop"))?;
    let Ok(width) = fitted::<u32, i32>(logical.width);
    let Ok(height) = fitted::<u32, i32>(logical.height);
    framed.viewport.set_destination(width, height);

    Ok(())
  }

  fn prepare_logical(&mut self) -> Result<(Size<u32>, QueueHandle<Bound>), SurfaceError> {
    let logical = self
      .bound
      .logical
      .ok_or(SurfaceError::Global("a configured surface"))?;
    let hand = self.queue.handle();
    let dot = Size {
      width: 1,
      height: 1,
    };
    let up = self
      .bound
      .up
      .as_ref()
      .ok_or(SurfaceError::Global("a surface for the backdrop"))?;

    match self.bound.shown.as_ref().map(|shown| shown.size) {
      Some(Size {
        width: 1,
        height: 1,
      }) => {}
      Some(_) | None => {
        let frame = Frame::new(&self.bound.shm, &hand, dot)?;
        let Ok(buffer) = frame.storage.buffer();
        up.surface.attach(Some(buffer), 0, 0);
        up.surface.damage_buffer(0, 0, 1, 1);
        let mut submitted = frame;
        let Ok(()) = submitted
          .ownership
          .request(BufferEvent::Submit(BufferRevision::default()));
        let Ok(()) = self.bound.present(submitted);
      }
    }

    Ok((logical, hand))
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn draw_with<State>(
    state: &mut State,
    paint: impl FnOnce(&mut State, &mut [u8], Size<u32>, Scale) -> Result<(), Never>,
  ) -> impl crate::Effect<(), SurfaceError, Self> {
    move |presentation: &mut Self| presentation.draw_from(PaintStart::Previous, state, paint)
  }

  fn draw_from<State>(
    &mut self,
    start: PaintStart,
    state: &mut State,
    paint: impl FnOnce(&mut State, &mut [u8], Size<u32>, Scale) -> Result<(), Never>,
  ) -> Result<(), SurfaceError> {
    let (logical, up) = match (self.bound.logical, &self.bound.up) {
      (Some(logical), Some(up)) => (logical, up),
      (None, _) | (_, None) => return Ok(()),
    };

    let hand = self.queue.handle();
    let scale = self.bound.scale;
    let Ok(device) = scale.device(logical);

    let mut frame = free(&mut self.bound.spare, &self.bound.shm, &hand, device)?;
    let Ok(painting) = start_painting(self.bound.timing.as_ref());
    let revision = frame.draw_contents(
      (
        &mut self.bound.retained,
        &mut self.bound.scratch,
        &mut self.bound.retained_geometry,
      ),
      (logical, scale, start),
      state,
      paint,
    )?;

    let Ok(()) = submit_retained(up, &frame, logical, Change::Full);
    let Ok(held) = frame.ownership.held();
    let Ok(()) = frame.ownership.request(BufferEvent::Submit(revision));
    let Ok(()) = self.bound.present(frame);
    let Ok(()) = record_frame(Timing {
      bound: &mut self.bound,
      painting,
      held,
      hand: &hand,
      region: None,
    });
    self.draw_up()
  }

  fn draw_up(&mut self) -> Result<(), SurfaceError> {
    let up_3 = match self.bound.up.as_ref() {
      Some(up_2) => up_2,
      None => return Ok(()),
    };

    up_3.surface.commit();
    let _flushed = self.flush()?;

    Ok(())
  }

  #[doc = "Update the retained device pixels and submit them when a buffer is available."]
  #[doc = "Call again after a release to submit any pending pixels."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn draw_retained(
    update: impl FnOnce(&mut Retained, Size<u32>) -> io::Result<()>,
  ) -> impl crate::Effect<Visible, SurfaceError, Self> {
    move |presentation: &mut Self| {
      presentation.draw_retained_using(
        FramePacing::Independent,
        None,
        &mut (),
        |retained, size, ()| update(retained, size),
      )
    }
  }

  #[doc = "Update and submit the retained frame using an explicitly supplied drawing dependency."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn draw_retained_with<'surface, 'drawing, Dependency>(
    update: impl FnOnce(&mut Retained, Size<u32>, &mut Dependency) -> io::Result<()>,
  ) -> impl crate::Effect<Visible, SurfaceError, (&'surface mut Self, &'drawing mut Dependency)>
  {
    move |(surface, dependency): &mut (&mut Self, &mut Dependency)| {
      surface.draw_retained_using(FramePacing::Independent, None, *dependency, update)
    }
  }

  #[doc = "Submit retained pixels and request the next animation frame in the same commit."]
  #[doc = "Wait for animation_frame to become ready before drawing the next frame."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn draw_retained_paced_with<'surface, 'drawing, Dependency>(
    update: impl FnOnce(&mut Retained, Size<u32>, &mut Dependency) -> io::Result<()>,
  ) -> impl crate::Effect<Visible, SurfaceError, (&'surface mut Self, &'drawing mut Dependency)>
  {
    move |(surface, dependency): &mut (&mut Self, &mut Dependency)| {
      surface.draw_retained_using(FramePacing::RequestCallback, None, *dependency, update)
    }
  }

  fn draw_retained_using<Dependency>(
    &mut self,
    pacing: FramePacing,
    child: Option<RegionUpdate>,
    dependency: &mut Dependency,
    update: impl FnOnce(&mut Retained, Size<u32>, &mut Dependency) -> io::Result<()>,
  ) -> Result<Visible, SurfaceError> {
    let logical = match (self.bound.logical, self.bound.up.as_ref()) {
      (Some(logical), Some(_)) => logical,
      (None, _) | (_, None) => return Ok(Visible::NotYet),
    };
    let Ok(device) = self.bound.scale.device(logical);
    let Ok(painting) = start_painting(self.bound.timing.as_ref());
    update(&mut self.bound.retained, device, dependency).map_err(SurfaceError::Memory)?;
    let Ok(retained_size) = self.bound.retained.size();

    match Equality::from(retained_size == device) {
      Equality::Equal => {}
      Equality::Unequal => return Ok(Visible::NotYet),
    }

    self.present_retained(Geometry { logical, device }, pacing, child, painting)
  }

  fn present_retained(
    &mut self,
    Geometry { logical, device }: Geometry,
    pacing: FramePacing,
    child: Option<RegionUpdate>,
    painting: Option<console_response_times::frames::Painting>,
  ) -> Result<Visible, SurfaceError> {
    let geometry = Some((logical, self.bound.scale));
    let Ok(shown) = self.draw_shown(geometry);
    let Ok(pending_damage) = self.bound.retained.damage_since(shown);

    match pending_damage {
      Change::Clean => {
        return self.present_clean(pacing, child);
      }
      Change::Partial(_) | Change::Full => {}
    }

    let shown_now = self.upload(device, Upload::Retained(shown), pacing, painting)?;

    self.draw_shown_now(child, shown_now)
  }

  fn present_clean(
    &mut self,
    pacing: FramePacing,
    child: Option<RegionUpdate>,
  ) -> Result<Visible, SurfaceError> {
    match pacing {
      FramePacing::RequestCallback => self.perform(Self::pace_animation())?,
      FramePacing::Independent => {}
    }

    match child {
      Some(region) => self.commit_region(Some(region)),
      None => Ok(Visible::Yes),
    }
  }

  fn draw_shown(
    &mut self,
    geometry: Option<(Size<u32>, Scale)>,
  ) -> core::result::Result<BufferRevision, Never> {
    match Equality::from(geometry == self.bound.retained_geometry) {
      Equality::Unequal => {
        let Ok(()) = self.bound.retained.invalidate(Change::Full);
        self.bound.retained_geometry = geometry;
      }
      Equality::Equal => {}
    }

    Ok(match self.bound.shown.as_ref() {
      Some(frame) => {
        let Ok(revision) = frame.ownership.revision();
        revision
      }
      None => BufferRevision::default(),
    })
  }

  fn draw_shown_now(
    &mut self,
    child: Option<RegionUpdate>,
    shown_now: Visible,
  ) -> Result<Visible, SurfaceError> {
    match (shown_now, child) {
      (
        Visible::Yes,
        Some(RegionUpdate {
          position: RegionPosition::Moved(role),
          ..
        }),
      ) => {
        role.set_desync();
        let _sent = self.flush()?;
      }
      (
        Visible::Yes,
        Some(RegionUpdate {
          position: RegionPosition::PositionOnly | RegionPosition::Unchanged,
          ..
        }),
      )
      | (Visible::NotYet, _)
      | (_, None) => {}
    }

    Ok(shown_now)
  }

  #[doc = "Attach immutable pixels from a previous showing. Check scene identity and logical size first."]
  #[doc = "A failed import or a size change leaves the current frame alone and returns NotYet."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn present_prepared(
    prepared: &PreparedFrame,
  ) -> impl crate::Effect<Visible, SurfaceError, Self> {
    move |surface: &mut Self| {
      let logical = match (surface.bound.logical, surface.bound.up.as_ref()) {
        (Some(size), Some(_)) => size,
        (None, _) | (_, None) => return Ok(Visible::NotYet),
      };
      let Ok(device) = surface.bound.scale.device(logical);
      let Ok(painting) = start_painting(surface.bound.timing.as_ref());
      let Ok(imported) = import_prepared(
        &surface.bound.shm,
        &surface.queue.handle(),
        device,
        Some(prepared),
      );
      let frame = match imported {
        Some(frame) => frame,
        None => return Ok(Visible::NotYet),
      };
      let Ok(()) = surface.bound.retained.discard();
      surface.bound.retained_geometry = None;
      surface
        .bound
        .spare
        .retain(|old| old.reuse == Reuse::Writable);
      surface.commit_upload(
        frame,
        (BufferRevision::default(), Change::Full),
        FramePacing::Independent,
        painting,
      )
    }
  }

  #[doc = "Send a complete packed ARGB8888 frame without building a retained copy."]
  #[doc = "Retry with current pixels after a release if no buffer was available."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn draw_packed_paced(
    size: Size<u32>,
    pixels: &[u8],
  ) -> impl crate::Effect<Visible, SurfaceError, Self> {
    move |surface: &mut Self| {
      let Ok(painting) = start_painting(surface.bound.timing.as_ref());
      surface.upload(
        size,
        Upload::Packed(pixels),
        FramePacing::RequestCallback,
        painting,
      )
    }
  }

  fn upload(
    &mut self,
    device: Size<u32>,
    source: Upload<'_>,
    pacing: FramePacing,
    painting: Option<console_response_times::frames::Painting>,
  ) -> Result<Visible, SurfaceError> {
    let logical = match (self.bound.logical, self.bound.up.as_ref()) {
      (Some(logical), Some(_)) => logical,
      (None, _) | (_, None) => return Ok(Visible::NotYet),
    };
    let Ok(expected) = self.bound.scale.device(logical);

    match Equality::from(device == expected) {
      Equality::Equal => {}
      Equality::Unequal => return Ok(Visible::NotYet),
    }

    self.upload_frame(device, source, pacing, painting)
  }

  fn upload_frame(
    &mut self,
    device: Size<u32>,
    source: Upload<'_>,
    pacing: FramePacing,
    painting: Option<console_response_times::frames::Painting>,
  ) -> Result<Visible, SurfaceError> {
    let hand = self.queue.handle();
    let available = retained_frame(&mut self.bound.spare, &self.bound.shm, &hand, device)?;
    let mut frame = match available {
      Some(released) => released,
      None => return Ok(Visible::NotYet),
    };
    let (revision, damage) = self.write_frame(&mut frame, source)?;
    self.commit_upload(frame, (revision, damage), pacing, painting)
  }

  fn write_frame(
    &mut self,
    frame: &mut Frame,
    source: Upload<'_>,
  ) -> Result<(BufferRevision, Change), SurfaceError> {
    let Ok(memory) = frame.storage.retained_memory();
    let (revision, damage) = match source {
      Upload::Retained(shown) => {
        let Ok(mut revision) = frame.ownership.revision();
        let damage = self
          .bound
          .retained
          .prepare(memory, &mut revision, shown)
          .map_err(SurfaceError::Memory)?;

        (revision, damage)
      }
      Upload::Packed(pixels) => {
        crate::memory::LocalSharedMemory::run(memory.write_pixels(pixels))
          .map_err(SurfaceError::Memory)?;
        let Ok(()) = self.bound.retained.discard();
        self.bound.retained_geometry = None;

        (BufferRevision::default(), Change::Full)
      }
    };
    Ok((revision, damage))
  }

  #[doc = "Copy packed XRGB into a released host buffer in one kernel transfer."]
  #[doc = "The returned descriptor is for readback before the next submission."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn draw_opaque_paced(
    size: Size<u32>,
    source: BorrowedFd<'_>,
    offset: u64,
  ) -> impl crate::Effect<OpaqueUpload, SurfaceError, Self> {
    move |surface: &mut Self| surface.upload_opaque(size, source, offset)
  }

  #[doc = "Present a fixed-resolution XRGB source at the current logical window"]
  #[doc = "size. The compositor scales it through the surface viewport. Use"]
  #[doc = "`draw_opaque_paced` when the producer must match device pixels exactly."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn draw_opaque_scaled_paced(
    size: Size<u32>,
    source: BorrowedFd<'_>,
    offset: u64,
  ) -> impl crate::Effect<OpaqueUpload, SurfaceError, Self> {
    move |surface: &mut Self| match (surface.bound.logical, &surface.bound.up) {
      (Some(_), Some(_)) => surface.submit_opaque(size, source, offset, 0..size.height),
      (None, _) | (_, None) => Ok(OpaqueUpload::Waiting),
    }
  }

  #[doc = "Present a complete XRGB snapshot. Rows are the half-open interval"]
  #[doc = "changed since the preceding submission. Supply all rows after a source"]
  #[doc = "or geometry change. Keep the same snapshot and interval while waiting."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn draw_opaque_rows_scaled_paced(
    size: Size<u32>,
    source: BorrowedFd<'_>,
    rows: std::ops::Range<u32>,
  ) -> impl crate::Effect<OpaqueUpload, SurfaceError, Self> {
    move |surface: &mut Self| match (surface.bound.logical, &surface.bound.up) {
      (Some(_), Some(_)) => surface.submit_opaque(size, source, 0, rows),
      (None, _) | (_, None) => Ok(OpaqueUpload::Waiting),
    }
  }

  fn upload_opaque(
    &mut self,
    size: Size<u32>,
    source: BorrowedFd<'_>,
    offset: u64,
  ) -> Result<OpaqueUpload, SurfaceError> {
    let logical = match (self.bound.logical, &self.bound.up) {
      (Some(logical), Some(_)) => logical,
      (None, _) | (_, None) => return Ok(OpaqueUpload::Waiting),
    };
    let Ok(device) = self.bound.scale.device(logical);

    match Equality::from(device == size) {
      Equality::Equal => {}
      Equality::Unequal => return Ok(OpaqueUpload::Unsupported),
    }

    self.submit_opaque(size, source, offset, 0..size.height)
  }

  fn submit_opaque(
    &mut self,
    size: Size<u32>,
    source: BorrowedFd<'_>,
    offset: u64,
    rows: std::ops::Range<u32>,
  ) -> Result<OpaqueUpload, SurfaceError> {
    let Ok(painting) = start_painting(self.bound.timing.as_ref());
    let hand = self.queue.handle();
    let available = frame_for(
      &mut self.bound.spare,
      &self.bound.shm,
      &hand,
      size,
      Reuse::Opaque,
    )?;
    let frame = match available {
      Some(frame) => frame,
      None => return Ok(OpaqueUpload::Waiting),
    };
    let Ok(shown) = self.opaque_revision(size);
    let plan = self
      .bound
      .opaque_history
      .plan(size, rows, frame.opaque_revision, shown)
      .map_err(SurfaceError::Memory)?;
    self.commit_opaque(frame, plan, (source, offset), painting)
  }

  fn opaque_revision(&self, size: Size<u32>) -> Result<BufferRevision, Never> {
    Ok(match &self.bound.shown {
      Some(previous) => match Equality::from(previous.size == size) {
        Equality::Equal => previous.opaque_revision,
        Equality::Unequal => BufferRevision::default(),
      },
      None => BufferRevision::default(),
    })
  }

  fn commit_opaque(
    &mut self,
    mut frame: Frame,
    plan: Commit,
    (source, offset): (BorrowedFd<'_>, u64),
    painting: Option<console_response_times::frames::Painting>,
  ) -> Result<OpaqueUpload, SurfaceError> {
    let snapshot = frame.copy_opaque(source, offset, plan.repair);
    let saved = match snapshot {
      Ok(file) => file,
      Err(_possibly_partial_copy) => {
        frame.opaque_revision = BufferRevision::default();
        self.bound.spare.push(frame);
        return Ok(OpaqueUpload::Unsupported);
      }
    };
    frame.opaque_revision = plan.revision;
    let Ok(()) = self.bound.retained.discard();
    self.bound.retained_geometry = None;
    let submitted = self.commit_upload(
      frame,
      (BufferRevision::default(), plan.damage),
      FramePacing::RequestCallback,
      painting,
    )?;

    Ok(match submitted {
      Visible::Yes => OpaqueUpload::Submitted(UploadedFrame(saved)),
      Visible::NotYet => OpaqueUpload::Waiting,
    })
  }

  fn commit_upload(
    &mut self,
    mut frame: Frame,
    (revision, damage): (BufferRevision, Change),
    pacing: FramePacing,
    painting: Option<console_response_times::frames::Painting>,
  ) -> Result<Visible, SurfaceError> {
    let (logical, up) = match (self.bound.logical, self.bound.up.as_ref()) {
      (Some(logical), Some(up)) => (logical, up),
      (None, _) | (_, None) => return Ok(Visible::NotYet),
    };
    let hand = self.queue.handle();
    let Ok(()) = frame.storage.retained_written();
    let Ok(()) = submit_retained(up, &frame, logical, damage);

    let Ok(held) = frame.ownership.held();
    let Ok(()) = frame.ownership.request(BufferEvent::Submit(revision));
    let Ok(()) = self.bound.present(frame);
    let Ok(()) = record_frame(Timing {
      bound: &mut self.bound,
      painting,
      held,
      hand: &hand,
      region: None,
    });

    self.commit_upload_with_hand(pacing, &hand)
  }

  fn commit_upload_with_hand(
    &mut self,
    pacing: FramePacing,
    hand: &QueueHandle<Bound>,
  ) -> Result<Visible, SurfaceError> {
    match self.bound.up.as_ref() {
      Some(active) => {
        match (pacing, &self.bound.animation) {
          (FramePacing::RequestCallback, None) => {
            self.bound.animation = Some(active.surface.frame(hand, AnimationCallback));
          }
          (FramePacing::Independent, _) | (_, Some(_)) => {}
        }

        active.surface.commit();
      }
      None => return Ok(Visible::NotYet),
    }

    let _flushed = self.flush()?;

    Ok(Visible::Yes)
  }

  #[doc = "Update a logical region of the displayed frame in place before repairing a released buffer."]
  #[doc = "The painter must confine writes to the supplied region."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn draw_over(
    part: Part,
    paint: impl FnOnce(&mut [u8], Size<u32>, Scale) -> Result<(), Never>,
  ) -> impl crate::Effect<Visible, SurfaceError, Self> {
    move |presentation: &mut Self| {
      let scale = presentation.bound.scale;
      let geometry = presentation.retained_source()?;
      let configured = match geometry {
        Some(available) => available,
        None => return Ok(Visible::NotYet),
      };
      let Ok(partial) = configured.area(part);
      let area = match partial {
        Some(area) => area,
        None => return Ok(Visible::NotYet),
      };

      presentation.perform(Self::draw_retained(|retained, current| {
        retained.paint(area, |pixels| paint(pixels, current, scale))
      }))
    }
  }

  #[doc = "Apply prepared device pixels to an existing parent surface."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn draw_patch(patch: &Patch) -> impl crate::Effect<Visible, SurfaceError, Self> {
    move |presentation: &mut Self| {
      let geometry = presentation.retained_source()?;

      match geometry {
        Some(_) => presentation.perform(Self::draw_retained(|retained, _| retained.patch(patch))),
        None => Ok(Visible::NotYet),
      }
    }
  }

  fn retained_source(&mut self) -> Result<Option<Geometry>, SurfaceError> {
    let (logical, shown) = match (self.bound.logical, self.bound.shown.as_mut()) {
      (Some(logical), Some(shown)) => (logical, shown),
      (None, _) | (_, None) => return Ok(None),
    };
    let scale = self.bound.scale;
    let Ok(device) = scale.device(logical);

    Self::adopt_shown(
      shown,
      (
        &mut self.bound.scratch,
        &mut self.bound.retained,
        &mut self.bound.retained_geometry,
      ),
      Geometry { logical, device },
      scale,
    )
  }

  fn adopt_shown(
    shown: &mut Frame,
    (scratch, retained, geometry): (
      &mut PaintScratch,
      &mut Retained,
      &mut Option<(Size<u32>, Scale)>,
    ),
    Geometry { logical, device }: Geometry,
    scale: Scale,
  ) -> Result<Option<Geometry>, SurfaceError> {
    match Equality::from(shown.size == device) {
      Equality::Equal => {}
      Equality::Unequal => return Ok(None),
    }

    let inherited = shown.inherit_scene(scratch, retained, device)?;

    match inherited {
      Inheritance::Copied => *geometry = Some((logical, scale)),
      Inheritance::Unchanged => {}
    }

    Ok(Some(Geometry { logical, device }))
  }

  fn flush(&mut self) -> Result<Flushed, SurfaceError> {
    match crate::run_shared(waiting::flush(), &self.connection) {
      Ok(sent) => {
        let Ok(()) = finish_dismissal(self.bound.deferred_dismissal.take(), sent);
        Ok(sent)
      }
      Err(fault) => {
        self.bound.closed = Closure::Ended;
        Err(SurfaceError::Went(io::Error::other(fault)))
      }
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn wait(
    also: &[BorrowedFd<'_>],
    until: Option<Duration>,
  ) -> impl crate::Effect<(), SurfaceError, Self> {
    move |surface: &mut Self| {
      let _source = surface.wait_for_events(also, until)?;
      Ok(())
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  #[doc = "Like `wait`, returning the index in `also` when one additional descriptor was the sole wakeup."]
  pub fn wait_with_source(
    also: &[BorrowedFd<'_>],
    until: Option<Duration>,
  ) -> impl crate::Effect<Option<u64>, SurfaceError, Self> {
    move |surface: &mut Self| {
      let activity = surface.wait_for_events(also, until)?;
      let Ok(source) = activity.descriptor();
      Ok(source)
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  #[doc = "Report a sole host or extra descriptor wakeup. Mixed and unpolled turns require general dispatch."]
  pub fn wait_with_activity(
    also: &[BorrowedFd<'_>],
    until: Option<Duration>,
  ) -> impl crate::Effect<waiting::Activity, SurfaceError, Self> {
    move |surface: &mut Self| surface.wait_for_events(also, until)
  }

  fn wait_for_events(
    &mut self,
    also: &[BorrowedFd<'_>],
    until: Option<Duration>,
  ) -> Result<waiting::Activity, SurfaceError> {
    match self.bound.timing.as_mut() {
      Some(timing) => {
        let Ok(()) = timing.end_input_turn();
      }
      ::core::option::Option::None => {}
    }

    let Ok(before_wait) = SystemMonotonicClock::run(monotonic_time());
    let Ok(repeat) = self.bound.keys.repeat.until(before_wait);
    let deadline = match (until, repeat) {
      (Some(caller), Some(keyboard)) => Some(caller.min(keyboard)),
      (caller, keyboard) => caller.or(keyboard),
    };

    let source = self.poll_events(also, deadline)?;
    let Ok(after_wait) = SystemMonotonicClock::run(monotonic_time());
    let Ok(due) = self.bound.keys.repeat.due(after_wait);
    let Ok(()) = self.wait_for_events_due(due);

    Ok(source)
  }

  fn poll_events(
    &mut self,
    also: &[BorrowedFd<'_>],
    deadline: Option<Duration>,
  ) -> Result<waiting::Activity, SurfaceError> {
    let source = match crate::Effect::run(
      waiting::wait_with_activity(also, deadline),
      &mut waiting::EventDispatch {
        connection: &self.connection,
        queue: &mut self.queue,
        state: &mut self.bound,
      },
    ) {
      Ok(source) => source,
      Err(WaitError::Poll(_)) => waiting::Activity::General,
      Err(WaitError::Closed) => {
        self.bound.closed = Closure::Ended;
        return Err(SurfaceError::Hung);
      }
      Err(WaitError::Wayland(fault)) => {
        self.bound.closed = Closure::Ended;
        return Err(SurfaceError::Went(io::Error::other(fault)));
      }
    };
    Ok(source)
  }

  fn wait_for_events_due(&mut self, due: Option<u32>) -> core::result::Result<(), Never> {
    match due {
      Some(code) => {
        let Ok(_press) = self.bound.record_key(code, KeyPressKind::Repeated);
      }
      None => {}
    }

    Ok(())
  }
}

impl Drop for Surface {
  fn drop(&mut self) {
    let Ok(()) = self.hide_surface();
  }
}

fn finish_dismissal(previous: Option<Frames>, sent: Flushed) -> Result<(), Never> {
  let mut timing = match previous {
    Some(timing) => timing,
    None => return Ok(()),
  };

  match sent {
    Flushed::Sent => {
      let Ok(()) = LocalTiming::run(timing.dismissed());
    }
    Flushed::Pending => {}
  }

  LocalTiming::run(timing.finish())
}

fn start_painting(
  timing: Option<&Frames>,
) -> Result<Option<console_response_times::frames::Painting>, Never> {
  Ok(match timing {
    Some(timing_2) => {
      let Ok(painting) = LocalTiming::run(timing_2.painting());

      Some(painting)
    }
    None => None,
  })
}

struct Timing<'a> {
  bound: &'a mut Bound,
  painting: Option<console_response_times::frames::Painting>,
  held: Buffer,
  hand: &'a QueueHandle<Bound>,
  region: Option<&'a wl_surface::WlSurface>,
}

fn drawing_feedback(
  bound: &mut Bound,
  hand: &QueueHandle<Bound>,
  region: Option<&wl_surface::WlSurface>,
) -> Result<(), Never> {
  let Ok(current) = match (region, bound.drawing.as_ref()) {
    (None, Some(drawing)) => drawing.id(),
    (Some(_), Some(_) | None) | (None, None) => return Ok(()),
  };
  let id = match current {
    Some(id) => id,
    None => return Ok(()),
  };

  match bound.presentation.as_ref().zip(bound.up.as_ref()) {
    Some((presentation, up)) => {
      let _feedback = presentation.feedback(&up.surface, hand, id);
      Ok(())
    }
    None => finish_drawing(&mut bound.drawing, id, Drawing::Unavailable),
  }
}

fn stamp_input(received: &mut Option<Duration>) -> Result<(), Never> {
  match received {
    Some(_) => {}
    None => {
      let Ok(now) = LocalTiming::run(console_response_times::monotonic_now());
      *received = now;
    }
  }

  Ok(())
}

fn record_frame(timing: Timing<'_>) -> Result<(), Never> {
  let Timing {
    bound,
    painting,
    held,
    hand,
    region,
  } = timing;

  let Ok(()) = drawing_feedback(bound, hand, region);
  let (tally, painting_3) = match (bound.timing.as_mut(), painting) {
    (Some(tally), Some(painting_2)) => (tally, painting_2),
    (None, _) | (_, None) => return Ok(()),
  };

  let Ok(committed) = LocalTiming::run(tally.committed(painting_3, held));

  let surface = region.or_else(|| bound.up.as_ref().map(|up| &up.surface));

  match (committed, bound.presentation.as_ref(), surface) {
    (Some(committed_2), Some(presentation), Some(surface_2)) => {
      let _ = presentation.feedback(surface_2, hand, committed_2);
    }
    (None, _, _) | (_, None, _) | (_, _, None) => {}
  }

  Ok(())
}

fn reserved_size(room: Room, anchor: Anchor, logical: Size<u32>) -> Result<i32, Never> {
  let along = match anchor {
    Anchor::Top | Anchor::Bottom => logical.height,
    Anchor::Left | Anchor::Right | Anchor::TopRight | Anchor::Whole => logical.width,
  };
  let Ok(many) = fitted::<u32, i32>(along);

  Ok(match room {
    Room::Reserves => many,
    Room::Over => -1,
    Room::Around => 0,
  })
}

fn exclusive_zone(anchor: Anchor, size: Size<u32>) -> Result<Size<u32>, Never> {
  Ok(match anchor {
    Anchor::Whole => Size {
      width: 0,
      height: 0,
    },
    Anchor::Top | Anchor::Bottom => Size {
      width: 0,
      height: size.height,
    },
    Anchor::Left | Anchor::Right => Size {
      width: size.width,
      height: 0,
    },
    Anchor::TopRight => size,
  })
}

fn among(under: Under) -> Result<zwlr_layer_shell_v1::Layer, Never> {
  Ok(match under {
    Under::AWindow => zwlr_layer_shell_v1::Layer::Bottom,
    Under::Anything => zwlr_layer_shell_v1::Layer::Top,
    Under::None => zwlr_layer_shell_v1::Layer::Overlay,
  })
}

fn side_edges(
  anchor: Anchor,
  vertical: zwlr_layer_surface_v1::Anchor,
) -> Result<zwlr_layer_surface_v1::Anchor, Never> {
  Ok(match anchor {
    Anchor::Left => vertical | zwlr_layer_surface_v1::Anchor::Left,
    Anchor::Right => vertical | zwlr_layer_surface_v1::Anchor::Right,
    Anchor::Top | Anchor::TopRight | Anchor::Bottom | Anchor::Whole => vertical,
  })
}

fn edges(anchor: Anchor) -> Result<zwlr_layer_surface_v1::Anchor, Never> {
  let horizontal = zwlr_layer_surface_v1::Anchor::Left | zwlr_layer_surface_v1::Anchor::Right;
  let vertical = zwlr_layer_surface_v1::Anchor::Top | zwlr_layer_surface_v1::Anchor::Bottom;

  Ok(match anchor {
    Anchor::Top => zwlr_layer_surface_v1::Anchor::Top | horizontal,
    Anchor::TopRight => zwlr_layer_surface_v1::Anchor::Top | zwlr_layer_surface_v1::Anchor::Right,
    Anchor::Bottom => zwlr_layer_surface_v1::Anchor::Bottom | horizontal,
    Anchor::Left | Anchor::Right => return side_edges(anchor, vertical),
    Anchor::Whole => {
      zwlr_layer_surface_v1::Anchor::Top
        | zwlr_layer_surface_v1::Anchor::Bottom
        | zwlr_layer_surface_v1::Anchor::Left
        | zwlr_layer_surface_v1::Anchor::Right
    }
  })
}

#[cfg(test)]
mod tests {
  use super::{
    AnimationFrame, Damage, LayerSupport, Part, Surface, SurfaceError, Visible, Window,
  };
  use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
  use console_core_geometry::{Point, Size};
  use console_core_never::Never;
  use console_core_number_conversion::indices;
  use console_core_time::Duration;
  use console_waiting::clock::SystemMonotonicClock;

  type TestFailure = Box<dyn std::error::Error>;
  const FRAME_GAP: Duration = Duration::from_millis(24);

  #[test]
  #[ignore = "run just test e2e-wayland in a disposable NixOS VM"]
  fn a_prepared_region_is_repainted_only_when_its_size_changes() -> Result<(), TestFailure> {
    let _ = LocalFiles::run(console_core_atomic_writes::filesystem::metadata(
      "/etc/console-test-vm",
    ))?;
    let mut surface = Surface::run(Surface::connect())?;
    surface.perform(Surface::show_window_sized(
      &Window {
        app_id: "org.console.PreparedFrameCheck".to_string(),
        title: "Console prepared frame check".to_string(),
      },
      Size {
        width: 800,
        height: 600,
      },
    ))?;
    let part = Part {
      at: Point { x: 16, y: 20 },
      size: Size {
        width: 320,
        height: 240,
      },
    };
    let mut cache = None;
    let mut finished = None;
    let mut painted = 0_u32;

    for size in [
      part.size,
      part.size,
      Size {
        width: 160,
        height: 120,
      },
    ] {
      let visible = surface.perform(Surface::draw_prepared_layer(
        Part { size, ..part },
        &mut finished,
        (&mut cache, &mut painted),
        |count, pixels, _, _| {
          pixels.fill(255);
          *count = count.within_limits_add(1);

          Ok(())
        },
      ))?;
      assert_eq!(visible, Visible::Yes);
    }

    assert_eq!(painted, 2);
    let _frame = cache.as_ref().ok_or("the prepared frame was not cached")?;

    check_finished(&mut surface, part, &mut cache, &mut finished)
  }

  #[cfg(test)]
  fn check_finished(
    surface: &mut Surface,
    part: Part,
    cache: &mut Option<PreparedFrame>,
    finished: &mut Option<DrawingSender>,
  ) -> Result<(), TestFailure> {
    let Ok(started) = SystemMonotonicClock::observe();

    for _ in 0..12 {
      let visible = surface.perform(Surface::draw_prepared_layer(
        part,
        finished,
        (cache, &mut ()),
        |(), pixels, _, _| {
          pixels.fill(127);

          Ok(())
        },
      ))?;
      assert_eq!(visible, Visible::Yes);
      surface.perform(Surface::pace_animation())?;
      assert_eq!(surface.animation_frame(), Ok(AnimationFrame::Waiting));
      assert_animation_ready(surface)?;
    }

    let Ok(elapsed) = SystemMonotonicClock::elapsed_since(started);
    println!("12 compositor frame callbacks in {elapsed:?}");

    Ok(())
  }

  fn assert_animation_ready(surface: &mut Surface) -> Result<(), SurfaceError> {
    for _ in 0..16 {
      surface.perform(Surface::wait(&[], Some(Duration::from_millis(100))))?;

      match surface.animation_frame() {
        Ok(AnimationFrame::Ready) => break,
        Ok(AnimationFrame::Waiting) => {}
      }
    }

    assert_eq!(surface.animation_frame(), Ok(AnimationFrame::Ready));

    Ok(())
  }

  #[test]
  #[ignore = "run just test e2e-wayland in a disposable NixOS VM"]
  fn region_presentation() -> Result<(), TestFailure> {
    let _ = LocalFiles::run(console_core_atomic_writes::filesystem::metadata(
      "/etc/console-test-vm",
    ))?;
    let mut surface = Surface::run(Surface::connect())?;
    surface.perform(Surface::show_window_sized(
      &Window {
        app_id: "org.console.RegionCheck".to_string(),
        title: "Console region check".to_string(),
      },
      Size {
        width: 800,
        height: 600,
      },
    ))?;
    assert_eq!(surface.layer_support(), Ok(LayerSupport::Available));
    surface.perform(Surface::draw(|pixels, _, _| {
      pixels.fill(255);
      Ok(())
    }))?;
    let Ok(configured) = surface.logical();
    let logical = configured.ok_or("missing configured dimensions")?;
    let part = Part {
      at: Point { x: 16, y: 20 },
      size: Size {
        width: 320,
        height: 240,
      },
    };
    region_presentation_with_part(&mut surface, logical, part)
  }

  #[cfg(test)]
  fn region_presentation_with_part(
    surface: &mut Surface,
    logical: Size<u32>,
    part: Part,
  ) -> Result<(), TestFailure> {
    let base = measure_redraws(surface, |target, shade| {
      target.perform(Surface::draw_over(part, |pixels, device, _| {
        let Ok(damage) = super::on_the_device(part, logical, device);
        shade_damage(pixels, device, damage, shade)
      }))
    })?;
    let baseline_late_frames = late_frames(surface)?;

    let child = measure_redraws(surface, |target, shade| {
      target.perform(Surface::draw_layer(part, |pixels, _, _| {
        shade_pixels(pixels, shade)
      }))
    })?;
    let total_late_frames = late_frames(surface)?;
    let child_late_frames = total_late_frames.within_limits_subtract(baseline_late_frames);
    let layer = surface
      .bound
      .region
      .as_ref()
      .ok_or("missing child surface")?;
    assert!(
      layer.spare.len() < 12,
      "the compositor never released a child buffer"
    );
    println!(
      "retained parent redraw: median {:?}, {baseline_late_frames} late frames",
      base.get(6)
    );
    println!(
      "child surface redraw: median {:?}, {child_late_frames} late frames",
      child.get(6)
    );
    let Ok(()) = surface.perform(Surface::hide());

    Ok(())
  }

  fn measure_redraws(
    surface: &mut Surface,
    mut draw: impl FnMut(&mut Surface, u8) -> Result<Visible, SurfaceError>,
  ) -> Result<Vec<Duration>, SurfaceError> {
    let mut times = Vec::new();

    for shade in 0..12 {
      let Ok(started) = SystemMonotonicClock::observe();
      let shown = draw(surface, shade)?;
      assert_eq!(shown, Visible::Yes);
      let Ok(elapsed) = SystemMonotonicClock::elapsed_since(started);
      times.push(elapsed);
      surface.perform(Surface::wait(&[], Some(FRAME_GAP)))?;
    }

    for _ in 0..3 {
      surface.perform(Surface::wait(&[], Some(FRAME_GAP)))?;
    }

    times.sort_unstable();
    Ok(times)
  }

  fn late_frames(surface: &Surface) -> Result<u64, TestFailure> {
    let timing = surface
      .bound
      .timing
      .as_ref()
      .ok_or("missing frame timing")?;
    let Ok(count) = timing.late_frames();
    Ok(count)
  }

  fn shade_damage(
    pixels: &mut [u8],
    device: Size<u32>,
    damage: Damage,
    shade: u8,
  ) -> Result<(), Never> {
    use console_core_number_conversion::fitted;

    let stride = u64::from(device.width).within_limits_multiply(4);
    let Ok(x) = fitted::<_, u32>(damage.at.x.max(0));
    let Ok(y) = fitted::<_, u32>(damage.at.y.max(0));
    let Ok(wide) = fitted::<_, u32>(damage.size.width.max(0));
    let Ok(tall) = fitted::<_, u32>(damage.size.height.max(0));
    let left = u64::from(x).within_limits_multiply(4);
    let right = left.within_limits_add(u64::from(wide).within_limits_multiply(4));

    match ::core::cmp::PartialOrd::partial_cmp(&(right), &(stride)) {
      Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) => {}
      Some(::core::cmp::Ordering::Greater) | None => return Ok(()),
    }

    for scanline in y..y.within_limits_add(tall).min(device.height) {
      let row = u64::from(scanline).within_limits_multiply(stride);
      let Ok(columns) = indices(row.within_limits_add(left)..row.within_limits_add(right));

      match pixels.get_mut(columns) {
        Some(part) => {
          let Ok(()) = shade_pixels(part, shade);
        }
        None => {}
      }
    }

    Ok(())
  }

  fn shade_pixels(pixels: &mut [u8], shade: u8) -> Result<(), Never> {
    let (colors, _tail) = pixels.as_chunks_mut::<4>();

    for pixel in colors {
      *pixel = [shade, 32, 128, 255];
    }

    Ok(())
  }

  #[test]
  fn a_part_redrawn_is_damaged_where_it_lands_on_the_glass_and_nowhere_else() {
    let part = super::Part {
      at: Point { x: 10, y: 20 },
      size: Size {
        width: 100,
        height: 50,
      },
    };
    let logical = Size {
      width: 1000,
      height: 600,
    };

    assert_eq!(
      super::on_the_device(
        part,
        logical,
        Size {
          width: 1500,
          height: 900
        }
      ),
      Ok(super::Damage {
        at: Point { x: 15, y: 30 },
        size: Size {
          width: 150,
          height: 75
        }
      }),
    );
    assert_eq!(
      super::on_the_device(part, logical, logical),
      Ok(super::Damage {
        at: Point { x: 10, y: 20 },
        size: Size {
          width: 100,
          height: 50
        }
      }),
    );
  }

  #[test]
  fn a_part_on_a_fractional_scale_is_damaged_out_to_the_whole_pixels_it_touches() {
    let part = super::Part {
      at: Point { x: 1, y: 1 },
      size: Size {
        width: 1,
        height: 1,
      },
    };
    let damaged = super::on_the_device(
      part,
      Size {
        width: 4,
        height: 4,
      },
      Size {
        width: 5,
        height: 5,
      },
    );

    assert_eq!(
      damaged,
      Ok(super::Damage {
        at: Point { x: 1, y: 1 },
        size: Size {
          width: 2,
          height: 2
        }
      })
    );
  }

  use super::*;

  #[test]
  fn a_keymap_over_the_limit_is_refused_before_reading() -> Result<(), Box<dyn std::error::Error>>
  {
    let empty = LocalFiles::run(console_core_atomic_writes::filesystem::open_read_only(
      "/dev/null",
    ))?;
    let too_large = LocalFiles::run(read_keymap(std::os::fd::OwnedFd::from(empty), u32::MAX));

    assert!(
      matches!(too_large, Err(KeymapError::Read(fault)) if fault.kind() == io::ErrorKind::InvalidData)
    );

    Ok(())
  }

  #[test]
  fn a_bar_along_the_top_reserves_how_deep_it_is_and_not_how_wide() {
    let Ok(zone) = reserved_size(
      Room::Reserves,
      Anchor::Top,
      Size {
        width: 1024,
        height: 38,
      },
    );

    assert_eq!(zone, 38);
  }

  #[test]
  fn a_sidebar_stretches_vertically_and_reserves_its_width_on_its_edge() {
    let screen = Size {
      width: 86,
      height: 640,
    };

    for (anchor, edge, opposite) in [
      (
        Anchor::Left,
        zwlr_layer_surface_v1::Anchor::Left,
        zwlr_layer_surface_v1::Anchor::Right,
      ),
      (
        Anchor::Right,
        zwlr_layer_surface_v1::Anchor::Right,
        zwlr_layer_surface_v1::Anchor::Left,
      ),
    ] {
      let Ok(anchored) = edges(anchor);
      assert!(anchored.contains(
        edge | zwlr_layer_surface_v1::Anchor::Top | zwlr_layer_surface_v1::Anchor::Bottom
      ));
      assert!(!anchored.contains(opposite));
      assert_eq!(
        exclusive_zone(anchor, screen),
        Ok(Size {
          width: 86,
          height: 0
        })
      );
      assert_eq!(reserved_size(Room::Reserves, anchor, screen), Ok(86));
    }
  }

  #[test]
  fn a_surface_that_takes_no_room_reserves_nothing_whichever_edge_it_is_on() {
    for anchor in [Anchor::Top, Anchor::TopRight, Anchor::Bottom, Anchor::Whole] {
      let Ok(zone) = reserved_size(
        Room::Over,
        anchor,
        Size {
          width: 1024,
          height: 38,
        },
      );

      assert_eq!(zone, -1, "{anchor:?}");
    }
  }

  #[test]
  fn a_surface_held_by_opposite_edges_is_never_given_a_size_along_them() {
    let screen = Size {
      width: 1024,
      height: 640,
    };

    assert_eq!(
      exclusive_zone(Anchor::Whole, screen),
      Ok(Size {
        width: 0,
        height: 0
      }),
      "a keyboard coming up would push it off the screen"
    );
    assert_eq!(
      exclusive_zone(Anchor::Top, screen),
      Ok(Size {
        width: 0,
        height: 640
      })
    );
    assert_eq!(
      exclusive_zone(Anchor::Bottom, screen),
      Ok(Size {
        width: 0,
        height: 640
      })
    );
    assert_eq!(exclusive_zone(Anchor::TopRight, screen), Ok(screen));
  }

  #[test]
  fn a_bar_is_anchored_to_three_edges_so_that_it_is_as_wide_as_the_screen() {
    let Ok(edges) = edges(Anchor::Top);

    assert!(edges.contains(zwlr_layer_surface_v1::Anchor::Left));
    assert!(edges.contains(zwlr_layer_surface_v1::Anchor::Right));
    assert!(edges.contains(zwlr_layer_surface_v1::Anchor::Top));
    assert!(!edges.contains(zwlr_layer_surface_v1::Anchor::Bottom));
  }

  #[test]
  fn a_card_is_over_everything_and_a_bar_is_under_what_comes_up_over_it() {
    let Ok(card) = among(Under::None);
    let Ok(bar) = among(Under::Anything);
    let Ok(home) = among(Under::AWindow);

    assert_eq!(card, zwlr_layer_shell_v1::Layer::Overlay);
    assert_eq!(bar, zwlr_layer_shell_v1::Layer::Top);
    assert_eq!(home, zwlr_layer_shell_v1::Layer::Bottom);
  }

  #[test]
  fn a_frame_is_never_painted_into_a_buffer_the_compositor_still_holds() {
    let size = Size {
      width: 4,
      height: 2,
    };
    let smaller = Size {
      width: 2,
      height: 2,
    };
    let spare = vec![
      ("held", size, Buffer::Acquired),
      ("other size", smaller, Buffer::Released),
      ("free", size, Buffer::Released),
    ];

    let Ok((taken, kept)) = pick_free(spare, size, |frame| (frame.1, frame.2));
    let kept_2: Vec<&str> = kept.iter().map(|frame| frame.0).collect();

    assert_eq!(taken.map(|frame| frame.0), Some("free"));
    assert_eq!(kept_2, vec!["held"]);

    let Ok((taken_2, kept_3)) =
      pick_free(vec![("held", size, Buffer::Acquired)], size, |frame| {
        (frame.1, frame.2)
      });

    assert_eq!(
      taken_2, None,
      "the only buffer is still on the screen, so a new one has to be cut"
    );
    assert_eq!(kept_3.len(), 1);
  }
}

delegate_dispatch!(Bound: [wl_registry::WlRegistry: GlobalListContents] => RegistryEvents);

delegate_dispatch!(Bound: [zwlr_layer_surface_v1::ZwlrLayerSurfaceV1: ()] => QueueEvents);

impl HandleEvent<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1, ()> for Bound {
  fn event(
    bound: &mut Self,
    layer: &zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
    event: zwlr_layer_surface_v1::Event,
    _held: &(),
    _hand: &QueueHandle<Self>,
  ) -> EventResult {
    let Ok(active) = Self::event_active(bound, layer);
    let Ok(destination) = bound.layer_target(layer, &active);
    let (dimensions, room, anchor) = match destination {
      Some(target) => target,
      None => return Ok(()),
    };
    let Ok(heard) = crate::heard::layer_surface(event);

    match heard {
      crate::heard::LayerSurface::Configure {
        serial,
        width,
        height,
      } => {
        layer.ack_configure(serial);

        let logical = Size {
          width: width.max(1),
          height: height.max(1),
        };
        let Ok(zone) = reserved_size(room, anchor, logical);
        layer.set_exclusive_zone(zone);
        *dimensions = Some(logical);
      }
      crate::heard::LayerSurface::Closed => return bound.close_layer(active),
      crate::heard::LayerSurface::Other => {}
    }

    Ok(())
  }
}

impl Bound {
  fn close_layer(&mut self, active: Same) -> Result<(), Never> {
    match active {
      Same::No => self.discard_standby(),
      Same::Yes => {
        self.closed = Closure::Ended;
        Ok(())
      }
    }
  }

  fn layer_target(
    &mut self,
    layer: &zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
    active: &Same,
  ) -> Result<Option<(&mut Option<Size<u32>>, Room, Anchor)>, Never> {
    let standby = match (active, &mut self.standby) {
      (Same::Yes, _) => return Ok(Some((&mut self.logical, self.room, self.anchor))),
      (Same::No, Some(standby)) => standby,
      (Same::No, None) => return Ok(None),
    };
    let Ok(matching) = Self::event_matching(layer, standby);

    Ok(match matching {
      Same::No => None,
      Same::Yes => Some((
        &mut standby.logical,
        standby.wanted.room,
        standby.wanted.anchor,
      )),
    })
  }

  fn event_active(
    bound: &mut Self,
    layer: &zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
  ) -> core::result::Result<Same, Never> {
    Ok(match &bound.up {
      Some(Up {
        role: Role::Layer(current),
        ..
      }) => Same::from(current == layer),
      Some(_) | None => Same::No,
    })
  }

  fn event_matching(
    layer: &zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
    standby: &mut Standby,
  ) -> core::result::Result<Same, Never> {
    Ok(match &standby.up.role {
      Role::Layer(next) => Same::from(next == layer),
      Role::Lock(_) | Role::Window(_, _) => Same::No,
    })
  }
}

delegate_dispatch!(Bound: [xdg_wm_base::XdgWmBase: ()] => QueueEvents);

impl HandleEvent<xdg_wm_base::XdgWmBase, ()> for Bound {
  fn event(
    _bound: &mut Self,
    windows: &xdg_wm_base::XdgWmBase,
    event: xdg_wm_base::Event,
    _held: &(),
    _hand: &QueueHandle<Self>,
  ) -> EventResult {
    let Ok(heard) = crate::heard::wm_base(event);

    match heard {
      crate::heard::WmBase::Ping { serial } => windows.pong(serial),
      crate::heard::WmBase::Other => {}
    }

    Ok(())
  }
}

delegate_dispatch!(Bound: [xdg_surface::XdgSurface: ()] => QueueEvents);

impl HandleEvent<xdg_surface::XdgSurface, ()> for Bound {
  fn event(
    bound: &mut Self,
    framed: &xdg_surface::XdgSurface,
    event: xdg_surface::Event,
    _held: &(),
    _hand: &QueueHandle<Self>,
  ) -> EventResult {
    let Ok(target) = Self::event_up(bound, framed);

    match target {
      Same::Yes => {}
      Same::No => return Ok(()),
    }

    let Ok(heard) = crate::heard::xdg_surface(event);

    match heard {
      crate::heard::XdgSurface::Configure { serial } => {
        framed.ack_configure(serial);

        let Ok(fallback) = Self::event_on_configure(bound);
        let Ok(()) = Self::event_for_configure(bound, fallback);
      }
      crate::heard::XdgSurface::Other => {}
    }

    Ok(())
  }
}

impl Bound {
  fn event_up(
    bound: &mut Self,
    framed: &xdg_surface::XdgSurface,
  ) -> core::result::Result<Same, Never> {
    Ok(match bound.up.as_ref() {
      Some(Up {
        role: Role::Window(current, _),
        ..
      }) => Same::from(current == framed),
      Some(_) | None => Same::No,
    })
  }

  fn event_on_configure(bound: &mut Self) -> core::result::Result<Size<u32>, Never> {
    Ok(match bound.logical.or(bound.asked) {
      Some(size) => size,
      None => Size {
        width: 1,
        height: 1,
      },
    })
  }

  fn event_for_configure(
    bound: &mut Self,
    fallback: Size<u32>,
  ) -> core::result::Result<(), Never> {
    bound.logical = Some(Size {
      width: match bound.given.width {
        0 => fallback.width.max(1),
        width => width,
      },
      height: match bound.given.height {
        0 => fallback.height.max(1),
        height => height,
      },
    });
    Ok(())
  }
}

delegate_dispatch!(Bound: [xdg_toplevel::XdgToplevel: ()] => QueueEvents);

impl HandleEvent<xdg_toplevel::XdgToplevel, ()> for Bound {
  fn event(
    bound: &mut Self,
    toplevel: &xdg_toplevel::XdgToplevel,
    event: xdg_toplevel::Event,
    _held: &(),
    _hand: &QueueHandle<Self>,
  ) -> EventResult {
    let target = match bound.up.as_ref() {
      Some(Up {
        role: Role::Window(_, current),
        ..
      }) => Same::from(current == toplevel),
      Some(_) | None => Same::No,
    };

    match target {
      Same::Yes => {}
      Same::No => return Ok(()),
    }

    Self::toplevel_event(bound, event)
  }
}

impl Bound {
  fn toplevel_event(bound: &mut Self, event: xdg_toplevel::Event) -> EventResult {
    let Ok(heard) = crate::heard::toplevel(event);

    match heard {
      crate::heard::Toplevel::Configure { width, height } => {
        let Ok(width_2) = fitted::<i32, u32>(width);
        let Ok(height_2) = fitted::<i32, u32>(height);

        bound.given = Size {
          width: width_2,
          height: height_2,
        };
      }
      crate::heard::Toplevel::Close => match bound.closed {
        Closure::Open | Closure::WindowRequested => bound.closed = Closure::WindowRequested,
        Closure::Ended => {}
      },
      crate::heard::Toplevel::Other => {}
    }

    Ok(())
  }
}

delegate_dispatch!(Bound: [ext_session_lock_v1::ExtSessionLockV1: ()] => QueueEvents);

impl HandleEvent<ext_session_lock_v1::ExtSessionLockV1, ()> for Bound {
  fn event(
    bound: &mut Self,
    _session: &ext_session_lock_v1::ExtSessionLockV1,
    event: ext_session_lock_v1::Event,
    _held: &(),
    _hand: &QueueHandle<Self>,
  ) -> EventResult {
    let Ok(heard) = crate::heard::session_lock(event);

    match heard {
      crate::heard::SessionLock::Locked => bound.lock = Lock::Acquired,
      crate::heard::SessionLock::Finished => bound.lock = Lock::Denied,
      crate::heard::SessionLock::Other => {}
    }

    Ok(())
  }
}

delegate_dispatch!(Bound: [ext_session_lock_surface_v1::ExtSessionLockSurfaceV1: ()] => QueueEvents);

impl HandleEvent<ext_session_lock_surface_v1::ExtSessionLockSurfaceV1, ()> for Bound {
  fn event(
    bound: &mut Self,
    surface: &ext_session_lock_surface_v1::ExtSessionLockSurfaceV1,
    event: ext_session_lock_surface_v1::Event,
    _held: &(),
    _hand: &QueueHandle<Self>,
  ) -> EventResult {
    let Ok(heard) = crate::heard::lock_surface(event);

    match heard {
      crate::heard::LockSurface::Configure {
        serial,
        width,
        height,
      } => {
        surface.ack_configure(serial);

        bound.logical = Some(Size {
          width: width.max(1),
          height: height.max(1),
        });
      }
      crate::heard::LockSurface::Other => {}
    }

    Ok(())
  }
}

delegate_dispatch!(Bound: [wp_fractional_scale_v1::WpFractionalScaleV1: ()] => QueueEvents);

impl HandleEvent<wp_fractional_scale_v1::WpFractionalScaleV1, ()> for Bound {
  fn event(
    bound: &mut Self,
    fraction: &wp_fractional_scale_v1::WpFractionalScaleV1,
    event: wp_fractional_scale_v1::Event,
    _held: &(),
    _hand: &QueueHandle<Self>,
  ) -> EventResult {
    let Ok(heard) = crate::heard::fractional_scale(event);

    match heard {
      crate::heard::FractionalScale::Preferred { scale } => {
        let Ok(()) = Self::event_for_preferred(bound, fraction, scale);
      }
      crate::heard::FractionalScale::Other => {}
    }

    Ok(())
  }
}

impl Bound {
  fn event_for_preferred(
    bound: &mut Self,
    fraction: &wp_fractional_scale_v1::WpFractionalScaleV1,
    scale: u32,
  ) -> core::result::Result<(), Never> {
    let Ok(said) = Scale::of(scale);

    let current = bound.up.as_ref().and_then(|up| up.fraction.as_ref());

    match Same::from(current == Some(fraction)) {
      Same::Yes => bound.scale = said,
      Same::No => match bound
        .standby
        .as_mut()
        .reject(|next| next.up.fraction.as_ref() != Some(fraction))
      {
        Some(standby) => standby.scale = Some(said),
        None => {}
      },
    }

    Ok(())
  }
}

delegate_dispatch!(Bound: [wl_seat::WlSeat: ()] => QueueEvents);

impl HandleEvent<wl_seat::WlSeat, ()> for Bound {
  fn event(
    bound: &mut Self,
    seat: &wl_seat::WlSeat,
    event: wl_seat::Event,
    _held: &(),
    hand: &QueueHandle<Self>,
  ) -> EventResult {
    let Ok(heard) = crate::heard::seat(event);

    match heard {
      crate::heard::Seat::Capabilities(wayland_client::WEnum::Value(has)) => {
        match bound.seat_events.as_mut() {
          Some(events) => events.push(SeatEvent::Capabilities(has)),
          None => {}
        }

        let Ok(()) = bound.pointer_capability(seat, has, hand);
        let Ok(()) = bound.touch_capability(seat, has, hand);
        let Ok(()) = bound.keyboard_capability(seat, has, hand);
      }
      crate::heard::Seat::Capabilities(wayland_client::WEnum::Unknown(_))
      | crate::heard::Seat::Other => {}
    }

    Ok(())
  }
}

fn context_press(
  context: &mut Vec<(f64, f64)>,
  state: wayland_client::WEnum<wl_pointer::ButtonState>,
  at: (f64, f64),
) -> Result<(), Never> {
  match state {
    wayland_client::WEnum::Value(wl_pointer::ButtonState::Pressed) => context.push(at),
    wayland_client::WEnum::Value(_) | wayland_client::WEnum::Unknown(_) => {}
  }

  Ok(())
}

struct PointerButton {
  serial: u32,
  button: u32,
}

impl Bound {
  fn touch_capability(
    &mut self,
    seat: &wl_seat::WlSeat,
    has: wl_seat::Capability,
    hand: &QueueHandle<Self>,
  ) -> Result<(), Never> {
    match (
      Presence::from(has & wl_seat::Capability::Touch),
      &self.touch,
    ) {
      (Presence::Present, None) => self.touch = Some(seat.get_touch(hand, ())),
      (Presence::Absent, Some(_)) => {
        let Ok(events) = self.touch_capability_events();
        self.pointer_events.extend(events);
      }
      (Presence::Present, Some(_)) | (Presence::Absent, None) => {}
    }

    Ok(())
  }

  fn touch_capability_events(&mut self) -> Result<Option<PointerEvent>, Never> {
    match self.touch.take() {
      Some(touch) => match touch.version() {
        0..=2 => {}
        3.. => touch.release(),
      },
      None => {}
    }

    self.fingers.handle_touch(Touch::Cancelled)
  }

  fn pointer_capability(
    &mut self,
    seat: &wl_seat::WlSeat,
    has: wl_seat::Capability,
    hand: &QueueHandle<Self>,
  ) -> Result<(), Never> {
    match (
      Presence::from(has & wl_seat::Capability::Pointer),
      &self.pointer.proxy,
    ) {
      (Presence::Present, None) => {
        let pointer = seat.get_pointer(hand, ());
        self.pointer.shape = self
          .pointer
          .manager
          .as_ref()
          .map(|manager| manager.get_pointer(&pointer, hand, ()));

        match self.pointer.relative.as_mut() {
          Some(relative) => {
            relative.device = Some(relative.manager.get_relative_pointer(&pointer, hand, ()));
          }
          None => {}
        }

        self.pointer.proxy = Some(pointer);
      }
      (Presence::Absent, Some(_)) => return self.drop_pointer(),
      (Presence::Present, Some(_)) | (Presence::Absent, None) => {}
    }

    Ok(())
  }

  fn drop_pointer(&mut self) -> Result<(), Never> {
    let released = match self.pointer.capture.as_mut() {
      Some(capture) => {
        let Ok(released) = capture.release();
        released
      }
      None => pointer_capture::Release::Inactive,
    };
    let Ok(()) = self.destroy_pointer_devices();

    match self.pointer.proxy.take() {
      Some(pointer) => {
        let Ok(()) = Self::release_pointer(pointer);
      }
      None => {}
    }

    let Ok(()) = self.capture_released(released);
    self.pointer_left()
  }

  fn release_pointer(pointer: wl_pointer::WlPointer) -> Result<(), Never> {
    match pointer.version() {
      3.. => pointer.release(),
      _ => {}
    }

    Ok(())
  }

  fn destroy_pointer_devices(&mut self) -> Result<(), Never> {
    match self
      .pointer
      .relative
      .as_mut()
      .and_then(|relative| relative.device.take())
    {
      Some(device) => device.destroy(),
      None => {}
    }

    match self.pointer.shape.take() {
      Some(device) => device.destroy(),
      None => {}
    }

    Ok(())
  }

  fn pointer_button(
    &mut self,
    state: wayland_client::WEnum<wl_pointer::ButtonState>,
    press: PointerButton,
  ) -> Result<(), Never> {
    let focus = match self.pointer.focus.as_mut() {
      Some(focus) => focus,
      None => return Ok(()),
    };

    match (press.button, self.context_presses.as_mut()) {
      (0x111, Some(context)) => {
        let Ok(()) = context_press(context, state, focus.at);

        return Ok(());
      }
      _ => {}
    }

    let Ok(input) = Self::pointer_button_press(state, &press, focus);
    let Ok(()) = self.queue_button(input);

    Ok(())
  }

  fn queue_button(&mut self, input: PointerEvent) -> Result<(), Never> {
    match input {
      PointerEvent::Down { .. } => {
        let Ok(()) = stamp_input(&mut self.pointer_pressed);
      }
      PointerEvent::Moved { .. }
      | PointerEvent::Up
      | PointerEvent::Cancelled
      | PointerEvent::Left
      | PointerEvent::Scrolled { .. }
      | PointerEvent::Pinched { .. } => {}
    }
    self.pointer_events.push(input);

    Ok(())
  }

  fn pointer_button_press(
    state: wayland_client::WEnum<wl_pointer::ButtonState>,
    press: &PointerButton,
    focus: &mut PointerFocus,
  ) -> Result<PointerEvent, Never> {
    Ok(match state {
      wayland_client::WEnum::Value(wl_pointer::ButtonState::Pressed) => {
        focus.pressed = (press.button == 0x110).then_some(press.serial);

        PointerEvent::Down { at: focus.at }
      }
      wayland_client::WEnum::Value(wl_pointer::ButtonState::Released)
      | wayland_client::WEnum::Unknown(_)
      | wayland_client::WEnum::Value(_) => {
        focus.pressed = None;

        PointerEvent::Up
      }
    })
  }

  fn pointer_left(&mut self) -> Result<(), Never> {
    match self.pointer.focus.take() {
      Some(_) => self.pointer_events.push(PointerEvent::Left),
      None => {}
    }

    Ok(())
  }

  fn pointer_entered(&mut self, serial: u32, at: (f64, f64)) -> Result<(), Never> {
    self.pointer.focus = Some(PointerFocus {
      serial,
      cursor: PointerCursor::Default,
      at,
      pressed: None,
    });

    match &self.pointer.shape {
      Some(device) => device.set_shape(serial, wp_cursor_shape_device_v1::Shape::Default),
      None => {}
    }

    self.pointer_events.push(PointerEvent::Moved { at });

    Ok(())
  }
}

delegate_dispatch!(Bound: [wl_keyboard::WlKeyboard: ()] => QueueEvents);

impl HandleEvent<wl_keyboard::WlKeyboard, ()> for Bound {
  fn event(
    bound: &mut Self,
    keyboard: &wl_keyboard::WlKeyboard,
    event: wl_keyboard::Event,
    _held: &(),
    _hand: &QueueHandle<Self>,
  ) -> EventResult {
    match Equality::from(bound.keys.device.as_ref() == Some(keyboard)) {
      Equality::Equal => {}
      Equality::Unequal => return Ok(()),
    }

    match bound.seat_events.as_mut() {
      Some(events) => Self::forward_keyboard(events, bound.up.as_ref(), event),
      None => Self::local_keyboard(bound, event),
    }
  }
}

impl Bound {
  fn forward_keyboard(
    events: &mut Vec<SeatEvent>,
    up: Option<&Up>,
    event: wl_keyboard::Event,
  ) -> EventResult {
    let Ok(surface) = crate::heard::keyboard_surface(&event);
    let Ok(route) = seat_route(up, surface);

    match route {
      SeatRoute::Deliver => events.push(SeatEvent::Keyboard(event)),
      SeatRoute::Ignore => {}
    }

    Ok(())
  }

  fn local_keyboard(bound: &mut Self, event: wl_keyboard::Event) -> EventResult {
    let Ok(heard) = crate::heard::keyboard(event);

    match heard {
      crate::heard::Keyboard::Keymap {
        format: wayland_client::WEnum::Value(wl_keyboard::KeymapFormat::XkbV1),
        fd,
        size,
      } => {
        let Ok(()) = bound.keys.repeat.stop();

        match LocalFiles::run(read_keymap(fd, size)) {
          Ok(typing) => bound.keys.typing = Some(typing),
          Err(why) => console_core_logging::warn!("{why}"),
        }
      }
      crate::heard::Keyboard::RepeatInfo { rate, delay } => {
        let Ok(cadence) = Cadence::from_repeat_info(RepeatInfo { rate, delay });
        bound.keys.cadence = cadence;
        let Ok(()) = bound.keys.repeat.stop();
      }
      other @ (crate::heard::Keyboard::Keymap { .. }
      | crate::heard::Keyboard::Enter { .. }
      | crate::heard::Keyboard::Leave { .. }
      | crate::heard::Keyboard::Modifiers { .. }
      | crate::heard::Keyboard::Key { .. }
      | crate::heard::Keyboard::Other) => return Self::keyboard_input(bound, other),
    }

    Ok(())
  }

  fn keyboard_input(bound: &mut Self, heard: crate::heard::Keyboard) -> EventResult {
    match heard {
      crate::heard::Keyboard::Enter { surface, .. } => {
        let Ok(route) = seat_route(bound.up.as_ref(), Some(&surface));

        match route {
          SeatRoute::Deliver => bound.focus = KeyboardFocus::Here,
          SeatRoute::Ignore => {}
        }
      }
      crate::heard::Keyboard::Leave { .. } => {
        bound.focus = KeyboardFocus::Elsewhere;
        let Ok(()) = bound.keys.repeat.stop();
      }
      other @ (crate::heard::Keyboard::Keymap { .. }
      | crate::heard::Keyboard::RepeatInfo { .. }
      | crate::heard::Keyboard::Modifiers { .. }
      | crate::heard::Keyboard::Key { .. }
      | crate::heard::Keyboard::Other) => return Self::keyboard_press(bound, other),
    }

    Ok(())
  }

  fn keyboard_press(bound: &mut Self, heard: crate::heard::Keyboard) -> EventResult {
    match heard {
      crate::heard::Keyboard::Modifiers {
        mods_depressed,
        mods_latched,
        mods_locked,
        group,
      } => match bound.keys.typing.as_mut() {
        Some(typing) => {
          typing.held.mods_pressed = ModifierMask(mods_depressed);
          typing.held.mods_latched = ModifierMask(mods_latched);
          typing.held.mods_locked = ModifierMask(mods_locked);
          typing.held.group_locked = GroupIndex(group);

          let Ok(()) = typing.held.update_effective();
        }
        None => {}
      },
      other @ (crate::heard::Keyboard::Keymap { .. }
      | crate::heard::Keyboard::RepeatInfo { .. }
      | crate::heard::Keyboard::Enter { .. }
      | crate::heard::Keyboard::Leave { .. }
      | crate::heard::Keyboard::Key { .. }
      | crate::heard::Keyboard::Other) => return Self::key_edge(bound, other),
    }

    Ok(())
  }

  fn key_edge(bound: &mut Self, heard: crate::heard::Keyboard) -> EventResult {
    match heard {
      crate::heard::Keyboard::Key {
        key,
        state: wayland_client::WEnum::Value(wl_keyboard::KeyState::Pressed),
        ..
      } => {
        let Ok(received) = SystemMonotonicClock::run(monotonic_time());
        let Ok(()) = bound.key_down(key, received);
      }
      crate::heard::Keyboard::Key {
        key,
        state: wayland_client::WEnum::Value(wl_keyboard::KeyState::Released),
        ..
      } => {
        let Ok(()) = bound.keys.repeat.released(key);
      }
      crate::heard::Keyboard::Enter { .. }
      | crate::heard::Keyboard::Leave { .. }
      | crate::heard::Keyboard::RepeatInfo { .. }
      | crate::heard::Keyboard::Modifiers { .. }
      | crate::heard::Keyboard::Keymap { .. }
      | crate::heard::Keyboard::Key { .. }
      | crate::heard::Keyboard::Other => {}
    }

    Ok(())
  }
}

delegate_dispatch!(Bound: [zwp_keyboard_shortcuts_inhibitor_v1::ZwpKeyboardShortcutsInhibitorV1: ()] => QueueEvents);

impl HandleEvent<zwp_keyboard_shortcuts_inhibitor_v1::ZwpKeyboardShortcutsInhibitorV1, ()>
  for Bound
{
  fn event(
    bound: &mut Self,
    inhibitor: &zwp_keyboard_shortcuts_inhibitor_v1::ZwpKeyboardShortcutsInhibitorV1,
    event: zwp_keyboard_shortcuts_inhibitor_v1::Event,
    _held: &(),
    _hand: &QueueHandle<Self>,
  ) -> EventResult {
    let Ok(heard) = crate::heard::shortcut_inhibitor(event);

    match bound
      .shortcut_capture
      .as_mut()
      .reject(|capture| &capture.inhibitor != inhibitor)
    {
      Some(capture) => match heard {
        crate::heard::ShortcutInhibitor::Active => {
          capture.inhibition = Inhibition::Active;
        }
        crate::heard::ShortcutInhibitor::Inactive => {
          capture.inhibition = Inhibition::Inactive;
        }
        crate::heard::ShortcutInhibitor::Other => {}
      },
      None => {}
    }

    Ok(())
  }
}

struct Typing {
  table: LookupTable,
  held: Components,
}

impl Typing {
  fn said(&self, key: u32) -> Result<Keysym, Never> {
    let Ok(code) = Keycode::from_evdev(key);
    let Ok(mut found) = self.table.lookup(self.held.group, self.held.mods, code);

    match (found.next(), found.next()) {
      (Some(one), None) => Ok(one),
      (None, _) | (Some(_), Some(_)) => Ok(Keysym::NoSymbol),
    }
  }
}

#[derive(Debug)]
enum KeymapError {
  Read(io::Error),
  Parse(Diagnostic),
}

impl std::fmt::Display for KeymapError {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      KeymapError::Read(why) => write!(to, "no keymap to read: {why}"),
      KeymapError::Parse(why) => write!(to, "the compositor's keymap would not compile: {why}"),
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
fn read_keymap<Dependency: FileSystem>(
  descriptor: std::os::fd::OwnedFd,
  size: u32,
) -> impl crate::Effect<Typing, KeymapError, Dependency> {
  move |files: &mut Dependency| read_keymap_with(descriptor, size, files)
}

fn read_keymap_with(
  descriptor: std::os::fd::OwnedFd,
  size: u32,
  files: &mut impl FileSystem,
) -> Result<Typing, KeymapError> {
  const MAX_KEYMAP_BYTES: u32 = 4 * 1024 * 1024;

  match ::core::cmp::PartialOrd::partial_cmp(&(size), &(MAX_KEYMAP_BYTES)) {
    Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) => {}
    Some(::core::cmp::Ordering::Greater) | None => {
      return Err(KeymapError::Read(io::Error::new(
        io::ErrorKind::InvalidData,
        "the compositor's keymap exceeds 4 MiB",
      )));
    }
  }

  let file = std::fs::File::from(descriptor);
  let Ok(many) = index(size);
  #[cfg_attr(
    dylint_lib = "explicit088_no_arriving_length",
    expect(
      explicit088_no_arriving_length,
      reason = "larger lengths have already been refused against the 4 MiB keymap limit"
    )
  )]
  let mut text = vec![0_u8; many];

  match std::os::unix::fs::FileExt::read_exact_at(&file, &mut text, 0) {
    Ok(()) => {}
    Err(why) => return Err(KeymapError::Read(why)),
  }

  let Ok(()) = read_text(&mut text);

  let compiled = crate::Effect::run(
    Context::default().keymap_from_bytes(
      (Vec::<Diagnostic>::new(), Severity::Error),
      None,
      &text,
    ),
    files,
  );

  let keymap = compiled.map_err(KeymapError::Parse)?;
  let Ok(builder) = keymap.to_builder();
  let Ok(table) = builder.build_lookup_table();

  Ok(Typing {
    table,
    held: Components::default(),
  })
}

fn read_text(text: &mut Vec<u8>) -> core::result::Result<(), Never> {
  match text.iter().position(|byte| *byte == 0) {
    Some(end) => text.truncate(end),
    None => {}
  }

  Ok(())
}

fn pointer_moved(was: &mut (f64, f64), at: (f64, f64)) -> Result<Option<PointerEvent>, Never> {
  let moved = match Equality::from(*was == at) {
    Equality::Equal => None,
    Equality::Unequal => Some(PointerEvent::Moved { at }),
  };

  *was = at;

  Ok(moved)
}

delegate_dispatch!(Bound: [wl_pointer::WlPointer: ()] => QueueEvents);

impl HandleEvent<wl_pointer::WlPointer, ()> for Bound {
  fn event(
    bound: &mut Self,
    pointer: &wl_pointer::WlPointer,
    event: wl_pointer::Event,
    _held: &(),
    _hand: &QueueHandle<Self>,
  ) -> EventResult {
    match Equality::from(bound.pointer.proxy.as_ref() == Some(pointer)) {
      Equality::Equal => {}
      Equality::Unequal => return Ok(()),
    }

    match bound.seat_events.as_mut() {
      Some(events) => Self::forward_pointer(events, bound.up.as_ref(), event, pointer),
      None => Self::local_pointer(bound, event),
    }
  }
}

impl Bound {
  fn forward_pointer(
    events: &mut Vec<SeatEvent>,
    up: Option<&Up>,
    event: wl_pointer::Event,
    pointer: &wl_pointer::WlPointer,
  ) -> EventResult {
    let Ok(surface) = crate::heard::pointer_surface(&event);
    let Ok(route) = seat_route(up, surface);

    match route {
      SeatRoute::Deliver => {}
      SeatRoute::Ignore => return Ok(()),
    }

    let Ok(serial) = crate::heard::pointer_enter_serial(&event);

    match serial {
      Some(serial_2) => pointer.set_cursor(serial_2, None, 0, 0),
      None => {}
    }

    events.push(SeatEvent::Pointer(event));
    Ok(())
  }

  fn local_pointer(bound: &mut Self, event: wl_pointer::Event) -> EventResult {
    let Ok(heard) = crate::heard::pointer(event);

    match heard {
      crate::heard::Pointer::Enter {
        serial,
        surface,
        surface_x,
        surface_y,
      } => {
        let Ok(route) = seat_route(bound.up.as_ref(), Some(&surface));

        match route {
          SeatRoute::Deliver => {}
          SeatRoute::Ignore => return Ok(()),
        }

        let Ok(()) = bound.pointer_entered(serial, (surface_x, surface_y));
      }
      other @ (crate::heard::Pointer::Motion { .. }
      | crate::heard::Pointer::Leave { .. }
      | crate::heard::Pointer::Axis { .. }
      | crate::heard::Pointer::Button { .. }
      | crate::heard::Pointer::Other) => return Self::pointer_movement(bound, other),
    }

    Ok(())
  }

  fn pointer_movement(bound: &mut Self, heard: crate::heard::Pointer) -> EventResult {
    match heard {
      crate::heard::Pointer::Motion {
        surface_x,
        surface_y,
        ..
      } => {
        let focus = match bound.pointer.focus.as_mut() {
          Some(focus) => focus,
          None => return Ok(()),
        };
        let Ok(moved) = pointer_moved(&mut focus.at, (surface_x, surface_y));

        bound.pointer_events.extend(moved);
      }
      other @ (crate::heard::Pointer::Enter { .. }
      | crate::heard::Pointer::Leave { .. }
      | crate::heard::Pointer::Axis { .. }
      | crate::heard::Pointer::Button { .. }
      | crate::heard::Pointer::Other) => return Self::pointer_departure(bound, other),
    }

    Ok(())
  }

  fn pointer_departure(bound: &mut Self, heard: crate::heard::Pointer) -> EventResult {
    match heard {
      crate::heard::Pointer::Leave { surface } => {
        let Ok(route) = seat_route(bound.up.as_ref(), Some(&surface));

        match route {
          SeatRoute::Deliver => {
            let Ok(()) = bound.pointer_left();
          }
          SeatRoute::Ignore => {}
        }
      }
      other @ (crate::heard::Pointer::Enter { .. }
      | crate::heard::Pointer::Motion { .. }
      | crate::heard::Pointer::Axis { .. }
      | crate::heard::Pointer::Button { .. }
      | crate::heard::Pointer::Other) => return Self::pointer_controls(bound, other),
    }

    Ok(())
  }

  fn pointer_controls(bound: &mut Self, heard: crate::heard::Pointer) -> EventResult {
    match heard {
      crate::heard::Pointer::Axis { axis, value, .. } => match axis {
        wayland_client::WEnum::Value(wl_pointer::Axis::VerticalScroll) => {
          bound
            .pointer_events
            .push(PointerEvent::Scrolled { by: value });
        }
        wayland_client::WEnum::Value(wl_pointer::Axis::HorizontalScroll)
        | wayland_client::WEnum::Value(_)
        | wayland_client::WEnum::Unknown(_) => {}
      },
      crate::heard::Pointer::Button {
        state,
        serial,
        button,
        ..
      } => {
        let Ok(()) = bound.pointer_button(state, PointerButton { serial, button });
      }
      crate::heard::Pointer::Enter { .. }
      | crate::heard::Pointer::Motion { .. }
      | crate::heard::Pointer::Leave { .. }
      | crate::heard::Pointer::Other => {}
    }

    Ok(())
  }
}

#[cfg(test)]
mod pointer_tests {
  use super::*;

  #[test]
  fn a_motion_at_the_entered_position_leaves_the_highlight_alone() {
    let mut at = (512.0, 280.0);
    let Ok(moved) = pointer_moved(&mut at, (512.0, 280.0));

    assert_eq!(moved, None);
  }

  #[test]
  fn moving_after_entering_still_reaches_the_panel() {
    let mut at = (512.0, 280.0);
    let Ok(moved) = pointer_moved(&mut at, (512.0, 281.0));
    let Ok(resting) = pointer_moved(&mut at, (512.0, 281.0));
    let Ok(back) = pointer_moved(&mut at, (512.0, 280.0));

    assert_eq!(moved, Some(PointerEvent::Moved { at: (512.0, 281.0) }));
    assert_eq!(resting, None);
    assert_eq!(back, Some(PointerEvent::Moved { at: (512.0, 280.0) }));
    assert_eq!(at, (512.0, 280.0));
  }
}

delegate_dispatch!(Bound: [wl_touch::WlTouch: ()] => QueueEvents);

impl HandleEvent<wl_touch::WlTouch, ()> for Bound {
  fn event(
    bound: &mut Self,
    touch: &wl_touch::WlTouch,
    event: wl_touch::Event,
    _held: &(),
    _hand: &QueueHandle<Self>,
  ) -> EventResult {
    match Equality::from(bound.touch.as_ref() == Some(touch)) {
      Equality::Equal => {}
      Equality::Unequal => return Ok(()),
    }

    match bound.seat_events.as_mut() {
      Some(events) => {
        events.push(SeatEvent::Touch(event));
        return Ok(());
      }
      None => {}
    }

    Self::local_touch(bound, event)
  }
}

impl Bound {
  fn local_touch(bound: &mut Self, event: wl_touch::Event) -> EventResult {
    let Ok(heard) = crate::heard::touch(event);
    let gesture = match heard {
      crate::heard::Touch::Down {
        surface, id, x, y, ..
      } => {
        return Self::touch_down(bound, &surface, Touch::Down { id, at: (x, y) });
      }
      crate::heard::Touch::Motion { id, x, y, .. } => Touch::Moved { id, at: (x, y) },
      crate::heard::Touch::Up { id, .. } => Touch::Up { id },
      crate::heard::Touch::Cancel => Touch::Cancelled,
      crate::heard::Touch::Frame | crate::heard::Touch::Other => return Ok(()),
    };
    Self::gesture(bound, gesture)
  }

  fn touch_down(
    bound: &mut Self,
    surface: &wl_surface::WlSurface,
    gesture: Touch,
  ) -> EventResult {
    let Ok(route) = seat_route(bound.up.as_ref(), Some(surface));

    match route {
      SeatRoute::Deliver => Self::gesture(bound, gesture),
      SeatRoute::Ignore => Ok(()),
    }
  }

  fn gesture(bound: &mut Self, gesture: Touch) -> EventResult {
    let Ok(heard_2) = bound.fingers.handle_touch(gesture);

    match heard_2 {
      Some(event) => {
        let Ok(()) = bound.queue_button(event);
      }
      None => {}
    }

    Ok(())
  }
}

delegate_noop!(Bound: ignore wl_compositor::WlCompositor);
delegate_noop!(Bound: ignore wl_surface::WlSurface);
delegate_noop!(Bound: ignore wl_region::WlRegion);
delegate_noop!(Bound: ignore wl_subcompositor::WlSubcompositor);
delegate_noop!(Bound: ignore wl_subsurface::WlSubsurface);
delegate_noop!(Bound: ignore wp_cursor_shape_manager_v1::WpCursorShapeManagerV1);
delegate_noop!(Bound: ignore wp_cursor_shape_device_v1::WpCursorShapeDeviceV1);
delegate_noop!(Bound: ignore zwp_text_input_manager_v3::ZwpTextInputManagerV3);
delegate_noop!(Bound: ignore zwp_keyboard_shortcuts_inhibit_manager_v1::ZwpKeyboardShortcutsInhibitManagerV1);
delegate_noop!(Bound: ignore wl_shm::WlShm);
delegate_noop!(Bound: ignore wl_shm_pool::WlShmPool);
delegate_noop!(Bound: ignore zwlr_layer_shell_v1::ZwlrLayerShellV1);
delegate_noop!(Bound: ignore ext_session_lock_manager_v1::ExtSessionLockManagerV1);
delegate_noop!(Bound: ignore wl_output::WlOutput);
delegate_noop!(Bound: ignore wp_viewporter::WpViewporter);
delegate_noop!(Bound: ignore wp_viewport::WpViewport);
delegate_noop!(Bound: ignore wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1);
delegate_noop!(Bound: ignore zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1);

delegate_dispatch!(Bound: [zwp_relative_pointer_v1::ZwpRelativePointerV1: ()] => QueueEvents);

impl HandleEvent<zwp_relative_pointer_v1::ZwpRelativePointerV1, ()> for Bound {
  fn event(
    bound: &mut Self,
    pointer: &zwp_relative_pointer_v1::ZwpRelativePointerV1,
    event: zwp_relative_pointer_v1::Event,
    _: &(),
    _: &QueueHandle<Self>,
  ) -> EventResult {
    let active = bound
      .pointer
      .relative
      .as_ref()
      .and_then(|relative| relative.device.as_ref());

    match (
      Equality::from(active == Some(pointer)),
      bound.seat_events.as_mut(),
    ) {
      (Equality::Equal, Some(events)) => events.push(SeatEvent::RelativePointer(event)),
      (Equality::Equal, None) | (Equality::Unequal, _) => {}
    }

    Ok(())
  }
}

delegate_dispatch!(Bound: [zwp_text_input_v3::ZwpTextInputV3: ()] => QueueEvents);

impl From<SeatRoute> for TextFocus {
  fn from(route: SeatRoute) -> Self {
    match route {
      SeatRoute::Deliver => Self::Entered,
      SeatRoute::Ignore => Self::Left,
    }
  }
}

impl HandleEvent<zwp_text_input_v3::ZwpTextInputV3, ()> for Bound {
  fn event(
    bound: &mut Self,
    _: &zwp_text_input_v3::ZwpTextInputV3,
    event: zwp_text_input_v3::Event,
    _: &(),
    _: &QueueHandle<Self>,
  ) -> EventResult {
    let input = match bound.text_input.as_mut() {
      Some(input) => input,
      None => return Ok(()),
    };

    let Ok(heard) = crate::heard::text_input(event);

    match heard {
      crate::heard::TextInput::Enter { surface } => {
        let Ok(route) = seat_route(bound.up.as_ref(), Some(&surface));
        input.focus(TextFocus::from(route))
      }
      crate::heard::TextInput::Leave => input.focus(TextFocus::Left),
      edit @ (crate::heard::TextInput::PreeditString { .. }
      | crate::heard::TextInput::CommitString { .. }
      | crate::heard::TextInput::DeleteSurroundingText { .. }
      | crate::heard::TextInput::Done { .. }
      | crate::heard::TextInput::Other) => input.edited(edit),
    }
  }
}

delegate_dispatch!(Bound: [wl_callback::WlCallback: AnimationCallback] => QueueEvents);

impl HandleEvent<wl_callback::WlCallback, AnimationCallback> for Bound {
  fn event(
    bound: &mut Self,
    callback: &wl_callback::WlCallback,
    _event: wl_callback::Event,
    _animation: &AnimationCallback,
    _hand: &QueueHandle<Self>,
  ) -> EventResult {
    match Equality::from(bound.animation.as_ref() == Some(callback)) {
      Equality::Equal => bound.animation = None,
      Equality::Unequal => {}
    }

    Ok(())
  }
}

delegate_dispatch!(Bound: [wl_buffer::WlBuffer: ()] => QueueEvents);

impl HandleEvent<wl_buffer::WlBuffer, ()> for Bound {
  fn event(
    bound: &mut Self,
    buffer: &wl_buffer::WlBuffer,
    event: wl_buffer::Event,
    _held: &(),
    _hand: &QueueHandle<Self>,
  ) -> EventResult {
    let Ok(heard) = crate::heard::buffer(event);

    match heard {
      crate::heard::Buffer::Release => {
        let region_frames = bound
          .region
          .iter_mut()
          .flat_map(|layer| layer.shown.iter_mut().chain(layer.spare.iter_mut()));

        for frame in bound
          .shown
          .iter_mut()
          .chain(bound.spare.iter_mut())
          .chain(region_frames)
        {
          let Ok(held) = frame.storage.buffer();

          match Equality::from(held == buffer) {
            Equality::Equal => {
              let Ok(()) = frame.ownership.request(BufferEvent::Release);
            }
            Equality::Unequal => {}
          }
        }
      }
      crate::heard::Buffer::Other => {}
    }

    Ok(())
  }
}

delegate_dispatch!(Bound: [wp_presentation::WpPresentation: ()] => QueueEvents);

impl HandleEvent<wp_presentation::WpPresentation, ()> for Bound {
  fn event(
    bound: &mut Self,
    _presentation: &wp_presentation::WpPresentation,
    event: wp_presentation::Event,
    _held: &(),
    _hand: &QueueHandle<Self>,
  ) -> EventResult {
    let Ok(heard) = crate::heard::presentation(event);

    match heard {
      crate::heard::Presentation::ClockId { clk_id } => bound.clock = Some(clk_id),
      crate::heard::Presentation::Other => {}
    }

    Ok(())
  }
}

delegate_dispatch!(Bound: [wp_presentation_feedback::WpPresentationFeedback: Committed] => QueueEvents);

impl HandleEvent<wp_presentation_feedback::WpPresentationFeedback, Committed> for Bound {
  fn event(
    bound: &mut Self,
    _feedback: &wp_presentation_feedback::WpPresentationFeedback,
    event: wp_presentation_feedback::Event,
    committed: &Committed,
    _hand: &QueueHandle<Self>,
  ) -> EventResult {
    let (tally, clock) = match (bound.timing.as_mut(), bound.clock) {
      (Some(tally), Some(clock)) => (tally, clock),
      (None, _) | (_, None) => return Ok(()),
    };

    let Ok(heard) = crate::heard::presentation_feedback(event);

    match heard {
      crate::heard::PresentationFeedback::Presented {
        tv_sec_hi,
        tv_sec_lo,
        tv_nsec,
        refresh,
      } => {
        let seconds = u64::from(tv_sec_hi)
          .within_limits_multiply(SECONDS_IN_THE_HIGH_WORD)
          .within_limits_add(u64::from(tv_sec_lo));
        let at = Duration::new(seconds, tv_nsec);
        let refresh_2 = Duration::from_nanos(u64::from(refresh));

        let Ok(()) = LocalTiming::run(tally.presented(
          *committed,
          Presented {
            clock,
            at,
            refresh: refresh_2,
          },
        ));
      }
      crate::heard::PresentationFeedback::Discarded => {
        let Ok(()) = tally.discarded(*committed);
      }
      crate::heard::PresentationFeedback::Other => {}
    }

    Ok(())
  }
}

delegate_dispatch!(Bound: [wp_presentation_feedback::WpPresentationFeedback: DrawingId] => QueueEvents);

impl HandleEvent<wp_presentation_feedback::WpPresentationFeedback, DrawingId> for Bound {
  fn event(
    bound: &mut Self,
    _feedback: &wp_presentation_feedback::WpPresentationFeedback,
    event: wp_presentation_feedback::Event,
    notice: &DrawingId,
    _hand: &QueueHandle<Self>,
  ) -> EventResult {
    let Ok(heard) = crate::heard::presentation_feedback(event);
    let finished = match heard {
      crate::heard::PresentationFeedback::Presented { .. } => Drawing::Presented,
      crate::heard::PresentationFeedback::Discarded => Drawing::Discarded,
      crate::heard::PresentationFeedback::Other => return Ok(()),
    };

    let Ok(()) = finish_drawing(&mut bound.drawing, *notice, finished);

    Ok(())
  }
}

enum SeatRoute {
  Deliver,
  Ignore,
}

fn seat_route(
  owner: Option<&Up>,
  surface: Option<&wl_surface::WlSurface>,
) -> Result<SeatRoute, Never> {
  Ok(match (owner, surface) {
    (Some(up), Some(target)) => match Equality::from(up.surface == *target) {
      Equality::Equal => SeatRoute::Deliver,
      Equality::Unequal => SeatRoute::Ignore,
    },
    (None, Some(_)) => SeatRoute::Ignore,
    (_, None) => SeatRoute::Deliver,
  })
}
