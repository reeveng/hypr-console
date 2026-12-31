//! Wayland delivery for a physical seat. The Linux adapter supplies input
//! reports, independent of the window and Wayland resource state.

use crate::desktop::{Desktop, modifier_for};
use crate::protocol::{HandleRequest, RequestContext, unsupported_request};
use console_compositor_core::input::{self, Axis, Press, Scroll, pointer};
use console_core_atomic_writes::filesystem::FileSystem;
use console_core_atomic_writes::{Effect, filesystem, run_shared};
use console_core_computer_concepts::{Bit, Equality};
use console_core_geometry::{Point, Rectangle};
use console_core_interprocess_communication::shared_memory::{
  SealedMemory, SealedMemoryProvider, sealed_bytes,
};
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_number_conversion::fixed_index;
use console_input_event_devices::keys::KeyCode;
use console_input_keymaps::{Context, DiagnosticKind, Group};
use console_operating_system::keyboard::Layout;
use console_operating_system::wayland::key_array::{held_key_array, held_key_codes};
use console_operating_system::wayland::key_repeat::RepeatInfo;
use console_operating_system::wayland::server::backend::{ClientId, ObjectId};
use console_operating_system::wayland::server::protocol::{
  wl_keyboard, wl_pointer, wl_seat, wl_surface,
};
use console_operating_system::wayland::server::{
  Client, DataInit, DisplayHandle, GlobalDispatch, New, Resource,
};
use std::collections::{BTreeSet, VecDeque};
use std::fs::File;
use std::io;
use std::os::fd::AsFd;

pub mod relative;
mod touch;
mod virtual_input;
pub use touch::Cancel;

pub struct PointerTarget {
  pub surface: wl_surface::WlSurface,
  pub root: wl_surface::WlSurface,
  pub local: Point<i32>,
  pub area: Rectangle<i32>,
}

pub enum AbsoluteMotion {
  Deliver,
  Suppress,
}

#[derive(Default)]
enum PointerFocus {
  #[default]
  Outside,
  Inside {
    target: PointerTarget,
    entered: u32,
    cursor: CursorSelection,
  },
}

enum PointerMotion {
  Unchanged,
  Moved,
  Redirected {
    previous: Option<wl_surface::WlSurface>,
  },
}

impl PointerFocus {
  fn target(&self) -> Result<Option<&PointerTarget>, Never> {
    Ok(match self {
      Self::Inside { target, .. } => Some(target),
      Self::Outside => None,
    })
  }

  fn redirect(
    &mut self,
    next: Option<PointerTarget>,
    serial: u32,
  ) -> Result<PointerMotion, Never> {
    let earlier = std::mem::take(self);
    let (focus, motion) = match (earlier, next) {
      (Self::Outside, None) => (Self::Outside, PointerMotion::Unchanged),
      (Self::Outside, Some(target)) => (
        Self::Inside {
          target,
          entered: serial,
          cursor: CursorSelection::Default,
        },
        PointerMotion::Redirected { previous: None },
      ),
      (Self::Inside { target, .. }, None) => (
        Self::Outside,
        PointerMotion::Redirected {
          previous: Some(target.surface),
        },
      ),
      (
        Self::Inside {
          target: previous,
          entered,
          cursor,
        },
        Some(target),
      ) => match Equality::from(previous.surface == target.surface) {
        Equality::Equal => {
          let motion = match Equality::from(previous.local == target.local) {
            Equality::Equal => PointerMotion::Unchanged,
            Equality::Unequal => PointerMotion::Moved,
          };

          (
            Self::Inside {
              target,
              entered,
              cursor,
            },
            motion,
          )
        }
        Equality::Unequal => (
          Self::Inside {
            target,
            entered: serial,
            cursor: CursorSelection::Default,
          },
          PointerMotion::Redirected {
            previous: Some(previous.surface),
          },
        ),
      },
    };
    *self = focus;

    Ok(motion)
  }
}

