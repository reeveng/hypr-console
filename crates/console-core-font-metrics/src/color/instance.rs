//! COLR table instance.

use console_core_font_reading::{
  ReadError,
  tables::{
    colr::*,
    variations::{
      DeltaSetIndex, DeltaSetIndexMap, FloatItemDelta, FloatItemDeltaTarget, ItemVariationStore,
    },
  },
  types::{BoundingBox, F2Dot14, GlyphId16, Point},
};
use console_core_never::Never;

use core::ops::{Deref, Range};

#[doc = " Unique paint identifier used for detecting cycles in the paint graph."]
pub type PaintId = u64;

#[doc = " Combination of a `COLR` table and a location in variation space for"]
#[doc = " resolving paints."]
#[doc = ""]
#[doc = " See [`resolve_paint`], [`ColorStops::resolve`] and [`resolve_clip_box`]."]
#[derive(Clone)]
pub struct ColrInstance<'a> {
  colr: Colr<'a>,
  index_map: Option<DeltaSetIndexMap<'a>>,
  var_store: Option<ItemVariationStore<'a>>,
  coords: &'a [F2Dot14],
}

impl<'a> ColrInstance<'a> {
  #[doc = " Creates a new instance for the given `COLR` table and normalized variation"]
  #[doc = " coordinates."]
  #[must_use]
  pub fn new(colr: Colr<'a>, coords: &'a [F2Dot14]) -> core::result::Result<Self, Never> {
    let index_map = match colr.var_index_map() {
      Ok(value) => Some(value),
      Err(_missing_delta_map) => None,
    }
    .flatten();
    let var_store = match colr.item_variation_store() {
      Ok(value) => Some(value),
      Err(_missing_variation_store) => None,
    }
    .flatten();

    Ok(Self {
      colr,
      coords,
      index_map,
      var_store,
    })
  }

  #[doc = " Computes a sequence of N variation deltas starting at the given"]
  #[doc = " `var_base` index."]
  #[must_use]
  fn var_deltas<const N: usize>(
    &self,
    var_index_base: u32,
  ) -> core::result::Result<[FloatItemDelta; N], Never> {
    const NO_VARIATION_DELTAS: u32 = 0xFFFFFFFF;

    let mut deltas = [FloatItemDelta::ZERO; N];

    match crate::explicit_answers::Alternatives::from(
      self.coords.is_empty() || var_index_base == NO_VARIATION_DELTAS,
    ) {
      crate::explicit_answers::Alternatives::Any => return Ok(deltas),
      crate::explicit_answers::Alternatives::None => {}
    }

    let actual_count = ({
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(
        u32::wrapping_sub(u32::MAX, var_index_base),
      );
      migrated_value
    })
    .min({
      let Ok(converted) = console_core_number_conversion::fixed_index(N);
      converted
    });
    let var_store = match self.var_store.as_ref() {
      Some(store) => store,
      None => return Ok(deltas),
    };

    match self.index_map.as_ref() {
      Some(index_map) => {
        for (i, delta) in deltas.iter_mut().enumerate().take({
          let Ok(position) = console_core_number_conversion::index(actual_count);
          position
        }) {
          let var_index = u32::wrapping_add(var_index_base, {
            let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(i);
            migrated_value
          });

          *delta = match index_map
            .get(var_index)
            .and_then(|index| var_store.compute_float_delta(index, self.coords))
          {
            Ok(value) => value,
            Err(_unavailable_delta) => FloatItemDelta::ZERO,
          };
        }
      }
      None => {
        for (i, delta) in deltas.iter_mut().enumerate().take({
          let Ok(position) = console_core_number_conversion::index(actual_count);
          position
        }) {
          let var_index = u32::wrapping_add(var_index_base, {
            let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(i);
            migrated_value
          });

          let delta_ix = DeltaSetIndex {
            outer: 0,
            inner: ({
              let Ok(migrated_value) =
                console_core_number_conversion::wrapped::<_, u16>(var_index);
              migrated_value
            }),
          };
          *delta = match var_store.compute_float_delta(delta_ix, self.coords) {
            Ok(v) => v,
            Err(_unavailable_delta) => FloatItemDelta::ZERO,
          };
        }
      }
    }

    Ok(deltas)
  }
}

impl<'a> Deref for ColrInstance<'a> {
  type Target = Colr<'a>;

  fn deref(&self) -> &Self::Target {
    &self.colr
  }
}

