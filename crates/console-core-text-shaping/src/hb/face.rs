use alloc::boxed::Box;
use alloc::vec::Vec;
use console_core_font_reading::types::{F2Dot14, Fixed};
use console_core_font_reading::{FontRef, TableProvider};
use console_core_iteration::reject::*;
use console_core_never::Never;

use super::aat::AatTables;
use super::charmap::{Charmap, cache_t};
use super::font_funcs::FontFuncsDispatch;
use super::glyph_metrics::GlyphMetrics;
use super::glyph_names::GlyphNames;
use super::ot::{LayoutTable, OtCache, OtTables};
use super::ot_layout::TableIndex;
use super::ot_shape::OtShapeContext;
use crate::hb::aat::AatCache;
use crate::hb::tables::TableRanges;
use crate::{Feature, GlyphBuffer, NormalizedCoord, ShapePlan, UnicodeBuffer, Variation, script};

pub use super::font_funcs::{
  AdvanceWidthBatch, BuiltinFontFuncs, FontFuncs, RawAdvanceWidthBatch,
};

#[derive(Clone, Copy)]
pub(crate) enum Tracking {
  Apply,
  NoTrackingTable,
  NoStyleAttributes,
}

#[doc = " Data required for shaping with a single font."]
pub struct ShaperData {
  table_ranges: TableRanges,
  ot_cache: OtCache,
  aat_cache: AatCache,
  cmap_cache: cache_t,

  tracking: Tracking,
}

impl ShaperData {
  #[doc = " Creates new cached shaper data for the given font."]
  #[must_use]
  pub fn new(font: &FontRef) -> core::result::Result<Self, console_core_never::Never> {
    let Ok(ot_cache) = OtCache::new(font);
    let Ok(aat_cache) = AatCache::new(font);
    let Ok(table_ranges) = TableRanges::new(font);
    let Ok(cmap_cache) = cache_t::new();
    let tracking = match font.trak() {
      Ok(_) => match font.stat() {
        Ok(_) => Tracking::Apply,
        Err(_missing_style_table) => Tracking::NoStyleAttributes,
      },
      Err(_missing_tracking_table) => Tracking::NoTrackingTable,
    };

    Ok(Self {
      table_ranges,
      ot_cache,
      aat_cache,
      cmap_cache,
      tracking,
    })
  }

  #[must_use]
  fn from_font(
    font: &crate::font::Font,
  ) -> core::result::Result<Self, console_core_never::Never> {
    let tables = font.tables();
    let Ok(ot_cache) = OtCache::new(&tables);
    let Ok(aat_cache) = AatCache::new(&tables);
    let Ok(table_ranges) = TableRanges::from_tables(&tables);
    let Ok(cmap_cache) = cache_t::new();
    let tracking = match (tables.trak_data(), tables.stat_data()) {
      (Some(_), Some(_)) => Tracking::Apply,
      (Some(_), None) => Tracking::NoStyleAttributes,
      (None, _) => Tracking::NoTrackingTable,
    };

    Ok(Self {
      table_ranges,
      ot_cache,
      aat_cache,
      cmap_cache,
      tracking,
    })
  }

  #[doc = " Returns a builder for constructing a new shaper with the given"]
  #[doc = " font."]
  #[must_use]
  pub fn shaper<'a>(
    &'a self,
    font: &FontRef<'a>,
  ) -> core::result::Result<ShaperBuilder<'a>, console_core_never::Never> {
    Ok(ShaperBuilder {
      data: self,
      font: font.clone(),
      instance: None,
    })
  }
}

#[doc = " An instance of a variable font."]
#[derive(Clone, Default, Debug)]
pub struct ShaperInstance {
  coords: Vec<F2Dot14>,
  pub(crate) feature_variations: [Option<u32>; 2],
}

impl ShaperInstance {
  #[doc = " Creates a new shaper instance for the given font from the specified"]
  #[doc = " list of variation settings."]
  #[doc = ""]
  #[doc = " The setting values are in user space and the order is insignificant."]
  #[must_use]
  pub fn from_variations<V>(
    font: &FontRef,
    variations: V,
  ) -> core::result::Result<Self, console_core_never::Never>
  where
    V: IntoIterator,
    V::Item: Into<Variation>,
  {
    let mut this = Self::default();
    let Ok(()) = this.set_variations(font, variations);

    Ok(this)
  }

