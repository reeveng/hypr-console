//! Wayland import of linear, single-plane graphics buffers.

use crate::buffers::{Frame, MAX_SIDE, PIXEL_BYTES, PixelFormat};
use crate::desktop::Desktop;
use crate::protocol::{HandleRequest, RequestContext, unsupported_request};
use console_core_arithmetic::WithinLimitsMultiply;
use console_core_atomic_writes::Effect;
use console_core_computer_concepts::Equality;
use console_core_geometry::Size;
use console_core_interprocess_communication::shared_memory::sealed_bytes;
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_number_conversion::{fixed_index, index};
use console_core_pixel_buffers::RowLayout;
use console_operating_system::shared_memory::LocalMemory;
use console_operating_system::wayland::protocols::wp::linux_dmabuf::zv1::server::{
  zwp_linux_buffer_params_v1::{self, Error, Flags, ZwpLinuxBufferParamsV1},
  zwp_linux_dmabuf_feedback_v1::{self, TrancheFlags, ZwpLinuxDmabufFeedbackV1},
  zwp_linux_dmabuf_v1::{self, ZwpLinuxDmabufV1},
};
use console_operating_system::wayland::server::backend::{ClientId, ObjectId};
use console_operating_system::wayland::server::protocol::wl_buffer::WlBuffer;
use console_operating_system::wayland::server::{
  Client, DataInit, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
};
use std::os::fd::{AsFd, OwnedFd};
use std::{
  cmp::Ordering,
  collections::{HashMap, HashSet},
  io,
};

const LINEAR_MODIFIER: u64 = 0;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Format {
  Xrgb2101010,
  BlueGreenRedUnused,
  BlueGreenRedAlpha,
  RedGreenBlueUnused,
  RedGreenBlueAlpha,
}

impl Format {
  fn from_code(code: u32) -> Result<Option<Self>, Never> {
    Ok(match &code.to_le_bytes() {
      b"XR30" => Some(Self::Xrgb2101010),
      b"XR24" => Some(Self::BlueGreenRedUnused),
      b"AR24" => Some(Self::BlueGreenRedAlpha),
      b"XB24" => Some(Self::RedGreenBlueUnused),
      b"AB24" => Some(Self::RedGreenBlueAlpha),
      _ => None,
    })
  }

  fn code(self) -> Result<u32, Never> {
    Ok(u32::from_le_bytes(match self {
      Self::Xrgb2101010 => *b"XR30",
      Self::BlueGreenRedUnused => *b"XR24",
      Self::BlueGreenRedAlpha => *b"AR24",
      Self::RedGreenBlueUnused => *b"XB24",
      Self::RedGreenBlueAlpha => *b"AB24",
    }))
  }

  fn pixel_format(self) -> Result<PixelFormat, Never> {
    Ok(match self {
      Self::Xrgb2101010 | Self::BlueGreenRedUnused | Self::RedGreenBlueUnused => {
        PixelFormat::Opaque
      }
      Self::BlueGreenRedAlpha | Self::RedGreenBlueAlpha => PixelFormat::Premultiplied,
    })
  }
}

#[derive(Clone, Copy)]
enum RowOrder {
  TopFirst,
  BottomFirst,
}

#[derive(Clone, Copy)]
pub struct Layout {
  pub size: Size<u32>,
  pub format: Format,
  pub stride: u32,
  pub offset: u32,
  order: RowOrder,
}

pub trait Importer {
  fn render_node(&self) -> Result<Option<u64>, Never> {
    Ok(None)
  }

  fn formats(&self) -> &[Format];

  #[doc = "Validate the descriptor and check that all addressed rows can be read before accepting the buffer."]
  fn import(&mut self, descriptor: OwnedFd, layout: Layout) -> io::Result<Box<dyn Pixels>>;
}

#[cfg(feature = "kms")]
pub(crate) mod scanout;

pub trait Pixels: Send + Sync {
  #[cfg(feature = "kms")]
  fn scanout_descriptor(&self) -> Result<Option<std::os::fd::BorrowedFd<'_>>, Never> {
    Ok(None)
  }

  #[doc = "Wait for the buffer producer and return an owned, tightly packed snapshot in the source channel and row order. Returning ends access to the client buffer."]
  fn snapshot(&self) -> io::Result<Vec<u8>>;
}