#[derive(Default)]
pub enum CursorSelection {
  #[default]
  Default,
  Hidden,
  Surface(ObjectId),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ClickFocus {
  ClickedWindow,
  Retain,
}

pub enum SelectionAccess {
  Denied,
  Granted,
}

impl From<bool> for SelectionAccess {
  fn from(permitted: bool) -> Self {
    match permitted {
      true => Self::Granted,
      false => Self::Denied,
    }
  }
}

struct Keymap {
  file: File,
  size: u32,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Modifiers {
  pub depressed: u32,
  pub latched: u32,
  pub locked: u32,
  pub group: u32,
}

enum KeyboardSource {
  Physical,
  Host { repeat: RepeatInfo },
}

#[derive(Clone, Copy)]
pub struct EventStamp {
  pub time: u32,
  pub serial: u32,
}

enum InputChange {
  Modified,
  Unchanged,
}

impl From<bool> for InputChange {
  fn from(changed: bool) -> Self {
    match changed {
      true => Self::Modified,
      false => Self::Unchanged,
    }
  }
}

pub struct Seat {
  pub layouts: Vec<String>,
  pub active_layout: u32,
  keymap: Option<Keymap>,
  available: wl_seat::Capability,
  device_capabilities: wl_seat::Capability,
  virtual_pointers: u64,
  seen: wl_seat::Capability,
  resources: Vec<wl_seat::WlSeat>,
  position: Point<i32>,
  pointer_focus: PointerFocus,
  keyboard_focus: Option<wl_surface::WlSurface>,
  virtual_keys: std::collections::HashMap<ObjectId, virtual_input::Keyboard>,
  keys: BTreeSet<u16>,
  buttons: pointer::Buttons<ObjectId, u16, u32>,
  modifiers: Modifiers,
  source: KeyboardSource,
  keyboards: Vec<wl_keyboard::WlKeyboard>,
  pointers: Vec<wl_pointer::WlPointer>,
  relative_pointers: Vec<relative::RelativePointer>,
  touches: touch::Touches,
  serials: VecDeque<(ObjectId, u32)>,
  press_serials: VecDeque<(ObjectId, u32)>,
}

impl Seat {
  pub fn repeat_info(&self) -> Result<RepeatInfo, Never> {
    Ok(match self.source {
      KeyboardSource::Physical => RepeatInfo {
        rate: 25,
        delay: 600,
      },
      KeyboardSource::Host { repeat } => repeat,
    })
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn open<Files: FileSystem, Memory: SealedMemoryProvider>(
    position: Point<i32>,
    available: wl_seat::Capability,
    group: Group<'_>,
  ) -> core::result::Result<
    impl Effect<Self, io::Error, (Files, Memory)>,
    console_core_never::Never,
  > {
    Ok(move |(files, memory): &mut (Files, Memory)| {
      Self::physical(position, available, group, files, memory)
    })
  }

  #[doc = "A saved layout can outlive its symbols file. Fall back only at startup so an explicit layout change still reports the error."]
  fn physical(
    position: Point<i32>,
    available: wl_seat::Capability,
    group: Group<'_>,
    files: &mut impl FileSystem,
    memory: &mut impl SealedMemoryProvider,
  ) -> io::Result<Self> {
    let (layout, map) = match Self::compile_layout(group, files, memory) {
      Ok(map) => (group.layout.to_owned(), map),
      Err(fault) => {
        let fallback = Layout::default();
        let default_group = Group {
          layout: &fallback.name,
          variant: &fallback.variant,
        };

        match (fault.kind(), Equality::from(group == default_group)) {
          (io::ErrorKind::NotFound, Equality::Unequal) => {
            console_core_logging::warn!("{fault}, using {}", fallback.name);
            let map = Self::compile_layout(default_group, files, memory)?;
            (fallback.name, map)
          }
          _ => return Err(fault),
        }
      }
    };
    let capabilities = available | wl_seat::Capability::Keyboard | wl_seat::Capability::Pointer;
    let Ok(mut seat) =
      Self::with_keymap(position, capabilities, Some(map), KeyboardSource::Physical);
    seat.layouts.push(layout);
    Ok(seat)
  }

  fn compile_layout(
    group: Group<'_>,
    files: &mut impl FileSystem,
    memory: &mut impl SealedMemoryProvider,
  ) -> io::Result<Keymap> {
    let Ok(builder) = Context::builder();
    let Ok(context) = builder.build();
    let mut diagnostics = Vec::new();
    let Ok(keymap) = context
      .keymap_from_names(&mut diagnostics, "evdev", &[group])
      .run(files);

    for diagnostic in diagnostics {
      let Ok(kind) = diagnostic.kind();

      match Equality::from(matches!(kind, DiagnosticKind::FileNotFound)) {
        Equality::Equal => {
          return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("cannot load XKB data for {}", group.layout),
          ));
        }
        Equality::Unequal => {}
      }
    }

    let Ok(text) = keymap.format();
    let rendered = text.to_string();
    let chunks = [rendered.as_bytes(), &[0]];
    let SealedMemory { file, length } =
      sealed_bytes("console-compositor-keymap", &chunks).run(memory)?;
    let keymap_size = u32::try_from(length).map_err(io::Error::other)?;

    Ok(Keymap {
      file,
      size: keymap_size,
    })
  }

