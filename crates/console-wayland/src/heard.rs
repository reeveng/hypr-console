//! Domain events this desktop reads from Wayland's open protocol enums.

#![cfg_attr(
  dylint_lib = "explicit016_no_wildcard_arm",
  allow(
    explicit016_no_wildcard_arm,
    reason = "a Wayland protocol enum is somebody else's and is marked non_exhaustive, so the compiler demands an arm for the events this version of the protocol has not heard of; the conversion names every event this desktop acts on and answers Other for the rest"
  )
)]

use std::os::fd::OwnedFd;

use console_core_never::Never;
use wayland_client::WEnum;
use wayland_client::protocol::{
  wl_buffer, wl_keyboard, wl_pointer, wl_registry, wl_seat, wl_shm, wl_surface, wl_touch,
};
use wayland_protocols::ext::foreign_toplevel_list::v1::client::{
  ext_foreign_toplevel_handle_v1, ext_foreign_toplevel_list_v1,
};
use wayland_protocols::ext::image_copy_capture::v1::client::{
  ext_image_copy_capture_frame_v1, ext_image_copy_capture_session_v1,
};
use wayland_protocols::ext::session_lock::v1::client::{
  ext_session_lock_surface_v1, ext_session_lock_v1,
};
use wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_v1;
use wayland_protocols::wp::keyboard_shortcuts_inhibit::zv1::client::zwp_keyboard_shortcuts_inhibitor_v1;
use wayland_protocols::wp::presentation_time::client::{
  wp_presentation, wp_presentation_feedback,
};
use wayland_protocols::wp::text_input::zv3::client::zwp_text_input_v3;
use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};
use wayland_protocols::xdg::xdg_output::zv1::client::zxdg_output_v1;
use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_surface_v1;

pub enum Registry {
  Global {
    name: u32,
    interface: String,
    version: u32,
  },
  GlobalRemove {
    name: u32,
  },
  Other,
}

pub enum OutputSize {
  Logical { width: i32, height: i32 },
  Other,
}

pub enum LayerSurface {
  Configure {
    serial: u32,
    width: u32,
    height: u32,
  },
  Closed,
  Other,
}

pub enum Surface {
  PreferredBufferScale { factor: i32 },
  Other,
}

pub enum FractionalScale {
  Preferred { scale: u32 },
  Other,
}

pub enum Seat {
  Capabilities(WEnum<wl_seat::Capability>),
  Other,
}

pub enum Buffer {
  Release,
  Other,
}

pub enum WmBase {
  Ping { serial: u32 },
  Other,
}

pub enum XdgSurface {
  Configure { serial: u32 },
  Other,
}

pub enum Toplevel {
  Configure { width: i32, height: i32 },
  Close,
  Other,
}

pub enum SessionLock {
  Locked,
  Finished,
  Other,
}

pub enum LockSurface {
  Configure {
    serial: u32,
    width: u32,
    height: u32,
  },
  Other,
}

pub enum ShortcutInhibitor {
  Active,
  Inactive,
  Other,
}

pub enum Keyboard {
  Keymap {
    format: WEnum<wl_keyboard::KeymapFormat>,
    fd: OwnedFd,
    size: u32,
  },
  Enter {
    surface: wl_surface::WlSurface,
    keys: Vec<u8>,
  },
  Leave {
    surface: wl_surface::WlSurface,
  },
  Modifiers {
    mods_depressed: u32,
    mods_latched: u32,
    mods_locked: u32,
    group: u32,
  },
  RepeatInfo {
    rate: i32,
    delay: i32,
  },
  Key {
    key: u32,
    time: u32,
    state: WEnum<wl_keyboard::KeyState>,
  },
  Other,
}

pub enum Pointer {
  Enter {
    serial: u32,
    surface: wl_surface::WlSurface,
    surface_x: f64,
    surface_y: f64,
  },
  Leave {
    surface: wl_surface::WlSurface,
  },
  Motion {
    time: u32,
    surface_x: f64,
    surface_y: f64,
  },
  Button {
    serial: u32,
    time: u32,
    button: u32,
    state: WEnum<wl_pointer::ButtonState>,
  },
  Axis {
    time: u32,
    axis: WEnum<wl_pointer::Axis>,
    value: f64,
  },
  Other,
}

pub enum Touch {
  Down {
    serial: u32,
    time: u32,
    surface: wl_surface::WlSurface,
    id: i32,
    x: f64,
    y: f64,
  },
  Up {
    serial: u32,
    time: u32,
    id: i32,
  },
  Motion {
    time: u32,
    id: i32,
    x: f64,
    y: f64,
  },
  Frame,
  Cancel,
  Other,
}

