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

use console_core_arithmetic::WithinLimitsMultiply;
use console_core_geometry::Size;
use console_core_iteration::reject::*;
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
  outer: Option<FloatRectangle>,
  exact: Option<ClipBounds>,
  mask: Option<Mask>,
}

#[derive(Clone, Copy)]
pub(crate) struct ClipBounds {
  pub(crate) left: u32,
  pub(crate) top: u32,
  pub(crate) right: u32,
  pub(crate) bottom: u32,
}

#[derive(Clone, Copy)]
pub(crate) enum ClipCoverage {
  WithinOpaque,
  Outside,
  NeedsMask,
}

#[derive(Clone, Copy, PartialEq)]
struct ClipKey {
  device: Size<u32>,
  transform: Transform,
  at: console_core_geometry::Point<i32>,
  size: Size<u32>,
}

enum BoundsRelation {
  Outside,
  WithinOpaque,
  Partial,
}

impl BoundsRelation {
  fn within_clip(opaque: Option<FloatRectangle>, [near, far]: [Point; 2]) -> Result<Self, Never> {
    let inner = match opaque {
      Some(rectangle) => rectangle,
      None => return Ok(Self::Partial),
    };
    let Ok(left) = inner.left();
    let Ok(top) = inner.top();
    let Ok(right) = inner.right();
    let Ok(bottom) = inner.bottom();

    Ok(
      match (
        near.x >= left,
        near.y >= top,
        far.x <= right,
        far.y <= bottom,
      ) {
        (true, true, true, true) => Self::WithinOpaque,
        _ => Self::Partial,
      },
    )
  }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CacheSave {
  Stored,
  Skipped,
}

enum MaskPresence {
  Ready,
  Deferred,
}

impl From<bool> for MaskPresence {
  fn from(ready: bool) -> Self {
    match ready {
      true => Self::Ready,
      false => Self::Deferred,
    }
  }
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

impl ClipMask {
  fn load(key: ClipKey) -> Result<Self, Cannot> {
    let cached = match LAST_CLIP.try_with(|last| {
      let mut saved = match last.try_borrow_mut() {
        Ok(saved) => saved,
        Err(_borrow) => return None,
      };

      saved.take().reject(|clip| clip.key != key)
    }) {
      Ok(found) => found,
      Err(_thread_local_unavailable) => None,
    };

    match cached {
      Some(clip) => return Ok(clip),
      None => {}
    }

    Self::load_clip_rect(key)
  }

  fn load_clip_rect(key: ClipKey) -> Result<Self, Cannot> {
    let Ok(bounds) = clip_rect(key);
    let regions = match bounds {
      Some(rect) => {
        let Ok(covered) = clip_regions(rect, key.transform, key.device);
        covered
      }
      None => ClipRegions {
        opaque: None,
        outer: None,
        exact: None,
      },
    };

    match regions.exact {
      Some(exact) => Ok(Self {
        key,
        opaque: regions.opaque,
        outer: regions.outer,
        exact: Some(exact),
        mask: None,
      }),
      None => Self::rasterize(key),
    }
  }

  fn rasterize_mask(key: ClipKey) -> Result<Option<Mask>, Never> {
    let Ok(mask) = Mask::new(key.device.width, key.device.height);
    let mut mask_2 = match mask {
      Some(mask_2) => mask_2,
      None => return Ok(None),
    };
    let Ok(bounds) = clip_rect(key);

    match bounds {
      Some(rect) => {
        let Ok(path) = PathBuilder::from_rect(rect);
        let Ok(()) = mask_2.fill_path(
          &path,
          FillRule::Winding,
          console_core_path_rasterizer::CoverageMode::Antialiased,
          key.transform,
        );
      }
      None => {}
    }

    Ok(Some(mask_2))
  }

