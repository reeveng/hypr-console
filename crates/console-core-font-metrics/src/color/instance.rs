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
      crate::explicit_answers::Alternatives::Any => Ok(deltas),
      crate::explicit_answers::Alternatives::None => {
        self.fill_var_deltas(var_index_base, &mut deltas)
      }
    }
  }

  fn fill_var_deltas<const N: usize>(
    &self,
    var_index_base: u32,
    deltas: &mut [FloatItemDelta; N],
  ) -> core::result::Result<[FloatItemDelta; N], Never> {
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

    match self.var_store.as_ref() {
      Some(var_store) => {
        fill_var_deltas_from_store(VarDeltaFill {
          instance: self,
          var_store,
          var_index_base,
          actual_count,
          deltas,
        })?;
        Ok(*deltas)
      }
      None => Ok(*deltas),
    }
  }
}

struct VarDeltaFill<'a, 'b, const N: usize> {
  instance: &'b ColrInstance<'a>,
  var_store: &'b ItemVariationStore<'a>,
  var_index_base: u32,
  actual_count: u64,
  deltas: &'b mut [FloatItemDelta; N],
}

fn fill_var_deltas_from_store<'a, const N: usize>(
  fill: VarDeltaFill<'a, '_, N>,
) -> Result<(), Never> {
  match fill.instance.index_map.as_ref() {
    Some(index_map) => fill_mapped_var_deltas(fill, index_map),
    None => fill_unmapped_var_deltas(fill),
  }
}

fn fill_mapped_var_deltas<'a, const N: usize>(
  fill: VarDeltaFill<'a, '_, N>,
  index_map: &DeltaSetIndexMap<'a>,
) -> Result<(), Never> {
  for (i, delta) in fill.deltas.iter_mut().enumerate().take({
    let Ok(position) = console_core_number_conversion::index(fill.actual_count);
    position
  }) {
    let Ok(slot) = console_core_number_conversion::wrapped::<_, u64>(i);
    let Ok(()) = write_mapped_var_delta(
      MappedDeltaWrite {
        instance: fill.instance,
        var_store: fill.var_store,
        index_map,
      },
      fill.var_index_base,
      slot,
      delta,
    );
  }

  Ok(())
}

struct MappedDeltaWrite<'a, 'b> {
  instance: &'b ColrInstance<'a>,
  var_store: &'b ItemVariationStore<'a>,
  index_map: &'b DeltaSetIndexMap<'a>,
}

fn write_mapped_var_delta<'a>(
  MappedDeltaWrite {
    instance,
    var_store,
    index_map,
  }: MappedDeltaWrite<'a, '_>,
  var_index_base: u32,
  i: u64,
  delta: &mut FloatItemDelta,
) -> Result<(), Never> {
  let var_index = u32::wrapping_add(var_index_base, {
    let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(i);
    migrated_value
  });

  *delta = match index_map
    .get(var_index)
    .and_then(|index| var_store.compute_float_delta(index, instance.coords))
  {
    Ok(value) => value,
    Err(_unavailable_delta) => FloatItemDelta::ZERO,
  };

  Ok(())
}

fn fill_unmapped_var_deltas<'a, const N: usize>(
  fill: VarDeltaFill<'a, '_, N>,
) -> Result<(), Never> {
  for (i, delta) in fill.deltas.iter_mut().enumerate().take({
    let Ok(position) = console_core_number_conversion::index(fill.actual_count);
    position
  }) {
    let Ok(slot) = console_core_number_conversion::wrapped::<_, u64>(i);
    let Ok(()) = write_unmapped_var_delta(
      fill.instance,
      fill.var_store,
      fill.var_index_base,
      slot,
      delta,
    );
  }

  Ok(())
}

fn write_unmapped_var_delta<'a>(
  instance: &ColrInstance<'a>,
  var_store: &ItemVariationStore<'a>,
  var_index_base: u32,
  i: u64,
  delta: &mut FloatItemDelta,
) -> Result<(), Never> {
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
  *delta = match var_store.compute_float_delta(delta_ix, instance.coords) {
    Ok(v) => v,
    Err(_unavailable_delta) => FloatItemDelta::ZERO,
  };

  Ok(())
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
  match clip_box {
    ClipBox::Format1(cbox) => format1_clip_box(cbox),
    ClipBox::Format2(cbox) => format2_clip_box(instance, cbox),
  }
}

fn format1_clip_box(
  cbox: &console_core_font_reading::tables::colr::ClipBoxFormat1,
) -> Result<BoundingBox<f32>, Never> {
  Ok(BoundingBox {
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
  })
}