struct Imported {
  layout: Layout,
  pixels: Box<dyn Pixels>,
}

enum ResourceBuffer {
  Imported(Imported),
  Rejected,
}

pub fn register(
  desktop: &mut Desktop,
  display: &DisplayHandle,
  importer: Option<Box<dyn Importer>>,
) -> Result<(), Never> {
  match importer {
    Some(adapter) => {
      let Ok(formats) = register_for_adapter(&adapter);

      match formats.as_slice() {
        [] => {}
        [_, ..] => {
          let Ok(node) = adapter.render_node();
          let Ok(feedback) = Feedback::prepare(node, &formats);
          let version = match feedback {
            Some(_) => 4,
            None => 3,
          };
          desktop.graphics_buffer_parameters.feedback = feedback;
          let _global = display.create_global::<Desktop, ZwpLinuxDmabufV1, _>(version, formats);
          desktop.graphics_buffer_importer = Some(adapter);
        }
      }
    }
    None => {}
  }

  Ok(())
}

fn register_for_adapter(adapter: &Box<dyn Importer>) -> Result<Vec<Format>, Never> {
  let mut seen = HashSet::new();
  let mut formats = Vec::new();

  for &format in adapter.formats() {
    match Equality::from(seen.contains(&format)) {
      Equality::Equal => {}
      Equality::Unequal => {
        let _added = seen.insert(format);
        formats.push(format);
      }
    }
  }

  Ok(formats)
}

pub fn size(buffer: &WlBuffer) -> Result<Option<Size<u32>>, Never> {
  Ok(match buffer.data::<ResourceBuffer>() {
    Some(ResourceBuffer::Imported(imported)) => Some(imported.layout.size),
    Some(ResourceBuffer::Rejected) | None => None,
  })
}

pub enum Snapshot {
  Frame(Frame),
  Unavailable,
  OtherBuffer,
}

pub fn snapshot(
  buffer: &WlBuffer,
  encoding: crate::desktop::color::Encoding,
  conversion: &crate::desktop::color::Conversion,
) -> Result<Snapshot, Never> {
  let imported = match buffer.data::<ResourceBuffer>() {
    Some(ResourceBuffer::Imported(imported)) => imported,
    Some(ResourceBuffer::Rejected) => return Ok(Snapshot::Unavailable),
    None => return Ok(Snapshot::OtherBuffer),
  };
  snapshot_with_imported(encoding, conversion, imported)
}

fn snapshot_with_imported(
  encoding: crate::desktop::color::Encoding,
  conversion: &crate::desktop::color::Conversion,
  imported: &Imported,
) -> Result<Snapshot, Never> {
  let mut pixels = match imported.pixels.snapshot() {
    Ok(pixels) => pixels,
    Err(fault) => {
      console_core_logging::warn!("compositor: could not read graphics buffer: {fault}");
      return Ok(Snapshot::Unavailable);
    }
  };
  let Ok(length) = fixed_index(pixels.len());
  let Ok(area) = imported.layout.size.area();
  let expected = area.within_limits_multiply(u64::from(PIXEL_BYTES));

  match length.cmp(&expected) {
    Ordering::Equal => {
      let Ok(()) = imported.layout.normalize(&mut pixels);
      let Ok(format) = snapshot_format(encoding, conversion, imported, &mut pixels);
      Ok(Snapshot::Frame(Frame {
        size: imported.layout.size,
        pixels,
        format,
      }))
    }
    Ordering::Less | Ordering::Greater => {
      console_core_logging::warn!(
        "compositor: graphics buffer importer returned an invalid snapshot length"
      );
      Ok(Snapshot::Unavailable)
    }
  }
}