  pub fn change_layout(
    &mut self,
    layouts: Vec<String>,
    selected: u64,
    serial: u32,
  ) -> io::Result<()> {
    use console_core_atomic_writes::LocalFiles;
    use console_operating_system::shared_memory::LocalMemory;
    let invalid = || io::Error::other("invalid keyboard layout");
    (layouts.len() <= 32).then_some(()).ok_or_else(invalid)?;

    for name in &layouts {
      (1..=64)
        .contains(&name.len())
        .then_some(())
        .ok_or_else(invalid)?;
      name
        .bytes()
        .all(|byte| matches!(byte, b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_' | b'-'))
        .then_some(())
        .ok_or_else(invalid)?;
    }

    let Ok(position) = console_core_number_conversion::index(selected);
    let layout = layouts.get(position).ok_or_else(invalid)?;
    let map = Self::compile_layout(
      Group {
        layout,
        variant: "",
      },
      &mut LocalFiles,
      &mut LocalMemory,
    )?;
    let group = u32::try_from(selected).map_err(io::Error::other)?;
    self.host_keymap(map.file, map.size)?;
    self.layouts = layouts;
    self.active_layout = group;
    let Ok(()) = self.host_modifiers(
      Modifiers {
        group: 0,
        ..self.modifiers
      },
      serial,
    );
    Ok(())
  }

  #[must_use]
  pub fn nested(position: Point<i32>) -> core::result::Result<Self, console_core_never::Never> {
    let Ok(seat) = Self::with_keymap(
      position,
      wl_seat::Capability::empty(),
      None,
      KeyboardSource::Host {
        repeat: RepeatInfo { rate: 0, delay: 0 },
      },
    );

    Ok(seat)
  }

  #[must_use]
  fn with_keymap(
    position: Point<i32>,
    available: wl_seat::Capability,
    keymap: Option<Keymap>,
    source: KeyboardSource,
  ) -> core::result::Result<Self, console_core_never::Never> {
    Ok(Self {
      keymap,
      available,
      layouts: Vec::new(),
      active_layout: 0,
      seen: available,
      device_capabilities: available,
      virtual_pointers: 0,
      resources: Vec::new(),
      position,
      pointer_focus: PointerFocus::Outside,
      keyboard_focus: None,
      virtual_keys: std::collections::HashMap::new(),
      keys: BTreeSet::new(),
      buttons: pointer::Buttons::Idle,
      modifiers: Modifiers::default(),
      source,
      keyboards: Vec::new(),
      pointers: Vec::new(),
      relative_pointers: Vec::new(),
      touches: touch::Touches::default(),
      serials: VecDeque::new(),
      press_serials: VecDeque::new(),
    })
  }

  pub fn host_keymap(&mut self, file: File, size: u32) -> io::Result<()> {
    const MAX_KEYMAP_BYTES: u32 = 4_194_304;

    match size {
      1..=MAX_KEYMAP_BYTES => {}
      _ => {
        return Err({
          let Ok(explicit_value) = invalid_host_keymap();
          explicit_value
        });
      }
    }

    let metadata = run_shared(filesystem::file_metadata(), &file)?;

    match metadata.len().cmp(&u64::from(size)) {
      std::cmp::Ordering::Less => {
        return Err({
          let Ok(explicit_value) = invalid_host_keymap();
          explicit_value
        });
      }
      std::cmp::Ordering::Equal | std::cmp::Ordering::Greater => {}
    }

    let keymap = Keymap { file, size };

    for keyboard in &self.keyboards {
      keyboard.keymap(
        wl_keyboard::KeymapFormat::XkbV1,
        keymap.file.as_fd(),
        keymap.size,
      );
    }

    self.keymap = Some(keymap);

    Ok(())
  }

  pub fn host_repeat(
    &mut self,
    info: RepeatInfo,
  ) -> core::result::Result<(), console_core_never::Never> {
    let repeat = RepeatInfo {
      rate: info.rate.max(0),
      delay: info.delay.max(0),
    };
    self.source = KeyboardSource::Host { repeat };

    for keyboard in self
      .keyboards
      .iter()
      .reject(|keyboard| keyboard.version() < wl_keyboard::EVT_REPEAT_INFO_SINCE)
    {
      keyboard.repeat_info(repeat.rate, repeat.delay);
    }

    Ok(())
  }

  pub fn host_modifiers(
    &mut self,
    modifiers: Modifiers,
    serial: u32,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      self.modifiers = modifiers;

      match self.keyboard_focus.as_ref() {
        Some(surface) => {
          let Ok(keyboards) = client_resources(&self.keyboards, surface);

          for keyboard in keyboards {
            let Ok(()) = self.send_modifiers(keyboard, serial);
          }
        }
        ::core::option::Option::None => {}
      }
    };

    Ok(())
  }

  pub fn host_pressed_keys(
    &mut self,
    held: &[u8],
  ) -> core::result::Result<(), console_core_never::Never> {
    let Ok(keys) = held_key_codes(held);
    self.keys = keys
      .flat_map(|code| match u16::try_from(code) {
        Ok(code_2) => Some(code_2),
        Err(_not_an_evdev_code) => None,
      })
      .collect();

    Ok(())
  }

  pub fn host_keyboard_left(
    &mut self,
    serial: u32,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      self.keys.clear();
      self.modifiers = Modifiers::default();
      self.press_serials.clear();
      self.serials.clear();
      let Ok(()) = self.focus_keyboard(None, serial);
    };

    Ok(())
  }

  pub fn host_pointer_left(
    &mut self,
    stamp: EventStamp,
  ) -> core::result::Result<(), console_core_never::Never> {
    let Ok(_released) = self.cancel_pointer_grab();
    let Ok(()) = self.motion(self.position, None, stamp, AbsoluteMotion::Deliver);

    Ok(())
  }

  #[must_use]
  pub const fn position(&self) -> core::result::Result<Point<i32>, console_core_never::Never> {
    Ok(self.position)
  }

  pub fn relocate(&mut self, position: Point<i32>) -> Result<(), Never> {
    self.position = position;

    Ok(())
  }

  pub fn capabilities(
    &mut self,
    reported: wl_seat::Capability,
  ) -> core::result::Result<(), console_core_never::Never> {
    let devices = match self.source {
      KeyboardSource::Physical => {
        reported | wl_seat::Capability::Keyboard | wl_seat::Capability::Pointer
      }
      KeyboardSource::Host { .. } => reported,
    };

    self.device_capabilities = devices;
    let available = match self.virtual_pointers {
      0 => devices,
      1.. => devices | wl_seat::Capability::Pointer,
    };

    match Equality::from(available == self.available) {
      Equality::Equal => return Ok(()),
      Equality::Unequal => {}
    }

    let before = Bit::from(self.available.contains(wl_seat::Capability::Touch));
    let after = Bit::from(available.contains(wl_seat::Capability::Touch));

    match (before, after) {
      (Bit::One, Bit::Zero) => {
        let Ok(()) = self.cancel_touch(Cancel::All);
      }
      (Bit::Zero, _) | (Bit::One, Bit::One) => {}
    }

    self.available = available;
    self.seen |= available;

    for resource in &self.resources {
      resource.capabilities(available);
    }

    Ok(())
  }

  pub fn motion(
    &mut self,
    position: Point<i32>,
    target: Option<PointerTarget>,
    stamp: EventStamp,
    delivery: AbsoluteMotion,
  ) -> core::result::Result<(), console_core_never::Never> {
    self.position = position;
    let Ok(motion) = self.pointer_focus.redirect(target, stamp.serial);

    match (motion, &self.pointer_focus, delivery) {
      (
        PointerMotion::Moved,
        PointerFocus::Inside {
          target: target_2, ..
        },
        AbsoluteMotion::Deliver,
      ) => {
        let Ok(pointers) = client_resources(&self.pointers, &target_2.surface);

        for pointer in pointers {
          pointer.motion(
            stamp.time,
            f64::from(target_2.local.x),
            f64::from(target_2.local.y),
          );
          let Ok(()) = pointer_frame(pointer);
        }
      }
      (PointerMotion::Redirected { previous }, focus, _) => {
        let Ok(()) = self.leave_pointer(previous, stamp.serial);

        match focus {
          PointerFocus::Inside {
            target: target_3,
            entered,
            ..
          } => {
            let Ok(pointers) = client_resources(&self.pointers, &target_3.surface);

            for pointer in pointers {
              let Ok(()) = enter_pointer(pointer, target_3, *entered);
            }
          }
          PointerFocus::Outside => {}
        }
      }
      (PointerMotion::Unchanged, _, _)
      | (PointerMotion::Moved, PointerFocus::Outside, _)
      | (PointerMotion::Moved, _, AbsoluteMotion::Suppress) => {}
    }

    Ok(())
  }