#[doc = " Resolves a clip box, applying variation deltas using the given"]
#[doc = " instance."]
#[must_use]
pub fn resolve_clip_box(
  instance: &ColrInstance,
  clip_box: &ClipBox,
) -> core::result::Result<BoundingBox<f32>, Never> {
  Ok(match clip_box {
    ClipBox::Format1(cbox) => BoundingBox {
      x_min: f32::from({
        let Ok(x_min) = cbox.x_min();
        let Ok(value) = x_min.to_i16();
        value
      }),
      y_min: f32::from({
        let Ok(y_min) = cbox.y_min();
        let Ok(value) = y_min.to_i16();
        value
      }),
      x_max: f32::from({
        let Ok(x_max) = cbox.x_max();
        let Ok(value) = x_max.to_i16();
        value
      }),
      y_max: f32::from({
        let Ok(y_max) = cbox.y_max();
        let Ok(value) = y_max.to_i16();
        value
      }),
    },
    ClipBox::Format2(cbox) => {
      let Ok(var_index_base) = cbox.var_index_base();
      let Ok(deltas) = instance.var_deltas::<4>(var_index_base);
      let Ok(x_min) = cbox.x_min();

      BoundingBox {
        x_min: x_min.apply_float_delta(match deltas {
          [_explicit_element, ..] => _explicit_element,
        }),
        y_min: ({
          let Ok(explicit_value) = cbox.y_min();
          explicit_value
        })
        .apply_float_delta(match deltas {
          [_, _explicit_element, ..] => _explicit_element,
        }),
        x_max: ({
          let Ok(explicit_value) = cbox.x_max();
          explicit_value
        })
        .apply_float_delta(match deltas {
          [_, _, _explicit_element, ..] => _explicit_element,
        }),
        y_max: ({
          let Ok(explicit_value) = cbox.y_max();
          explicit_value
        })
        .apply_float_delta(match deltas {
          [_, _, _, _explicit_element, ..] => _explicit_element,
        }),
      }
    }
  })
}

#[doc = " Simplified version of a [`ColorStop`] or [`VarColorStop`] with applied"]
#[doc = " variation deltas."]
#[derive(Clone, Debug)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "Offset and opacity are dimensionless fractions after resolving variations"
  )
)]
pub struct ResolvedColorStop {
  pub offset: f32,
  pub palette_index: u16,
  pub alpha: f32,
}

#[doc = " Collection of [`ColorStop`] or [`VarColorStop`]."]
#[derive(Clone)]
pub struct ColorStops<'a> {
  stops: &'a [ColorStop],
  var_stops: &'a [VarColorStop],
}

impl ColorStops<'_> {
  #[must_use]
  pub fn len(&self) -> core::result::Result<u64, Never> {
    let Ok(fixed_index) = console_core_number_conversion::fixed_index(self.stops.len());

    Ok(fixed_index.wrapping_add({
      let Ok(length) = console_core_number_conversion::fixed_index(self.var_stops.len());
      length
    }))
  }

  #[must_use]
  pub fn is_empty(&self) -> core::result::Result<crate::explicit_answers::Emptiness, Never> {
    Ok(crate::explicit_answers::Emptiness::from(
      self.stops.is_empty() && self.var_stops.is_empty(),
    ))
  }
}

impl<'a> From<ColorLine<'a>> for ColorStops<'a> {
  fn from(value: ColorLine<'a>) -> Self {
    let Ok(stops) = value.color_stops();

    Self {
      stops,
      var_stops: &[],
    }
  }
}

impl<'a> From<VarColorLine<'a>> for ColorStops<'a> {
  fn from(value: VarColorLine<'a>) -> Self {
    let Ok(var_stops) = value.color_stops();

    Self {
      stops: &[],
      var_stops,
    }
  }
}

impl<'a> ColorStops<'a> {
  #[doc = " Returns an iterator yielding resolved color stops with variation deltas"]
  #[doc = " applied."]
  #[must_use = "iterators are lazy and must be consumed"]
  pub fn resolve(
    &self,
    instance: &'a ColrInstance<'a>,
  ) -> core::result::Result<impl Iterator<Item = ResolvedColorStop> + 'a, Never> {
    Ok(
      self
        .stops
        .iter()
        .map(|stop| ResolvedColorStop {
          offset: ({
            let Ok(stop_offset) = stop.stop_offset();
            let Ok(value) = stop_offset.to_f32();
            value
          }),
          palette_index: ({
            let Ok(explicit_value) = stop.palette_index();
            explicit_value
          }),
          alpha: ({
            let Ok(alpha) = stop.alpha();
            let Ok(value) = alpha.to_f32();
            value
          }),
        })
        .chain(self.var_stops.iter().map(|stop| {
          let Ok(var_index_base) = stop.var_index_base();
          let Ok(deltas) = instance.var_deltas::<2>(var_index_base);
          let Ok(stop_offset) = stop.stop_offset();

          ResolvedColorStop {
            offset: stop_offset.apply_float_delta(match deltas {
              [_explicit_element, ..] => _explicit_element,
            }),
            palette_index: ({
              let Ok(explicit_value) = stop.palette_index();
              explicit_value
            }),
            alpha: ({
              let Ok(explicit_value) = stop.alpha();
              explicit_value
            })
            .apply_float_delta(match deltas {
              [_, _explicit_element, ..] => _explicit_element,
            }),
          }
        })),
    )
  }
}

