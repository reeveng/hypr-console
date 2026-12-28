//! A glyph as the pixels it covers, filled by the rasterizer everything else is filled by.
//!
//! This was swash. It opened every font a third time with a table reader of its
//! own, beside the one the shaper reads through and the one metrics come from,
//! and it filled a glyph's outline with zeno while every shape, picture and
//! diagram on the same screen was filled by the path rasterizer. Two fillers
//! disagree about an edge by a few levels of grey, which nobody sees until a
//! letter sits on a rule drawn by the other one.
//!
//! So an outline is walked out of the font by the metrics reader, hinted by it
//! the way swash asked it to, and handed to the path rasterizer as a path.
//! [`Slant::path_point`] applies the shear using the glyph's upward Y axis
//! before switching to the rasterizer's downward Y axis.
//! A glyph that is a picture, which is every emoji in the font this desktop
//! carries, is the nearest strike the font holds, read by the PNG reader and
//! brought to size by the picture scaler.
//!
//! Two things are read differently from before and both on purpose. The part
//! of a pixel a glyph is placed at moves it down as well as right; swash was
//! handed the vertical part with its axis pointing up and moved the glyph the
//! other way. And a colour glyph drawn from layered outlines is drawn as its
//! plain outline: the only font here with colour in it holds pictures, and
//! layers are a painter this does not have yet.

use console_core_arithmetic::{SignedValue, WithinLimitsAdd, WithinLimitsSubtract};
use console_core_computer_concepts::Equality;
use console_core_font_metrics::bitmap::{BitmapData, BitmapGlyph, BitmapStrikes, Origin};
use console_core_font_metrics::console_core_font_reading::types::Point;
use console_core_font_metrics::outline::{
  DrawSettings, HintingInstance, HintingMode, LcdLayout, LinearMetrics, OutlinePen,
};
use console_core_font_metrics::prelude::{FontRef, GlyphId, LocationRef, Size};
use console_core_font_metrics::{MetadataProvider, Tag};
use console_core_geometry::Rectangle;
use console_core_never::Never;
use console_core_number_conversion::{narrow_f32, toward_zero_i32, toward_zero_u32};
use console_core_path_rasterizer::{FillRule, Mask, Path, PathBuilder, Transform};
use console_core_picture_scaling::Source;
use core::cmp::Ordering;
use core::fmt;

use crate::{CacheKey, CacheKeyFlags, Color, Font, FontSystem, HashMap};

const WEIGHT: Tag = {
  let Ok(adapted) = Tag::new(b"wght");
  adapted
};

const SLANT: f32 = 0.249_328;

const UPRIGHT: f32 = 0.0;

const HINTING: HintingMode = HintingMode::Smooth {
  lcd_subpixel: Some(LcdLayout::Horizontal),
  linear_metrics: LinearMetrics::Preserve,
};

const OPAQUE_SHIFT: u32 = 24;

const INK: u32 = 0x00FF_FFFF;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlyphContent {
  Mask,
  Color,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GlyphPlacement {
  pub left: i32,
  pub top: i32,
  pub width: u32,
  pub height: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlyphImage {
  pub placement: GlyphPlacement,
  pub content: GlyphContent,
  pub data: Vec<u8>,
}

type Hinted = (
  console_core_font_database::ID,
  console_core_font_database::Weight,
  u32,
);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GlyphStretch(u32);

impl GlyphStretch {
  pub const ONE: Self = Self(1.0_f32.to_bits());

  #[must_use]
  pub fn from_device_scale(
    scale: console_core_geometry::Size<crate::ScaleFactor>,
  ) -> Result<Self, Never> {
    Ok(Self((scale.width.0 / scale.height.0).to_bits()))
  }
}

#[derive(Debug)]
pub struct PixelRequest<'a, State, F> {
  pub font_system: &'a mut FontSystem,
  pub cache_key: CacheKey,
  pub base: Color,
  pub state: &'a mut State,
  pub each: F,
}

fn paint_pixels<State, F: FnMut(&mut State, i32, i32, Color)>(
  image: &GlyphImage,
  base: Color,
  state: &mut State,
  each: &mut F,
) -> Result<(), Never> {
  let left = image.placement.left;
  let top = image.placement.top.within_limits_reverse_sign();
  let Ok(wide) = i32::try_from(image.placement.width).map_or(Ok::<i32, Never>(i32::MAX), Ok);
  let Ok(tall) = i32::try_from(image.placement.height).map_or(Ok::<i32, Never>(i32::MAX), Ok);
  let places = (0..tall).flat_map(|row| (0..wide).map(move |column| (column, row)));

  match image.content {
    GlyphContent::Mask => paint_mask(
      PaintTarget {
        image,
        left,
        top,
        state,
        each,
      },
      places,
      base,
    ),
    GlyphContent::Color => paint_color(
      PaintTarget {
        image,
        left,
        top,
        state,
        each,
      },
      places,
    ),
  }
}

struct PaintTarget<'a, State, F> {
  image: &'a GlyphImage,
  left: i32,
  top: i32,
  state: &'a mut State,
  each: &'a mut F,
}