  pub fn pointer_target(&self) -> Result<Option<&PointerTarget>, Never> {
    self.pointer_focus.target()
  }

  pub fn known_pointer(&self, pointer: &wl_pointer::WlPointer) -> Result<Option<()>, Never> {
    Ok(self.pointers.contains(pointer).then_some(()))
  }

  pub fn available_pointer(&self, pointer: &wl_pointer::WlPointer) -> Result<Option<()>, Never> {
    Ok(
      match (
        self.available.contains(wl_seat::Capability::Pointer),
        self.pointers.contains(pointer),
      ) {
        (true, true) => pointer.is_alive().then_some(()),
        _ => None,
      },
    )
  }

  fn leave_pointer(
    &self,
    previous: Option<wl_surface::WlSurface>,
    serial: u32,
  ) -> Result<(), Never> {
    let surface = match previous.reject(|item| !Resource::is_alive(item)) {
      Some(surface) => surface,
      None => return Ok(()),
    };

    let Ok(pointers) = client_resources(&self.pointers, &surface);

    for pointer in pointers {
      pointer.leave(serial, &surface);
      let Ok(()) = pointer_frame(pointer);
    }

    Ok(())
  }

  #[must_use]
  pub fn keyboard_focus(
    &self,
  ) -> core::result::Result<Option<&wl_surface::WlSurface>, console_core_never::Never> {
    Ok(self.keyboard_focus.as_ref())
  }

  pub fn shortcut_modifiers(&self) -> Result<input::Modifiers, Never> {
    input::Modifiers::held(self.keys.iter().copied().flat_map(|explicit_argument_0| {
      let Ok(explicit_value) = modifier_for(explicit_argument_0);
      explicit_value
    }))
  }

  #[must_use]
  pub fn selection_access(
    &self,
    device: ObjectId,
    serial: u32,
  ) -> Result<SelectionAccess, Never> {
    self.focused_serial(&device, serial, &self.serials)
  }

  #[must_use]
  pub fn popup_access(
    &self,
    resource: &wl_seat::WlSeat,
    serial: u32,
  ) -> Result<SelectionAccess, Never> {
    match SelectionAccess::from(self.resources.contains(resource)) {
      SelectionAccess::Denied => Ok(SelectionAccess::Denied),
      SelectionAccess::Granted => {
        self.focused_serial(&resource.id(), serial, &self.press_serials)
      }
    }
  }

  fn focused_serial(
    &self,
    requester: &ObjectId,
    serial: u32,
    history: &VecDeque<(ObjectId, u32)>,
  ) -> Result<SelectionAccess, Never> {
    let focused = self
      .keyboard_focus
      .as_ref()
      .is_some_and(|surface| surface.id().same_client_as(requester));

    match SelectionAccess::from(focused) {
      SelectionAccess::Denied => Ok(SelectionAccess::Denied),
      SelectionAccess::Granted => {
        let issued = history
          .iter()
          .rev()
          .reject(|(_, number)| *number != serial)
          .any(|(surface, _)| surface.same_client_as(requester));
        Ok(SelectionAccess::from(issued))
      }
    }
  }

  fn record_press(
    &mut self,
    surface: ObjectId,
    serial: u32,
  ) -> core::result::Result<(), console_core_never::Never> {
    remember_serial(&mut self.press_serials, (surface, serial))
  }

  fn record_input(
    &mut self,
    surface: ObjectId,
    serial: u32,
  ) -> core::result::Result<(), console_core_never::Never> {
    remember_serial(&mut self.serials, (surface, serial))
  }

  #[must_use]
  pub fn pointer_grab(
    &self,
  ) -> core::result::Result<Option<&wl_surface::WlSurface>, console_core_never::Never> {
    let Ok(origin) = self.buttons.origin();

    Ok(match (origin, &self.pointer_focus) {
      (Some(owner), PointerFocus::Inside { target, .. }) => {
        match Equality::from(target.surface.id() == *owner) {
          Equality::Equal => target.surface.is_alive().then_some(&target.surface),
          Equality::Unequal => None,
        }
      }
      (None, _) | (_, PointerFocus::Outside) => None,
    })
  }

  #[must_use]
  pub fn pointer_surface(
    &self,
  ) -> core::result::Result<Option<&wl_surface::WlSurface>, console_core_never::Never> {
    let Ok(target) = self.pointer_focus.target();

    Ok(target.map(|target_2| &target_2.surface))
  }

  #[must_use]
  pub fn pointer_root(
    &self,
  ) -> core::result::Result<Option<&wl_surface::WlSurface>, console_core_never::Never> {
    let Ok(target) = self.pointer_focus.target();

    Ok(target.map(|target_2| &target_2.root))
  }

  pub fn pointer_cursor(&self) -> Result<&CursorSelection, Never> {
    Ok(match &self.pointer_focus {
      PointerFocus::Inside { cursor, .. } => cursor,
      PointerFocus::Outside => &CursorSelection::Default,
    })
  }