  #[doc = " Creates a new shaper instance for the given font from the specified"]
  #[doc = " set of normalized coordinates."]
  #[doc = ""]
  #[doc = " The sequence of coordinates is expected to be in axis order."]
  #[must_use]
  pub fn from_coords(
    font: &FontRef,
    coords: impl IntoIterator<Item = NormalizedCoord>,
  ) -> core::result::Result<Self, console_core_never::Never> {
    let mut this = Self::default();
    let Ok(()) = this.set_coords(font, coords);

    Ok(this)
  }

  #[doc = " Creates a new shaper instance for the given font using the variation"]
  #[doc = " position from the named instance at the specified index."]
  #[must_use]
  pub fn from_named_instance(
    font: &FontRef,
    index: ::console_core_application_programming_interface_compatibility::NativeSize,
  ) -> core::result::Result<Self, console_core_never::Never> {
    let mut this = Self::default();
    let Ok(()) = this.set_named_instance(font, index);

    Ok(this)
  }

  #[doc = " Returns the underlying set of normalized coordinates."]
  #[must_use]
  pub fn coords(&self) -> core::result::Result<&[F2Dot14], console_core_never::Never> {
    Ok(&self.coords)
  }

  #[doc = " Resets the instance for the given font and variation settings."]
  pub fn set_variations<V>(
    &mut self,
    font: &FontRef,
    variations: V,
  ) -> core::result::Result<(), console_core_never::Never>
  where
    V: IntoIterator,
    V::Item: Into<Variation>,
  {
    self.coords.clear();

    match font.fvar() {
      Ok(fvar) => {
        let Ok(count) = fvar.axis_count();
        let Ok(axis_count) = console_core_number_conversion::index(count);
        self.coords.resize(axis_count.min(65_535), F2Dot14::ZERO);
        fvar.user_to_normalized(
          match font.avar() {
            Ok(value) => Some(value),
            Err(_missing_avar_table) => None,
          }
          .as_ref(),
          variations.into_iter().map(Into::into).map(|var| {
            (
              var.tag,
              ({
                let Ok(value) = Fixed::from_f64(f64::from(var.value));
                value
              }),
            )
          }),
          self.coords.as_mut_slice(),
        );
        let Ok(()) = self.check_default();
        let Ok(()) = self.set_feature_variations(font);
      }
      Err(_missing_fvar_table) => self.feature_variations = [None; 2],
    }

    Ok(())
  }

  #[doc = " Resets the instance for the given font and normalized coordinates."]
  pub fn set_coords(
    &mut self,
    font: &FontRef,
    coords: impl IntoIterator<Item = F2Dot14>,
  ) -> core::result::Result<(), console_core_never::Never> {
    self.coords.clear();

    match font.fvar() {
      Ok(fvar) => {
        let count = {
          let Ok(axis_count) = fvar.axis_count();
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(axis_count);
          migrated_value
        };
        self.coords.reserve(
          {
            let Ok(position) = console_core_number_conversion::index(count);
            position
          }
          .min(65_535),
        );
        self.coords.extend(coords.into_iter().take({
          let Ok(position) = console_core_number_conversion::index(count);
          position
        }));
        let Ok(()) = self.check_default();
        let Ok(()) = self.set_feature_variations(font);
      }
      Err(_missing_fvar_table) => self.feature_variations = [None; 2],
    }

    Ok(())
  }

  #[doc = " Resets the instance for the given font using the variation"]
  #[doc = " position from the named instance at the specified index."]
  pub fn set_named_instance(
    &mut self,
    font: &FontRef,
    index: ::console_core_application_programming_interface_compatibility::NativeSize,
  ) -> core::result::Result<(), console_core_never::Never> {
    self.coords.clear();

    match font.fvar() {
      Ok(fvar) => {
        match fvar.axis_instance_arrays().and_then(|arrays| {
          let Ok(arrays_axes) = arrays.axes();
          let Ok(instances) = arrays.instances();

          let instance = instances.get({
            let Ok(value) = console_core_number_conversion::fitted::<_, u64>(index);
            value
          })?;
          Ok((arrays_axes, instance))
        }) {
          Ok((axes, instance)) => {
            let Ok(()) = self.set_variations(font, {
              let value = axes.iter().zip(instance.coordinates).map(|(axis, coord)| {
                let Ok(axis_tag) = axis.axis_tag();

                (
                  axis_tag,
                  ({
                    let Ok(value) = ({
                      let Ok(value) = coord.get();
                      value
                    })
                    .to_f32();
                    value
                  }),
                )
              });
              value
            });
          }
          Err(_invalid_axis_records) => self.feature_variations = [None; 2],
        }
      }
      Err(_missing_fvar_table) => self.feature_variations = [None; 2],
    }

    Ok(())
  }