fn paint_mask<State, F: FnMut(&mut State, i32, i32, Color)>(
  target: PaintTarget<'_, State, F>,
  places: impl Iterator<Item = (i32, i32)>,
  base: Color,
) -> Result<(), Never> {
  let PaintTarget {
    image,
    left,
    top,
    state,
    each,
  } = target;

  for ((column, row), cover) in places.zip(&image.data) {
    each(
      state,
      left.within_limits_add(column),
      top.within_limits_add(row),
      Color(u32::from(*cover).wrapping_shl(OPAQUE_SHIFT) | base.0 & INK),
    );
  }

  Ok(())
}

fn paint_color<State, F: FnMut(&mut State, i32, i32, Color)>(
  target: PaintTarget<'_, State, F>,
  places: impl Iterator<Item = (i32, i32)>,
) -> Result<(), Never> {
  let PaintTarget {
    image,
    left,
    top,
    state,
    each,
  } = target;

  for ((column, row), pixel) in places.zip(image.data.as_chunks::<4>().0) {
    let Ok(color) = Color::rgba(*pixel);

    each(
      state,
      left.within_limits_add(column),
      top.within_limits_add(row),
      color,
    );
  }

  Ok(())
}

pub struct GlyphCache {
  pub image_cache: HashMap<CacheKey, Option<GlyphImage>>,
  stretched_images: HashMap<(CacheKey, GlyphStretch), Option<GlyphImage>>,
  rasterizer: Rasterizer,
}

struct Rasterizer {
  hinting: HashMap<Hinted, Option<HintingInstance>>,
}

impl fmt::Debug for GlyphCache {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter.pad("GlyphCache { .. }")
  }
}

#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "the shear factor for synthetic italic is dimensionless"
  )
)]
struct Slant(f32);

impl Slant {
  fn path_point(&self, glyph: Point<f32>) -> Result<console_core_path_rasterizer::Point, Never> {
    Ok(console_core_path_rasterizer::Point {
      x: glyph.x + self.0 * glyph.y,
      y: -glyph.y,
    })
  }
}

struct Rendered {
  path: PathBuilder,
  slant: Slant,
}

impl OutlinePen for Rendered {
  fn move_to(&mut self, x: f32, y: f32) {
    let Ok(point) = self.slant.path_point(Point { x, y });
    let Ok(()) = self.path.move_to_pt(point);
  }

  fn line_to(&mut self, x: f32, y: f32) {
    let Ok(point) = self.slant.path_point(Point { x, y });
    let Ok(()) = self.path.line_to_pt(point);
  }

  fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
    let Ok(control) = self.slant.path_point(Point { x: cx0, y: cy0 });
    let Ok(end) = self.slant.path_point(Point { x, y });
    let Ok(()) = self.path.quad_to_pt(control, end);
  }

  console_core_font_metrics::console_core_font_reading::font_curve_coordinates!(
    curve_to_points,
    f32,
    Point
  );

  fn curve_to_points(
    &mut self,
    first: Point<f32>,
    second: Point<f32>,
    end: Point<f32>,
  ) -> Result<(), Never> {
    let Ok(first_control) = self.slant.path_point(first);
    let Ok(second_control) = self.slant.path_point(second);
    let Ok(endpoint) = self.slant.path_point(end);
    self
      .path
      .cubic_to_pt(first_control, second_control, endpoint)
  }

  fn close(&mut self) {
    let ::core::result::Result::Ok(()) = self.path.close();
  }
}