  pub fn update_cursor(&mut self, cursor: CursorSelection) -> Result<(), Never> {
    match &mut self.pointer_focus {
      PointerFocus::Inside {
        cursor: current, ..
      } => *current = cursor,
      PointerFocus::Outside => {}
    }

    Ok(())
  }

  pub fn cursor_access(
    &self,
    pointer: &wl_pointer::WlPointer,
    serial: u32,
  ) -> Result<SelectionAccess, Never> {
    Ok(match &self.pointer_focus {
      PointerFocus::Inside {
        target, entered, ..
      } => match (
        *entered == serial,
        self.available.contains(wl_seat::Capability::Pointer),
        target.surface.is_alive(),
      ) {
        (true, true, true) => {
          SelectionAccess::from(pointer.id().same_client_as(&target.surface.id()))
        }
        _ => SelectionAccess::Denied,
      },

      PointerFocus::Outside => SelectionAccess::Denied,
    })
  }

  pub fn drag_button(
    &self,
    origin: &wl_surface::WlSurface,
    device: &ObjectId,
    serial: u32,
  ) -> Result<Option<u16>, Never> {
    let Ok(grabbed) = self.pointer_grab();
    let access = match Equality::from(grabbed == Some(origin)) {
      Equality::Equal => SelectionAccess::from(origin.id().same_client_as(device)),
      Equality::Unequal => SelectionAccess::Denied,
    };

    match access {
      SelectionAccess::Granted => self.buttons.drag_button(&origin.id(), serial),
      SelectionAccess::Denied => Ok(None),
    }
  }

  pub fn cancel_pointer_grab(
    &mut self,
  ) -> core::result::Result<BTreeSet<u16>, console_core_never::Never> {
    let Ok(effect) = self.buttons.apply(pointer::Request::Cancel);

    Ok(match effect {
      Some(pointer::Effect::Cancelled(buttons)) => buttons,
      Some(pointer::Effect::Send(_)) | None => BTreeSet::new(),
    })
  }

  pub(crate) fn focus_keyboard(
    &mut self,
    target: Option<wl_surface::WlSurface>,
    serial: u32,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      match Equality::from(self.keyboard_focus == target) {
        Equality::Equal => return Ok(()),
        Equality::Unequal => {}
      }

      let previous = std::mem::replace(&mut self.keyboard_focus, target);

      match self.keyboard_focus.as_ref() {
        Some(surface) => {
          let Ok(()) = self.record_input(surface.id(), serial);
        }
        ::core::option::Option::None => {}
      }

      match previous.reject(|item| !Resource::is_alive(item)) {
        Some(surface) => {
          let Ok(keyboards) = client_resources(&self.keyboards, &surface);

          for keyboard in keyboards {
            keyboard.leave(serial, &surface);
          }
        }
        ::core::option::Option::None => {}
      }

      match &self.keyboard_focus {
        Some(surface) => {
          let Ok(keyboards) = client_resources(&self.keyboards, surface);

          for keyboard in keyboards {
            let Ok(()) = self.enter_keyboard(keyboard, surface, serial);
          }
        }
        ::core::option::Option::None => {}
      }
    };

    Ok(())
  }

  pub fn key(
    &mut self,
    code: u16,
    press: Press,
    EventStamp { time, serial }: EventStamp,
  ) -> core::result::Result<(), console_core_never::Never> {
    let change = match press {
      Press::Down => InputChange::from(self.keys.insert(code)),
      Press::Up => InputChange::from(self.keys.remove(&code)),
    };

    match change {
      InputChange::Unchanged => return Ok(()),
      InputChange::Modified => {}
    }

    let before = self.modifiers;

    match self.source {
      KeyboardSource::Physical => {
        let lock = match (KeyCode(code), press) {
          (KeyCode::KEY_CAPSLOCK, Press::Down) => ::core::primitive::u32::wrapping_shl(1, 1_u32),
          (KeyCode::KEY_NUMLOCK, Press::Down) => ::core::primitive::u32::wrapping_shl(1, 4_u32),
          _ => 0,
        };
        self.modifiers.locked ^= lock;
        let Ok(depressed) = self.depressed();
        self.modifiers.depressed = depressed;
      }
      KeyboardSource::Host { .. } => {}
    }

    let surface = match &self.keyboard_focus {
      Some(surface) => surface.clone(),
      None => return Ok(()),
    };
    let Ok(()) = self.record_input(surface.id(), serial);
    let state = match press {
      Press::Down => {
        let Ok(()) = self.record_press(surface.id(), serial);
        wl_keyboard::KeyState::Pressed
      }
      Press::Up => wl_keyboard::KeyState::Released,
    };
    let modifiers = Equality::from(self.modifiers == before);

    let Ok(keyboards) = client_resources(&self.keyboards, &surface);

    for keyboard in keyboards {
      keyboard.key(serial, time, u32::from(code), state);

      match modifiers {
        Equality::Unequal => {
          let Ok(()) = self.send_modifiers(keyboard, serial);
        }
        Equality::Equal => {}
      }
    }

    Ok(())
  }

