//! Keep preview bytes borrowed until the frame is painted. Each preview separates
//! two runs of shapes so that overlapping windows and resize handles keep their
//! stacking order. The scratch image is reused across windows in the same frame.
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsDivide, WithinLimitsSubtract};
use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_core_number_conversion::{index, whole_u32};
use console_core_picture_scaling::{ChannelOrder, resize_opaque};
use console_panel_user_interface::ui::shapes::{Panel, Picture, Pixels, Shape};
use console_panel_user_interface::ui::painting::{Cannot, Frame, onto_region, over_picture, over_region};
use console_panel_user_interface::ui::surface::Part;

enum Blit {
  Visible,
  Fallback,
}

#[derive(Default)]
pub struct Painting<'a> {
  photos: Vec<Photo<'a>>,
  pub(super) above: Vec<Shape>,
}

struct Photo<'a> {
  below: Vec<Shape>,
  part: Part,
  pixels: &'a Pixels,
}

impl<'a> Painting<'a> {
  pub(super) fn picture(&mut self, part: Part, pixels: &'a Pixels) -> Result<(), Never> {
    self.photos.push(Photo {
      below: std::mem::take(&mut self.above),
      part,
      pixels,
    });
    Ok(())
  }

  pub fn guide(&mut self, guide: Option<Panel>) -> Result<(), Never> {
    self.above.extend(guide.map(Shape::Panel));
    Ok(())
  }

  pub(super) fn into_shapes(self) -> Result<Vec<Shape>, Never> {
    let mut shapes = Vec::new();

    for photo in self.photos {
      shapes.extend(photo.below);
      let Ok(image) = Picture::rectangular(photo.part.at, photo.part.size, photo.pixels.clone());
      shapes.push(Shape::Picture(image));
    }

    shapes.extend(self.above);
    Ok(shapes)
  }

  pub fn paint(&self, target: &mut [u8], frame: Frame, origin: Point<i32>) -> Result<(), Cannot> {
    let (first, rest) = match self.photos.split_first() {
      Some(split) => split,
      None => return onto_region(target, frame, &self.above, origin),
    };
    let mut scratch = Vec::new();
    onto_region(target, frame, &first.below, origin)?;
    first.paint(target, frame, origin, &mut scratch)?;

    Self::paint_photo(target, frame, origin, rest, &mut scratch)?;

    over_region(target, frame, &self.above, origin)
  }

  fn paint_photo(
    target: &mut [u8],
    frame: Frame,
    origin: Point<i32>,
    rest: &[Photo<'_>],
    scratch: &mut Vec<[u8; 4]>,
  ) -> Result<(), Cannot> {
    for photo in rest {
      over_region(target, frame, &photo.below, origin)?;
      photo.paint(target, frame, origin, scratch)?;
    }

    Ok(())
  }
}

struct Placement {
  at: Point<u32>,
  size: Size<u32>,
}

fn placement(frame: Frame, at: Point<i32>, size: Size<u32>) -> Result<Option<Placement>, Never> {
  let right = i64::from(at.x).within_limits_add(i64::from(size.width));
  let bottom = i64::from(at.y).within_limits_add(i64::from(size.height));

  match (at.x, at.y, size.width, size.height) {
    (0.., 0.., 1.., 1..) => {}
    _ => return Ok(None),
  }

  match (
    right <= i64::from(frame.points.width),
    bottom <= i64::from(frame.points.height),
  ) {
    (true, true) => {}
    _ => return Ok(None),
  }

  let sx = f64::from(frame.device.width) / f64::from(frame.points.width);
  let sy = f64::from(frame.device.height) / f64::from(frame.points.height);
  let Ok(x) = whole_u32(f64::from(at.x) * sx);
  let Ok(y) = whole_u32(f64::from(at.y) * sy);
  let Ok(end_x) = whole_u32((f64::from(at.x) + f64::from(size.width)) * sx);
  let Ok(end_y) = whole_u32((f64::from(at.y) + f64::from(size.height)) * sy);
  let width = end_x.within_limits_subtract(x);
  let height = end_y.within_limits_subtract(y);
  Ok(matches!((width, height), (1.., 1..)).then_some(Placement {
    at: Point { x, y },
    size: Size { width, height },
  }))
}

impl Photo<'_> {
  fn paint(
    &self,
    target: &mut [u8],
    frame: Frame,
    origin: Point<i32>,
    scratch: &mut Vec<[u8; 4]>,
  ) -> Result<(), Cannot> {
    let at = Point {
      x: self.part.at.x.within_limits_subtract(origin.x),
      y: self.part.at.y.within_limits_subtract(origin.y),
    };
    let Ok(fitted) = placement(frame, at, self.part.size);

    match fitted {
      Some(area) => {
        let Ok(drawn) = area.blit(self.pixels, target, frame.device, scratch);

        match drawn {
          Blit::Visible => return Ok(()),
          Blit::Fallback => {}
        }
      }
      None => {}
    }

    let Ok(image) = Picture::rectangular(at, self.part.size, self.pixels);
    over_picture(target, frame, image, &[])
  }
}