  fn set_feature_variations(
    &mut self,
    font: &FontRef,
  ) -> core::result::Result<(), console_core_never::Never> {
    self.feature_variations = [None; 2];

    match crate::explicit_answers::Emptiness::from(self.coords.is_empty()) {
      crate::explicit_answers::Emptiness::Empty => return Ok(()),
      crate::explicit_answers::Emptiness::NonEmpty => {}
    }

    *{
      let [_explicit_part, ..] = &mut self.feature_variations;
      _explicit_part
    } = font
      .gsub()
      .map_or_else(|_missing_gsub_table| None, Some)
      .and_then(|t| {
        let Ok(explicit_value) = LayoutTable::Gsub(t).feature_variation_index(&self.coords);
        explicit_value
      });
    *{
      let [_, _explicit_part, ..] = &mut self.feature_variations;
      _explicit_part
    } = font
      .gpos()
      .map_or_else(|_missing_gpos_table| None, Some)
      .and_then(|t| {
        let Ok(explicit_value) = LayoutTable::Gpos(t).feature_variation_index(&self.coords);
        explicit_value
      });

    Ok(())
  }

  fn check_default(&mut self) -> core::result::Result<(), console_core_never::Never> {
    match crate::explicit_answers::Requirements::from(
      self.coords.iter().all(|coord| *coord == F2Dot14::ZERO),
    ) {
      crate::explicit_answers::Requirements::Met => {
        self.coords.clear();
      }
      crate::explicit_answers::Requirements::Unmet => {}
    };

    Ok(())
  }
}

#[doc = " Builder type for constructing a [`Shaper`](crate::Shaper)."]
pub struct ShaperBuilder<'a> {
  data: &'a ShaperData,
  font: FontRef<'a>,
  instance: Option<&'a ShaperInstance>,
}

impl<'a> ShaperBuilder<'a> {
  #[doc = " Sets an optional instance for the shaper."]
  #[doc = ""]
  #[doc = " This defines the variable font configuration."]
  #[must_use]
  pub fn instance(
    mut self,
    instance: Option<&'a ShaperInstance>,
  ) -> core::result::Result<Self, console_core_never::Never> {
    self.instance = instance;

    Ok(self)
  }

  #[doc = " Builds the shaper with the current configuration."]
  #[must_use]
  pub fn build(self) -> core::result::Result<crate::Shaper<'a>, console_core_never::Never> {
    let font = self.font;
    let units_per_em = self.data.table_ranges.units_per_em;
    let Ok(charmap) = Charmap::new(&font, &self.data.table_ranges);
    let Ok(glyph_metrics) = GlyphMetrics::new(&font, &self.data.table_ranges);
    let (coords, feature_variations) = match self.instance.map(|instance| {
      (
        ({
          let Ok(explicit_value) = instance.coords();
          explicit_value
        }),
        instance.feature_variations,
      )
    }) {
      ::core::option::Option::Some(present) => present,
      ::core::option::Option::None => ([].as_slice(), [::core::option::Option::None; 2]),
    };
    let Ok(ot_tables) = OtTables::new(
      &font,
      &self.data.ot_cache,
      &self.data.table_ranges,
      coords,
      feature_variations,
    );
    let Ok(aat_tables) = AatTables::new(&font, &self.data.aat_cache, &self.data.table_ranges);
    let font_2 = FontKind::FontRef(FontRefData {
      font,
      glyph_metrics,
      charmap,
    });

    Ok(Shaper {
      font: font_2,
      units_per_em,
      cmap_cache: &self.data.cmap_cache,
      ot_tables,
      aat_tables,
      tracking: self.data.tracking,
    })
  }
}

#[doc = " Options which can be used to configure shaping."]
#[derive(Default)]
pub struct ShapeOptions<'a> {
  plan: Option<&'a ShapePlan>,
  scale: Option<(i32, i32)>,
  point_size: Option<f32>,
  features: &'a [Feature],
  font_funcs: Option<&'a mut (dyn FontFuncs + 'a)>,
}

impl<'a> ShapeOptions<'a> {
  #[doc = " Creates a default set of shape options ready for configuration."]
  #[must_use]
  pub fn new() -> core::result::Result<Self, console_core_never::Never> {
    Ok(Self::default())
  }