  pub fn button(
    &mut self,
    code: u16,
    press: Press,
    EventStamp { time, serial }: EventStamp,
    focus: ClickFocus,
  ) -> core::result::Result<(), console_core_never::Never> {
    let Ok(target) = self.pointer_focus.target();
    let target_3 = target.reject(|target_2| !target_2.surface.is_alive());
    let at = target_3.map(|target_4| target_4.surface.id());
    let request = match press {
      Press::Down => pointer::Request::Press {
        button: code,
        token: serial,
        at,
      },
      Press::Up => pointer::Request::Release { button: code, at },
    };
    let Ok(effect) = self.buttons.apply(request);
    let (target_6, edge) = match (target_3, effect) {
      (Some(target_5), Some(pointer::Effect::Send(edge))) => (target_5, edge),
      (None, _) | (_, Some(pointer::Effect::Cancelled(_)) | None) => return Ok(()),
    };
    let state = match edge {
      Press::Down => wl_pointer::ButtonState::Pressed,
      Press::Up => wl_pointer::ButtonState::Released,
    };

    let Ok(pointers) = client_resources(&self.pointers, &target_6.surface);

    for pointer in pointers {
      pointer.button(serial, time, u32::from(code), state);
      let ::core::result::Result::Ok(()) = pointer_frame(pointer);
    }

    let root = target_6.root.clone();
    let Ok(()) = self.record_input(root.id(), serial);

    match edge {
      Press::Down => {
        let Ok(()) = self.record_press(root.id(), serial);

        match focus {
          ClickFocus::ClickedWindow => self.focus_keyboard(Some(root), serial),
          ClickFocus::Retain => Ok(()),
        }
      }
      Press::Up => Ok(()),
    }
  }

  pub fn scroll(
    &self,
    scroll: Scroll,
    time: u32,
  ) -> core::result::Result<(), console_core_never::Never> {
    let Ok(target) = self.pointer_focus.target();
    let target_3 = match (target, scroll) {
      (None, _) | (_, Scroll::Steps(Point { x: 0, y: 0 })) => return Ok(()),
      (Some(target_2), _) => target_2,
    };
    let Ok(pointers) = client_resources(&self.pointers, &target_3.surface);

    for pointer in pointers {
      match scroll {
        Scroll::Steps(delta) => {
          let Ok(()) = wheel_steps(pointer, delta, time);
        }
        Scroll::Distance { axis, distance } => {
          let Ok(axis) = wire_axis(axis);
          pointer.axis(time, axis, distance);
        }
        Scroll::Finger { axis, distance } => {
          let Ok(axis) = wire_axis(axis);
          match pointer.version() {
            wl_pointer::EVT_AXIS_SOURCE_SINCE.. => {
              pointer.axis_source(wl_pointer::AxisSource::Finger)
            }
            _older => {}
          }
          pointer.axis(time, axis, distance);
        }
        Scroll::FingerStop(axis) => {
          let Ok(axis) = wire_axis(axis);
          match pointer.version() {
            wl_pointer::EVT_AXIS_STOP_SINCE.. => {
              pointer.axis_source(wl_pointer::AxisSource::Finger);
              pointer.axis_stop(time, axis);
            }
            _older => {}
          }
        }
      }

      let Ok(()) = pointer_frame(pointer);
    }

    Ok(())
  }

  #[must_use]
  fn depressed(&self) -> core::result::Result<u32, console_core_never::Never> {
    Ok(self.keys.iter().fold(0, |mask, code| {
      mask
        | match KeyCode(*code) {
          KeyCode::KEY_LEFTSHIFT | KeyCode::KEY_RIGHTSHIFT => {
            ::core::primitive::u32::wrapping_shl(1, 0_u32)
          }
          KeyCode::KEY_LEFTCTRL | KeyCode::KEY_RIGHTCTRL => {
            ::core::primitive::u32::wrapping_shl(1, 2_u32)
          }
          KeyCode::KEY_LEFTALT => ::core::primitive::u32::wrapping_shl(1, 3_u32),
          KeyCode::KEY_LEFTMETA | KeyCode::KEY_RIGHTMETA => {
            ::core::primitive::u32::wrapping_shl(1, 6_u32)
          }
          KeyCode::KEY_RIGHTALT => ::core::primitive::u32::wrapping_shl(1, 7_u32),
          _ => 0,
        }
    }))
  }

  fn enter_keyboard(
    &self,
    keyboard: &wl_keyboard::WlKeyboard,
    surface: &wl_surface::WlSurface,
    serial: u32,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let Ok(keys) = held_key_array(self.keys.iter().copied().map(u32::from));
      keyboard.enter(serial, surface, keys);
      let Ok(()) = self.send_modifiers(keyboard, serial);
    };

    Ok(())
  }

  fn send_modifiers(
    &self,
    keyboard: &wl_keyboard::WlKeyboard,
    serial: u32,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let modifiers = self.modifiers;
      keyboard.modifiers(
        serial,
        modifiers.depressed,
        modifiers.latched,
        modifiers.locked,
        modifiers.group,
      );
    };

    Ok(())
  }

  fn add_keyboard(
    &mut self,
    keyboard: wl_keyboard::WlKeyboard,
    serial: u32,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      match self.keymap.as_ref() {
        Some(keymap) => {
          keyboard.keymap(
            wl_keyboard::KeymapFormat::XkbV1,
            keymap.file.as_fd(),
            keymap.size,
          );
        }
        ::core::option::Option::None => {}
      }

      match keyboard.version() {
        wl_keyboard::EVT_REPEAT_INFO_SINCE.. => {
          let Ok(repeat) = self.repeat_info();
          keyboard.repeat_info(repeat.rate, repeat.delay);
        }
        _older => {}
      }

      for surface in self
        .keyboard_focus
        .iter()
        .reject(|surface| !keyboard.id().same_client_as(&surface.id()))
      {
        let Ok(()) = self.enter_keyboard(&keyboard, surface, serial);
      }

      self.keyboards.push(keyboard);
    };

    Ok(())
  }

  fn add_pointer(
    &mut self,
    pointer: wl_pointer::WlPointer,
  ) -> core::result::Result<(), console_core_never::Never> {
    match &self.pointer_focus {
      PointerFocus::Inside {
        target, entered, ..
      } => match SelectionAccess::from(pointer.id().same_client_as(&target.surface.id())) {
        SelectionAccess::Granted => {
          let Ok(()) = enter_pointer(&pointer, target, *entered);
        }
        SelectionAccess::Denied => {}
      },
      PointerFocus::Outside => {}
    }

    self.pointers.push(pointer);

    Ok(())
  }
}

