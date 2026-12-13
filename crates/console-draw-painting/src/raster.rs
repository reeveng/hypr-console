//! A borrowed Wayland buffer while paths are drawn into it.
//!
//! The rasterizer blends each color channel independently. On little-endian
//! machines, feeding it blue in place of red draws directly into Wayland's
//! BGRA bytes. Only incoming colors and images change order, so a video overlay
//! touches its rectangle rather than converting the whole frame twice.
//!
//! On big-endian machines native ARGB also moves alpha; those buffers change
//! order while borrowed and are restored when the borrow ends. Both paths
//! keep the caller's bytes borrowed safely without a second frame buffer.

use console_core_geometry::Size;
use console_core_never::Never;
use console_core_number_conversion::{fitted, index, narrow_f32};
use console_core_path_rasterizer::{
  Color, ColorU8, FillRule, FloatRectangle, Mask, Paint, Path, PathBuilder, PixmapMut, Transform,
};
use console_core_paths::{HasSkewAnswer, Point};
use console_core_shapes::Clip;
use kurbo::{PathEl, RoundedRect, Shape};
use std::cell::RefCell;

use crate::Cannot;

const MAX_SAVED_MASK_BYTES: u64 = 8 * 1024 * 1024;

thread_local! {
  static LAST_CLIP: RefCell<Option<ClipMask>> = const { RefCell::new(None) };
}

pub struct Canvas<'a> {
  pub(crate) pixels: PixmapMut<'a>,
  pub(crate) transform: Transform,
  pub(crate) clip: Option<ClipMask>,
}

pub(crate) struct ClipMask {
  key: ClipKey,
  opaque: Option<FloatRectangle>,
  mask: Mask,
}

#[derive(Clone, Copy, PartialEq)]
struct ClipKey {
  device: Size<u32>,
  transform: Transform,
  at: console_core_geometry::Point<i32>,
  size: Size<u32>,
}

enum BoundsCoverage {
  WithinOpaque,
  NeedsMask,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CacheSave {
  Stored,
  Skipped,
}

enum ClipReuse {
  Same,
  Different,
}

impl From<bool> for ClipReuse {
  fn from(same: bool) -> Self {
    match same {
      true => Self::Same,
      false => Self::Different,
    }
  }
}

impl From<bool> for BoundsCoverage {
  fn from(contained: bool) -> Self {
    match contained {
      true => Self::WithinOpaque,
      false => Self::NeedsMask,
    }
  }
}

impl ClipMask {
  fn load(key: ClipKey) -> Result<Self, Cannot> {
    let cached = LAST_CLIP.try_with(|last| {
      let mut saved = match last.try_borrow_mut() {
        Ok(saved) => saved,
        Err(_borrow) => return None,
      };

      saved.take().filter(|clip| clip.key == key)
    });

    match cached {
      Ok(Some(clip)) => Ok(clip),
      Ok(None) => Self::rasterize(key),
      Err(_thread_local_unavailable) => Self::rasterize(key),
    }
  }

  fn rasterize(key: ClipKey) -> Result<Self, Cannot> {
    let Ok(mask) = Mask::new(key.device.width, key.device.height);
    let mut mask_2 = mask.ok_or(Cannot::Mask)?;
    let Ok(x) = narrow_f32(f64::from(key.at.x));
    let Ok(y) = narrow_f32(f64::from(key.at.y));
    let Ok(width) = narrow_f32(f64::from(key.size.width));
    let Ok(height) = narrow_f32(f64::from(key.size.height));
    let Ok(bounds) = FloatRectangle::from_xywh(x, y, width, height);
    let opaque = match bounds {
      Some(rect) => {
        let Ok(path) = PathBuilder::from_rect(rect);
        let Ok(()) = mask_2.fill_path(
          &path,
          FillRule::Winding,
          console_core_path_rasterizer::CoverageMode::Antialiased,
          key.transform,
        );
        let Ok(covered) = opaque_pixels(rect, key.transform);
        covered
      }
      None => None,
    };

    Ok(Self {
      key,
      opaque,
      mask: mask_2,
    })
  }

  fn save(self) -> Result<CacheSave, Never> {
    let device = self.key.device;
    let bytes = u64::from(device.width).saturating_mul(u64::from(device.height));

    match bytes.cmp(&MAX_SAVED_MASK_BYTES) {
      std::cmp::Ordering::Greater => Ok(CacheSave::Skipped),
      std::cmp::Ordering::Less | std::cmp::Ordering::Equal => {
        let saved = LAST_CLIP.try_with(|last| match last.try_borrow_mut() {
          Ok(mut saved) => {
            *saved = Some(self);

            CacheSave::Stored
          }
          Err(_borrow) => CacheSave::Skipped,
        });

        Ok(match saved {
          Ok(outcome) => outcome,
          Err(_thread_local_unavailable) => CacheSave::Skipped,
        })
      }
    }
  }

