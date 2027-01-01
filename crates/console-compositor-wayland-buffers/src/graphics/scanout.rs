//! A client buffer may only be released after the last display stops reading it.

use super::{Format, ResourceBuffer, RowOrder, WlBuffer};
use crate::Encoding;
use console_core_computer_concepts::Equality;
use console_core_never::Never;
use console_operating_system::kms::{DynamicRange, SharedFrame};
use console_operating_system::wayland::server::Resource;

use crate::synchronization::Release;

use std::rc::Rc;

struct Access(WlBuffer);

#[derive(Clone, Copy)]
enum Backing {
  Snapshot,
  Client,
}

/// The window, outstanding render and displayed framebuffer can independently
/// retire their interest. The last reader releases the buffer and timeline.
#[derive(Clone)]
pub struct Lease {
  access: Rc<Access>,
  encoding: Encoding,
  release: Option<Rc<Release>>,
  backing: Backing,
}

impl Lease {
  fn new(
    buffer: &WlBuffer,
    encoding: Encoding,
    backing: Backing,
    previous: Option<&Self>,
  ) -> Result<Self, Never> {
    let access = match previous {
      Some(existing) if existing.access.0 == *buffer => Rc::clone(&existing.access),
      Some(_) | None => Rc::new(Access(buffer.clone())),
    };
    Ok(Self {
      access,
      encoding,
      release: None,
      backing,
    })
  }

  pub fn acquire(
    buffer: &WlBuffer,
    encoding: Encoding,
    previous: Option<&Self>,
  ) -> Result<Option<Self>, Never> {
    let Ok(sharing) = source(buffer, encoding);
    sharing
      .map(|_| Self::new(buffer, encoding, Backing::Snapshot, previous))
      .transpose()
  }

  pub fn hold(&mut self, release: Release) -> Result<(), Never> {
    self.release = Some(Rc::new(release));
    Ok(())
  }

  pub fn frame(&self) -> Result<Option<SharedFrame<'_>>, Never> {
    source(&self.access.0, self.encoding)
  }

  pub fn resident(&self) -> Option<&Self> {
    match self.backing {
      Backing::Snapshot => None,
      Backing::Client => Some(self),
    }
  }
}

fn source(buffer: &WlBuffer, encoding: Encoding) -> Result<Option<SharedFrame<'_>>, Never> {
  let imported = match buffer.data::<ResourceBuffer>() {
    Some(ResourceBuffer::Imported(imported)) => imported,
    Some(ResourceBuffer::Rejected) | None => return Ok(None),
  };
  let layout = imported.layout;
  let range = match (layout.format, layout.order, encoding) {
    (Format::BlueGreenRedUnused, RowOrder::TopFirst, Encoding::Srgb) => DynamicRange::Sdr,
    (Format::Xrgb2101010, RowOrder::TopFirst, Encoding::Pq) => DynamicRange::Hdr10,
    (
      Format::BlueGreenRedAlpha | Format::RedGreenBlueUnused | Format::RedGreenBlueAlpha,
      _,
      _,
    )
    | (Format::BlueGreenRedUnused | Format::Xrgb2101010, RowOrder::BottomFirst, _)
    | (Format::BlueGreenRedUnused, RowOrder::TopFirst, Encoding::Pq)
    | (Format::Xrgb2101010, RowOrder::TopFirst, Encoding::Srgb) => return Ok(None),
  };

  let Ok(source) = imported.pixels.scanout_descriptor();
  Ok(source.map(|descriptor| SharedFrame {
    descriptor,
    size: layout.size,
    stride: layout.stride,
    offset: layout.offset,
    range,
  }))
}

impl Drop for Access {
  fn drop(&mut self) {
    match Equality::from(self.0.is_alive()) {
      Equality::Equal => self.0.release(),
      Equality::Unequal => {}
    }
  }
}

impl Lease {
  pub fn composition(
    buffer: &WlBuffer,
    encoding: Encoding,
    previous: Option<&Self>,
  ) -> Result<Option<(Self, super::Frame)>, Never> {
    let imported = match (buffer.data::<ResourceBuffer>(), encoding) {
      (Some(ResourceBuffer::Imported(imported)), Encoding::Srgb) => imported,
      _ => return Ok(None),
    };
    let layout = imported.layout;
    match (layout.format, imported.pixels.scanout_descriptor()) {
      (Format::Xrgb2101010, _) | (_, Ok(None)) => return Ok(None),
      (_, Ok(Some(_))) => {}
    }
    let Ok(format) = layout.format.pixel_format();
    let metadata = super::Frame {
      size: layout.size,
      format,
      pixels: Vec::new(),
    };
    let Ok(lease) = Self::new(buffer, encoding, Backing::Client, previous);
    Ok(Some((lease, metadata)))
  }

  pub fn plane(&self) -> std::io::Result<console_compositor_graphics::Plane<'_>> {
    use console_compositor_graphics::{LinearLayout, PixelOrder, Plane};
    let imported = match self.access.0.data::<ResourceBuffer>() {
      Some(ResourceBuffer::Imported(imported)) => imported,
      _ => return Err(std::io::Error::other("missing client buffer")),
    };
    let Ok(fd) = imported.pixels.scanout_descriptor();
    let descriptor = fd.ok_or_else(|| std::io::Error::other("missing client plane"))?;
    let layout = imported.layout;
    let order = match (layout.format, layout.order) {
      (Format::BlueGreenRedUnused | Format::BlueGreenRedAlpha, RowOrder::TopFirst) => {
        PixelOrder::BlueFirst
      }
      (Format::BlueGreenRedUnused | Format::BlueGreenRedAlpha, RowOrder::BottomFirst) => {
        PixelOrder::BlueFirstInverted
      }
      (Format::RedGreenBlueUnused | Format::RedGreenBlueAlpha, RowOrder::TopFirst) => {
        PixelOrder::RedFirst
      }
      (Format::RedGreenBlueUnused | Format::RedGreenBlueAlpha, RowOrder::BottomFirst) => {
        PixelOrder::RedFirstInverted
      }
      (Format::Xrgb2101010, _) => {
        return Err(std::io::Error::from(std::io::ErrorKind::Unsupported));
      }
    };
    Ok(Plane {
      descriptor,
      order,
      layout: LinearLayout {
        size: layout.size,
        stride: layout.stride,
        offset: layout.offset,
      },
    })
  }

  pub fn snapshot(&self, conversion: &crate::Conversion) -> Result<super::Snapshot, Never> {
    super::snapshot(&self.access.0, self.encoding, conversion)
  }
}