  fn rasterize(key: ClipKey) -> Result<Self, Cannot> {
    let Ok(built_mask) = Self::rasterize_mask(key);
    let mask_2 = built_mask.ok_or(Cannot::Mask)?;
    let Ok(bounds) = clip_rect(key);
    let regions = match bounds {
      Some(rect) => {
        let Ok(covered) = clip_regions(rect, key.transform, key.device);
        covered
      }
      None => ClipRegions {
        opaque: None,
        outer: None,
        exact: None,
      },
    };

    Ok(Self {
      key,
      opaque: regions.opaque,
      outer: regions.outer,
      exact: regions.exact,
      mask: Some(mask_2),
    })
  }

  fn save(self) -> Result<CacheSave, Never> {
    let device = self.key.device;
    let bytes = u64::from(device.width).within_limits_multiply(u64::from(device.height));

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

        Self::save_saved(saved)
      }
    }
  }

  fn save_saved(saved: Result<CacheSave, std::thread::AccessError>) -> Result<CacheSave, Never> {
    Ok(match saved {
      Ok(outcome) => outcome,
      Err(_thread_local_unavailable) => CacheSave::Skipped,
    })
  }

  #[must_use]
  pub(crate) fn ensure_mask(&mut self) -> Result<Option<&Mask>, Never> {
    match MaskPresence::from(self.mask.is_some()) {
      MaskPresence::Ready => {}
      MaskPresence::Deferred => {
        let Ok(built) = Self::rasterize_mask(self.key);
        self.mask = built;
      }
    }

    Ok(self.mask.as_ref())
  }

  #[must_use]
  pub(crate) fn exact_bounds(&self) -> Result<Option<ClipBounds>, Never> {
    Ok(self.exact)
  }

  #[must_use]
  pub(crate) fn coverage_for(
    &self,
    bounds: FloatRectangle,
    transform: Transform,
  ) -> Result<ClipCoverage, Never> {
    let Ok(skew) = transform.has_skew();

    match skew {
      HasSkewAnswer::No => {}
      HasSkewAnswer::Yes => return Ok(ClipCoverage::NeedsMask),
    }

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

    let Ok(relation) = self.coverage_for_relation(near, far);

    Ok(match relation {
      BoundsRelation::Outside => ClipCoverage::Outside,
      BoundsRelation::WithinOpaque => ClipCoverage::WithinOpaque,
      BoundsRelation::Partial => ClipCoverage::NeedsMask,
    })
  }

  fn coverage_for_relation(&self, near: Point, far: Point) -> Result<BoundsRelation, Never> {
    Ok(match (self.outer, self.opaque) {
      (Some(outer), opaque) => {
        let Ok(outer_left) = outer.left();
        let Ok(outer_top) = outer.top();
        let Ok(outer_right) = outer.right();
        let Ok(outer_bottom) = outer.bottom();

        match (
          far.x <= outer_left,
          near.x >= outer_right,
          far.y <= outer_top,
          near.y >= outer_bottom,
        ) {
          (false, false, false, false) => {
            let Ok(relation) = BoundsRelation::within_clip(opaque, [near, far]);
            relation
          }
          _ => BoundsRelation::Outside,
        }
      }
      (None, _) => BoundsRelation::Outside,
    })
  }
}

fn clip_rect(key: ClipKey) -> Result<Option<FloatRectangle>, Never> {
  let Ok(x) = narrow_f32(f64::from(key.at.x));
  let Ok(y) = narrow_f32(f64::from(key.at.y));
  let Ok(width) = narrow_f32(f64::from(key.size.width));
  let Ok(height) = narrow_f32(f64::from(key.size.height));

  FloatRectangle::from_xywh(x, y, width, height)
}