  #[doc = " Sets the plan to use for shaping."]
  #[doc = ""]
  #[doc = " The shape plan must be compatible with the properties of the buffer"]
  #[doc = " passed to shaping."]
  #[must_use]
  pub fn plan(
    mut self,
    plan: Option<&'a ShapePlan>,
  ) -> core::result::Result<Self, console_core_never::Never> {
    self.plan = plan;

    Ok(self)
  }

  #[doc = " Sets the scale factor to use during shaping."]
  #[doc = ""]
  #[doc = " The font scale is a number related to, but not the same as, font size."]
  #[doc = " Typically the client establishes a scale factor to be used between the"]
  #[doc = " two. For example, 64, or 256, which would be the fractional-precision"]
  #[doc = " part of the font scale. This is necessary because position and metric"]
  #[doc = " values are integer types and you need to leave room for fractional"]
  #[doc = " values in there."]
  #[doc = ""]
  #[doc = " For example, to set the font size to 20, with 64 levels of fractional"]
  #[doc = " precision you would call provide a scale of `20 * 64`."]
  #[doc = ""]
  #[doc = " In the example above, even what font size 20 means is up to you. It"]
  #[doc = " might be 20 pixels, or 20 points, or 20 millimeters. HarfRust does"]
  #[doc = " not care about that."]
  #[doc = ""]
  #[doc = " The choice of scale is yours but needs to be consistent between what"]
  #[doc = " you set here, and what you expect as output as well as the values"]
  #[doc = " returned by [font functions](FontFuncs)."]
  #[doc = ""]
  #[doc = " This defaults to `None` which means that no scale is applied-- positions"]
  #[doc = " and metrics will be returned in font units."]
  #[must_use]
  pub fn scale(
    mut self,
    scale: Option<i32>,
  ) -> core::result::Result<Self, console_core_never::Never> {
    self.scale = scale.map(|s| (s, s));

    Ok(self)
  }

  #[doc = " Sets separate x- and y-scale factors to use during shaping."]
  #[doc = ""]
  #[doc = " Each axis uses the same semantics as [`scale`](Self::scale)."]
  #[must_use]
  pub fn scale_separate(
    mut self,
    scale: Option<(i32, i32)>,
  ) -> core::result::Result<Self, console_core_never::Never> {
    self.scale = scale;

    Ok(self)
  }

  #[doc = " Sets the size used for application of the tracking table."]
  #[must_use]
  pub fn point_size(
    mut self,
    point_size: Option<f32>,
  ) -> core::result::Result<Self, console_core_never::Never> {
    self.point_size = point_size;

    Ok(self)
  }

  #[doc = " Sets the features to apply during shaping."]
  #[must_use]
  pub fn features(
    mut self,
    features: &'a [Feature],
  ) -> core::result::Result<Self, console_core_never::Never> {
    self.features = features;

    Ok(self)
  }

  #[doc = " Sets optional font functions used for shaping."]
  #[must_use]
  pub fn font_funcs(
    mut self,
    funcs: Option<&'a mut (dyn FontFuncs + 'a)>,
  ) -> core::result::Result<Self, console_core_never::Never> {
    self.font_funcs = funcs;

    Ok(self)
  }
}

#[derive(Copy, Clone)]
pub(crate) struct Scale {
  x_mult: i64,
  y_mult: i64,
  x_multf: ScaleFactor,
  y_multf: ScaleFactor,
}

impl Default for Scale {
  fn default() -> Self {
    Self {
      x_mult: ::core::primitive::i64::wrapping_shl(1, 16_u32),
      y_mult: ::core::primitive::i64::wrapping_shl(1, 16_u32),
      x_multf: ScaleFactor(1.0),
      y_multf: ScaleFactor(1.0),
    }
  }
}

impl Scale {
  #[must_use]
  pub(crate) fn new(
    scale: Option<(i32, i32)>,
    upem: i32,
  ) -> core::result::Result<Self, console_core_never::Never> {
    let (x_scale, y_scale) = match scale.reject(|_| upem == 0) {
      Some(pair) => pair,
      None => return Ok(Self::default()),
    };

    let [x_mult, y_mult] = [x_scale, y_scale].map(|s| {
      let Ok(explicit_value) =
        Self::mult_from_scale(crate::arguments::GlyphScale { scale: s, upem });
      explicit_value
    });
    let ::core::result::Result::Ok(upem_2) =
      ::console_core_number_conversion::nearest_f32_from_i64(
        <::core::primitive::i64 as ::core::convert::From<::core::primitive::i32>>::from(upem),
      );

    Ok(Self {
      x_mult,
      y_mult,
      x_multf: ScaleFactor(
        ({
          let Ok(_converted_number) = ::console_core_number_conversion::nearest_f32_from_i64(
            <::core::primitive::i64 as ::core::convert::From<::core::primitive::i32>>::from(
              x_scale,
            ),
          );
          _converted_number
        }) / upem_2,
      ),
      y_multf: ScaleFactor(
        ({
          let Ok(_converted_number) = ::console_core_number_conversion::nearest_f32_from_i64(
            <::core::primitive::i64 as ::core::convert::From<::core::primitive::i32>>::from(
              y_scale,
            ),
          );
          _converted_number
        }) / upem_2,
      ),
    })
  }