  #[must_use]
  pub(crate) fn mask(&self) -> Result<&Mask, Never> {
    Ok(&self.mask)
  }

  #[must_use]
  pub(crate) fn mask_for(
    &self,
    bounds: FloatRectangle,
    transform: Transform,
  ) -> Result<Option<&Mask>, Never> {
    let Ok(skew) = transform.has_skew();

    match skew {
      HasSkewAnswer::No => {}
      HasSkewAnswer::Yes => return Ok(Some(&self.mask)),
    }

    let opaque = match self.opaque {
      Some(opaque) => opaque,
      None => return Ok(Some(&self.mask)),
    };
    let Ok(left) = bounds.left();
    let Ok(top) = bounds.top();
    let Ok(right) = bounds.right();
    let Ok(bottom) = bounds.bottom();
    let mut near = Point { x: left, y: top };
    let mut far = Point {
      x: right,
      y: bottom,
    };
    let Ok(()) = transform.map_point(&mut near);
    let Ok(()) = transform.map_point(&mut far);
    let Ok(x) = opaque.left();
    let Ok(y) = opaque.top();
    let Ok(end_x) = opaque.right();
    let Ok(end_y) = opaque.bottom();

    let coverage =
      BoundsCoverage::from(near.x >= x && near.y >= y && far.x <= end_x && far.y <= end_y);

    Ok(match coverage {
      BoundsCoverage::WithinOpaque => None,
      BoundsCoverage::NeedsMask => Some(&self.mask),
    })
  }
}

impl<'a> Canvas<'a> {
  pub fn new(
    bytes: &'a mut [u8],
    device: Size<u32>,
    transform: Transform,
  ) -> Result<Self, Cannot> {
    (({
      let Ok(explicit_value) = transform.is_finite();
      explicit_value == console_core_paths::IsFiniteAnswer::Yes
    }) && ({
      let Ok(explicit_value) = transform.is_valid();
      explicit_value == console_core_paths::IsValidAnswer::Yes
    }) && transform.sx > 0.0
      && transform.sy > 0.0)
      .then_some(())
      .ok_or_else(|| Cannot::Transform)?;

    let Ok(available) = fitted::<_, u64>(bytes.len());
    let required = u64::from(device.width)
      .checked_mul(u64::from(device.height))
      .and_then(|area| area.checked_mul(4))
      .ok_or(Cannot::Buffer {
        device,
        bytes: available,
      })?;
    let Ok(length) = index(required);
    let frame = bytes.get_mut(..length).ok_or(Cannot::Buffer {
      device,
      bytes: available,
    })?;
    let Ok(pixmap_mut) = PixmapMut::from_bytes(frame, device.width, device.height);
    let pixels = pixmap_mut.ok_or(Cannot::Buffer {
      device,
      bytes: available,
    })?;
    #[cfg(target_endian = "big")]
    let pixels = {
      let mut pixels = pixels;
      let Ok(data_mut) = pixels.data_mut();
      let Ok(()) = channels(data_mut);

      pixels
    };

    Ok(Self {
      pixels,
      transform,
      clip: None,
    })
  }

  pub fn fill_path(
    &mut self,
    path: &Path,
    paint: &Paint<'_>,
    rule: FillRule,
  ) -> Result<(), Never> {
    let Ok(bounds) = path.bounds();
    let mask = self.clip.as_ref().and_then(|clip| {
      let Ok(mask) = clip.mask_for(bounds, self.transform);

      mask
    });

    self
      .pixels
      .fill_path(path, paint, rule, self.transform, mask)
  }