fn clip_delta(deltas: [FloatItemDelta; 4], slot: u64) -> Result<FloatItemDelta, Never> {
  Ok(match slot {
    0 => match deltas {
      [explicit_element, ..] => explicit_element,
    },
    1 => match deltas {
      [_, explicit_element, ..] => explicit_element,
    },
    2 => match deltas {
      [_, _, explicit_element, ..] => explicit_element,
    },
    _ => match deltas {
      [_, _, _, explicit_element, ..] => explicit_element,
    },
  })
}

fn format2_clip_box(
  instance: &ColrInstance,
  cbox: &console_core_font_reading::tables::colr::ClipBoxFormat2,
) -> Result<BoundingBox<f32>, Never> {
  let Ok(var_index_base) = cbox.var_index_base();
  let Ok(deltas) = instance.var_deltas::<4>(var_index_base);
  let Ok(x_min) = cbox.x_min();
  let Ok(delta0) = clip_delta(deltas, 0);
  let Ok(delta1) = clip_delta(deltas, 1);
  let Ok(delta2) = clip_delta(deltas, 2);
  let Ok(delta3) = clip_delta(deltas, 3);

  Ok(BoundingBox {
    x_min: x_min.apply_float_delta(delta0),
    y_min: ({
      let Ok(explicit_value) = cbox.y_min();
      explicit_value
    })
    .apply_float_delta(delta1),
    x_max: ({
      let Ok(explicit_value) = cbox.x_max();
      explicit_value
    })
    .apply_float_delta(delta2),
    y_max: ({
      let Ok(explicit_value) = cbox.y_max();
      explicit_value
    })
    .apply_float_delta(delta3),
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
  match paint {
    Paint::ColrLayers(layers) => resolve_colr_layers(layers),
    Paint::Solid(solid) => resolve_solid(solid),
    Paint::VarSolid(solid) => resolve_var_solid(instance, solid),
    Paint::LinearGradient(gradient) => resolve_linear_gradient(gradient),
    Paint::VarLinearGradient(gradient) => resolve_var_linear_gradient(instance, gradient),
    Paint::RadialGradient(gradient) => resolve_radial_gradient(gradient),
    Paint::VarRadialGradient(gradient) => resolve_var_radial_gradient(instance, gradient),
    Paint::SweepGradient(gradient) => resolve_sweep_gradient(gradient),
    Paint::VarSweepGradient(gradient) => resolve_var_sweep_gradient(instance, gradient),
    Paint::Glyph(glyph) => resolve_glyph_paint(glyph),
    Paint::ColrGlyph(glyph) => resolve_colr_glyph(glyph),
    Paint::Transform(transform) => resolve_transform(transform),
    Paint::VarTransform(transform) => resolve_var_transform(instance, transform),
    Paint::Translate(transform) => resolve_translate(transform),
    Paint::VarTranslate(transform) => resolve_var_translate(instance, transform),
    Paint::Scale(transform) => resolve_scale(transform),
    Paint::VarScale(transform) => resolve_var_scale(instance, transform),
    Paint::ScaleAroundCenter(transform) => resolve_scale_around_center(transform),
    Paint::VarScaleAroundCenter(transform) => {
      resolve_var_scale_around_center(instance, transform)
    }
    Paint::ScaleUniform(transform) => resolve_scale_uniform(transform),
    Paint::VarScaleUniform(transform) => resolve_var_scale_uniform(instance, transform),
    Paint::ScaleUniformAroundCenter(transform) => resolve_scale_uniform_around_center(transform),
    Paint::VarScaleUniformAroundCenter(transform) => {
      resolve_var_scale_uniform_around_center(instance, transform)
    }
    Paint::Rotate(transform) => resolve_rotate(transform),
    Paint::VarRotate(transform) => resolve_var_rotate(instance, transform),
    Paint::RotateAroundCenter(transform) => resolve_rotate_around_center(transform),
    Paint::VarRotateAroundCenter(transform) => {
      resolve_var_rotate_around_center(instance, transform)
    }
    Paint::Skew(transform) => resolve_skew(transform),
    Paint::VarSkew(transform) => resolve_var_skew(instance, transform),
    Paint::SkewAroundCenter(transform) => resolve_skew_around_center(transform),
    Paint::VarSkewAroundCenter(transform) => resolve_var_skew_around_center(instance, transform),
    Paint::Composite(composite) => resolve_composite(composite),
  }
}

fn resolve_colr_layers<'a>(
  layers: &PaintColrLayers<'a>,
) -> Result<ResolvedPaint<'a>, ReadError> {
  let start = {
    let Ok(first_layer_index) = layers.first_layer_index();
    let Ok(migrated_value) =
      console_core_number_conversion::wrapped::<_, u64>(first_layer_index);
    migrated_value
  };

  Ok(ResolvedPaint::ColrLayers {
    range: start..start.wrapping_add({
      let Ok(num_layers) = layers.num_layers();
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(num_layers);
      migrated_value
    }),
  })
}