fn remember_serial(
  issued: &mut VecDeque<(ObjectId, u32)>,
  serial: (ObjectId, u32),
) -> Result<(), Never> {
  const RECENT_SERIALS: u64 = 32;
  let Ok(count) = fixed_index(issued.len());

  match count.cmp(&RECENT_SERIALS) {
    std::cmp::Ordering::Less => {}
    std::cmp::Ordering::Equal | std::cmp::Ordering::Greater => {
      let _expired = issued.pop_front();
    }
  }

  issued.push_back(serial);

  Ok(())
}

fn client_resources<'list, Wire: Resource>(
  resources: &'list [Wire],
  surface: &wl_surface::WlSurface,
) -> Result<impl Iterator<Item = &'list Wire> + use<'list, Wire>, Never> {
  let surface_2 = surface.id();

  Ok(
    resources
      .iter()
      .reject(move |resource| !resource.id().same_client_as(&surface_2)),
  )
}

fn wire_axis(axis: Axis) -> Result<wl_pointer::Axis, Never> {
  Ok(match axis {
    Axis::Horizontal => wl_pointer::Axis::HorizontalScroll,
    Axis::Vertical => wl_pointer::Axis::VerticalScroll,
  })
}

fn wheel_steps(
  pointer: &wl_pointer::WlPointer,
  delta: Point<i32>,
  time: u32,
) -> Result<(), Never> {
  match pointer.version() {
    wl_pointer::EVT_AXIS_SOURCE_SINCE.. => pointer.axis_source(wl_pointer::AxisSource::Wheel),
    _older => {}
  }

  for (ticks, axis) in [
    (delta.x, wl_pointer::Axis::HorizontalScroll),
    (delta.y, wl_pointer::Axis::VerticalScroll),
  ] {
    match ticks {
      0 => continue,
      _steps => {}
    }

    match pointer.version() {
      wl_pointer::EVT_AXIS_DISCRETE_SINCE.. => pointer.axis_discrete(axis, ticks),
      _older => {}
    }

    const UNITS_PER_STEP: f64 = 10.0;
    pointer.axis(time, axis, f64::from(ticks) * UNITS_PER_STEP);
  }

  Ok(())
}

fn enter_pointer(
  pointer: &wl_pointer::WlPointer,
  target: &PointerTarget,
  serial: u32,
) -> ::core::result::Result<(), ::console_core_never::Never> {
  pointer.enter(
    serial,
    &target.surface,
    f64::from(target.local.x),
    f64::from(target.local.y),
  );
  let ::core::result::Result::Ok(()) = pointer_frame(pointer);
  ::core::result::Result::Ok(())
}

fn pointer_frame(
  pointer: &wl_pointer::WlPointer,
) -> ::core::result::Result<(), ::console_core_never::Never> {
  match pointer.version() {
    wl_pointer::EVT_FRAME_SINCE.. => pointer.frame(),
    _older => {}
  }

  Ok(())
}

pub fn register(display: &DisplayHandle) -> core::result::Result<(), console_core_never::Never> {
  {
    let Ok(()) = virtual_input::register(display);
    let _seat = display.create_global::<Desktop, wl_seat::WlSeat, ()>(5, ());
  };

  Ok(())
}

impl GlobalDispatch<wl_seat::WlSeat, ()> for Desktop {
  fn bind(
    state: &mut Self,
    _: &DisplayHandle,
    _: &Client,
    resource: New<wl_seat::WlSeat>,
    _: &(),
    data: &mut DataInit<'_, Self>,
  ) {
    let bound = data.init(resource, ());
    let capabilities = match state.seat.as_ref() {
      Some(seat) => seat.available,
      None => wl_seat::Capability::empty(),
    };
    bound.capabilities(capabilities);

    match bound.version() {
      wl_seat::EVT_NAME_SINCE.. => bound.name("seat0".to_owned()),
      _older => {}
    }

    match state.seat.as_mut() {
      Some(seat) => {
        seat.resources.push(bound);
      }
      ::core::option::Option::None => {}
    }
  }
}

enum SeatDevice {
  Keyboard(New<wl_keyboard::WlKeyboard>),
  Pointer(New<wl_pointer::WlPointer>),
  Touch(New<console_operating_system::wayland::server::protocol::wl_touch::WlTouch>),
}

impl HandleRequest<wl_seat::WlSeat, ()> for Desktop {
  fn request(
    state: &mut Self,
    resource: &wl_seat::WlSeat,
    request: wl_seat::Request,
    _: &(),
    RequestContext { init: data, .. }: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use wl_seat::{
      REQ_GET_KEYBOARD_SINCE, REQ_GET_POINTER_SINCE, REQ_GET_TOUCH_SINCE, REQ_RELEASE_SINCE,
      Request,
    };
    let opcode = request.opcode();
    let (device, capability, name) = match (resource.version(), request) {
      (REQ_GET_KEYBOARD_SINCE.., Request::GetKeyboard { id }) => (
        SeatDevice::Keyboard(id),
        wl_seat::Capability::Keyboard,
        "keyboard",
      ),
      (REQ_GET_POINTER_SINCE.., Request::GetPointer { id }) => (
        SeatDevice::Pointer(id),
        wl_seat::Capability::Pointer,
        "pointer",
      ),
      (REQ_GET_TOUCH_SINCE.., Request::GetTouch { id }) => {
        (SeatDevice::Touch(id), wl_seat::Capability::Touch, "touch")
      }
      (REQ_RELEASE_SINCE.., Request::Release) => return Ok(()),
      (_, _) => {
        let Ok(()) = unsupported_request(resource, opcode);
        return Ok(());
      }
    };
    let Ok(serial) = state.next_serial();
    let seat = match state
      .seat
      .as_mut()
      .reject(|seat| !seat.seen.contains(capability))
    {
      Some(seat) => seat,
      None => {
        resource.post_error(
          wl_seat::Error::MissingCapability,
          format!("{name} is unavailable"),
        );

        return Ok(());
      }
    };

    match device {
      SeatDevice::Keyboard(id) => {
        let Ok(()) = seat.add_keyboard(data.init(id, ()), serial);
      }
      SeatDevice::Pointer(id) => {
        let Ok(()) = seat.add_pointer(data.init(id, ()));
      }
      SeatDevice::Touch(id) => {
        let Ok(()) = seat.touches.bind(data.init(id, ()));
      }
    }

    Ok(())
  }