  pub fn set_clip(&mut self, clip: Clip) -> Result<(), Cannot> {
    let next = match clip {
      Clip::Lifted => None,
      Clip::To { at, size } => {
        let Ok(width) = self.pixels.width();
        let Ok(height) = self.pixels.height();
        let key = ClipKey {
          device: Size { width, height },
          transform: self.transform,
          at,
          size,
        };

        let reuse = match self.clip.as_ref() {
          Some(active) => ClipReuse::from(active.key == key),
          None => ClipReuse::Different,
        };

        match reuse {
          ClipReuse::Same => return Ok(()),
          ClipReuse::Different => {}
        }

        Some({
          let checked_value = ClipMask::load(key)?;
          checked_value
        })
      }
    };
    let previous = std::mem::replace(&mut self.clip, next);

    match previous {
      Some(used) => {
        let Ok(_outcome) = used.save();
      }
      None => {}
    }

    Ok(())
  }
}

fn opaque_pixels(
  rect: FloatRectangle,
  transform: Transform,
) -> Result<Option<FloatRectangle>, Never> {
  let Ok(skew) = transform.has_skew();

  match skew {
    HasSkewAnswer::No => {}
    HasSkewAnswer::Yes => return Ok(None),
  }

  let Ok(left) = rect.left();
  let Ok(top) = rect.top();
  let Ok(right) = rect.right();
  let Ok(bottom) = rect.bottom();
  let mut near = Point { x: left, y: top };
  let mut far = Point {
    x: right,
    y: bottom,
  };
  let Ok(()) = transform.map_point(&mut near);
  let Ok(()) = transform.map_point(&mut far);

  FloatRectangle::from_ltrb(near.x.ceil(), near.y.ceil(), far.x.floor(), far.y.floor())
}

impl Drop for Canvas<'_> {
  fn drop(&mut self) {
    match self.clip.take() {
      Some(used) => {
        let Ok(_outcome) = used.save();
      }
      None => {}
    }

    #[cfg(target_endian = "big")]
    let Ok(data_mut) = self.pixels.data_mut();
    #[cfg(target_endian = "big")]
    let Ok(()) = native_channels(data_mut);
  }
}

#[cfg(target_endian = "big")]
fn channels(bytes: &mut [u8]) -> Result<(), Never> {
  for pixel in bytes.as_chunks_mut::<4>().0 {
    let [alpha, red, green, blue] = *pixel;

    *pixel = [red, green, blue, alpha];
  }

  Ok(())
}

#[cfg(target_endian = "big")]
fn native_channels(bytes: &mut [u8]) -> Result<(), Never> {
  for pixel in bytes.as_chunks_mut::<4>().0 {
    let [red, green, blue, alpha] = *pixel;

    *pixel = [alpha, red, green, blue];
  }

  Ok(())
}

pub fn buffer_color(color: Color) -> Result<Color, Never> {
  #[cfg(target_endian = "little")]
  let adjusted = {
    let Ok(blue) = color.blue();
    let Ok(green) = color.green();
    let Ok(red) = color.red();
    let Ok(alpha) = color.alpha();
    let Ok(channels) = Color::from_rgba(blue, green, red, alpha);

    match channels {
      Some(ready) => ready,
      None => Color::TRANSPARENT,
    }
  };
  #[cfg(target_endian = "big")]
  let adjusted = color;

  Ok(adjusted)
}

pub fn buffer_pixel(color: ColorU8) -> Result<[u8; 4], Never> {
  let Ok(pixel) = color.premultiply();
  let Ok(red) = pixel.red();
  let Ok(green) = pixel.green();
  let Ok(blue) = pixel.blue();
  let Ok(alpha) = pixel.alpha();

  #[cfg(target_endian = "little")]
  let bytes = [blue, green, red, alpha];
  #[cfg(target_endian = "big")]
  let bytes = [red, green, blue, alpha];

  Ok(bytes)
}

#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "the existing rasterizer entry point accepts a radius in the same logical pixels as Rect"
  )
)]
pub fn rounded(rect: FloatRectangle, radius: f32) -> Result<Option<Path>, Never> {
  let radius_2 = radius.max(0.0).min(
    ({
      let Ok(explicit_value) = rect.width();
      explicit_value
    })
    .min({
      let Ok(value) = rect.height();
      value
    }) / 2.0,
  );

  match ::core::cmp::PartialOrd::partial_cmp(&(radius_2), &(0.0)) {
    Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) => {
      let Ok(path_builder) = PathBuilder::from_rect(rect);

      return Ok(Some(path_builder));
    }
    Some(::core::cmp::Ordering::Greater) | None => {}
  }

  let Ok(left) = rect.left();
  let Ok(top) = rect.top();
  let Ok(right) = rect.right();
  let Ok(bottom) = rect.bottom();
  let radius_pixels = f64::from(radius_2);
  let rounded = RoundedRect::new(
    f64::from(left),
    f64::from(top),
    f64::from(right),
    f64::from(bottom),
    radius_pixels,
  );
  let Ok(mut path) = PathBuilder::new();

  const SINGLE_CUBIC_CORNER_TOLERANCE: f64 = 0.001;

  for element in rounded.path_elements(radius_pixels * SINGLE_CUBIC_CORNER_TOLERANCE) {
    let Ok(()) = match element {
      PathEl::MoveTo(end) => {
        let Ok(point) = path_point(end);
        path.move_to_pt(point)
      }
      PathEl::LineTo(end) => {
        let Ok(point) = path_point(end);
        path.line_to_pt(point)
      }
      PathEl::QuadTo(control, end) => {
        let Ok(handle) = path_point(control);
        let Ok(destination) = path_point(end);
        path.quad_to_pt(handle, destination)
      }
      PathEl::CurveTo(first, second, end) => {
        let Ok(handle_in) = path_point(first);
        let Ok(handle_out) = path_point(second);
        let Ok(destination) = path_point(end);
        path.cubic_to_pt(handle_in, handle_out, destination)
      }
      PathEl::ClosePath => path.close(),
    };
  }

  let Ok(finish) = path.finish();

  Ok(finish)
}