fn snapshot_format(
  encoding: crate::desktop::color::Encoding,
  conversion: &crate::desktop::color::Conversion,
  imported: &Imported,
  pixels: &mut Vec<u8>,
) -> Result<PixelFormat, Never> {
  let Ok(format) = imported.layout.format.pixel_format();

  let Ok(()) = match imported.layout.format {
    Format::Xrgb2101010 => conversion.unpack(encoding, pixels),
    Format::BlueGreenRedUnused
    | Format::BlueGreenRedAlpha
    | Format::RedGreenBlueUnused
    | Format::RedGreenBlueAlpha => conversion.convert(encoding, pixels, format),
  };
  Ok(format)
}

impl Layout {
  fn validate(&self) -> Result<(), CreationFault> {
    let width = u64::from(self.size.width).within_limits_multiply(u64::from(PIXEL_BYTES));
    let size = Size {
      width,
      height: u64::from(self.size.height),
    };
    let _row_layout = RowLayout::new(size, u64::from(self.offset), i64::from(self.stride))
      .map_err(|_| {
        CreationFault::Protocol(
          Error::OutOfBounds,
          "plane offset or stride does not describe complete rows",
        )
      })?;

    Ok(())
  }

  fn normalize(self, pixels: &mut [u8]) -> Result<(), Never> {
    match self.format {
      Format::Xrgb2101010 | Format::BlueGreenRedUnused | Format::BlueGreenRedAlpha => {}
      Format::RedGreenBlueUnused | Format::RedGreenBlueAlpha => {
        let (colors, _) = pixels.as_chunks_mut::<4>();

        for color in colors {
          let [red, green, blue, alpha] = *color;
          *color = [blue, green, red, alpha];
        }
      }
    }

    match self.order {
      RowOrder::TopFirst => Ok(()),
      RowOrder::BottomFirst => self.flip_rows(pixels),
    }
  }

  fn flip_rows(self, pixels: &mut [u8]) -> Result<(), Never> {
    let row_bytes = self.size.width.within_limits_multiply(PIXEL_BYTES);
    let middle = row_bytes.within_limits_multiply(self.size.height.wrapping_div(2));
    let Ok(stride) = index(row_bytes);
    let Ok(split) = index(middle);
    let (top, bottom) = match pixels.split_at_mut_checked(split) {
      Some(halves) => halves,
      None => return Ok(()),
    };

    for (above, below) in top
      .chunks_exact_mut(stride.max(1))
      .zip(bottom.rchunks_exact_mut(stride.max(1)))
    {
      let (upper, _) = above.as_chunks_mut::<4>();
      let (lower, _) = below.as_chunks_mut::<4>();

      for (first, last) in upper.iter_mut().zip(lower) {
        core::mem::swap(first, last);
      }
    }

    Ok(())
  }
}

struct Plane {
  descriptor: OwnedFd,
  stride: u32,
  offset: u32,
  modifier: u64,
}

enum PlaneSlot {
  Empty,
  Described(Plane),
}

enum Collection {
  Collecting([PlaneSlot; 4]),
  Used,
}

#[derive(Default)]
pub(crate) struct Parameters {
  pending: HashMap<ObjectId, Collection>,
  feedback: Option<Feedback>,
}

// The importer is fixed for the display lifetime. All surfaces share one sealed
// table and one preference tranche. No direct scanout guarantee is implied.
struct Feedback {
  node: u64,
  table: std::fs::File,
  size: u32,
  indices: Vec<u8>,
}

impl Feedback {
  fn prepare(node: Option<u64>, formats: &[Format]) -> Result<Option<Self>, Never> {
    let Some(node) = node else { return Ok(None) };
    match Self::new(node, formats) {
      Ok(feedback) => Ok(Some(feedback)),
      Err(fault) => {
        console_core_logging::warn!("compositor: DMA buffer feedback unavailable: {fault}");
        Ok(None)
      }
    }
  }