fn whole(crate::SubpixelPosition(part): crate::SubpixelPosition) -> Result<i32, Never> {
  toward_zero_i32(f64::from(part))
}

fn offset(key: CacheKey) -> Result<(f32, f32), Never> {
  let Ok(across) = key.x_bin.as_float();
  let Ok(down) = key.y_bin.as_float();
  let Ok(pixel_font) = key.flags.contains(CacheKeyFlags::PIXEL_FONT);

  Ok(match pixel_font {
    crate::Presence::Present => (across.round(), down.round()),
    crate::Presence::Absent => (across, down),
  })
}

fn slant(key: CacheKey) -> Result<Slant, Never> {
  let Ok(faked) = key.flags.contains(CacheKeyFlags::FAKE_ITALIC);

  Ok(match faked {
    crate::Presence::Present => Slant(SLANT),
    crate::Presence::Absent => Slant(UPRIGHT),
  })
}

fn finish_drawn_path(
  drawn: Result<
    console_core_font_metrics::outline::AdjustedMetrics,
    console_core_font_metrics::outline::DrawError,
  >,
  pen: Rendered,
) -> Result<Option<Path>, Never> {
  Ok(match drawn {
    Ok(_metrics) => {
      let Ok(finish) = pen.path.finish();

      finish
    }
    Err(_undrawn) => None,
  })
}

fn path(
  face: &FontRef<'_>,
  key: CacheKey,
  hinting: Option<&HintingInstance>,
) -> Result<Option<Path>, Never> {
  let outlines = face.outline_glyphs();
  let Ok(glyph_id) = GlyphId::new(u32::from(key.glyph_id));
  let Ok(found) = outlines.get(glyph_id);
  let glyph = match found {
    Some(glyph) => glyph,
    None => return Ok(None),
  };
  let location = {
    let Ok(explicit_value) = face
      .axes()
      .location([(WEIGHT, f32::from(key.font_weight.0))]);
    explicit_value
  };
  let size = {
    let Ok(explicit_value) = Size::new(f32::from_bits(key.font_size_bits));
    explicit_value
  };
  let Ok(slant) = slant(key);
  let Ok(path) = PathBuilder::new();
  let mut pen = Rendered { path, slant };

  let drawn = match hinting {
    Some(instance) => glyph.draw(
      {
        let Ok(explicit_value) = DrawSettings::hinted(
          instance,
          console_core_font_metrics::explicit_answers::HintValidation::Lenient,
        );
        explicit_value
      },
      &mut pen,
    ),
    None => glyph.draw(
      {
        let Ok(explicit_value) = DrawSettings::unhinted(size, LocationRef::from(&location));
        explicit_value
      },
      &mut pen,
    ),
  };

  finish_drawn_path(drawn, pen)
}

fn hinting(face: &FontRef<'_>, key: CacheKey) -> Result<Option<HintingInstance>, Never> {
  let outlines = face.outline_glyphs();
  let location = {
    let Ok(explicit_value) = face
      .axes()
      .location([(WEIGHT, f32::from(key.font_weight.0))]);
    explicit_value
  };
  let size = {
    let Ok(explicit_value) = Size::new(f32::from_bits(key.font_size_bits));
    explicit_value
  };

  Ok(
    match HintingInstance::new(&outlines, size, LocationRef::from(&location), HINTING) {
      Ok(instance) => Some(instance),
      Err(_unhinted) => None,
    },
  )
}