pub enum Presentation {
  ClockId { clk_id: u32 },
  Other,
}

pub enum PresentationFeedback {
  Presented {
    tv_sec_hi: u32,
    tv_sec_lo: u32,
    tv_nsec: u32,
    refresh: u32,
  },
  Discarded,
  Other,
}

pub enum TextInput {
  Enter {
    surface: wl_surface::WlSurface,
  },
  Leave,
  PreeditString {
    text: Option<String>,
    cursor_begin: i32,
    cursor_end: i32,
  },
  CommitString {
    text: Option<String>,
  },
  DeleteSurroundingText {
    before_length: u32,
    after_length: u32,
  },
  Done {
    serial: u32,
  },
  Other,
}

pub enum ToplevelList {
  Toplevel {
    toplevel: ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1,
  },
  Other,
}

pub enum ToplevelHandle {
  Identifier { identifier: String },
  Closed,
  Other,
}

pub enum CaptureSession {
  BufferSize { width: u32, height: u32 },
  ShmFormat { format: WEnum<wl_shm::Format> },
  Done,
  Stopped,
  Other,
}

pub enum CaptureFrame {
  Ready,
  Failed,
  Other,
}

pub fn registry(event: wl_registry::Event) -> Result<Registry, Never> {
  Ok(match event {
    wl_registry::Event::Global {
      name,
      interface,
      version,
    } => Registry::Global {
      name,
      interface,
      version,
    },
    wl_registry::Event::GlobalRemove { name } => Registry::GlobalRemove { name },
    _ => Registry::Other,
  })
}

pub fn output_size(event: zxdg_output_v1::Event) -> Result<OutputSize, Never> {
  Ok(match event {
    zxdg_output_v1::Event::LogicalSize { width, height } => OutputSize::Logical { width, height },
    _ => OutputSize::Other,
  })
}

pub fn layer_surface(event: zwlr_layer_surface_v1::Event) -> Result<LayerSurface, Never> {
  Ok(match event {
    zwlr_layer_surface_v1::Event::Configure {
      serial,
      width,
      height,
    } => LayerSurface::Configure {
      serial,
      width,
      height,
    },
    zwlr_layer_surface_v1::Event::Closed => LayerSurface::Closed,
    _ => LayerSurface::Other,
  })
}

pub fn surface(event: wl_surface::Event) -> Result<Surface, Never> {
  Ok(match event {
    wl_surface::Event::PreferredBufferScale { factor } => {
      Surface::PreferredBufferScale { factor }
    }
    _ => Surface::Other,
  })
}

pub fn fractional_scale(event: wp_fractional_scale_v1::Event) -> Result<FractionalScale, Never> {
  Ok(match event {
    wp_fractional_scale_v1::Event::PreferredScale { scale } => {
      FractionalScale::Preferred { scale }
    }
    _ => FractionalScale::Other,
  })
}

pub fn seat(event: wl_seat::Event) -> Result<Seat, Never> {
  Ok(match event {
    wl_seat::Event::Capabilities { capabilities } => Seat::Capabilities(capabilities),
    _ => Seat::Other,
  })
}

pub fn buffer(event: wl_buffer::Event) -> Result<Buffer, Never> {
  Ok(match event {
    wl_buffer::Event::Release => Buffer::Release,
    _ => Buffer::Other,
  })
}

pub fn wm_base(event: xdg_wm_base::Event) -> Result<WmBase, Never> {
  Ok(match event {
    xdg_wm_base::Event::Ping { serial } => WmBase::Ping { serial },
    _ => WmBase::Other,
  })
}

pub fn xdg_surface(event: xdg_surface::Event) -> Result<XdgSurface, Never> {
  Ok(match event {
    xdg_surface::Event::Configure { serial } => XdgSurface::Configure { serial },
    _ => XdgSurface::Other,
  })
}

pub fn toplevel(event: xdg_toplevel::Event) -> Result<Toplevel, Never> {
  Ok(match event {
    xdg_toplevel::Event::Configure { width, height, .. } => Toplevel::Configure { width, height },
    xdg_toplevel::Event::Close => Toplevel::Close,
    _ => Toplevel::Other,
  })
}

