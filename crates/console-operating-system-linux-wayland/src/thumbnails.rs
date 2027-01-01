//! A picture of every open window, asked of the compositor.
//!
//! A card that says "foot" twice says nothing about which foot is which, and
//! the answer is on the screen already: the compositor has drawn every window
//! it holds, the ones on other places included. `ext-foreign-toplevel-list`
//! names each of them and `ext-image-copy-capture` copies one into memory this
//! process shares. Hyprland's mapping protocol matches the listed toplevel with
//! the window address used by the control socket.
//!
//! A window is copied at the size it is drawn, which at 2.5 is fifteen
//! megabytes for a window the size of the screen, and a card shows it a
//! quarter as wide. Only the sampled rows are read from the shared buffer,
//! and every few pixels from each are kept until the picture fits.

#![forbid(unsafe_code)]

use console_core_arithmetic::WithinLimitsMultiply;
use console_core_iteration::reject::*;

use crate::client::{
  EventResult, HandleEvent, QueueEvents, RegistryEvents, delegate_dispatch, delegate_noop,
};
use std::cmp::Ordering;
use std::fmt;
use std::io;

use crate::buffer::ShmBuffer;
use crate::memory::Shared;
use crate::{Connections, Effect, client, protocols, registry};
use console_core_geometry::Size;
use console_core_iteration::Step;
use console_core_number_conversion::{fitted, index};
use console_core_pixel_buffers::StridedPixels;

use crate::toplevel_mapping::{
  hyprland_toplevel_mapping_manager_v1::HyprlandToplevelMappingManagerV1,
  hyprland_toplevel_window_mapping_handle_v1::{self, HyprlandToplevelWindowMappingHandleV1},
};
use client::globals::{GlobalList, GlobalListContents};
use client::protocol::{wl_buffer, wl_registry, wl_shm, wl_shm_pool};
use client::{EventQueue, QueueHandle, WEnum, event_created_child};
use protocols::ext::foreign_toplevel_list::v1::client::{
  ext_foreign_toplevel_handle_v1::{self, ExtForeignToplevelHandleV1},
  ext_foreign_toplevel_list_v1::{self, ExtForeignToplevelListV1},
};
use protocols::ext::image_capture_source::v1::client::{
  ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1,
  ext_image_capture_source_v1::ExtImageCaptureSourceV1,
};
use protocols::ext::image_copy_capture::v1::client::{
  ext_image_copy_capture_frame_v1::{self, ExtImageCopyCaptureFrameV1},
  ext_image_copy_capture_manager_v1::{self, ExtImageCopyCaptureManagerV1},
  ext_image_copy_capture_session_v1::{self, ExtImageCopyCaptureSessionV1},
};

const OPAQUE: u8 = 255;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Capture {
  pub address: String,
  pub pixels: StridedPixels,
}

#[derive(Debug)]
pub enum Unpictured {
  Compositor(io::Error),
  Global(&'static str),
  Protocol(io::Error),
  Memory(io::Error),
}

impl fmt::Display for Unpictured {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Unpictured::Compositor(why) => {
        write!(to, "no compositor to ask for pictures of windows: {why}")
      }
      Unpictured::Global(what) => write!(
        to,
        "the compositor offers no {what}, so windows are shown by name"
      ),
      Unpictured::Protocol(why) => write!(
        to,
        "the compositor stopped answering while windows were pictured: {why}"
      ),
      Unpictured::Memory(why) => write!(to, "no memory to copy a window into: {why}"),
    }
  }
}

impl std::error::Error for Unpictured {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
  Waiting,
  Succeeded,
  Failed,
}

struct Listed {
  handle: ExtForeignToplevelHandleV1,
  address: Option<String>,
}

struct Taking {
  listed: Vec<Listed>,
  size: Option<(u32, u32)>,
  formats: Vec<wl_shm::Format>,
  session: Outcome,
  frame: Outcome,
}

struct Globals {
  shm: wl_shm::WlShm,
  sources: ExtForeignToplevelImageCaptureSourceManagerV1,
  copier: ExtImageCopyCaptureManagerV1,
}

const HALF: u32 = 32;

pub fn take(widest: u32) -> Result<Vec<Capture>, Unpictured> {
  crate::LocalWayland::run(capture(widest))
}