fn filled(
  path: &Path,
  at: (f32, f32),
  stretch: GlyphStretch,
) -> Result<Option<GlyphImage>, Never> {
  let (across, down) = at;
  let across_scale = f32::from_bits(stretch.0);
  let Ok(bounds) = path.bounds();
  let Ok(bounds_left) = bounds.left();
  let Ok(left) = whole(crate::SubpixelPosition(
    bounds_left.mul_add(across_scale, across).floor(),
  ));
  let Ok(bounds_top) = bounds.top();
  let Ok(top) = whole(crate::SubpixelPosition((bounds_top + down).floor()));
  let Ok(bounds_right) = bounds.right();
  let Ok(right) = whole(crate::SubpixelPosition(
    bounds_right.mul_add(across_scale, across).ceil(),
  ));
  let Ok(bounds_bottom) = bounds.bottom();
  let Ok(bottom) = whole(crate::SubpixelPosition((bounds_bottom + down).ceil()));

  let (width, height) = match (
    u32::try_from(right.within_limits_subtract(left)),
    u32::try_from(bottom.within_limits_subtract(top)),
  ) {
    (Ok(width), Ok(height)) => (width, height),
    (Err(_inside_out), _) | (_, Err(_inside_out)) => return Ok(None),
  };

  let mut mask = {
    let Ok(explicit_value) = Mask::new(width, height);

    match explicit_value {
      Some(mask) => mask,
      None => return Ok(None),
    }
  };
  let Ok(shift_across) = narrow_f32(f64::from(across) - f64::from(left));
  let Ok(shift_down) = narrow_f32(f64::from(down) - f64::from(top));

  let transform = Transform {
    sx: across_scale,
    tx: shift_across,
    ty: shift_down,
    ..Transform::default()
  };
  let ::core::result::Result::Ok(()) = mask.fill_path(
    path,
    FillRule::Winding,
    console_core_path_rasterizer::CoverageMode::Antialiased,
    transform,
  );

  Ok(Some(GlyphImage {
    placement: GlyphPlacement {
      left,
      top: top.within_limits_reverse_sign(),
      width,
      height,
    },
    content: GlyphContent::Mask,
    data: ({
      let Ok(value) = mask.data();
      value
    })
    .to_vec(),
  }))
}

fn struck(
  face: &FontRef<'_>,
  key: CacheKey,
  stretch: GlyphStretch,
) -> Result<Option<GlyphImage>, Never> {
  let size = f32::from_bits(key.font_size_bits);
  let strike = {
    let Ok(explicit_value) = ({
      let Ok(explicit_value) = BitmapStrikes::new(face);
      explicit_value
    })
    .glyph_for_size(
      {
        let Ok(explicit_value) = Size::new(size);
        explicit_value
      },
      {
        let Ok(converted_glyph) = GlyphId::new(u32::from(key.glyph_id));
        converted_glyph
      },
    );

    match explicit_value {
      Some(strike) => strike,
      None => return Ok(None),
    }
  };

  decode_strike(face, key, stretch, strike)
}

fn decode_strike(
  face: &FontRef<'_>,
  key: CacheKey,
  stretch: GlyphStretch,
  strike: BitmapGlyph<'_>,
) -> Result<Option<GlyphImage>, Never> {
  let encoded = match strike.data {
    BitmapData::Png(encoded) => encoded,
    BitmapData::Bgra(_) | BitmapData::Mask(_) => return Ok(None),
  };

  let picture = match console_core_portable_network_graphics_files::decoded(encoded) {
    Ok(picture) => picture,
    Err(_unread) => return Ok(None),
  };

  sized(&strike, &picture, (face, key, stretch))
}