pub fn session_lock(event: ext_session_lock_v1::Event) -> Result<SessionLock, Never> {
  Ok(match event {
    ext_session_lock_v1::Event::Locked => SessionLock::Locked,
    ext_session_lock_v1::Event::Finished => SessionLock::Finished,
    _ => SessionLock::Other,
  })
}

pub fn lock_surface(event: ext_session_lock_surface_v1::Event) -> Result<LockSurface, Never> {
  Ok(match event {
    ext_session_lock_surface_v1::Event::Configure {
      serial,
      width,
      height,
    } => LockSurface::Configure {
      serial,
      width,
      height,
    },
    _ => LockSurface::Other,
  })
}

pub fn shortcut_inhibitor(
  event: zwp_keyboard_shortcuts_inhibitor_v1::Event,
) -> Result<ShortcutInhibitor, Never> {
  Ok(match event {
    zwp_keyboard_shortcuts_inhibitor_v1::Event::Active => ShortcutInhibitor::Active,
    zwp_keyboard_shortcuts_inhibitor_v1::Event::Inactive => ShortcutInhibitor::Inactive,
    _ => ShortcutInhibitor::Other,
  })
}

pub fn keyboard_surface(
  event: &wl_keyboard::Event,
) -> Result<Option<&wl_surface::WlSurface>, Never> {
  Ok(match event {
    wl_keyboard::Event::Enter { surface, .. } | wl_keyboard::Event::Leave { surface, .. } => {
      Some(surface)
    }
    _ => None,
  })
}

pub fn pointer_surface(
  event: &wl_pointer::Event,
) -> Result<Option<&wl_surface::WlSurface>, Never> {
  Ok(match event {
    wl_pointer::Event::Enter { surface, .. } | wl_pointer::Event::Leave { surface, .. } => {
      Some(surface)
    }
    _ => None,
  })
}

pub fn pointer_enter_serial(event: &wl_pointer::Event) -> Result<Option<u32>, Never> {
  Ok(match event {
    wl_pointer::Event::Enter { serial, .. } => Some(*serial),
    _ => None,
  })
}

pub fn keyboard(event: wl_keyboard::Event) -> Result<Keyboard, Never> {
  Ok(match event {
    wl_keyboard::Event::Keymap { format, fd, size } => Keyboard::Keymap { format, fd, size },
    wl_keyboard::Event::Enter { surface, keys, .. } => Keyboard::Enter { surface, keys },
    wl_keyboard::Event::Leave { surface, .. } => Keyboard::Leave { surface },
    other => {
      let Ok(mapped) = keyboard_state(other);
      mapped
    }
  })
}

fn keyboard_state(event: wl_keyboard::Event) -> Result<Keyboard, Never> {
  Ok(match event {
    wl_keyboard::Event::Modifiers {
      mods_depressed,
      mods_latched,
      mods_locked,
      group,
      ..
    } => Keyboard::Modifiers {
      mods_depressed,
      mods_latched,
      mods_locked,
      group,
    },
    wl_keyboard::Event::RepeatInfo { rate, delay } => Keyboard::RepeatInfo { rate, delay },
    wl_keyboard::Event::Key {
      key, time, state, ..
    } => Keyboard::Key { key, time, state },
    _ => Keyboard::Other,
  })
}

pub fn pointer(event: wl_pointer::Event) -> Result<Pointer, Never> {
  Ok(match event {
    wl_pointer::Event::Enter {
      serial,
      surface,
      surface_x,
      surface_y,
    } => Pointer::Enter {
      serial,
      surface,
      surface_x,
      surface_y,
    },
    wl_pointer::Event::Leave { surface, .. } => Pointer::Leave { surface },
    wl_pointer::Event::Motion {
      time,
      surface_x,
      surface_y,
    } => Pointer::Motion {
      time,
      surface_x,
      surface_y,
    },
    other => {
      let Ok(mapped) = pointer_action(other);
      mapped
    }
  })
}

fn pointer_action(event: wl_pointer::Event) -> Result<Pointer, Never> {
  Ok(match event {
    wl_pointer::Event::Button {
      serial,
      time,
      button,
      state,
    } => Pointer::Button {
      serial,
      time,
      button,
      state,
    },
    wl_pointer::Event::Axis {
      time, axis, value, ..
    } => Pointer::Axis { time, axis, value },
    _ => Pointer::Other,
  })
}