fn path_point(point: kurbo::Point) -> Result<Point, Never> {
  let Ok(x) = narrow_f32(point.x);
  let Ok(y) = narrow_f32(point.y);
  Ok(Point { x, y })
}

#[cfg(test)]
mod tests {
  use super::{Cannot, ClipKey, ClipMask, FloatRectangle, LAST_CLIP, Size, Transform, rounded};
  use console_core_geometry::Point;
  use console_core_paths::{PathSegment, ScaleFactors};

  #[test]
  fn reused_coverage_matches_fresh_masks_after_clip_and_frame_changes() -> Result<(), Cannot> {
    let Ok(transform) = Transform::from_scale_factors(ScaleFactors { x: 2.5, y: 2.2 });
    let original = ClipKey {
      device: Size {
        width: 97,
        height: 59,
      },
      transform,
      at: Point { x: 3, y: 4 },
      size: Size {
        width: 31,
        height: 13,
      },
    };
    let Ok(translated) =
      transform.post_translate_by(console_core_paths::Point { x: 0.25, y: -0.5 });
    let Ok(rescaled) = Transform::from_scale_factors(ScaleFactors { x: 2.25, y: 2.2 });

    for next in [
      original,
      ClipKey {
        at: Point { x: 8, y: 4 },
        ..original
      },
      ClipKey {
        size: Size {
          width: 30,
          height: 17,
        },
        ..original
      },
      ClipKey {
        device: Size {
          width: 99,
          height: 62,
        },
        ..original
      },
      ClipKey {
        transform: translated,
        ..original
      },
      ClipKey {
        transform: rescaled,
        ..original
      },
    ] {
      let Ok(_saved) = {
        let checked_value = ClipMask::rasterize(original)?;
        checked_value
      }
      .save();
      let observed = ClipMask::load(next)?;
      let expected = ClipMask::rasterize(next)?;
      assert_eq!(observed.mask.data(), expected.mask.data());
      assert_eq!(observed.opaque, expected.opaque);
      let empty = LAST_CLIP.try_with(|last| last.try_borrow().map(|saved| saved.is_none()));
      assert!(matches!(empty, Ok(Ok(true))));
    }

    Ok(())
  }

  #[test]
  #[ignore = "opt-in Criterion benchmark of clip coverage"]
  fn benchmark_clip_coverage() -> Result<(), Cannot> {
    let Ok(transform) = Transform::from_scale_factors(ScaleFactors { x: 2.5, y: 2.5 });
    let key = ClipKey {
      device: Size {
        width: 2_000,
        height: 1_200,
      },
      transform,
      at: Point { x: 0, y: 54 },
      size: Size {
        width: 800,
        height: 416,
      },
    };
    let Ok(_saved) = {
      let checked_value = ClipMask::rasterize(key)?;
      checked_value
    }
    .save();
    let mut criterion = criterion::Criterion::default()
      .without_plots()
      .sample_size(50);
    let mut group = criterion.benchmark_group("panel_clip_coverage");
    let _fresh = group.bench_function("rasterize", |bench| {
      bench.iter(|| ClipMask::rasterize(std::hint::black_box(key)));
    });
    let _reused = group.bench_function("reuse", |bench| {
      bench.iter(|| {
        let clip = ClipMask::load(std::hint::black_box(key))?;
        let Ok(_saved) = clip.save();

        Ok::<(), Cannot>(())
      });
    });
    group.finish();

    Ok(())
  }

  #[test]
  fn rounded_panel_has_four_cubic_corners_and_the_original_bounds() -> Result<(), &'static str> {
    let Ok(rect) = FloatRectangle::from_ltrb(1.0, 2.0, 31.0, 22.0);
    let rectangle = rect.ok_or("positive panel dimensions")?;
    let Ok(rounded_panel) = rounded(rectangle, 8.0);
    let path = rounded_panel.ok_or("rounded panel path")?;

    assert_eq!(path.bounds(), Ok(rectangle));

    let Ok(segments) = path.segments();
    assert_eq!(
      segments
        .clone()
        .filter(|segment| matches!(segment, PathSegment::CubicTo(..)))
        .count(),
      4
    );
    assert!(matches!(segments.last(), Some(PathSegment::Close)));

    Ok(())
  }
}