fn resolve_solid<'a>(solid: &PaintSolid) -> Result<ResolvedPaint<'a>, ReadError> {
  let Ok(palette_index) = solid.palette_index();

  Ok(ResolvedPaint::Solid {
    palette_index,
    alpha: ({
      let Ok(alpha) = solid.alpha();
      let Ok(value) = alpha.to_f32();
      value
    }),
  })
}

fn resolve_var_solid<'a>(
  instance: &ColrInstance<'a>,
  solid: &PaintVarSolid,
) -> Result<ResolvedPaint<'a>, ReadError> {
  let Ok(var_index_base) = solid.var_index_base();
  let Ok(deltas) = instance.var_deltas::<1>(var_index_base);
  let Ok(palette_index) = solid.palette_index();
  let Ok(alpha) = solid.alpha();

  Ok(ResolvedPaint::Solid {
    palette_index,
    alpha: alpha.apply_float_delta(match deltas {
      [_explicit_element, ..] => _explicit_element,
    }),
  })
}

fn resolve_linear_gradient<'a>(
  gradient: &PaintLinearGradient<'a>,
) -> Result<ResolvedPaint<'a>, ReadError> {
  let color_line = gradient.color_line()?;
  let Ok(extend) = color_line.extend();

  Ok(ResolvedPaint::LinearGradient {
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
  })
}

fn resolve_var_linear_gradient<'a>(
  instance: &ColrInstance<'a>,
  gradient: &PaintVarLinearGradient<'a>,
) -> Result<ResolvedPaint<'a>, ReadError> {
  let color_line = gradient.color_line()?;
  let Ok(extend) = color_line.extend();
  let Ok(var_index_base) = gradient.var_index_base();
  let Ok(deltas) = instance.var_deltas::<6>(var_index_base);
  let Ok(x0) = gradient.x0();

  Ok(ResolvedPaint::LinearGradient {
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
  })
}

fn resolve_radial_gradient<'a>(
  gradient: &PaintRadialGradient<'a>,
) -> Result<ResolvedPaint<'a>, ReadError> {
  let color_line = gradient.color_line()?;
  let Ok(extend) = color_line.extend();

  Ok(ResolvedPaint::RadialGradient {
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
  })
}

fn resolve_var_radial_gradient<'a>(
  instance: &ColrInstance<'a>,
  gradient: &PaintVarRadialGradient<'a>,
) -> Result<ResolvedPaint<'a>, ReadError> {
  let color_line = gradient.color_line()?;
  let Ok(extend) = color_line.extend();
  let Ok(var_index_base) = gradient.var_index_base();
  let Ok(deltas) = instance.var_deltas::<6>(var_index_base);
  let Ok(x0) = gradient.x0();

  Ok(ResolvedPaint::RadialGradient {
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
  })
}

fn resolve_sweep_gradient<'a>(
  gradient: &PaintSweepGradient<'a>,
) -> Result<ResolvedPaint<'a>, ReadError> {
  let color_line = gradient.color_line()?;
  let Ok(extend) = color_line.extend();

  Ok(ResolvedPaint::SweepGradient {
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
  })
}

fn resolve_var_sweep_gradient<'a>(
  instance: &ColrInstance<'a>,
  gradient: &PaintVarSweepGradient<'a>,
) -> Result<ResolvedPaint<'a>, ReadError> {
  let color_line = gradient.color_line()?;
  let Ok(extend) = color_line.extend();
  let Ok(var_index_base) = gradient.var_index_base();
  let Ok(deltas) = instance.var_deltas::<4>(var_index_base);
  let Ok(center_x) = gradient.center_x();

  Ok(ResolvedPaint::SweepGradient {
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
  })
}

fn resolve_glyph_paint<'a>(glyph: &PaintGlyph<'a>) -> Result<ResolvedPaint<'a>, ReadError> {
  let Ok(glyph_id) = glyph.glyph_id();
  let glyph_paint = glyph.paint()?;

  Ok(ResolvedPaint::Glyph {
    glyph_id,
    paint: glyph_paint,
  })
}

fn resolve_colr_glyph<'a>(glyph: &PaintColrGlyph) -> Result<ResolvedPaint<'a>, ReadError> {
  let Ok(glyph_id) = glyph.glyph_id();

  Ok(ResolvedPaint::ColrGlyph { glyph_id })
}