impl Placement {
  fn blit(
    &self,
    source: &Pixels,
    target: &mut [u8],
    device: Size<u32>,
    scratch: &mut Vec<[u8; 4]>,
  ) -> Result<Blit, Never> {
    const MAX_PREVIEW_PIXELS: u64 = 4096 * 2160;
    let Ok(count) = self.size.area();
    let Ok(length) = index(count);

    match (
      cfg!(target_endian = "little"),
      source.width.checked_mul(4) == Some(source.stride),
      count,
      length <= target.len().within_limits_divide(4),
    ) {
      (true, true, ..=MAX_PREVIEW_PIXELS, true) => {}
      _ => return Ok(Blit::Fallback),
    }

    let Ok(size) = source.size();
    scratch.resize(length.min(target.len().within_limits_divide(4)), [0; 4]);

    match resize_opaque(
      source.bytes.as_chunks::<4>().0,
      size,
      scratch,
      self.size,
      ChannelOrder::Bgra,
    ) {
      Ok(()) => {}
      Err(_needs_compositing) => return Ok(Blit::Fallback),
    }

    self.blit_chunks_exact_mut(target, device, scratch)
  }

  fn blit_chunks_exact_mut(
    &self,
    target: &mut [u8],
    device: Size<u32>,
    scratch: &mut Vec<[u8; 4]>,
  ) -> Result<Blit, Never> {
    let Ok(stride) = index(device.width);
    let Ok(left) = index(self.at.x);
    let Ok(top) = index(self.at.y);
    let Ok(columns) = index(self.size.width);
    let rows = target
      .as_chunks_mut::<4>()
      .0
      .chunks_exact_mut(stride.max(1))
      .skip(top);

    for (row, line) in rows.zip(scratch.chunks_exact(columns.max(1))) {
      let output = match row.get_mut(left..left.within_limits_add(columns)) {
        Some(output) => output,
        None => return Ok(Blit::Fallback),
      };

      for (pixel, value) in output.iter_mut().zip(line) {
        *pixel = *value;
      }
    }

    Ok(Blit::Visible)
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_panel_user_interface::ui::shapes::{Edge, Round};

  const SIZE: Size<u32> = Size {
    width: 4,
    height: 4,
  };

  #[test]
  fn overlapping_translucent_clipped_and_padded_previews_keep_their_order()
  -> Result<(), Box<dyn std::error::Error>> {
    let room = Size {
      width: 12,
      height: 8,
    };
    let frame = Frame {
      device: room,
      points: room,
    };
    let wearing = console_device_palette::bundled()?;
    let Ok(solid) = Pixels::packed(SIZE, [220, 48, 74, 255].repeat(16));
    let Ok(translucent) = Pixels::packed(SIZE, [0, 100, 200, 125].repeat(16));
    let padded = Pixels {
      width: 4,
      height: 4,
      stride: 20,
      bytes: [50, 180, 90, 255].repeat(20),
    };
    let mut plan = Painting::default();
    let origin = Point { x: 22, y: 7 };

    for (x, pixels) in [
      (21, &solid),
      (23, &solid),
      (24, &translucent),
      (29, &padded),
    ] {
      let Ok(()) = plan.picture(
        Part {
          at: Point { x, y: 8 },
          size: SIZE,
        },
        pixels,
      );
    }

    let Ok(()) = plan.guide(Some(Panel {
      at: Point { x: 25, y: 9 },
      size: SIZE,
      fill: wearing.pink,
      round: Round(0),
      edge: Edge::None,
    }));
    let mut actual = vec![0; 384];
    let mut reference = vec![0; 384];
    plan.paint(&mut actual, frame, origin)?;
    let Ok(shapes) = plan.into_shapes();
    onto_region(&mut reference, frame, &shapes, origin)?;
    assert_eq!(actual, reference);
    Ok(())
  }

  #[cfg(target_endian = "little")]
  #[test]
  fn fractional_scale_rounds_shared_boundaries_together() -> Result<(), Cannot> {
    let frame = Frame {
      device: Size {
        width: 10,
        height: 10,
      },
      points: SIZE,
    };
    let Ok(red) = Pixels::packed(SIZE, [255, 0, 0, 255].repeat(16));
    let Ok(blue) = Pixels::packed(SIZE, [0, 0, 255, 255].repeat(16));
    let mut plan = Painting::default();

    for (x, width, pixels) in [(0, 1, &red), (1, 3, &blue)] {
      let Ok(()) = plan.picture(
        Part {
          at: Point { x, y: 0 },
          size: Size { width, height: 4 },
        },
        pixels,
      );
    }

    let mut target = vec![0; 400];
    plan.paint(&mut target, frame, Point::default())?;

    for row in target.chunks_exact(40) {
      let colors: Vec<_> = row
        .as_chunks::<4>()
        .0
        .iter()
        .map(|pixel| u32::from_le_bytes(*pixel))
        .collect();
      assert_eq!(colors, [vec![0xffff0000; 3], vec![0xff0000ff; 7]].concat());
    }

    Ok(())
  }
}