impl<'a> Canvas<'a> {
  pub fn new(
    bytes: &'a mut [u8],
    device: Size<u32>,
    transform: Transform,
  ) -> Result<Self, Cannot> {
    let Ok(valid) = transform.is_valid();

    match (valid, transform.sx > 0.0, transform.sy > 0.0) {
      (console_core_paths::IsValidAnswer::Yes, true, true) => {}
      _ => return Err(Cannot::Transform),
    }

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
    let mask = match self.clip.as_mut() {
      Some(clip) => {
        let Ok(coverage) = clip.coverage_for(bounds, self.transform);

        match coverage {
          ClipCoverage::WithinOpaque => None,
          ClipCoverage::Outside => return Ok(()),
          ClipCoverage::NeedsMask => {
            let Ok(built) = clip.ensure_mask();

            built
          }
        }
      }
      None => None,
    };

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

        let Ok(reuse) = self.set_to(key);

        match reuse {
          ClipReuse::Same => return Ok(()),
          ClipReuse::Different => {}
        }

        let mask = ClipMask::load(key)?;
        Some(mask)
      }
    };
    self.set_replace(next)
  }

  fn set_to(&mut self, key: ClipKey) -> Result<ClipReuse, Never> {
    Ok(match self.clip.as_ref() {
      Some(active) => ClipReuse::from(active.key == key),
      None => ClipReuse::Different,
    })
  }

  fn set_replace(&mut self, next: Option<ClipMask>) -> Result<(), Cannot> {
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

struct ClipRegions {
  opaque: Option<FloatRectangle>,
  outer: Option<FloatRectangle>,
  exact: Option<ClipBounds>,
}

fn clip_regions(
  rect: FloatRectangle,
  transform: Transform,
  device: Size<u32>,
) -> Result<ClipRegions, Never> {
  let Ok(skew) = transform.has_skew();

  match skew {
    HasSkewAnswer::No => {}
    HasSkewAnswer::Yes => {
      return Ok(ClipRegions {
        opaque: None,
        outer: None,
        exact: None,
      });
    }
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
  let Ok(opaque) =
    FloatRectangle::from_ltrb(near.x.ceil(), near.y.ceil(), far.x.floor(), far.y.floor());
  let Ok(outer) =
    FloatRectangle::from_ltrb(near.x.floor(), near.y.floor(), far.x.ceil(), far.y.ceil());
  let exact = match (
    near.x.fract().to_bits(),
    near.y.fract().to_bits(),
    far.x.fract().to_bits(),
    far.y.fract().to_bits(),
  ) {
    (0, 0, 0, 0) => {
      let Ok(clamped_left) = console_core_number_conversion::toward_zero_u32(
        f64::from(near.x).clamp(0.0, f64::from(device.width)),
      );
      let Ok(clamped_top) = console_core_number_conversion::toward_zero_u32(
        f64::from(near.y).clamp(0.0, f64::from(device.height)),
      );
      let Ok(clamped_right) = console_core_number_conversion::toward_zero_u32(
        f64::from(far.x).clamp(0.0, f64::from(device.width)),
      );
      let Ok(clamped_bottom) = console_core_number_conversion::toward_zero_u32(
        f64::from(far.y).clamp(0.0, f64::from(device.height)),
      );

      Some(ClipBounds {
        left: clamped_left.min(device.width),
        top: clamped_top.min(device.height),
        right: clamped_right.min(device.width),
        bottom: clamped_bottom.min(device.height),
      })
    }
    _ => None,
  };

  Ok(ClipRegions {
    opaque,
    outer,
    exact,
  })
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
    let Ok(()) = rounded_for_path_elements(&mut path, element);
  }

  let Ok(finish) = path.finish();

  Ok(finish)
}

fn rounded_for_path_elements(path: &mut PathBuilder, element: PathEl) -> Result<(), Never> {
  match element {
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
  }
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
  use console_core_iteration::reject::*;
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
      let Ok(_saved) = { ClipMask::rasterize(original)? }.save();
      let mut observed = ClipMask::load(next)?;
      let expected = ClipMask::rasterize(next)?;
      let Ok(observed_mask) = observed.ensure_mask();
      assert_eq!(
        observed_mask.map(super::Mask::data),
        expected.mask.as_ref().map(super::Mask::data)
      );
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
    let Ok(_saved) = { ClipMask::rasterize(key)? }.save();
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
        .reject(|segment| !matches!(segment, PathSegment::CubicTo(..)))
        .count(),
      4
    );
    assert!(matches!(segments.last(), Some(PathSegment::Close)));

    Ok(())
  }
}