  #[inline(always)]
  #[must_use]
  pub(crate) fn scale_x(&self, x: i32) -> core::result::Result<i32, console_core_never::Never> {
    let Ok(explicit_value) = Self::scale_by_mult(x, self.x_mult);

    Ok(explicit_value)
  }

  #[inline(always)]
  #[must_use]
  pub(crate) fn scale_y(&self, y: i32) -> core::result::Result<i32, console_core_never::Never> {
    let Ok(explicit_value) = Self::scale_by_mult(y, self.y_mult);

    Ok(explicit_value)
  }

  #[doc = " Scales a fractional (font-unit) value, matching HarfBuzz's `em_scalef`"]
  #[doc = " (`roundf(v * scale / upem)`)."]
  #[inline(always)]
  #[must_use]
  pub(crate) fn scale_x_f(
    &self,
    FontUnits(x): FontUnits,
  ) -> core::result::Result<i32, console_core_never::Never> {
    let Ok(position) = Self::round_position(ScaledPosition(x * self.x_multf.0));

    Ok(position)
  }

  #[inline(always)]
  #[must_use]
  pub(crate) fn scale_y_f(
    &self,
    FontUnits(y): FontUnits,
  ) -> core::result::Result<i32, console_core_never::Never> {
    let Ok(position) = Self::round_position(ScaledPosition(y * self.y_multf.0));

    Ok(position)
  }

  #[inline]
  fn round_position(ScaledPosition(value): ScaledPosition) -> Result<i32, Never> {
    #[cfg(feature = "libm")]
    let rounded = libm::roundf(value);
    #[cfg(not(feature = "libm"))]
    let rounded = value.round();

    console_core_number_conversion::toward_zero_i32(f64::from(rounded))
  }

  #[doc = " Scales glyph extents using HarfBuzz's corner-based float arithmetic:"]
  #[doc = " floor the origin corners and ceil the far corners before deriving the"]
  #[doc = " final width/height."]
  #[doc = " Shaper::scale_glyph_extents: <https://github.com/harfbuzz/harfbuzz/blob/88adc6437ef561486a5adf1822410297ef4a852b/src/hb-font.hh#L201>'"]
  #[must_use]
  pub(crate) fn scale_extents(
    &self,
    mut extents: GlyphExtents,
  ) -> core::result::Result<GlyphExtents, console_core_never::Never> {
    let x1 = ({
      let Ok(_converted_number) = ::console_core_number_conversion::nearest_f32_from_i64(
        <::core::primitive::i64 as ::core::convert::From<::core::primitive::i32>>::from(
          extents.x_bearing,
        ),
      );
      _converted_number
    }) * self.x_multf.0;
    let y1 = ({
      let Ok(_converted_number) = ::console_core_number_conversion::nearest_f32_from_i64(
        <::core::primitive::i64 as ::core::convert::From<::core::primitive::i32>>::from(
          extents.y_bearing,
        ),
      );
      _converted_number
    }) * self.y_multf.0;
    let x2 = ({
      let Ok(_converted_number) = ::console_core_number_conversion::nearest_f32_from_i64(
        <::core::primitive::i64 as ::core::convert::From<::core::primitive::i32>>::from(
          i32::wrapping_add(extents.x_bearing, extents.width),
        ),
      );
      _converted_number
    }) * self.x_multf.0;
    let y2 = ({
      let Ok(_converted_number) = ::console_core_number_conversion::nearest_f32_from_i64(
        <::core::primitive::i64 as ::core::convert::From<::core::primitive::i32>>::from(
          i32::wrapping_add(extents.y_bearing, extents.height),
        ),
      );
      _converted_number
    }) * self.y_multf.0;
    #[cfg(feature = "libm")]
    let (left, top, right, bottom) = (
      libm::floorf(x1),
      libm::floorf(y1),
      libm::ceilf(x2),
      libm::ceilf(y2),
    );
    #[cfg(not(feature = "libm"))]
    let (left, top, right, bottom) = (x1.floor(), y1.floor(), x2.ceil(), y2.ceil());

    extents.x_bearing = {
      let Ok(migrated_value) = console_core_number_conversion::toward_zero_i32(f64::from(left));
      migrated_value
    };
    extents.y_bearing = {
      let Ok(migrated_value) = console_core_number_conversion::toward_zero_i32(f64::from(top));
      migrated_value
    };
    extents.width = i32::wrapping_sub(
      {
        let Ok(migrated_value) =
          console_core_number_conversion::toward_zero_i32(f64::from(right));
        migrated_value
      },
      extents.x_bearing,
    );
    extents.height = i32::wrapping_sub(
      {
        let Ok(migrated_value) =
          console_core_number_conversion::toward_zero_i32(f64::from(bottom));
        migrated_value
      },
      extents.y_bearing,
    );

    Ok(extents)
  }