  fn new(node: u64, formats: &[Format]) -> io::Result<Self> {
    let mut bytes = Vec::new();
    let mut indices = Vec::new();
    for (slot, &format) in (0u16..).zip(formats) {
      let Ok(code) = format.code();
      bytes.extend_from_slice(&code.to_ne_bytes());
      bytes.extend_from_slice(&[0; 4]);
      bytes.extend_from_slice(&LINEAR_MODIFIER.to_ne_bytes());
      indices.extend_from_slice(&slot.to_ne_bytes());
    }
    let table = sealed_bytes("console-dmabuf-formats", &[&bytes]).run(&mut LocalMemory)?;
    let size = u32::try_from(table.length).map_err(io::Error::other)?;
    Ok(Self {
      node,
      table: table.file,
      size,
      indices,
    })
  }

  fn send(&self, wire: &ZwpLinuxDmabufFeedbackV1) -> Result<(), Never> {
    wire.format_table(self.table.as_fd(), self.size);
    wire.main_device(self.node.to_ne_bytes().to_vec());
    wire.tranche_target_device(self.node.to_ne_bytes().to_vec());
    wire.tranche_flags(TrancheFlags::empty());
    wire.tranche_formats(self.indices.clone());
    wire.tranche_done();
    wire.done();
    Ok(())
  }
}

impl HandleRequest<ZwpLinuxDmabufFeedbackV1, ()> for Desktop {
  fn request(
    _: &mut Self,
    wire: &ZwpLinuxDmabufFeedbackV1,
    request: zwp_linux_dmabuf_feedback_v1::Request,
    _: &(),
    _: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    match request {
      zwp_linux_dmabuf_feedback_v1::Request::Destroy => Ok(()),
      _ => unsupported_request(wire, request.opcode()),
    }
  }
}

enum CreationFault {
  Protocol(Error, &'static str),
  Rejected(io::Error),
}

impl Parameters {
  fn begin(&mut self, wire: &ZwpLinuxBufferParamsV1) -> Result<(), Never> {
    let _previous = self.pending.insert(
      wire.id(),
      Collection::Collecting([const { PlaneSlot::Empty }; 4]),
    );

    Ok(())
  }

  fn forget(&mut self, wire: &ZwpLinuxBufferParamsV1) -> Result<(), Never> {
    let _removed = self.pending.remove(&wire.id());

    Ok(())
  }

  fn collection(
    &mut self,
    wire: &ZwpLinuxBufferParamsV1,
  ) -> Result<&mut Collection, CreationFault> {
    self
      .pending
      .get_mut(&wire.id())
      .ok_or(CreationFault::Protocol(
        Error::AlreadyUsed,
        "buffer parameters are no longer available",
      ))
  }
}

impl Collection {
  fn add(&mut self, index: u32, plane: Plane) -> Result<(), CreationFault> {
    let planes = match self {
      Collection::Collecting(planes) => planes,
      Collection::Used => {
        return Err(CreationFault::Protocol(
          Error::AlreadyUsed,
          "buffer parameters have already been used",
        ));
      }
    };
    let Ok(position) = console_core_number_conversion::index(index);
    let slot = planes.get_mut(position).ok_or(CreationFault::Protocol(
      Error::PlaneIdx,
      "plane index must be between zero and three",
    ))?;

    match slot {
      PlaneSlot::Described(_) => Err(CreationFault::Protocol(
        Error::PlaneSet,
        "plane has already been set",
      )),
      PlaneSlot::Empty => {
        *slot = PlaneSlot::Described(plane);

        Ok(())
      }
    }
  }

  fn take(&mut self) -> Result<Plane, CreationFault> {
    use PlaneSlot::{Described, Empty};

    match core::mem::replace(self, Collection::Used) {
      Collection::Collecting([Described(plane), Empty, Empty, Empty]) => Ok(plane),
      Collection::Collecting(_) => Err(CreationFault::Protocol(
        Error::Incomplete,
        "one plane with index zero is required",
      )),
      Collection::Used => Err(CreationFault::Protocol(
        Error::AlreadyUsed,
        "buffer parameters have already been used",
      )),
    }
  }