fn resolve_transform<'a>(
  transform: &PaintTransform<'a>,
) -> Result<ResolvedPaint<'a>, ReadError> {
  let affine = transform.transform()?;
  let paint_2 = transform.paint()?;

  Ok(ResolvedPaint::Transform {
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
  })
}

fn resolve_var_transform<'a>(
  instance: &ColrInstance<'a>,
  transform: &PaintVarTransform<'a>,
) -> Result<ResolvedPaint<'a>, ReadError> {
  let affine = transform.transform()?;
  let paint_3 = transform.paint()?;
  let Ok(var_index_base) = affine.var_index_base();
  let Ok(deltas) = instance.var_deltas::<6>(var_index_base);
  let Ok(xx) = affine.xx();

  Ok(ResolvedPaint::Transform {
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
  })
}

fn resolve_translate<'a>(
  transform: &PaintTranslate<'a>,
) -> Result<ResolvedPaint<'a>, ReadError> {
  let transform_paint = transform.paint()?;

  Ok(ResolvedPaint::Translate {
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
  })
}

fn resolve_var_translate<'a>(
  instance: &ColrInstance<'a>,
  transform: &PaintVarTranslate<'a>,
) -> Result<ResolvedPaint<'a>, ReadError> {
  let Ok(var_index_base) = transform.var_index_base();
  let Ok(deltas) = instance.var_deltas::<2>(var_index_base);
  let Ok(dx) = transform.dx();
  let transform_paint = transform.paint()?;

  Ok(ResolvedPaint::Translate {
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
  })
}

fn resolve_scale<'a>(transform: &PaintScale<'a>) -> Result<ResolvedPaint<'a>, ReadError> {
  let transform_paint = transform.paint()?;

  Ok(ResolvedPaint::Scale {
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
  })
}

fn resolve_var_scale<'a>(
  instance: &ColrInstance<'a>,
  transform: &PaintVarScale<'a>,
) -> Result<ResolvedPaint<'a>, ReadError> {
  let Ok(var_index_base) = transform.var_index_base();
  let Ok(deltas) = instance.var_deltas::<2>(var_index_base);
  let Ok(scale_x) = transform.scale_x();
  let transform_paint = transform.paint()?;

  Ok(ResolvedPaint::Scale {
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
  })
}

fn resolve_scale_around_center<'a>(
  transform: &PaintScaleAroundCenter<'a>,
) -> Result<ResolvedPaint<'a>, ReadError> {
  let transform_paint = transform.paint()?;

  Ok(ResolvedPaint::Scale {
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
  })
}

fn resolve_var_scale_around_center<'a>(
  instance: &ColrInstance<'a>,
  transform: &PaintVarScaleAroundCenter<'a>,
) -> Result<ResolvedPaint<'a>, ReadError> {
  let Ok(var_index_base) = transform.var_index_base();
  let Ok(deltas) = instance.var_deltas::<4>(var_index_base);
  let Ok(scale_x) = transform.scale_x();
  let transform_paint = transform.paint()?;

  Ok(ResolvedPaint::Scale {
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
  })
}

fn resolve_scale_uniform<'a>(
  transform: &PaintScaleUniform<'a>,
) -> Result<ResolvedPaint<'a>, ReadError> {
  let scale = {
    let Ok(transform_scale) = transform.scale();
    let Ok(value) = transform_scale.to_f32();
    value
  };
  let transform_paint = transform.paint()?;

  Ok(ResolvedPaint::Scale {
    scale_x: (scale),
    scale_y: (scale),
    around_center: None,
    paint: transform_paint,
  })
}

fn resolve_var_scale_uniform<'a>(
  instance: &ColrInstance<'a>,
  transform: &PaintVarScaleUniform<'a>,
) -> Result<ResolvedPaint<'a>, ReadError> {
  let Ok(var_index_base) = transform.var_index_base();
  let Ok(deltas) = instance.var_deltas::<1>(var_index_base);
  let Ok(transform_scale) = transform.scale();
  let scale = transform_scale.apply_float_delta(match deltas {
    [_explicit_element, ..] => _explicit_element,
  });
  let transform_paint = transform.paint()?;

  Ok(ResolvedPaint::Scale {
    scale_x: scale,
    scale_y: scale,
    around_center: None,
    paint: transform_paint,
  })
}

fn resolve_scale_uniform_around_center<'a>(
  transform: &PaintScaleUniformAroundCenter<'a>,
) -> Result<ResolvedPaint<'a>, ReadError> {
  let scale = {
    let Ok(transform_scale) = transform.scale();
    let Ok(value) = transform_scale.to_f32();
    value
  };
  let transform_paint = transform.paint()?;

  Ok(ResolvedPaint::Scale {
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
  })
}