  #[inline(always)]
  #[must_use]
  fn mult_from_scale(
    crate::arguments::GlyphScale { scale, upem }: crate::arguments::GlyphScale,
  ) -> core::result::Result<i64, console_core_never::Never> {
    let numerator = i64::from(scale).wrapping_shl(16);
    Ok(match numerator.checked_div(i64::from(upem)) {
      Some(multiplier) => multiplier,
      None => 0,
    })
  }

  #[inline(always)]
  #[must_use]
  fn scale_by_mult(
    value: i32,
    mult: i64,
  ) -> core::result::Result<i32, console_core_never::Never> {
    let Ok(migrated_value) =
      console_core_number_conversion::wrapped::<_, i32>(::core::primitive::i64::wrapping_shr(
        i64::wrapping_add(
          i64::wrapping_mul(
            {
              let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, i64>(value);
              migrated_value
            },
            mult,
          ),
          32768,
        ),
        16_u32,
      ));

    Ok(migrated_value)
  }
}

#[cfg(feature = "experimental_font_api")]
#[doc = " Shapes the buffer content using provided options."]
#[doc = ""]
#[doc = " Consumes the buffer. You can then run [`GlyphBuffer::clear`] to get the [`UnicodeBuffer`] back"]
#[doc = " without allocating a new one."]
#[doc = ""]
#[doc = " An incompatible plan leaves the glyph buffer empty with a failed state."]
#[must_use]
pub fn shape(
  font: &crate::font::FontInstance,
  mut buffer: UnicodeBuffer,
  mut options: ShapeOptions<'_>,
) -> core::result::Result<GlyphBuffer, console_core_never::Never> {
  let hb_font = {
    let Ok(explicit_value) = Shaper::from_font(font);

    match explicit_value {
      Some(hb_font) => hb_font,
      None => {
        let Ok(()) = buffer.clear();
        return Ok(GlyphBuffer(buffer.0));
      }
    }
  };

  match crate::explicit_answers::Presence::from(options.scale.is_some()) {
    crate::explicit_answers::Presence::Absent => match font.size() {
      Some(ppem) => {
        options = {
          let Ok(explicit_value) = options.scale(Some({
            let Ok(migrated_value) =
              console_core_number_conversion::toward_zero_i32(f64::from(ppem * 65536.0));
            migrated_value
          }));
          explicit_value
        };
      }
      None => {}
    },
    crate::explicit_answers::Presence::Present => {}
  }

  hb_font.shape(buffer, options)
}

#[derive(Clone)]
#[expect(
  clippy::large_enum_variant,
  reason = "shaping from borrowed font data keeps its parsing state inline without a heap allocation per font"
)]
pub enum FontKind<'a> {
  FontRef(FontRefData<'a>),
  FontInstance(&'a crate::font::FontInstance, BasicFontMetrics),
}

#[derive(Clone)]
pub struct FontRefData<'a> {
  pub(crate) font: FontRef<'a>,
  pub(crate) glyph_metrics: GlyphMetrics<'a>,
  pub(crate) charmap: Charmap<'a>,
}

#[derive(Copy, Clone, Debug)]
pub struct BasicFontMetrics {
  pub units_per_em: u16,
  pub num_glyphs: u32,
  pub ascent: i16,
  pub descent: i16,
}

#[doc = " A configured shaper."]
#[derive(Clone)]
pub struct Shaper<'a> {
  pub(crate) font: FontKind<'a>,
  pub(crate) units_per_em: u16,
  pub(crate) cmap_cache: &'a cache_t,
  pub(crate) ot_tables: OtTables<'a>,
  pub(crate) aat_tables: AatTables<'a>,
  pub(crate) tracking: Tracking,
}