  fn create(
    &mut self,
    available: &mut Option<Box<dyn Importer>>,
    dimensions: Size<i32>,
    format: u32,
    flags: WEnum<Flags>,
  ) -> Result<Imported, CreationFault> {
    let plane = self.take()?;
    let importer = available.as_deref_mut().ok_or_else(|| {
      CreationFault::Rejected(io::Error::other("graphics buffer import is unavailable"))
    })?;
    let size = match (dimensions.width, dimensions.height) {
      (width @ 1.., height @ 1..) => Size {
        width: width.cast_unsigned(),
        height: height.cast_unsigned(),
      },
      (_, _) => {
        return Err(CreationFault::Protocol(
          Error::InvalidDimensions,
          "graphics buffer dimensions must be positive",
        ));
      }
    };
    let Ok(selected) = Format::from_code(format);
    let supported = selected
      .reject(|candidate| !importer.formats().contains(candidate))
      .reject(|_| plane.modifier != LINEAR_MODIFIER)
      .reject(|_| size.width.max(size.height) > MAX_SIDE)
      .ok_or_else(|| {
        CreationFault::Rejected(io::Error::other(
          "unsupported graphics buffer format, modifier, or size",
        ))
      })?;
    let order = RowOrder::decode(flags)?;
    let layout = Layout {
      size,
      format: supported,
      stride: plane.stride,
      offset: plane.offset,
      order,
    };
    layout.validate()?;
    let pixels = importer
      .import(plane.descriptor, layout)
      .map_err(CreationFault::Rejected)?;

    Ok(Imported { layout, pixels })
  }
}

impl RowOrder {
  fn decode(flags: WEnum<Flags>) -> Result<Self, CreationFault> {
    let bits = match flags {
      WEnum::Value(value) => value,
      WEnum::Unknown(unknown) => {
        return Err(CreationFault::Rejected(io::Error::other(format!(
          "unknown graphics buffer flags {unknown:#x}"
        ))));
      }
    };

    match (
      Equality::from(bits == Flags::empty()),
      Equality::from(bits == Flags::YInvert),
    ) {
      (Equality::Equal, _) => Ok(Self::TopFirst),
      (Equality::Unequal, Equality::Equal) => Ok(Self::BottomFirst),
      (Equality::Unequal, Equality::Unequal) => Err(CreationFault::Rejected(io::Error::other(
        "unsupported graphics buffer flags",
      ))),
    }
  }
}

impl GlobalDispatch<ZwpLinuxDmabufV1, Vec<Format>> for Desktop {
  fn bind(
    _: &mut Self,
    _: &DisplayHandle,
    _: &Client,
    resource: New<ZwpLinuxDmabufV1>,
    formats: &Vec<Format>,
    data: &mut DataInit<'_, Self>,
  ) {
    let wire = data.init(resource, ());

    match wire.version() {
      0..=2 | 4.. => {}
      3 => {
        for &format in formats {
          let Ok(code) = format.code();
          wire.modifier(code, 0, 0);
        }
      }
    }
  }
}

impl HandleRequest<ZwpLinuxDmabufV1, ()> for Desktop {
  fn request(
    desktop: &mut Self,
    wire: &ZwpLinuxDmabufV1,
    request: zwp_linux_dmabuf_v1::Request,
    _: &(),
    RequestContext { init: data, .. }: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use zwp_linux_dmabuf_v1::{REQ_CREATE_PARAMS_SINCE, REQ_DESTROY_SINCE, Request};
    let opcode = request.opcode();

    match (wire.version(), request) {
      (REQ_DESTROY_SINCE.., Request::Destroy) => {}
      (4.., Request::GetDefaultFeedback { id } | Request::GetSurfaceFeedback { id, .. }) => {
        let feedback = data.init(id, ());
        if let Some(description) = &desktop.graphics_buffer_parameters.feedback {
          let Ok(()) = description.send(&feedback);
        }
      }
      (REQ_CREATE_PARAMS_SINCE.., Request::CreateParams { params_id }) => {
        let parameters = data.init(params_id, ());
        let Ok(()) = desktop.graphics_buffer_parameters.begin(&parameters);
      }
      (_, _) => {
        let Ok(()) = unsupported_request(wire, opcode);
      }
    }

    Ok(())
  }
}

fn import_buffer(
  desktop: &mut Desktop,
  wire: &ZwpLinuxBufferParamsV1,
  dimensions: Size<i32>,
  format: u32,
  flags: WEnum<Flags>,
) -> Result<Imported, CreationFault> {
  let parameters = desktop.graphics_buffer_parameters.collection(wire)?;

  parameters.create(
    &mut desktop.graphics_buffer_importer,
    dimensions,
    format,
    flags,
  )
}

impl HandleRequest<ZwpLinuxBufferParamsV1, ()> for Desktop {
  fn request(
    desktop: &mut Self,
    wire: &ZwpLinuxBufferParamsV1,
    request: zwp_linux_buffer_params_v1::Request,
    _: &(),
    RequestContext {
      client,
      display,
      init: data,
    }: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use zwp_linux_buffer_params_v1::{
      REQ_ADD_SINCE, REQ_CREATE_IMMED_SINCE, REQ_CREATE_SINCE, REQ_DESTROY_SINCE, Request,
    };
    let opcode = request.opcode();

    match (wire.version(), request) {
      (REQ_DESTROY_SINCE.., Request::Destroy) => {}
      (
        REQ_ADD_SINCE..,
        Request::Add {
          fd,
          plane_idx,
          offset,
          stride,
          modifier_hi,
          modifier_lo,
        },
      ) => {
        let modifier = u64::from(modifier_hi).wrapping_shl(32) | u64::from(modifier_lo);
        let plane = Plane {
          descriptor: fd,
          stride,
          offset,
          modifier,
        };

        let added = desktop
          .graphics_buffer_parameters
          .collection(wire)
          .and_then(|parameters| parameters.add(plane_idx, plane));

        match added {
          Ok(()) => {}
          Err(CreationFault::Protocol(code, message)) => wire.post_error(code, message),
          Err(CreationFault::Rejected(fault)) => {
            wire.post_error(Error::InvalidWlBuffer, fault.to_string())
          }
        }
      }
      (
        REQ_CREATE_SINCE..,
        Request::Create {
          width,
          height,
          format,
          flags,
        },
      ) => match import_buffer(desktop, wire, Size { width, height }, format, flags) {
        Ok(imported) => match client.create_resource::<WlBuffer, _, Desktop>(
          display,
          1,
          ResourceBuffer::Imported(imported),
        ) {
          Ok(buffer) => wire.created(&buffer),
          Err(_client_gone) => wire.failed(),
        },
        Err(CreationFault::Protocol(code, message)) => wire.post_error(code, message),
        Err(CreationFault::Rejected(fault)) => {
          console_core_logging::debug!("compositor: graphics buffer import failed: {fault}");
          wire.failed();
        }
      },
      (
        REQ_CREATE_IMMED_SINCE..,
        Request::CreateImmed {
          buffer_id,
          width,
          height,
          format,
          flags,
        },
      ) => match import_buffer(desktop, wire, Size { width, height }, format, flags) {
        Ok(imported) => {
          let _bound = data.init(buffer_id, ResourceBuffer::Imported(imported));
        }
        Err(creation_failed) => {
          let _rejected = data.init(buffer_id, ResourceBuffer::Rejected);

          match creation_failed {
            CreationFault::Protocol(code, message) => wire.post_error(code, message),
            CreationFault::Rejected(fault) => {
              wire.post_error(Error::InvalidWlBuffer, fault.to_string())
            }
          }
        }
      },
      (_, _) => {
        let Ok(()) = unsupported_request(wire, opcode);
      }
    }

    Ok(())
  }

  fn destroyed(
    desktop: &mut Self,
    _: ClientId,
    wire: &ZwpLinuxBufferParamsV1,
    _: &(),
  ) -> Result<(), Never> {
    let Ok(()) = desktop.graphics_buffer_parameters.forget(wire);

    Ok(())
  }
}

impl HandleRequest<WlBuffer, ResourceBuffer> for Desktop {
  fn request(
    _: &mut Self,
    _: &WlBuffer,
    _: console_operating_system::wayland::server::protocol::wl_buffer::Request,
    _: &ResourceBuffer,
    _: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    Ok(())
  }
}

#[cfg(test)]
mod tests;