#[must_use = "this effect does nothing until it is run"]
fn capture<Dependency: Connections>(
  widest: u32,
) -> impl Effect<Vec<Capture>, Unpictured, Dependency> {
  move |connections: &mut Dependency| capture_with(widest, connections)
}

fn capture_with(
  widest: u32,
  connections: &mut impl Connections,
) -> Result<Vec<Capture>, Unpictured> {
  let connection = crate::connect()
    .run(connections)
    .map_err(io::Error::other)
    .map_err(Unpictured::Compositor)?;
  let (globals, mut queue) =
    registry::queue::<Taking>(&connection).map_err(|_| Unpictured::Global("list of globals"))?;
  let hand = queue.handle();

  let bound = Globals::bind(&globals, &hand)?;
  let listing = Listing::bind(&globals, &hand)?;

  listing.capture(&mut queue, &bound, widest)
}

impl Globals {
  fn bind(globals: &GlobalList, hand: &QueueHandle<Taking>) -> Result<Self, Unpictured> {
    let shm = registry::shared_memory(globals, hand).map_err(|_| Unpictured::Global("wl_shm"))?;
    let sources = globals
      .bind::<ExtForeignToplevelImageCaptureSourceManagerV1, _, _>(hand, 1..=1, ())
      .map_err(|_| Unpictured::Global("ext_foreign_toplevel_image_capture_source_manager_v1"))?;
    let copier = globals
      .bind::<ExtImageCopyCaptureManagerV1, _, _>(hand, 1..=1, ())
      .map_err(|_| Unpictured::Global("ext_image_copy_capture_manager_v1"))?;

    Ok(Self {
      shm,
      sources,
      copier,
    })
  }
}

struct Listing {
  list: ExtForeignToplevelListV1,
  addresses: Option<HyprlandToplevelMappingManagerV1>,
}

impl Listing {
  fn bind(globals: &GlobalList, hand: &QueueHandle<Taking>) -> Result<Self, Unpictured> {
    let list = globals
      .bind::<ExtForeignToplevelListV1, _, _>(hand, 1..=1, ())
      .map_err(|_| Unpictured::Global("ext_foreign_toplevel_list_v1"))?;
    let addresses = match globals.bind::<HyprlandToplevelMappingManagerV1, _, _>(hand, 1..=1, ())
    {
      Ok(manager) => Some(manager),
      Err(client::globals::BindError::NotPresent) => None,
      Err(_version) => return Err(Unpictured::Global("hyprland_toplevel_mapping_manager_v1")),
    };

    Ok(Self { list, addresses })
  }

  fn discover(
    &self,
    queue: &mut EventQueue<Taking>,
    taking: &mut Taking,
  ) -> Result<(), Unpictured> {
    queue
      .roundtrip(taking)
      .map_err(io::Error::other)
      .map_err(Unpictured::Protocol)?;

    match &self.addresses {
      Some(manager) => {
        let hand = queue.handle();

        for listed in &taking.listed {
          let _asked =
            manager.get_window_for_toplevel(&listed.handle, &hand, listed.handle.clone());
        }

        queue
          .roundtrip(taking)
          .map_err(io::Error::other)
          .map_err(Unpictured::Protocol)?;
      }
      None => {}
    }

    Ok(())
  }

  fn capture(
    self,
    queue: &mut EventQueue<Taking>,
    bound: &Globals,
    widest: u32,
  ) -> Result<Vec<Capture>, Unpictured> {
    let mut taking = Taking {
      listed: Vec::new(),
      size: None,
      formats: Vec::new(),
      session: Outcome::Waiting,
      frame: Outcome::Waiting,
    };

    self.discover(queue, &mut taking)?;
    let taken = taking.pictures(queue, bound, widest)?;
    self.list.stop();

    match self.addresses {
      Some(manager) => manager.destroy(),
      None => {}
    }

    Ok(taken)
  }
}

impl Taking {
  fn pictures(
    &mut self,
    queue: &mut EventQueue<Taking>,
    bound: &Globals,
    widest: u32,
  ) -> Result<Vec<Capture>, Unpictured> {
    let wanted: Vec<(ExtForeignToplevelHandleV1, String)> = self
      .listed
      .iter()
      .flat_map(|listed| {
        listed
          .address
          .clone()
          .map(|address| (listed.handle.clone(), address))
      })
      .collect();

    let mut taken = Vec::new();

    for (window, address) in wanted {
      let pictured = picture(queue, self, bound, &window)?;

      match pictured {
        Some(captured) => {
          let pixels = smaller(&captured, widest).map_err(Unpictured::Memory)?;

          taken.push(Capture { address, pixels });
        }
        None => {}
      }
    }

    Ok(taken)
  }
}