impl<'a> crate::Shaper<'a> {
  #[must_use]
  pub(crate) fn from_font(
    font: &'a crate::font::FontInstance,
  ) -> core::result::Result<Option<Self>, console_core_never::Never> {
    let data = match crate::font::interop::_get_or_init_shaping_data(font, || {
      Box::new({
        let Ok(explicit_value) = ShaperData::from_font(font);
        explicit_value
      })
    })
    .downcast_ref::<ShaperData>()
    {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };
    let metrics = BasicFontMetrics {
      units_per_em: data.table_ranges.units_per_em,
      num_glyphs: data.table_ranges.num_glyphs,
      ascent: data.table_ranges.ascent,
      descent: data.table_ranges.descent,
    };
    let coords = font.normalized_coords();
    let feature_variations = font.feature_variations();
    let feature_variations_2 = [feature_variations.gsub(), feature_variations.gpos()];
    let tables = font.tables();
    let Ok(ot_tables) =
      OtTables::from_tables(&tables, &data.ot_cache, coords, feature_variations_2);
    let Ok(aat_tables) = AatTables::from_tables(&tables, &ot_tables, &data.aat_cache);

    Ok(Some(Self {
      font: FontKind::FontInstance(font, metrics),
      units_per_em: data.table_ranges.units_per_em,
      cmap_cache: &data.cmap_cache,
      ot_tables,
      aat_tables,
      tracking: data.tracking,
    }))
  }

  #[doc = " Returns font's units per EM."]
  #[inline]
  #[must_use]
  pub fn units_per_em(&self) -> core::result::Result<i32, console_core_never::Never> {
    let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, i32>(self.units_per_em);

    Ok(migrated_value)
  }

