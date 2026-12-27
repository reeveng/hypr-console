//! A client buffer may only be released after the last display stops reading it.

use super::{Format, ResourceBuffer, RowOrder, WlBuffer};
use crate::desktop::color::Encoding;
use console_core_computer_concepts::Equality;
use console_core_never::Never;
use console_operating_system::kms::{DynamicRange, SharedFrame};
use console_operating_system::wayland::server::Resource;

use crate::desktop::explicit_sync::Release;

pub(crate) struct Lease(WlBuffer, Option<Release>, Encoding);

impl Lease {
  pub(crate) fn acquire(buffer: &WlBuffer, encoding: Encoding) -> Result<Option<Self>, Never> {
    let Ok(sharing) = source(buffer, encoding);

    Ok(sharing.map(|_| Self(buffer.clone(), None, encoding)))
  }

  pub(crate) fn hold(&mut self, release: Release) -> Result<(), Never> {
    self.1 = Some(release);
    Ok(())
  }

  pub(crate) fn frame(&self) -> Result<Option<SharedFrame<'_>>, Never> {
    source(&self.0, self.2)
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

impl Drop for Lease {
  fn drop(&mut self) {
    match Equality::from(self.0.is_alive()) {
      Equality::Equal => self.0.release(),
      Equality::Unequal => {}
    }
  }
}