pub fn touch(event: wl_touch::Event) -> Result<Touch, Never> {
  Ok(match event {
    wl_touch::Event::Down {
      serial,
      time,
      surface,
      id,
      x,
      y,
    } => Touch::Down {
      serial,
      time,
      surface,
      id,
      x,
      y,
    },
    wl_touch::Event::Up {
      serial, time, id, ..
    } => Touch::Up { serial, time, id },
    wl_touch::Event::Motion { time, id, x, y } => Touch::Motion { time, id, x, y },
    other => {
      let Ok(mapped) = touch_sequence(other);
      mapped
    }
  })
}

fn touch_sequence(event: wl_touch::Event) -> Result<Touch, Never> {
  Ok(match event {
    wl_touch::Event::Frame => Touch::Frame,
    wl_touch::Event::Cancel => Touch::Cancel,
    _ => Touch::Other,
  })
}

pub fn presentation(event: wp_presentation::Event) -> Result<Presentation, Never> {
  Ok(match event {
    wp_presentation::Event::ClockId { clk_id } => Presentation::ClockId { clk_id },
    _ => Presentation::Other,
  })
}

pub fn presentation_feedback(
  event: wp_presentation_feedback::Event,
) -> Result<PresentationFeedback, Never> {
  Ok(match event {
    wp_presentation_feedback::Event::Presented {
      tv_sec_hi,
      tv_sec_lo,
      tv_nsec,
      refresh,
      ..
    } => PresentationFeedback::Presented {
      tv_sec_hi,
      tv_sec_lo,
      tv_nsec,
      refresh,
    },
    wp_presentation_feedback::Event::Discarded => PresentationFeedback::Discarded,
    _ => PresentationFeedback::Other,
  })
}

pub fn text_input(event: zwp_text_input_v3::Event) -> Result<TextInput, Never> {
  Ok(match event {
    zwp_text_input_v3::Event::Enter { surface } => TextInput::Enter { surface },
    zwp_text_input_v3::Event::Leave { .. } => TextInput::Leave,
    other => {
      let Ok(mapped) = edited_text(other);
      mapped
    }
  })
}

fn edited_text(event: zwp_text_input_v3::Event) -> Result<TextInput, Never> {
  Ok(match event {
    zwp_text_input_v3::Event::PreeditString {
      text,
      cursor_begin,
      cursor_end,
    } => TextInput::PreeditString {
      text,
      cursor_begin,
      cursor_end,
    },
    zwp_text_input_v3::Event::CommitString { text } => TextInput::CommitString { text },
    zwp_text_input_v3::Event::DeleteSurroundingText {
      before_length,
      after_length,
    } => TextInput::DeleteSurroundingText {
      before_length,
      after_length,
    },
    zwp_text_input_v3::Event::Done { serial } => TextInput::Done { serial },
    _ => TextInput::Other,
  })
}

pub fn toplevel_list(event: ext_foreign_toplevel_list_v1::Event) -> Result<ToplevelList, Never> {
  Ok(match event {
    ext_foreign_toplevel_list_v1::Event::Toplevel { toplevel } => {
      ToplevelList::Toplevel { toplevel }
    }
    _ => ToplevelList::Other,
  })
}

pub fn toplevel_handle(
  event: ext_foreign_toplevel_handle_v1::Event,
) -> Result<ToplevelHandle, Never> {
  Ok(match event {
    ext_foreign_toplevel_handle_v1::Event::Identifier { identifier } => {
      ToplevelHandle::Identifier { identifier }
    }
    ext_foreign_toplevel_handle_v1::Event::Closed => ToplevelHandle::Closed,
    _ => ToplevelHandle::Other,
  })
}

pub fn capture_session(
  event: ext_image_copy_capture_session_v1::Event,
) -> Result<CaptureSession, Never> {
  Ok(match event {
    ext_image_copy_capture_session_v1::Event::BufferSize { width, height } => {
      CaptureSession::BufferSize { width, height }
    }
    ext_image_copy_capture_session_v1::Event::ShmFormat { format } => {
      CaptureSession::ShmFormat { format }
    }
    ext_image_copy_capture_session_v1::Event::Done => CaptureSession::Done,
    ext_image_copy_capture_session_v1::Event::Stopped => CaptureSession::Stopped,
    _ => CaptureSession::Other,
  })
}

pub fn capture_frame(
  event: ext_image_copy_capture_frame_v1::Event,
) -> Result<CaptureFrame, Never> {
  Ok(match event {
    ext_image_copy_capture_frame_v1::Event::Ready => CaptureFrame::Ready,
    ext_image_copy_capture_frame_v1::Event::Failed { .. } => CaptureFrame::Failed,
    _ => CaptureFrame::Other,
  })
}