struct Captured {
  shared: Shared,
  width: u32,
  height: u32,
  stride: u32,
}

fn picture(
  queue: &mut EventQueue<Taking>,
  taking: &mut Taking,
  bound: &Globals,
  window: &ExtForeignToplevelHandleV1,
) -> Result<Option<Captured>, Unpictured> {
  let hand = queue.handle();
  let source = bound.sources.create_source(window, &hand, ());
  let session = bound.copier.create_session(
    &source,
    ext_image_copy_capture_manager_v1::Options::empty(),
    &hand,
    (),
  );

  taking.size = None;
  taking.formats.clear();
  taking.session = Outcome::Waiting;

  let said = until_told(queue, taking, Awaited::Session)?;

  let format = taking
    .formats
    .iter()
    .copied()
    .find(|format| matches!(format, wl_shm::Format::Xrgb8888 | wl_shm::Format::Argb8888));

  let captured = match (said, taking.size, format) {
    (Outcome::Succeeded, Some((width, height)), Some(format_2)) => copied(
      queue,
      taking,
      bound,
      &session,
      Copying {
        width,
        height,
        format: format_2,
      },
    )?,
    (Outcome::Succeeded | Outcome::Failed | Outcome::Waiting, _, _) => None,
  };

  session.destroy();
  source.destroy();

  Ok(captured)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Copying {
  width: u32,
  height: u32,
  format: wl_shm::Format,
}

fn copied(
  queue: &mut EventQueue<Taking>,
  taking: &mut Taking,
  bound: &Globals,
  session: &ExtImageCopyCaptureSessionV1,
  copying: Copying,
) -> Result<Option<Captured>, Unpictured> {
  let hand = queue.handle();
  let size = Size {
    width: copying.width,
    height: copying.height,
  };
  let pixels =
    ShmBuffer::new(&bound.shm, &hand, size, copying.format).map_err(Unpictured::Memory)?;
  let Ok(wide) = fitted::<u32, i32>(copying.width);
  let Ok(tall) = fitted::<u32, i32>(copying.height);
  let frame = session.create_frame(&hand, ());

  let Ok(buffer) = pixels.buffer();
  frame.attach_buffer(buffer);
  frame.damage_buffer(0, 0, wide, tall);
  frame.capture();
  taking.frame = Outcome::Waiting;

  let said = until_told(queue, taking, Awaited::Frame);

  frame.destroy();
  let Ok((shared, stride)) = pixels.into_memory();
  let said_2 = said?;

  Ok(match said_2 {
    Outcome::Succeeded => Some(Captured {
      shared,
      width: copying.width,
      height: copying.height,
      stride,
    }),
    Outcome::Failed | Outcome::Waiting => None,
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Awaited {
  Session,
  Frame,
}

type Pending<'a> = (&'a mut EventQueue<Taking>, &'a mut Taking);

impl Awaited {
  fn dispatch<'a>(
    self,
    queue: &'a mut EventQueue<Taking>,
    taking: &'a mut Taking,
  ) -> Result<Step<Pending<'a>, Outcome>, Unpictured> {
    let told = match self {
      Self::Session => taking.session,
      Self::Frame => taking.frame,
    };

    match told {
      Outcome::Succeeded | Outcome::Failed => Ok(Step::Halt(told)),
      Outcome::Waiting => {
        queue
          .blocking_dispatch(taking)
          .map_err(io::Error::other)
          .map_err(Unpictured::Protocol)?;
        Ok(Step::Again((queue, taking)))
      }
    }
  }
}

fn until_told(
  queue: &mut EventQueue<Taking>,
  taking: &mut Taking,
  awaited: Awaited,
) -> Result<Outcome, Unpictured> {
  let told = console_core_iteration::iterate((queue, taking), |(events, state)| {
    Ok(match awaited.dispatch(events, state) {
      Ok(Step::Again(pending)) => Step::Again(pending),
      Ok(Step::Halt(done)) => Step::Halt(Ok(done)),
      Err(error) => Step::Halt(Err(error)),
    })
  });

  match told {
    Ok(outcome) => outcome,
    Err(_endless) => Ok(Outcome::Failed),
  }
}

fn row_buffer(row_bytes: u32) -> io::Result<Vec<u8>> {
  const MAX_POOL_BYTES: u32 = 2_147_483_647;

  match row_bytes.cmp(&MAX_POOL_BYTES) {
    Ordering::Less | Ordering::Equal => {}
    Ordering::Greater => {
      return Err(io::Error::new(
        io::ErrorKind::InvalidInput,
        "thumbnail row exceeds the Wayland pool limit",
      ));
    }
  }

  let Ok(stride) = index(row_bytes);
  let mut row = Vec::new();
  row
    .try_reserve_exact(stride.min(2_147_483_647))
    .map_err(io::Error::other)?;
  row.resize(row.capacity().min(stride), 0);
  Ok(row)
}

fn smaller(captured: &Captured, widest: u32) -> io::Result<StridedPixels> {
  let step = captured.width.div_ceil(widest.max(1)).max(1);
  let row_bytes = captured.stride;
  let mut row = row_buffer(row_bytes)?;
  let width = captured.width.div_ceil(step);
  let height = captured.height.div_ceil(step);
  let mut bytes = Vec::new();

  for rendered_row in 0..height {
    let line = rendered_row.within_limits_multiply(step);
    let offset = u64::from(line).within_limits_multiply(u64::from(row_bytes));
    crate::memory::LocalSharedMemory::run(captured.shared.read_pixels_at(&mut row, offset))?;
    let (pixels, _padding) = row.as_chunks::<4>();

    for rendered_column in 0..width {
      let Ok(column) = index(rendered_column.within_limits_multiply(step));
      let [blue, green, red, _alpha] = pixels.get(column).ok_or(io::ErrorKind::InvalidData)?;
      bytes.extend([*red, *green, *blue, OPAQUE]);
    }
  }

  let Ok(pixels) = StridedPixels::packed(Size { width, height }, bytes);

  Ok(pixels)
}

delegate_noop!(Taking: ignore wl_shm::WlShm);
delegate_noop!(Taking: ignore wl_shm_pool::WlShmPool);
delegate_noop!(Taking: ignore wl_buffer::WlBuffer);
delegate_noop!(Taking: ignore ExtForeignToplevelImageCaptureSourceManagerV1);
delegate_noop!(Taking: ignore ExtImageCaptureSourceV1);
delegate_noop!(Taking: ignore ExtImageCopyCaptureManagerV1);
delegate_noop!(Taking: ignore HyprlandToplevelMappingManagerV1);

delegate_dispatch!(Taking: [wl_registry::WlRegistry: GlobalListContents] => RegistryEvents);

delegate_dispatch!(Taking: [ExtForeignToplevelListV1: ()] => QueueEvents);

impl HandleEvent<ExtForeignToplevelListV1, ()> for Taking {
  fn event(
    taking: &mut Self,
    _list: &ExtForeignToplevelListV1,
    event: ext_foreign_toplevel_list_v1::Event,
    _held: &(),
    _hand: &QueueHandle<Self>,
  ) -> EventResult {
    let Ok(heard) = crate::heard::toplevel_list(event);

    match heard {
      crate::heard::ToplevelList::Toplevel { toplevel } => taking.listed.push(Listed {
        handle: toplevel,
        address: None,
      }),
      crate::heard::ToplevelList::Other => {}
    }

    Ok(())
  }

  event_created_child!(Taking, ExtForeignToplevelListV1, [
      ext_foreign_toplevel_list_v1::EVT_TOPLEVEL_OPCODE => (ExtForeignToplevelHandleV1, ()),
  ]);
}

delegate_dispatch!(Taking: [ExtForeignToplevelHandleV1: ()] => QueueEvents);

impl HandleEvent<ExtForeignToplevelHandleV1, ()> for Taking {
  fn event(
    taking: &mut Self,
    window: &ExtForeignToplevelHandleV1,
    event: ext_foreign_toplevel_handle_v1::Event,
    _held: &(),
    _hand: &QueueHandle<Self>,
  ) -> EventResult {
    let Ok(heard) = crate::heard::toplevel_handle(event);

    match heard {
      crate::heard::ToplevelHandle::Identifier { identifier } => {
        for entry in taking
          .listed
          .iter_mut()
          .reject(|entry| entry.handle != *window)
        {
          entry.address = Some(identifier.clone());
        }
      }
      crate::heard::ToplevelHandle::Closed => {
        taking.listed.retain(|listed| listed.handle != *window)
      }
      crate::heard::ToplevelHandle::Other => {}
    }

    Ok(())
  }
}

delegate_dispatch!(Taking: [HyprlandToplevelWindowMappingHandleV1: ExtForeignToplevelHandleV1] => QueueEvents);

impl HandleEvent<HyprlandToplevelWindowMappingHandleV1, ExtForeignToplevelHandleV1> for Taking {
  fn event(
    taking: &mut Self,
    mapping: &HyprlandToplevelWindowMappingHandleV1,
    event: hyprland_toplevel_window_mapping_handle_v1::Event,
    window: &ExtForeignToplevelHandleV1,
    _hand: &QueueHandle<Self>,
  ) -> EventResult {
    let address = match event {
      hyprland_toplevel_window_mapping_handle_v1::Event::WindowAddress {
        address_hi,
        address,
      } => Some(format!(
        "0x{:x}",
        u64::from(address_hi).wrapping_shl(HALF) | u64::from(address)
      )),
      hyprland_toplevel_window_mapping_handle_v1::Event::Failed => None,
    };

    for listed in taking
      .listed
      .iter_mut()
      .reject(|listed| listed.handle != *window)
    {
      listed.address.clone_from(&address);
    }

    mapping.destroy();

    Ok(())
  }
}

delegate_dispatch!(Taking: [ExtImageCopyCaptureSessionV1: ()] => QueueEvents);

impl HandleEvent<ExtImageCopyCaptureSessionV1, ()> for Taking {
  fn event(
    taking: &mut Self,
    _session: &ExtImageCopyCaptureSessionV1,
    event: ext_image_copy_capture_session_v1::Event,
    _held: &(),
    _hand: &QueueHandle<Self>,
  ) -> EventResult {
    let Ok(heard) = crate::heard::capture_session(event);

    match heard {
      crate::heard::CaptureSession::BufferSize { width, height } => {
        taking.size = Some((width, height))
      }
      crate::heard::CaptureSession::ShmFormat {
        format: WEnum::Value(format),
      } => taking.formats.push(format),
      crate::heard::CaptureSession::ShmFormat {
        format: WEnum::Unknown(_),
      }
      | crate::heard::CaptureSession::Other => {}
      crate::heard::CaptureSession::Done => taking.session = Outcome::Succeeded,
      crate::heard::CaptureSession::Stopped => taking.session = Outcome::Failed,
    }

    Ok(())
  }
}

delegate_dispatch!(Taking: [ExtImageCopyCaptureFrameV1: ()] => QueueEvents);

impl HandleEvent<ExtImageCopyCaptureFrameV1, ()> for Taking {
  fn event(
    taking: &mut Self,
    _frame: &ExtImageCopyCaptureFrameV1,
    event: ext_image_copy_capture_frame_v1::Event,
    _held: &(),
    _hand: &QueueHandle<Self>,
  ) -> EventResult {
    let Ok(heard) = crate::heard::capture_frame(event);

    match heard {
      crate::heard::CaptureFrame::Ready => taking.frame = Outcome::Succeeded,
      crate::heard::CaptureFrame::Failed => taking.frame = Outcome::Failed,
      crate::heard::CaptureFrame::Other => {}
    }

    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use std::fs::File;
  use std::io::Write;

  use super::*;

  #[test]
  fn sampling_keeps_odd_edges_and_converts_bgra_to_opaque_rgba() -> io::Result<()> {
    let shared = crate::memory::LocalSharedMemory::run(Shared::of(36))?;
    let Ok(descriptor) = shared.descriptor();
    let owned = descriptor.try_clone_to_owned()?;
    let source: Vec<_> = (0_u8..9).flat_map(|blue| [blue, 20, 30, 40]).collect();
    File::from(owned).write_all(&source)?;

    let pixels = smaller(
      &Captured {
        shared,
        width: 3,
        height: 3,
        stride: 12,
      },
      2,
    )?;
    assert_eq!((pixels.width, pixels.height, pixels.stride), (2, 2, 8));
    assert_eq!(
      pixels.bytes,
      [
        30, 20, 0, OPAQUE, 30, 20, 2, OPAQUE, 30, 20, 6, OPAQUE, 30, 20, 8, OPAQUE
      ]
    );
    Ok(())
  }
}