fn resolve_var_scale_uniform_around_center<'a>(
  instance: &ColrInstance<'a>,
  transform: &PaintVarScaleUniformAroundCenter<'a>,
) -> Result<ResolvedPaint<'a>, ReadError> {
  let Ok(var_index_base) = transform.var_index_base();
  let Ok(deltas) = instance.var_deltas::<3>(var_index_base);
  let Ok(transform_scale) = transform.scale();
  let scale = transform_scale.apply_float_delta(match deltas {
    [_explicit_element, ..] => _explicit_element,
  });
  let transform_paint = transform.paint()?;

  Ok(ResolvedPaint::Scale {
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
  })
}

fn resolve_rotate<'a>(transform: &PaintRotate<'a>) -> Result<ResolvedPaint<'a>, ReadError> {
  let transform_paint = transform.paint()?;

  Ok(ResolvedPaint::Rotate {
    angle: ({
      let Ok(angle) = transform.angle();
      let Ok(value) = angle.to_f32();
      value
    }),
    around_center: None,
    paint: transform_paint,
  })
}

fn resolve_var_rotate<'a>(
  instance: &ColrInstance<'a>,
  transform: &PaintVarRotate<'a>,
) -> Result<ResolvedPaint<'a>, ReadError> {
  let Ok(var_index_base) = transform.var_index_base();
  let Ok(deltas) = instance.var_deltas::<1>(var_index_base);
  let Ok(angle) = transform.angle();
  let transform_paint = transform.paint()?;

  Ok(ResolvedPaint::Rotate {
    angle: angle.apply_float_delta(match deltas {
      [_explicit_element, ..] => _explicit_element,
    }),
    around_center: None,
    paint: transform_paint,
  })
}

fn resolve_rotate_around_center<'a>(
  transform: &PaintRotateAroundCenter<'a>,
) -> Result<ResolvedPaint<'a>, ReadError> {
  let transform_paint = transform.paint()?;

  Ok(ResolvedPaint::Rotate {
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
  })
}

fn resolve_var_rotate_around_center<'a>(
  instance: &ColrInstance<'a>,
  transform: &PaintVarRotateAroundCenter<'a>,
) -> Result<ResolvedPaint<'a>, ReadError> {
  let Ok(var_index_base) = transform.var_index_base();
  let Ok(deltas) = instance.var_deltas::<3>(var_index_base);
  let Ok(angle) = transform.angle();
  let transform_paint = transform.paint()?;

  Ok(ResolvedPaint::Rotate {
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
  })
}

fn resolve_skew<'a>(transform: &PaintSkew<'a>) -> Result<ResolvedPaint<'a>, ReadError> {
  let transform_paint = transform.paint()?;

  Ok(ResolvedPaint::Skew {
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
  })
}

fn resolve_var_skew<'a>(
  instance: &ColrInstance<'a>,
  transform: &PaintVarSkew<'a>,
) -> Result<ResolvedPaint<'a>, ReadError> {
  let Ok(var_index_base) = transform.var_index_base();
  let Ok(deltas) = instance.var_deltas::<2>(var_index_base);
  let Ok(x_skew_angle) = transform.x_skew_angle();
  let transform_paint = transform.paint()?;

  Ok(ResolvedPaint::Skew {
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
  })
}

fn resolve_skew_around_center<'a>(
  transform: &PaintSkewAroundCenter<'a>,
) -> Result<ResolvedPaint<'a>, ReadError> {
  let transform_paint = transform.paint()?;

  Ok(ResolvedPaint::Skew {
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
  })
}

fn resolve_var_skew_around_center<'a>(
  instance: &ColrInstance<'a>,
  transform: &PaintVarSkewAroundCenter<'a>,
) -> Result<ResolvedPaint<'a>, ReadError> {
  let Ok(var_index_base) = transform.var_index_base();
  let Ok(deltas) = instance.var_deltas::<4>(var_index_base);
  let Ok(x_skew_angle) = transform.x_skew_angle();
  let transform_paint = transform.paint()?;

  Ok(ResolvedPaint::Skew {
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
  })
}

fn resolve_composite<'a>(
  composite: &PaintComposite<'a>,
) -> Result<ResolvedPaint<'a>, ReadError> {
  let source_paint = composite.source_paint()?;
  let backdrop_paint = composite.backdrop_paint()?;

  Ok(ResolvedPaint::Composite {
    source_paint,
    mode: ({
      let Ok(explicit_value) = composite.composite_mode();
      explicit_value
    }),
    backdrop_paint,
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
