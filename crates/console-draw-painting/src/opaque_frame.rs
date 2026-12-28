//! Whole-frame pictures can use the shared opaque resize directly.

use console_core_geometry::Point;
use console_core_never::Never;
use console_core_picture_scaling::{ChannelOrder, resize_opaque};
use console_core_shapes::{Picture, PictureGeometry, Pixels};

use crate::{FastPath, Frame, raster::Canvas};

pub(super) enum OpaquePaint {
  Rendered,
  Fallback,
}

pub(super) fn paint(
  canvas: &mut Canvas<'_>,
  frame: Frame,
  picture: &Picture<&Pixels>,
) -> Result<OpaquePaint, Never> {
  let Ok(covered) = covers(frame, picture);
  let source = picture.pixels;
  let fits = matches!(
    (covered, source.width.checked_mul(4) == Some(source.stride)),
    (FastPath::Available, true)
  );

  match FastPath::from(fits) {
    FastPath::Available => {}
    FastPath::Fallback => return Ok(OpaquePaint::Fallback),
  }

  #[cfg(target_endian = "little")]
  let order = ChannelOrder::Bgra;
  #[cfg(target_endian = "big")]
  let order = ChannelOrder::Rgba;
  let Ok(size) = source.size();
  let Ok(destination) = canvas.pixels.data_mut();
  let resized = resize_opaque(
    source.bytes.as_chunks::<4>().0,
    size,
    destination.as_chunks_mut::<4>().0,
    frame.device,
    order,
  );

  Ok(match resized {
    Ok(()) => OpaquePaint::Rendered,
    Err(_incompatible_pixels) => OpaquePaint::Fallback,
  })
}

pub(super) fn covers(frame: Frame, picture: &Picture<&Pixels>) -> Result<FastPath, Never> {
  let rectangle = match picture.geometry {
    PictureGeometry::Rectangle(rectangle) => rectangle,
    PictureGeometry::Circle(_) | PictureGeometry::Triangle(_) => {
      return Ok(FastPath::Fallback);
    }
  };
  covers_with_rectangle(frame, picture, rectangle)
}

fn covers_with_rectangle(
  frame: Frame,
  picture: &Picture<&Pixels>,
  rectangle: console_core_geometry::Rectangle<f64>,
) -> Result<FastPath, Never> {
  let source = picture.pixels;
  let Ok(points) = frame.points.map(f64::from);
  let fits = match (
    rectangle.origin == Point::default(),
    rectangle.size == points,
  ) {
    (true, true) => ![
      frame.points.width,
      frame.points.height,
      source.width,
      source.height,
    ]
    .contains(&0),
    _ => false,
  };
  Ok(FastPath::from(fits))
}