  #[doc = " Returns the currently active normalized coordinates."]
  #[must_use]
  pub fn coords(&self) -> core::result::Result<&'a [NormalizedCoord], console_core_never::Never> {
    Ok(self.ot_tables.coords)
  }

  #[doc = " Shapes the buffer content using provided options."]
  #[doc = ""]
  #[doc = " Consumes the buffer. You can then run [`GlyphBuffer::clear`] to get the [`UnicodeBuffer`] back"]
  #[doc = " without allocating a new one."]
  #[doc = ""]
  #[doc = " An incompatible plan leaves the glyph buffer empty with a failed state."]
  #[must_use]
  pub fn shape(
    &self,
    buffer: UnicodeBuffer,
    options: ShapeOptions<'_>,
  ) -> core::result::Result<GlyphBuffer, console_core_never::Never> {
    Ok(match options.plan {
      Some(plan) => {
        let Ok(explicit_value) = self.shape_with_plan(plan, buffer, options);
        explicit_value
      }
      None => {
        let plan = match ShapePlan::new(
          self,
          buffer.0.direction,
          buffer.0.script,
          buffer.0.language.as_ref(),
          options.features,
        ) {
          Ok(plan) => plan,
          Err(limit) => return GlyphBuffer::failed(buffer, limit),
        };

        {
          let Ok(explicit_value) = self.shape_with_plan(&plan, buffer, options);
          explicit_value
        }
      }
    })
  }

  #[must_use]
  fn shape_with_plan(
    &self,
    plan: &ShapePlan,
    buffer: UnicodeBuffer,
    options: ShapeOptions<'_>,
  ) -> core::result::Result<GlyphBuffer, console_core_never::Never> {
    let direction_pattern_match =
      match crate::explicit_answers::PatternMatch::from(buffer.0.direction == plan.direction) {
        crate::explicit_answers::PatternMatch::Matched => {
          crate::explicit_answers::PatternMatch::from(
            (match buffer.0.script {
              ::core::option::Option::Some(option_value) => option_value,
              ::core::option::Option::None => script::UNKNOWN,
            }) == match plan.script {
              ::core::option::Option::Some(option_value) => option_value,
              ::core::option::Option::None => script::UNKNOWN,
            },
          )
        }
        crate::explicit_answers::PatternMatch::Mismatched => {
          crate::explicit_answers::PatternMatch::Mismatched
        }
      };

    match direction_pattern_match {
      crate::explicit_answers::PatternMatch::Matched => {}
      crate::explicit_answers::PatternMatch::Mismatched => {
        return GlyphBuffer::failed(buffer, crate::BufferLimit::InvalidPlan);
      }
    }

    let mut buffer_2 = buffer.0;
    let Ok(()) = buffer_2.enter();

    match crate::explicit_answers::UpperBound::from(buffer_2.len > 0) {
      crate::explicit_answers::UpperBound::Above => {
        let target_direction = buffer_2.direction;
        let Ok(scale) = Scale::new(options.scale, {
          let Ok(migrated_value) =
            console_core_number_conversion::wrapped::<_, i32>(self.units_per_em);
          migrated_value
        });
        let Ok(mut font_funcs) = FontFuncsDispatch::new(self, scale, options.font_funcs);
        let Ok(()) = OtShapeContext {
          plan,
          face: self,
          buffer: &mut buffer_2,
          target_direction,
          features: options.features,
          point_size: options.point_size,
          font_funcs: &mut font_funcs,
        }
        .shape_internal();
      }
      crate::explicit_answers::UpperBound::NotAbove => {}
    }

    let Ok(()) = buffer_2.leave();

    Ok(GlyphBuffer(buffer_2))
  }

  #[must_use]
  pub(crate) fn glyph_names(
    &self,
  ) -> core::result::Result<GlyphNames<'a>, console_core_never::Never> {
    let Ok(explicit_value) = GlyphNames::new(&self.font);

    Ok(explicit_value)
  }

  #[must_use]
  pub(crate) fn glyph_metrics(
    &self,
  ) -> core::result::Result<GlyphMetrics<'a>, console_core_never::Never> {
    Ok(match &self.font {
      FontKind::FontRef(data) => data.glyph_metrics.clone(),
      FontKind::FontInstance(instance, metrics) => {
        let Ok(explicit_value) = GlyphMetrics::from_tables(&instance.tables(), metrics);
        explicit_value
      }
    })
  }

  #[must_use]
  pub(crate) fn layout_table(
    &self,
    table_index: TableIndex,
  ) -> core::result::Result<Option<LayoutTable<'a>>, console_core_never::Never> {
    Ok(match table_index {
      TableIndex::Substitution => self
        .ot_tables
        .gsub
        .as_ref()
        .map(|table| LayoutTable::Gsub(table.table.clone())),
      TableIndex::Positioning => self
        .ot_tables
        .gpos
        .as_ref()
        .map(|table| LayoutTable::Gpos(table.table.clone())),
    })
  }

  #[must_use = "iterators are lazy and must be consumed"]
  pub(crate) fn layout_tables(
    &self,
  ) -> core::result::Result<
    impl Iterator<Item = (TableIndex, LayoutTable<'a>)> + '_,
    console_core_never::Never,
  > {
    Ok(
      ({
        let Ok(explicit_value) = TableIndex::iter();
        explicit_value
      })
      .flat_map(move |idx| {
        ({
          let Ok(explicit_value) = self.layout_table(idx);
          explicit_value
        })
        .map(|table| (idx, table))
      }),
    )
  }
}

#[doc = " Glyph ink extents in font units."]
#[doc = ""]
#[doc = " This matches HarfBuzz's glyph extents layout and semantics."]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
pub struct GlyphExtents {
  #[doc = " Horizontal bearing from glyph origin to the left side of the ink box."]
  pub x_bearing: i32,
  #[doc = " Vertical bearing from glyph origin to the top of the ink box."]
  pub y_bearing: i32,
  #[doc = " Width of the glyph ink box."]
  pub width: i32,
  #[doc = " Height of the glyph ink box."]
  pub height: i32,
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn extents_scale_from_corners_like_harfbuzz() {
    let Ok(scale) = Scale::new(Some((1500, 1500)), 1000);
    let extents = GlyphExtents {
      x_bearing: 1,
      y_bearing: 4,
      width: 3,
      height: -2,
    };
    let Ok(scaled) = scale.scale_extents(extents);
    assert_eq!(scaled.x_bearing, 1);
    assert_eq!(scaled.y_bearing, 6);
    assert_eq!(scaled.width, 5);
    assert_eq!(scaled.height, -3);
  }
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "FontUnits is the newtype for fractional design grid measurements"
  )
)]
pub(crate) struct FontUnits(pub(crate) f32);

#[derive(Clone, Copy, Debug)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "The scale factor is a dimensionless multiplier"
  )
)]
struct ScaleFactor(f32);

#[derive(Clone, Copy, Debug)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "ScaledPosition distinguishes fractional output coordinates from the design grid"
  )
)]
struct ScaledPosition(f32);
