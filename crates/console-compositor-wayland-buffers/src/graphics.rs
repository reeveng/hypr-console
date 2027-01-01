//! Wayland import of linear, single-plane graphics buffers.

use crate::{Frame, MAX_SIDE, PIXEL_BYTES, PixelFormat};
use console_core_arithmetic::WithinLimitsMultiply;
use console_core_computer_concepts::Equality;
use console_core_geometry::Size;
use console_core_interprocess_communication::shared_memory::sealed_bytes;
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_number_conversion::{fixed_index, index};
use console_core_pixel_buffers::RowLayout;
use console_operating_system::shared_memory::LocalMemory;
use console_operating_system::wayland::protocols::wp::linux_dmabuf::zv1::server::{
  zwp_linux_buffer_params_v1::{Error, Flags, ZwpLinuxBufferParamsV1},
  zwp_linux_dmabuf_feedback_v1::{TrancheFlags, ZwpLinuxDmabufFeedbackV1},
};
use console_operating_system::wayland::server::backend::ObjectId;
use console_operating_system::wayland::server::protocol::wl_buffer::WlBuffer;
use console_operating_system::wayland::server::{Resource, WEnum};
use console_operating_system_atomic_writes::Effect;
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

  pub fn code(self) -> Result<u32, Never> {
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
pub mod scanout;

pub trait Pixels: Send + Sync {
  #[cfg(feature = "kms")]
  fn scanout_descriptor(&self) -> Result<Option<std::os::fd::BorrowedFd<'_>>, Never> {
    Ok(None)
  }

  #[doc = "Wait for the buffer producer and return an owned, tightly packed snapshot in the source channel and row order. Returning ends access to the client buffer."]
  fn snapshot(&self) -> io::Result<Vec<u8>>;
}

pub struct Imported {
  layout: Layout,
  pixels: Box<dyn Pixels>,
}

pub enum ResourceBuffer {
  Imported(Imported),
  Rejected,
}

fn register_for_adapter(adapter: &dyn Importer) -> Result<Vec<Format>, Never> {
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
  encoding: crate::Encoding,
  conversion: &crate::Conversion,
) -> Result<Snapshot, Never> {
  let imported = match buffer.data::<ResourceBuffer>() {
    Some(ResourceBuffer::Imported(imported)) => imported,
    Some(ResourceBuffer::Rejected) => return Ok(Snapshot::Unavailable),
    None => return Ok(Snapshot::OtherBuffer),
  };
  snapshot_with_imported(encoding, conversion, imported)
}

fn snapshot_with_imported(
  encoding: crate::Encoding,
  conversion: &crate::Conversion,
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
  encoding: crate::Encoding,
  conversion: &crate::Conversion,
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

pub struct Plane {
  pub descriptor: OwnedFd,
  pub stride: u32,
  pub offset: u32,
  pub modifier: u64,
}

enum PlaneSlot {
  Empty,
  Described(Plane),
}

enum Collection {
  Collecting([PlaneSlot; 4]),
  Used,
}

/// Owns the display importer and the pending planes for each live parameter object.
/// A create attempt consumes the collection, including on failure. Destroying
/// the parameter object drops any descriptors the client never submitted.
#[derive(Default)]
pub struct Imports {
  importer: Option<Box<dyn Importer>>,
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

pub enum CreationFault {
  Protocol(Error, &'static str),
  Rejected(io::Error),
}

impl Imports {
  pub fn install(
    &mut self,
    adapter: Box<dyn Importer>,
  ) -> Result<Option<(u32, Vec<Format>)>, Never> {
    let Ok(formats) = register_for_adapter(adapter.as_ref());
    match formats.as_slice() {
      [] => Ok(None),
      [_, ..] => {
        let Ok(node) = adapter.render_node();
        let Ok(feedback) = Feedback::prepare(node, &formats);
        let version = match feedback {
          Some(_) => 4,
          None => 3,
        };
        self.feedback = feedback;
        self.importer = Some(adapter);
        Ok(Some((version, formats)))
      }
    }
  }

  pub fn send_feedback(&self, wire: &ZwpLinuxDmabufFeedbackV1) -> Result<(), Never> {
    match &self.feedback {
      Some(description) => description.send(wire),
      None => Ok(()),
    }
  }

  pub fn pending_count(&self) -> Result<u64, Never> {
    fixed_index(self.pending.len())
  }

  pub fn add(
    &mut self,
    wire: &ZwpLinuxBufferParamsV1,
    index: u32,
    plane: Plane,
  ) -> Result<(), CreationFault> {
    let parameters = Self::find(&mut self.pending, wire)?;
    parameters.add(index, plane)
  }

  pub fn import(
    &mut self,
    wire: &ZwpLinuxBufferParamsV1,
    dimensions: Size<i32>,
    format: u32,
    flags: WEnum<Flags>,
  ) -> Result<Imported, CreationFault> {
    let parameters = Self::find(&mut self.pending, wire)?;
    parameters.create(&mut self.importer, dimensions, format, flags)
  }

  pub fn begin(&mut self, wire: &ZwpLinuxBufferParamsV1) -> Result<(), Never> {
    let _previous = self.pending.insert(
      wire.id(),
      Collection::Collecting([const { PlaneSlot::Empty }; 4]),
    );

    Ok(())
  }

  pub fn forget(&mut self, wire: &ZwpLinuxBufferParamsV1) -> Result<(), Never> {
    let _removed = self.pending.remove(&wire.id());

    Ok(())
  }

  fn find<'a>(
    pending: &'a mut HashMap<ObjectId, Collection>,
    wire: &ZwpLinuxBufferParamsV1,
  ) -> Result<&'a mut Collection, CreationFault> {
    pending.get_mut(&wire.id()).ok_or(CreationFault::Protocol(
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

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn an_incomplete_create_consumes_the_parameters() {
    let mut planes = Collection::Collecting([const { PlaneSlot::Empty }; 4]);
    assert!(matches!(
      planes.take(),
      Err(CreationFault::Protocol(Error::Incomplete, _))
    ));
    assert!(matches!(
      planes.take(),
      Err(CreationFault::Protocol(Error::AlreadyUsed, _))
    ));
  }
}