  fn destroyed(
    state: &mut Self,
    _: ClientId,
    resource: &wl_seat::WlSeat,
    _: &(),
  ) -> Result<(), Never> {
    match &mut state.seat {
      Some(seat) => {
        seat.resources.retain(|bound| bound != resource);
      }
      ::core::option::Option::None => {}
    }

    Ok(())
  }
}

impl HandleRequest<wl_keyboard::WlKeyboard, ()> for Desktop {
  fn request(
    _: &mut Self,
    _: &wl_keyboard::WlKeyboard,
    _: wl_keyboard::Request,
    _: &(),
    _: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    Ok(())
  }

  fn destroyed(
    state: &mut Self,
    _: ClientId,
    keyboard: &wl_keyboard::WlKeyboard,
    _: &(),
  ) -> Result<(), Never> {
    match &mut state.seat {
      Some(seat) => {
        seat.keyboards.retain(|bound| bound != keyboard);
      }
      ::core::option::Option::None => {}
    }

    Ok(())
  }
}

impl HandleRequest<wl_pointer::WlPointer, ()> for Desktop {
  fn request(
    state: &mut Self,
    pointer: &wl_pointer::WlPointer,
    request: wl_pointer::Request,
    _: &(),
    _: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use wl_pointer::{REQ_RELEASE_SINCE, REQ_SET_CURSOR_SINCE, Request};
    let opcode = request.opcode();

    match (pointer.version(), request) {
      (
        REQ_SET_CURSOR_SINCE..,
        Request::SetCursor {
          serial,
          surface,
          hotspot_x,
          hotspot_y,
        },
      ) => {
        let changed = state.set_pointer_cursor(
          pointer,
          serial,
          surface.as_ref(),
          Point {
            x: hotspot_x,
            y: hotspot_y,
          },
        );

        match changed {
          Ok(()) => {}
          Err(fault) => pointer.post_error(
            wl_pointer::Error::Role,
            format!("invalid cursor surface: {fault:?}"),
          ),
        }
      }
      (REQ_RELEASE_SINCE.., Request::Release) => {}
      (_, _) => {
        let Ok(()) = unsupported_request(pointer, opcode);
      }
    }

    Ok(())
  }

  fn destroyed(
    state: &mut Self,
    _: ClientId,
    pointer: &wl_pointer::WlPointer,
    _: &(),
  ) -> Result<(), Never> {
    let Ok(()) = state.remove_pointer_constraints(pointer);

    match &mut state.seat {
      Some(seat) => {
        seat.pointers.retain(|bound| bound != pointer);
        let Ok(()) = seat.release_relative_pointers(pointer);
      }
      ::core::option::Option::None => {}
    }

    Ok(())
  }
}

#[must_use]
fn invalid_host_keymap() -> core::result::Result<io::Error, console_core_never::Never> {
  Ok(io::Error::new(
    io::ErrorKind::InvalidData,
    "invalid host keymap size",
  ))
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::WithinLimitsSubtract;
  use console_core_atomic_writes::LocalFiles;
  use console_operating_system::shared_memory::LocalMemory;
  use std::os::unix::fs::FileExt;
  use std::path::Path;

  enum KeymapRules {
    Available,
    OtherEntry,
  }

  impl From<bool> for KeymapRules {
    fn from(regular_file: bool) -> Self {
      match regular_file {
        true => Self::Available,
        false => Self::OtherEntry,
      }
    }
  }

  #[test]
  fn the_native_keyboard_supplies_a_terminated_keymap() -> io::Result<()> {
    let rules = Path::new(console_input_keymaps::DEFAULT_INCLUDE_DIR).join("rules/evdev");

    let installed = LocalFiles::run(filesystem::metadata(&rules));

    match installed {
      Ok(information) => match KeymapRules::from(information.is_file()) {
        KeymapRules::Available => {}
        KeymapRules::OtherEntry => return Ok(()),
      },
      Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
        std::cmp::Ordering::Equal => return Ok(()),
        std::cmp::Ordering::Less | std::cmp::Ordering::Greater => return Err(fault),
      },
    }

    let position = Point { x: 0, y: 0 };
    let group = Group {
      layout: "us",
      variant: "",
    };
    let Ok(open) = Seat::open(position, wl_seat::Capability::Keyboard, group);
    let seat = open.run(&mut (LocalFiles, LocalMemory))?;
    let keymap = seat
      .keymap
      .ok_or_else(|| io::Error::other("missing native keymap"))?;
    let mut beginning = [0; 10];
    let mut end = [1];
    keymap.file.read_exact_at(&mut beginning, 0)?;
    keymap
      .file
      .read_exact_at(&mut end, u64::from(keymap.size.within_limits_subtract(1)))?;
    assert_eq!(&beginning, b"xkb_keymap");
    assert_eq!(end, [0]);

    let missing = Group {
      layout: "console_missing_layout",
      variant: "",
    };
    let Ok(reopen) = Seat::open(position, wl_seat::Capability::Keyboard, missing);
    let restored = reopen.run(&mut (LocalFiles, LocalMemory))?;
    assert_eq!(restored.layouts, ["us"]);

    Ok(())
  }
}