#[doc = " Simplified version of `Paint` with applied variation deltas."]
#[doc = ""]
#[doc = " These are constructed with the [`resolve_paint`] function."]
#[doc = ""]
#[doc = " This is roughly equivalent to FreeType's"]
#[doc = " [`FT_COLR_Paint`](https://freetype.org/freetype2/docs/reference/ft2-layer_management.html#ft_colr_paint)"]
#[doc = " type."]
pub enum ResolvedPaint<'a> {
  ColrLayers {
    range: Range<u64>,
  },
  Solid {
    palette_index: u16,
    alpha: f32,
  },
  LinearGradient {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    color_stops: ColorStops<'a>,
    extend: Extend,
  },
  RadialGradient {
    x0: f32,
    y0: f32,
    radius0: f32,
    x1: f32,
    y1: f32,
    radius1: f32,
    color_stops: ColorStops<'a>,
    extend: Extend,
  },
  SweepGradient {
    center_x: f32,
    center_y: f32,
    start_angle: f32,
    end_angle: f32,
    color_stops: ColorStops<'a>,
    extend: Extend,
  },
  Glyph {
    glyph_id: GlyphId16,
    paint: Paint<'a>,
  },
  ColrGlyph {
    glyph_id: GlyphId16,
  },
  Transform {
    xx: f32,
    yx: f32,
    xy: f32,
    yy: f32,
    dx: f32,
    dy: f32,
    paint: Paint<'a>,
  },
  Translate {
    dx: f32,
    dy: f32,
    paint: Paint<'a>,
  },
  Scale {
    scale_x: f32,
    scale_y: f32,
    around_center: Option<Point<f32>>,
    paint: Paint<'a>,
  },
  Rotate {
    angle: f32,
    around_center: Option<Point<f32>>,
    paint: Paint<'a>,
  },
  Skew {
    x_skew_angle: f32,
    y_skew_angle: f32,
    around_center: Option<Point<f32>>,
    paint: Paint<'a>,
  },
  Composite {
    source_paint: Paint<'a>,
    mode: CompositeMode,
    backdrop_paint: Paint<'a>,
  },
}