fn sized(
  strike: &BitmapGlyph<'_>,
  picture: &console_core_portable_network_graphics_files::Picture,
  drawn: (&FontRef<'_>, CacheKey, GlyphStretch),
) -> Result<Option<GlyphImage>, Never> {
  let (face, key, stretch) = drawn;
  let size = f32::from_bits(key.font_size_bits);

  match (strike.ppem_y.0.partial_cmp(&0.0), size.partial_cmp(&0.0)) {
    (Some(Ordering::Greater), Some(Ordering::Greater)) => {}
    _ => return Ok(None),
  }

  let scale = size / strike.ppem_y.0;
  let across_scale = f32::from_bits(stretch.0);
  let Ok(source_width) = narrow_f32(f64::from(picture.size.width));
  let Ok(source_height) = narrow_f32(f64::from(picture.size.height));
  let Ok(width) = toward_zero_u32(f64::from(
    (source_width * scale * across_scale).round().max(1.0),
  ));
  let Ok(height) = toward_zero_u32(f64::from((source_height * scale).round().max(1.0)));
  let whole_picture = Rectangle {
    origin: console_core_geometry::Point { x: 0, y: 0 },
    size: picture.size,
  };
  let Ok(data) = console_core_picture_scaling::scaled(
    Source {
      rgba: &picture.bytes,
      width: picture.size.width,
      region: whole_picture,
    },
    console_core_geometry::Size { width, height },
  );

  let units = f32::from(
    face
      .metrics(
        {
          let Ok(explicit_value) = Size::unscaled();
          explicit_value
        },
        LocationRef::default(),
      )
      .units_per_em,
  )
  .max(1.0);
  let Ok((across, down)) = offset(key);
  let bearing_x = strike.bearing_x.0 * size / units + strike.inner_bearing_x.0 * scale;
  let Ok(left) = whole(crate::SubpixelPosition(
    (bearing_x.mul_add(across_scale, across) + 0.5).floor(),
  ));
  let Ok(above) = whole(crate::SubpixelPosition(
    (strike.bearing_y.0 * size / units + strike.inner_bearing_y.0 * scale - down).round(),
  ));
  let Ok(tall) = i32::try_from(height).map_or(Ok::<i32, Never>(i32::MAX), Ok);

  let top = match strike.placement_origin {
    Origin::TopLeft => above,
    Origin::BottomLeft => above.within_limits_add(tall),
  };

  Ok(Some(GlyphImage {
    placement: GlyphPlacement {
      left,
      top,
      width,
      height,
    },
    content: GlyphContent::Color,
    data,
  }))
}

impl GlyphCache {
  pub fn new() -> Result<Self, Never> {
    Ok(Self {
      image_cache: HashMap::default(),
      stretched_images: HashMap::default(),
      rasterizer: Rasterizer {
        hinting: HashMap::default(),
      },
    })
  }

  pub fn get_image_uncached(
    &mut self,
    font_system: &mut FontSystem,
    cache_key: CacheKey,
  ) -> Result<Option<GlyphImage>, Never> {
    self
      .rasterizer
      .rasterize(font_system, cache_key, GlyphStretch::ONE)
  }

  pub fn get_stretched_image_uncached(
    &mut self,
    font_system: &mut FontSystem,
    cache_key: CacheKey,
    stretch: GlyphStretch,
  ) -> Result<Option<GlyphImage>, Never> {
    self.rasterizer.rasterize(font_system, cache_key, stretch)
  }
}

impl Rasterizer {
  fn rasterize(
    &mut self,
    font_system: &mut FontSystem,
    cache_key: CacheKey,
    stretch: GlyphStretch,
  ) -> Result<Option<GlyphImage>, Never> {
    let Ok(found) = font_system.get_font(cache_key.font_id, cache_key.font_weight);

    match found {
      Some(font) => self.rasterize_font(&font, cache_key, stretch),
      None => {
        console_core_logging::warn!("did not find font {:?}", cache_key.font_id);

        Ok(None)
      }
    }
  }

  fn rasterize_font(
    &mut self,
    font: &Font,
    cache_key: CacheKey,
    stretch: GlyphStretch,
  ) -> Result<Option<GlyphImage>, Never> {
    let Ok(opened) = font.face();

    match opened {
      Some(face) => self.rasterize_face(face, cache_key, stretch),
      None => Ok(None),
    }
  }

  fn rasterize_face(
    &mut self,
    face: console_core_font_metrics::FontRef<'_>,
    cache_key: CacheKey,
    stretch: GlyphStretch,
  ) -> Result<Option<GlyphImage>, Never> {
    let Ok(picture) = struck(&face, cache_key, stretch);

    match picture {
      Some(image) => Ok(Some(image)),
      None => self.rasterize_outline(face, cache_key, stretch),
    }
  }

  fn rasterize_outline(
    &mut self,
    face: console_core_font_metrics::FontRef<'_>,
    cache_key: CacheKey,
    stretch: GlyphStretch,
  ) -> Result<Option<GlyphImage>, Never> {
    let Ok(instance) = self.hinting_instance(&face, cache_key);
    let Ok(outline) = path(&face, cache_key, instance);
    let Ok(at) = offset(cache_key);

    match outline {
      Some(outline_2) => filled(&outline_2, at, stretch),
      None => Ok(None),
    }
  }

  fn hinting_instance(
    &mut self,
    face: &console_core_font_metrics::FontRef<'_>,
    cache_key: CacheKey,
  ) -> Result<Option<&HintingInstance>, Never> {
    let Ok(unhinted) = cache_key.flags.contains(CacheKeyFlags::DISABLE_HINTING);

    match unhinted {
      crate::Presence::Present => Ok(None),
      crate::Presence::Absent => Ok(
        match self.hinting.entry((
          cache_key.font_id,
          cache_key.font_weight,
          cache_key.font_size_bits,
        )) {
          std::collections::hash_map::Entry::Occupied(held) => held.into_mut().as_ref(),
          std::collections::hash_map::Entry::Vacant(room) => {
            let Ok(made) = hinting(face, cache_key);

            room.insert(made).as_ref()
          }
        },
      ),
    }
  }
}

impl GlyphCache {
  pub fn get_stretched_image(
    &mut self,
    font_system: &mut FontSystem,
    key: CacheKey,
    stretch: GlyphStretch,
  ) -> Result<&Option<GlyphImage>, Never> {
    match Equality::from(stretch == GlyphStretch::ONE) {
      Equality::Equal => self.get_image(font_system, key),
      Equality::Unequal => self.stretched_image(font_system, key, stretch),
    }
  }

  fn stretched_image(
    &mut self,
    font_system: &mut FontSystem,
    key: CacheKey,
    stretch: GlyphStretch,
  ) -> Result<&Option<GlyphImage>, Never> {
    Ok(match self.stretched_images.entry((key, stretch)) {
      std::collections::hash_map::Entry::Occupied(held) => held.into_mut(),
      std::collections::hash_map::Entry::Vacant(slot) => {
        let Ok(image) = self.rasterizer.rasterize(font_system, key, stretch);

        slot.insert(image)
      }
    })
  }

  pub fn get_image(
    &mut self,
    font_system: &mut FontSystem,
    cache_key: CacheKey,
  ) -> Result<&Option<GlyphImage>, Never> {
    Ok(match self.image_cache.entry(cache_key) {
      std::collections::hash_map::Entry::Occupied(held) => held.into_mut(),
      std::collections::hash_map::Entry::Vacant(slot) => {
        let Ok(image) = self
          .rasterizer
          .rasterize(font_system, cache_key, GlyphStretch::ONE);

        slot.insert(image)
      }
    })
  }

  pub fn with_pixels<State, F: FnMut(&mut State, i32, i32, Color)>(
    &mut self,
    request: PixelRequest<'_, State, F>,
  ) -> Result<(), Never> {
    let PixelRequest {
      font_system,
      cache_key,
      base,
      state,
      mut each,
    } = request;
    let Ok(held) = self.get_image(font_system, cache_key);
    let image = match held {
      Some(image) => image,
      None => return Ok(()),
    };

    paint_pixels(image, base, state, &mut each)
  }
}

#[cfg(test)]
mod tests {
  use super::{OutlinePen, PathBuilder, Rendered, Slant};
  use console_core_path_rasterizer::Point;

  #[test]
  fn italic_shear_uses_glyph_height_for_every_control_point_and_endpoint() {
    let Ok(builder) = PathBuilder::new();
    let mut pen = Rendered {
      path: builder,
      slant: Slant(0.25),
    };
    pen.move_to(1.0, 4.0);
    pen.line_to(2.0, -4.0);
    pen.quad_to(3.0, 8.0, 4.0, 0.0);
    pen.curve_to(5.0, -8.0, 6.0, 4.0, 7.0, 8.0);

    let Ok(path) = pen.path.finish();
    let points = path.as_ref().map(|outline| {
      let Ok(coordinates) = outline.points();
      coordinates
    });
    let expected = [
      Point { x: 2.0, y: -4.0 },
      Point { x: 1.0, y: 4.0 },
      Point { x: 5.0, y: -8.0 },
      Point { x: 4.0, y: 0.0 },
      Point { x: 3.0, y: 8.0 },
      Point { x: 7.0, y: -4.0 },
      Point { x: 9.0, y: -8.0 },
    ];
    assert_eq!(points, Some(expected.as_slice()));
  }
}