#[doc = " Resolves this paint with the given instance."]
#[doc = ""]
#[doc = " Resolving means that all numeric values are converted to 32-bit floating"]
#[doc = " point, variation deltas are applied (also computed fully in floating"]
#[doc = " point), and the various transform paints are collapsed into a single value"]
#[doc = " for their category (transform, translate, scale, rotate and skew)."]
#[doc = ""]
#[doc = " This provides a simpler type for consumers that are more interested"]
#[doc = " in extracting the semantics of the graph rather than working with the"]
#[doc = " raw encoded structures."]
pub fn resolve_paint<'a>(
  instance: &ColrInstance<'a>,
  paint: &Paint<'a>,
) -> Result<ResolvedPaint<'a>, ReadError> {
  Ok(match paint {
    Paint::ColrLayers(layers) => {
      let start = {
        let Ok(first_layer_index) = layers.first_layer_index();
        let Ok(migrated_value) =
          console_core_number_conversion::wrapped::<_, u64>(first_layer_index);
        migrated_value
      };
      ResolvedPaint::ColrLayers {
        range: start..start.wrapping_add({
          let Ok(num_layers) = layers.num_layers();
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(num_layers);
          migrated_value
        }),
      }
    }
    Paint::Solid(solid) => {
      let Ok(palette_index) = solid.palette_index();

      ResolvedPaint::Solid {
        palette_index,
        alpha: ({
          let Ok(alpha) = solid.alpha();
          let Ok(value) = alpha.to_f32();
          value
        }),
      }
    }
    Paint::VarSolid(solid) => {
      let Ok(var_index_base) = solid.var_index_base();
      let Ok(deltas) = instance.var_deltas::<1>(var_index_base);
      let Ok(palette_index) = solid.palette_index();
      let Ok(alpha) = solid.alpha();

      ResolvedPaint::Solid {
        palette_index,
        alpha: alpha.apply_float_delta(match deltas {
          [_explicit_element, ..] => _explicit_element,
        }),
      }
    }
    Paint::LinearGradient(gradient) => {
      let color_line = gradient.color_line()?;
      let Ok(extend) = color_line.extend();
      ResolvedPaint::LinearGradient {
        x0: f32::from({
          let Ok(x0) = gradient.x0();
          let Ok(value) = x0.to_i16();
          value
        }),
        y0: f32::from({
          let Ok(y0) = gradient.y0();
          let Ok(value) = y0.to_i16();
          value
        }),
        x1: f32::from({
          let Ok(x1) = gradient.x1();
          let Ok(value) = x1.to_i16();
          value
        }),
        y1: f32::from({
          let Ok(y1) = gradient.y1();
          let Ok(value) = y1.to_i16();
          value
        }),
        x2: f32::from({
          let Ok(x2) = gradient.x2();
          let Ok(value) = x2.to_i16();
          value
        }),
        y2: f32::from({
          let Ok(y2) = gradient.y2();
          let Ok(value) = y2.to_i16();
          value
        }),
        color_stops: <crate::color::instance::ColorStops<'_> as ::core::convert::From<
          ::console_core_font_reading::tables::colr::ColorLine<'_>,
        >>::from(color_line),
        extend,
      }
    }
    Paint::VarLinearGradient(gradient) => {
      let color_line = gradient.color_line()?;
      let Ok(extend) = color_line.extend();
      let Ok(var_index_base) = gradient.var_index_base();
      let Ok(deltas) = instance.var_deltas::<6>(var_index_base);
      let Ok(x0) = gradient.x0();

      ResolvedPaint::LinearGradient {
        x0: x0.apply_float_delta(match deltas {
          [_explicit_element, ..] => _explicit_element,
        }),
        y0: ({
          let Ok(explicit_value) = gradient.y0();
          explicit_value
        })
        .apply_float_delta(match deltas {
          [_, _explicit_element, ..] => _explicit_element,
        }),
        x1: ({
          let Ok(explicit_value) = gradient.x1();
          explicit_value
        })
        .apply_float_delta(match deltas {
          [_, _, _explicit_element, ..] => _explicit_element,
        }),
        y1: ({
          let Ok(explicit_value) = gradient.y1();
          explicit_value
        })
        .apply_float_delta(match deltas {
          [_, _, _, _explicit_element, ..] => _explicit_element,
        }),
        x2: ({
          let Ok(explicit_value) = gradient.x2();
          explicit_value
        })
        .apply_float_delta(match deltas {
          [_, _, _, _, _explicit_element, ..] => _explicit_element,
        }),
        y2: ({
          let Ok(explicit_value) = gradient.y2();
          explicit_value
        })
        .apply_float_delta(match deltas {
          [_, _, _, _, _, _explicit_element, ..] => _explicit_element,
        }),
        color_stops: <crate::color::instance::ColorStops<'_> as ::core::convert::From<
          ::console_core_font_reading::tables::colr::VarColorLine<'_>,
        >>::from(color_line),
        extend,
      }
    }
    Paint::RadialGradient(gradient) => {
      let color_line = gradient.color_line()?;
      let Ok(extend) = color_line.extend();
      ResolvedPaint::RadialGradient {
        x0: f32::from({
          let Ok(x0) = gradient.x0();
          let Ok(value) = x0.to_i16();
          value
        }),
        y0: f32::from({
          let Ok(y0) = gradient.y0();
          let Ok(value) = y0.to_i16();
          value
        }),
        radius0: f32::from({
          let Ok(radius0) = gradient.radius0();
          let Ok(value) = radius0.to_u16();
          value
        }),
        x1: f32::from({
          let Ok(x1) = gradient.x1();
          let Ok(value) = x1.to_i16();
          value
        }),
        y1: f32::from({
          let Ok(y1) = gradient.y1();
          let Ok(value) = y1.to_i16();
          value
        }),
        radius1: f32::from({
          let Ok(radius1) = gradient.radius1();
          let Ok(value) = radius1.to_u16();
          value
        }),
        color_stops: <crate::color::instance::ColorStops<'_> as ::core::convert::From<
          ::console_core_font_reading::tables::colr::ColorLine<'_>,
        >>::from(color_line),
        extend,
      }
    }
    Paint::VarRadialGradient(gradient) => {
      let color_line = gradient.color_line()?;
      let Ok(extend) = color_line.extend();
      let Ok(var_index_base) = gradient.var_index_base();
      let Ok(deltas) = instance.var_deltas::<6>(var_index_base);
      let Ok(x0) = gradient.x0();

      ResolvedPaint::RadialGradient {
        x0: x0.apply_float_delta(match deltas {
          [_explicit_element, ..] => _explicit_element,
        }),
        y0: ({
          let Ok(explicit_value) = gradient.y0();
          explicit_value
        })
        .apply_float_delta(match deltas {
          [_, _explicit_element, ..] => _explicit_element,
        }),
        radius0: ({
          let Ok(explicit_value) = gradient.radius0();
          explicit_value
        })
        .apply_float_delta(match deltas {
          [_, _, _explicit_element, ..] => _explicit_element,
        }),
        x1: ({
          let Ok(explicit_value) = gradient.x1();
          explicit_value
        })
        .apply_float_delta(match deltas {
          [_, _, _, _explicit_element, ..] => _explicit_element,
        }),
        y1: ({
          let Ok(explicit_value) = gradient.y1();
          explicit_value
        })
        .apply_float_delta(match deltas {
          [_, _, _, _, _explicit_element, ..] => _explicit_element,
        }),
        radius1: ({
          let Ok(explicit_value) = gradient.radius1();
          explicit_value
        })
        .apply_float_delta(match deltas {
          [_, _, _, _, _, _explicit_element, ..] => _explicit_element,
        }),
        color_stops: <crate::color::instance::ColorStops<'_> as ::core::convert::From<
          ::console_core_font_reading::tables::colr::VarColorLine<'_>,
        >>::from(color_line),
        extend,
      }
    }
    Paint::SweepGradient(gradient) => {
      let color_line = gradient.color_line()?;
      let Ok(extend) = color_line.extend();
      ResolvedPaint::SweepGradient {
        center_x: f32::from({
          let Ok(center_x) = gradient.center_x();
          let Ok(value) = center_x.to_i16();
          value
        }),
        center_y: f32::from({
          let Ok(center_y) = gradient.center_y();
          let Ok(value) = center_y.to_i16();
          value
        }),
        start_angle: ({
          let Ok(start_angle) = gradient.start_angle();
          let Ok(value) = start_angle.to_f32();
          value
        }),
        end_angle: ({
          let Ok(end_angle) = gradient.end_angle();
          let Ok(value) = end_angle.to_f32();
          value
        }),
        color_stops: <crate::color::instance::ColorStops<'_> as ::core::convert::From<
          ::console_core_font_reading::tables::colr::ColorLine<'_>,
        >>::from(color_line),
        extend,
      }
    }
    Paint::VarSweepGradient(gradient) => {
      let color_line = gradient.color_line()?;
      let Ok(extend) = color_line.extend();
      let Ok(var_index_base) = gradient.var_index_base();
      let Ok(deltas) = instance.var_deltas::<4>(var_index_base);
      let Ok(center_x) = gradient.center_x();

      ResolvedPaint::SweepGradient {
        center_x: center_x.apply_float_delta(match deltas {
          [_explicit_element, ..] => _explicit_element,
        }),
        center_y: ({
          let Ok(explicit_value) = gradient.center_y();
          explicit_value
        })
        .apply_float_delta(match deltas {
          [_, _explicit_element, ..] => _explicit_element,
        }),
        start_angle: ({
          let Ok(explicit_value) = gradient.start_angle();
          explicit_value
        })
        .apply_float_delta(match deltas {
          [_, _, _explicit_element, ..] => _explicit_element,
        }),
        end_angle: ({
          let Ok(explicit_value) = gradient.end_angle();
          explicit_value
        })
        .apply_float_delta(match deltas {
          [_, _, _, _explicit_element, ..] => _explicit_element,
        }),
        color_stops: <crate::color::instance::ColorStops<'_> as ::core::convert::From<
          ::console_core_font_reading::tables::colr::VarColorLine<'_>,
        >>::from(color_line),
        extend,
      }
    }
    Paint::Glyph(glyph) => {
      let Ok(glyph_id) = glyph.glyph_id();

      let glyph_paint = glyph.paint()?;

      ResolvedPaint::Glyph {
        glyph_id,
        paint: glyph_paint,
      }
    }
    Paint::ColrGlyph(glyph) => {
      let Ok(glyph_id) = glyph.glyph_id();

      ResolvedPaint::ColrGlyph { glyph_id }
    }
    Paint::Transform(transform) => {
      let affine = transform.transform()?;
      let paint_2 = transform.paint()?;
      ResolvedPaint::Transform {
        xx: ({
          let Ok(xx) = affine.xx();
          let Ok(value) = xx.to_f32();
          value
        }),
        yx: ({
          let Ok(yx) = affine.yx();
          let Ok(value) = yx.to_f32();
          value
        }),
        xy: ({
          let Ok(xy) = affine.xy();
          let Ok(value) = xy.to_f32();
          value
        }),
        yy: ({
          let Ok(yy) = affine.yy();
          let Ok(value) = yy.to_f32();
          value
        }),
        dx: ({
          let Ok(dx) = affine.dx();
          let Ok(value) = dx.to_f32();
          value
        }),
        dy: ({
          let Ok(dy) = affine.dy();
          let Ok(value) = dy.to_f32();
          value
        }),
        paint: paint_2,
      }
    }
    Paint::VarTransform(transform) => {
      let affine = transform.transform()?;
      let paint_3 = transform.paint()?;
      let Ok(var_index_base) = affine.var_index_base();
      let Ok(deltas) = instance.var_deltas::<6>(var_index_base);
      let Ok(xx) = affine.xx();

      ResolvedPaint::Transform {
        xx: xx.apply_float_delta(match deltas {
          [_explicit_element, ..] => _explicit_element,
        }),
        yx: ({
          let Ok(explicit_value) = affine.yx();
          explicit_value
        })
        .apply_float_delta(match deltas {
          [_, _explicit_element, ..] => _explicit_element,
        }),
        xy: ({
          let Ok(explicit_value) = affine.xy();
          explicit_value
        })
        .apply_float_delta(match deltas {
          [_, _, _explicit_element, ..] => _explicit_element,
        }),
        yy: ({
          let Ok(explicit_value) = affine.yy();
          explicit_value
        })
        .apply_float_delta(match deltas {
          [_, _, _, _explicit_element, ..] => _explicit_element,
        }),
        dx: ({
          let Ok(explicit_value) = affine.dx();
          explicit_value
        })
        .apply_float_delta(match deltas {
          [_, _, _, _, _explicit_element, ..] => _explicit_element,
        }),
        dy: ({
          let Ok(explicit_value) = affine.dy();
          explicit_value
        })
        .apply_float_delta(match deltas {
          [_, _, _, _, _, _explicit_element, ..] => _explicit_element,
        }),
        paint: paint_3,
      }
    }
    Paint::Translate(transform) => {
      let transform_paint = transform.paint()?;

      ResolvedPaint::Translate {
        dx: f32::from({
          let Ok(dx) = transform.dx();
          let Ok(value) = dx.to_i16();
          value
        }),
        dy: f32::from({
          let Ok(dy) = transform.dy();
          let Ok(value) = dy.to_i16();
          value
        }),
        paint: transform_paint,
      }
    }
    Paint::VarTranslate(transform) => {
      let Ok(var_index_base) = transform.var_index_base();
      let Ok(deltas) = instance.var_deltas::<2>(var_index_base);
      let Ok(dx) = transform.dx();

      let transform_paint = transform.paint()?;

      ResolvedPaint::Translate {
        dx: dx.apply_float_delta(match deltas {
          [_explicit_element, ..] => _explicit_element,
        }),
        dy: ({
          let Ok(explicit_value) = transform.dy();
          explicit_value
        })
        .apply_float_delta(match deltas {
          [_, _explicit_element, ..] => _explicit_element,
        }),
        paint: transform_paint,
      }
    }
    Paint::Scale(transform) => {
      let transform_paint = transform.paint()?;

      ResolvedPaint::Scale {
        scale_x: ({
          let Ok(scale_x) = transform.scale_x();
          let Ok(value) = scale_x.to_f32();
          value
        }),
        scale_y: ({
          let Ok(scale_y) = transform.scale_y();
          let Ok(value) = scale_y.to_f32();
          value
        }),
        around_center: None,
        paint: transform_paint,
      }
    }
    Paint::VarScale(transform) => {
      let Ok(var_index_base) = transform.var_index_base();
      let Ok(deltas) = instance.var_deltas::<2>(var_index_base);
      let Ok(scale_x) = transform.scale_x();

      let transform_paint = transform.paint()?;

      ResolvedPaint::Scale {
        scale_x: scale_x.apply_float_delta(match deltas {
          [_explicit_element, ..] => _explicit_element,
        }),
        scale_y: ({
          let Ok(explicit_value) = transform.scale_y();
          explicit_value
        })
        .apply_float_delta(match deltas {
          [_, _explicit_element, ..] => _explicit_element,
        }),
        around_center: None,
        paint: transform_paint,
      }
    }
    Paint::ScaleAroundCenter(transform) => {
      let transform_paint = transform.paint()?;

      ResolvedPaint::Scale {
        scale_x: ({
          let Ok(scale_x) = transform.scale_x();
          let Ok(value) = scale_x.to_f32();
          value
        }),
        scale_y: ({
          let Ok(scale_y) = transform.scale_y();
          let Ok(value) = scale_y.to_f32();
          value
        }),
        around_center: Some({
          let Ok(value) = Point::new(
            f32::from({
              let Ok(center_x) = transform.center_x();
              let Ok(value) = center_x.to_i16();
              value
            }),
            f32::from({
              let Ok(center_y) = transform.center_y();
              let Ok(value) = center_y.to_i16();
              value
            }),
          );
          value
        }),
        paint: transform_paint,
      }
    }
    Paint::VarScaleAroundCenter(transform) => {
      let Ok(var_index_base) = transform.var_index_base();
      let Ok(deltas) = instance.var_deltas::<4>(var_index_base);
      let Ok(scale_x) = transform.scale_x();

      let transform_paint = transform.paint()?;

      ResolvedPaint::Scale {
        scale_x: scale_x.apply_float_delta(match deltas {
          [_explicit_element, ..] => _explicit_element,
        }),
        scale_y: ({
          let Ok(explicit_value) = transform.scale_y();
          explicit_value
        })
        .apply_float_delta(match deltas {
          [_, _explicit_element, ..] => _explicit_element,
        }),
        around_center: Some({
          let Ok(center_x) = transform.center_x();
          let Ok(value) = Point::new(
            center_x.apply_float_delta(match deltas {
              [_, _, _explicit_element, ..] => _explicit_element,
            }),
            ({
              let Ok(explicit_value) = transform.center_y();
              explicit_value
            })
            .apply_float_delta(match deltas {
              [_, _, _, _explicit_element, ..] => _explicit_element,
            }),
          );
          value
        }),
        paint: transform_paint,
      }
    }
    Paint::ScaleUniform(transform) => {
      let scale = {
        let Ok(transform_scale) = transform.scale();
        let Ok(value) = transform_scale.to_f32();
        value
      };
      let transform_paint = transform.paint()?;

      ResolvedPaint::Scale {
        scale_x: (scale),
        scale_y: (scale),
        around_center: None,
        paint: transform_paint,
      }
    }
    Paint::VarScaleUniform(transform) => {
      let Ok(var_index_base) = transform.var_index_base();
      let Ok(deltas) = instance.var_deltas::<1>(var_index_base);
      let Ok(transform_scale) = transform.scale();
      let scale = transform_scale.apply_float_delta(match deltas {
        [_explicit_element, ..] => _explicit_element,
      });
      let transform_paint = transform.paint()?;

      ResolvedPaint::Scale {
        scale_x: scale,
        scale_y: scale,
        around_center: None,
        paint: transform_paint,
      }
    }
    Paint::ScaleUniformAroundCenter(transform) => {
      let scale = {
        let Ok(transform_scale) = transform.scale();
        let Ok(value) = transform_scale.to_f32();
        value
      };
      let transform_paint = transform.paint()?;

      ResolvedPaint::Scale {
        scale_x: (scale),
        scale_y: (scale),
        around_center: Some({
          let Ok(value) = Point::new(
            f32::from({
              let Ok(center_x) = transform.center_x();
              let Ok(value) = center_x.to_i16();
              value
            }),
            f32::from({
              let Ok(center_y) = transform.center_y();
              let Ok(value) = center_y.to_i16();
              value
            }),
          );
          value
        }),
        paint: transform_paint,
      }
    }
    Paint::VarScaleUniformAroundCenter(transform) => {
      let Ok(var_index_base) = transform.var_index_base();
      let Ok(deltas) = instance.var_deltas::<3>(var_index_base);
      let Ok(transform_scale) = transform.scale();
      let scale = transform_scale.apply_float_delta(match deltas {
        [_explicit_element, ..] => _explicit_element,
      });
      let transform_paint = transform.paint()?;

      ResolvedPaint::Scale {
        scale_x: scale,
        scale_y: scale,
        around_center: Some({
          let Ok(center_x) = transform.center_x();
          let Ok(value) = Point::new(
            center_x.apply_float_delta(match deltas {
              [_, _explicit_element, ..] => _explicit_element,
            }),
            ({
              let Ok(explicit_value) = transform.center_y();
              explicit_value
            })
            .apply_float_delta(match deltas {
              [_, _, _explicit_element, ..] => _explicit_element,
            }),
          );
          value
        }),
        paint: transform_paint,
      }
    }
    Paint::Rotate(transform) => {
      let transform_paint = transform.paint()?;

      ResolvedPaint::Rotate {
        angle: ({
          let Ok(angle) = transform.angle();
          let Ok(value) = angle.to_f32();
          value
        }),
        around_center: None,
        paint: transform_paint,
      }
    }
    Paint::VarRotate(transform) => {
      let Ok(var_index_base) = transform.var_index_base();
      let Ok(deltas) = instance.var_deltas::<1>(var_index_base);
      let Ok(angle) = transform.angle();

      let transform_paint = transform.paint()?;

      ResolvedPaint::Rotate {
        angle: angle.apply_float_delta(match deltas {
          [_explicit_element, ..] => _explicit_element,
        }),
        around_center: None,
        paint: transform_paint,
      }
    }
    Paint::RotateAroundCenter(transform) => {
      let transform_paint = transform.paint()?;

      ResolvedPaint::Rotate {
        angle: ({
          let Ok(angle) = transform.angle();
          let Ok(value) = angle.to_f32();
          value
        }),
        around_center: Some({
          let Ok(value) = Point::new(
            f32::from({
              let Ok(center_x) = transform.center_x();
              let Ok(value) = center_x.to_i16();
              value
            }),
            f32::from({
              let Ok(center_y) = transform.center_y();
              let Ok(value) = center_y.to_i16();
              value
            }),
          );
          value
        }),
        paint: transform_paint,
      }
    }
    Paint::VarRotateAroundCenter(transform) => {
      let Ok(var_index_base) = transform.var_index_base();
      let Ok(deltas) = instance.var_deltas::<3>(var_index_base);
      let Ok(angle) = transform.angle();

      let transform_paint = transform.paint()?;

      ResolvedPaint::Rotate {
        angle: angle.apply_float_delta(match deltas {
          [_explicit_element, ..] => _explicit_element,
        }),
        around_center: Some({
          let Ok(center_x) = transform.center_x();
          let Ok(value) = Point::new(
            center_x.apply_float_delta(match deltas {
              [_, _explicit_element, ..] => _explicit_element,
            }),
            ({
              let Ok(explicit_value) = transform.center_y();
              explicit_value
            })
            .apply_float_delta(match deltas {
              [_, _, _explicit_element, ..] => _explicit_element,
            }),
          );
          value
        }),
        paint: transform_paint,
      }
    }
    Paint::Skew(transform) => {
      let transform_paint = transform.paint()?;

      ResolvedPaint::Skew {
        x_skew_angle: ({
          let Ok(x_skew_angle) = transform.x_skew_angle();
          let Ok(value) = x_skew_angle.to_f32();
          value
        }),
        y_skew_angle: ({
          let Ok(y_skew_angle) = transform.y_skew_angle();
          let Ok(value) = y_skew_angle.to_f32();
          value
        }),
        around_center: None,
        paint: transform_paint,
      }
    }
    Paint::VarSkew(transform) => {
      let Ok(var_index_base) = transform.var_index_base();
      let Ok(deltas) = instance.var_deltas::<2>(var_index_base);
      let Ok(x_skew_angle) = transform.x_skew_angle();

      let transform_paint = transform.paint()?;

      ResolvedPaint::Skew {
        x_skew_angle: x_skew_angle.apply_float_delta(match deltas {
          [_explicit_element, ..] => _explicit_element,
        }),
        y_skew_angle: ({
          let Ok(explicit_value) = transform.y_skew_angle();
          explicit_value
        })
        .apply_float_delta(match deltas {
          [_, _explicit_element, ..] => _explicit_element,
        }),
        around_center: None,
        paint: transform_paint,
      }
    }
    Paint::SkewAroundCenter(transform) => {
      let transform_paint = transform.paint()?;

      ResolvedPaint::Skew {
        x_skew_angle: ({
          let Ok(x_skew_angle) = transform.x_skew_angle();
          let Ok(value) = x_skew_angle.to_f32();
          value
        }),
        y_skew_angle: ({
          let Ok(y_skew_angle) = transform.y_skew_angle();
          let Ok(value) = y_skew_angle.to_f32();
          value
        }),
        around_center: Some({
          let Ok(value) = Point::new(
            f32::from({
              let Ok(center_x) = transform.center_x();
              let Ok(value) = center_x.to_i16();
              value
            }),
            f32::from({
              let Ok(center_y) = transform.center_y();
              let Ok(value) = center_y.to_i16();
              value
            }),
          );
          value
        }),
        paint: transform_paint,
      }
    }
    Paint::VarSkewAroundCenter(transform) => {
      let Ok(var_index_base) = transform.var_index_base();
      let Ok(deltas) = instance.var_deltas::<4>(var_index_base);
      let Ok(x_skew_angle) = transform.x_skew_angle();

      let transform_paint = transform.paint()?;

      ResolvedPaint::Skew {
        x_skew_angle: x_skew_angle.apply_float_delta(match deltas {
          [_explicit_element, ..] => _explicit_element,
        }),
        y_skew_angle: ({
          let Ok(explicit_value) = transform.y_skew_angle();
          explicit_value
        })
        .apply_float_delta(match deltas {
          [_, _explicit_element, ..] => _explicit_element,
        }),
        around_center: Some({
          let Ok(center_x) = transform.center_x();
          let Ok(value) = Point::new(
            center_x.apply_float_delta(match deltas {
              [_, _, _explicit_element, ..] => _explicit_element,
            }),
            ({
              let Ok(explicit_value) = transform.center_y();
              explicit_value
            })
            .apply_float_delta(match deltas {
              [_, _, _, _explicit_element, ..] => _explicit_element,
            }),
          );
          value
        }),
        paint: transform_paint,
      }
    }
    Paint::Composite(composite) => {
      let source_paint = composite.source_paint()?;
      let backdrop_paint = composite.backdrop_paint()?;

      ResolvedPaint::Composite {
        source_paint,
        mode: ({
          let Ok(explicit_value) = composite.composite_mode();
          explicit_value
        }),
        backdrop_paint,
      }
    }
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_font_reading::{FontRef, TableProvider};

  #[doc = " OSS Fuzz caught add with overflow when computing delta indices."]
  #[doc = " See <https://oss-fuzz.com/testcase-detail/5180237819478016>"]
  #[doc = " and <https://g-issues.oss-fuzz.com/issues/439498857>"]
  #[test]
  fn var_delta_index_overflow() -> ::core::result::Result<(), console_core_font_reading::ReadError>
  {
    let font = FontRef::new(console_core_font_fixtures::COLRV0V1_VARIABLE)?;
    let coords = &[({
      let Ok(value) = F2Dot14::from_f32(0.5);
      value
    })];
    let instance = {
      let colr = font.colr()?;
      let Ok(explicit_value) = ColrInstance::new(colr, coords);
      explicit_value
    };

    let _: [FloatItemDelta; 4] = {
      let Ok(explicit_value) = instance.var_deltas(0xFFFFFFFE);
      explicit_value
    };
    ::core::result::Result::Ok(())
  }
}
