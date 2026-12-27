//! Drawing color glyphs.
//!
//! # Examples
//! ## Retrieve the clip box of a COLRv1 glyph if it has one:
//!
//! ```
//! # use core::result::Result;
//! # use console_core_font_metrics::{instance::{Size, Location}, color::{ColorGlyphFormat, ColorPainter, PaintError}, GlyphId, MetadataProvider};
//! # fn get_colr_bb(font: console_core_font_reading::FontRef, color_painter_impl : &mut impl ColorPainter, glyph_id : GlyphId, size: Size) -> Result<(), PaintError> {
//! let Ok(glyph) = font.color_glyphs()
//!     .get_with_format(glyph_id, ColorGlyphFormat::ColrV1);
//! let glyph = glyph.expect("Glyph not found");
//! let Ok(bounds) = glyph.bounding_box(&Location::default(), size);
//! match bounds {
//!   Some(bounding_box) => {
//!       println!("Bounding box is {:?}", bounding_box);
//!   }
//!   None => {
//!       println!("Glyph has no clip box.");
//!   }
//! }
//! # Ok(())
//! # }
//! ```
//!
//! ## Paint a COLRv1 glyph given a font, and a glyph id and a [`ColorPainter`] implementation:
//! ```
//! # use core::result::Result;
//! # use console_core_font_metrics::{instance::{Size, Location}, color::{ColorGlyphFormat, ColorPainter, PaintError}, GlyphId, MetadataProvider};
//! # fn paint_colr(font: console_core_font_reading::FontRef, color_painter_impl : &mut impl ColorPainter, glyph_id : GlyphId) -> Result<(), PaintError> {
//! let Ok(glyph) = font.color_glyphs()
//!     .get_with_format(glyph_id, ColorGlyphFormat::ColrV1);
//! let color_glyph = glyph.expect("Glyph not found");
//! color_glyph.paint(&Location::default(), color_painter_impl)
//! # }
//! ```
//!
use console_core_iteration::reject::*;

mod instance;
mod transform;
mod traversal;

#[cfg(test)]
mod traversal_tests;

use console_core_font_reading::{
  FontRef,
  tables::{colr, cpal},
  types::BigEndian,
};
#[cfg(test)]
use serde::{Deserialize, Serialize};

pub use console_core_font_reading::tables::colr::{CompositeMode, Extend};

use console_core_font_reading::{
  ReadError, TableProvider,
  types::{BoundingBox, GlyphId, Point},
};

#[doc(inline)]
pub use cpal::ColorRecord;

use core::{fmt::Debug, ops::Range};

use traversal::{
  PaintDecycler, TraverseWalk, get_clipbox_font_units, traverse_v0_range, traverse_with_callbacks,
};

pub use transform::Transform;

use crate::prelude::{LocationRef, Size};
use crate::string::NameId;

use self::instance::{PaintId, resolve_paint};

#[doc = " An error during drawing a COLR glyph."]
#[doc = ""]
#[doc = " This covers inconsistencies in the COLRv1 paint graph as well as downstream"]
#[doc = " parse errors from read-fonts."]
#[derive(Debug, Clone)]
pub enum PaintError {
  ParseError(ReadError),
  GlyphNotFound(GlyphId),
  PaintCycleDetected,
  DepthLimitExceeded,
}

impl core::fmt::Display for PaintError {
  fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    match self {
      PaintError::ParseError(read_error) => {
        write!(f, "Error parsing font data: {read_error}")
      }
      PaintError::GlyphNotFound(glyph_id) => {
        write!(f, "No COLRv1 glyph found for glyph id: {glyph_id}")
      }
      PaintError::PaintCycleDetected => write!(f, "Paint cycle detected in COLRv1 glyph."),
      PaintError::DepthLimitExceeded => write!(f, "Depth limit exceeded in COLRv1 glyph."),
    }
  }
}

impl core::error::Error for PaintError {
  fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
    match self {
      PaintError::ParseError(read_error) => Some(read_error),
      PaintError::GlyphNotFound(_)
      | PaintError::PaintCycleDetected
      | PaintError::DepthLimitExceeded => None,
    }
  }
}

impl From<ReadError> for PaintError {
  fn from(value: ReadError) -> Self {
    PaintError::ParseError(value)
  }
}

#[doc = " A color stop of a gradient."]
#[doc = ""]
#[doc = " All gradient callbacks of [`ColorPainter`] normalize color stops to be in the range of 0"]
#[doc = " to 1."]
#[derive(Copy, Clone, PartialEq, Debug, Default)]
#[cfg_attr(test, derive(Serialize, Deserialize))]
#[repr(C)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "Offset and alpha are dimensionless fractions along a gradient"
  )
)]
pub struct ColorStop {
  pub offset: f32,
  #[doc = " Specifies a color from the `CPAL` table."]
  pub palette_index: u16,
  #[doc = " Additional alpha value, to be multiplied with the color above before use."]
  pub alpha: f32,
}

#[doc = " A fill type of a COLRv1 glyph (solid fill or various gradient types)."]
#[doc = ""]
#[doc = " The client receives the information about the fill type in the"]
#[doc = " [`fill`](ColorPainter::fill) callback of the [`ColorPainter`] trait."]
#[derive(Debug, Clone, PartialEq)]
pub enum Brush<'a> {
  #[doc = " A solid fill with the color specified by `palette_index`. The respective"]
  #[doc = " color from the CPAL table then needs to be multiplied with `alpha`."]
  Solid { palette_index: u16, alpha: f32 },
  #[doc = " A linear gradient, normalized from the P0, P1 and P2 representation in"]
  #[doc = " the COLRv1 table to a linear gradient between two points `p0` and"]
  #[doc = " `p1`. If there is only one color stop, the client should draw a solid"]
  #[doc = " fill with that color. The `color_stops` are normalized to the range from"]
  #[doc = " 0 to 1."]
  LinearGradient {
    p0: Point<f32>,
    p1: Point<f32>,
    color_stops: &'a [ColorStop],
    extend: Extend,
  },
  #[doc = " A radial gradient, with color stops normalized to the range of 0 to 1."]
  #[doc = " Caution: This normalization can mean that negative radii occur. It is"]
  #[doc = " the client's responsibility to truncate the color line at the 0"]
  #[doc = " position, interpolating between `r0` and `r1` and compute an"]
  #[doc = " interpolated color at that position."]
  RadialGradient {
    c0: Point<f32>,
    r0: f32,
    c1: Point<f32>,
    r1: f32,
    color_stops: &'a [ColorStop],
    extend: Extend,
  },
  #[doc = " A sweep gradient, also called conical gradient. The color stops are"]
  #[doc = " normalized to the range from 0 to 1 and the returned angles are to be"]
  #[doc = " interpreted in _clockwise_ direction (swapped from the meaning in the"]
  #[doc = " font file).  The stop normalization may mean that the angles may be"]
  #[doc = " larger or smaller than the range of 0 to 360. Note that only the range"]
  #[doc = " from 0 to 360 degrees is to be drawn, see"]
  #[doc = " <https://learn.microsoft.com/en-us/typography/opentype/spec/colr#sweep-gradients>."]
  SweepGradient {
    c0: Point<f32>,
    start_angle: f32,
    end_angle: f32,
    color_stops: &'a [ColorStop],
    extend: Extend,
  },
}

#[doc = " Signals success of request to draw a COLRv1 sub glyph from cache."]
#[doc = ""]
#[doc = " Result of [`paint_cached_color_glyph`](ColorPainter::paint_cached_color_glyph)"]
#[doc = " through which the client signals whether a COLRv1 glyph referenced by"]
#[doc = " another COLRv1 glyph was drawn from cache or whether the glyph's subgraph"]
#[doc = " should be traversed by the skria side COLRv1 implementation."]
pub enum PaintCachedColorGlyph {
  #[doc = " The specified COLRv1 glyph has been successfully painted client side."]
  Ok,
  #[doc = " The client does not implement drawing COLRv1 glyphs from cache and the"]
  #[doc = " Fontations side COLRv1 implementation is asked to traverse the"]
  #[doc = " respective PaintColorGlyph sub graph."]
  Unimplemented,
}

#[doc = " A group of required painting callbacks to be provided by the client."]
#[doc = ""]
#[doc = " Each callback is executing a particular drawing or canvas transformation"]
#[doc = " operation. The trait's callback functions are invoked when"]
#[doc = " [`paint`](ColorGlyph::paint) is called with a [`ColorPainter`] trait"]
#[doc = " object. The documentation for each function describes what actions are to be"]
#[doc = " executed using the client side 2D graphics API, usually by performing some"]
#[doc = " kind of canvas operation."]
pub trait ColorPainter {
  #[doc = " Push the specified transform by concatenating it to the current"]
  #[doc = " transformation matrix."]
  fn push_transform(&mut self, transform: Transform);

  #[doc = " Restore the transformation matrix to the state before the previous"]
  #[doc = " [`push_transform`](ColorPainter::push_transform) call."]
  fn pop_transform(&mut self);

  #[doc = " Apply a clip path in the shape of glyph specified by `glyph_id`."]
  fn push_clip_glyph(&mut self, glyph_id: GlyphId);

  #[doc = " Apply a clip rectangle specified by `clip_rect`."]
  fn push_clip_box(&mut self, clip_box: BoundingBox<f32>);

  #[doc = " Restore the clip state to the state before a previous"]
  #[doc = " [`push_clip_glyph`](ColorPainter::push_clip_glyph) or"]
  #[doc = " [`push_clip_box`](ColorPainter::push_clip_box) call."]
  fn pop_clip(&mut self);

  #[doc = " Fill the current clip area with the specified gradient fill."]
  fn fill(&mut self, brush: Brush<'_>);

  #[doc = " Combined clip and fill operation."]
  #[doc = ""]
  #[doc = " Apply the clip path determined by the specified `glyph_id`, then fill it"]
  #[doc = " with the specified [`brush`](Brush), applying the `_brush_transform`"]
  #[doc = " transformation matrix to the brush. The default implementation works"]
  #[doc = " based on existing methods in this trait. It is recommended for clients"]
  #[doc = " to override the default implementaition with a custom combined clip and"]
  #[doc = " fill operation. In this way overriding likely results in performance"]
  #[doc = " gains depending on performance characteristics of the 2D graphics stack"]
  #[doc = " that these calls are mapped to."]
  fn fill_glyph(
    &mut self,
    glyph_id: GlyphId,
    brush_transform: Option<Transform>,
    brush: Brush<'_>,
  ) -> core::result::Result<(), console_core_never::Never> {
    self.push_clip_glyph(glyph_id);

    match brush_transform {
      Some(wrap_in_transform) => {
        self.push_transform(wrap_in_transform);
        self.fill(brush);
        self.pop_transform();
      }
      None => {
        self.fill(brush);
      }
    }

    self.pop_clip();

    Ok(())
  }

  #[doc = " Optionally implement this method: Draw an unscaled COLRv1 glyph given"]
  #[doc = " the current transformation matrix (as accumulated by"]
  #[doc = " [`push_transform`](ColorPainter::push_transform) calls)."]
  fn paint_cached_color_glyph(
    &mut self,
    _glyph: GlyphId,
  ) -> Result<PaintCachedColorGlyph, PaintError> {
    Ok(PaintCachedColorGlyph::Unimplemented)
  }

  #[doc = " Open a new layer, and merge the layer down using `composite_mode` when"]
  #[doc = " [`pop_layer`](ColorPainter::pop_layer) is called, signalling that this layer is done drawing."]
  fn push_layer(&mut self, composite_mode: CompositeMode);

  #[doc = " Merge the pushed layer down using `composite_mode` passed to the matching"]
  #[doc = " [`push_layer`](ColorPainter::push_layer)."]
  fn pop_layer(&mut self) -> core::result::Result<(), console_core_never::Never> {
    {};

    Ok(())
  }

  #[doc = " Alternative version of [`push_layer`](ColorPainter::push_layer) where the"]
  #[doc = " `composite_mode` is also passed to the method. This is useful for"]
  #[doc = " graphics libraries that need the compositing mode at layer pop time"]
  #[doc = " and do not want to manually track the mode."]
  #[doc = ""]
  #[doc = " Only one of [`pop_layer`](ColorPainter::pop_layer) or this method"]
  #[doc = " need to be implemented. By default, this simply calls"]
  #[doc = " [`pop_layer`](ColorPainter::pop_layer)."]
  fn pop_layer_with_mode(
    &mut self,
    _composite_mode: CompositeMode,
  ) -> core::result::Result<(), console_core_never::Never> {
    let Ok(()) = self.pop_layer();

    Ok(())
  }
}

#[doc = " Distinguishes available color glyph formats."]
#[derive(Clone, Copy)]
pub enum ColorGlyphFormat {
  ColrV0,
  ColrV1,
}

#[doc = " A representation of a color glyph that can be painted through a sequence of [`ColorPainter`] callbacks."]
#[derive(Clone)]
pub struct ColorGlyph<'a> {
  colr: colr::Colr<'a>,
  root_paint_ref: ColorGlyphRoot<'a>,
}

#[derive(Clone)]
enum ColorGlyphRoot<'a> {
  V0Range(Range<u64>),
  V1Paint(colr::Paint<'a>, PaintId, GlyphId, Result<u16, ReadError>),
}

impl<'a> ColorGlyph<'a> {
  #[doc = " Returns the version of the color table from which this outline was"]
  #[doc = " selected."]
  #[must_use]
  pub fn format(&self) -> core::result::Result<ColorGlyphFormat, console_core_never::Never> {
    Ok(match &self.root_paint_ref {
      ColorGlyphRoot::V0Range(_) => ColorGlyphFormat::ColrV0,
      ColorGlyphRoot::V1Paint(..) => ColorGlyphFormat::ColrV1,
    })
  }

  #[doc = " Returns the bounding box."]
  #[doc = ""]
  #[doc = " For COLRv1 glyphs, this is the clip box of the specified COLRv1 glyph,"]
  #[doc = " or `None` if clip boxes are not present or if there is none for the"]
  #[doc = " particular glyph."]
  #[doc = ""]
  #[doc = " Always returns `None` for COLRv0 glyphs because precomputed clip boxes"]
  #[doc = " are never available."]
  #[doc = ""]
  #[doc = " The `size` argument can optionally be used to scale the bounding box"]
  #[doc = " to a particular font size and `location` allows specifying a variation"]
  #[doc = " instance."]
  #[must_use]
  pub fn bounding_box(
    &self,
    location: impl Into<LocationRef<'a>>,
    size: Size,
  ) -> core::result::Result<Option<BoundingBox<f32>>, console_core_never::Never> {
    Ok(match &self.root_paint_ref {
      ColorGlyphRoot::V1Paint(_paint, _paint_id, glyph_id, upem) => {
        let Ok(instance) = instance::ColrInstance::new(self.colr.clone(), {
          let Ok(explicit_value) =
            <_ as ::core::convert::Into<crate::instance::LocationRef<'_>>>::into(location)
              .coords();
          explicit_value
        });
        let Ok(resolved_bounding_box) = get_clipbox_font_units(&instance, *glyph_id);
        resolved_bounding_box.map(|bounding_box| {
          let Ok(scale_factor) = size.linear_scale(match (*upem).clone() {
            Ok(value) => value,
            Err(_missing_units_per_em) => 0,
          });

          {
            let Ok(scaled) = bounding_box.scale(scale_factor);
            scaled
          }
        })
      }
      ColorGlyphRoot::V0Range(_) => None,
    })
  }

  #[doc = " Evaluates the paint graph at the specified location in variation space"]
  #[doc = " and emits the results to the given painter."]
  #[doc = ""]
  #[doc = ""]
  #[doc = " For a COLRv1 glyph, traverses the COLRv1 paint graph and invokes drawing callbacks on a"]
  #[doc = " specified [`ColorPainter`] trait object.  The traversal operates in font"]
  #[doc = " units and will call `ColorPainter` methods with font unit values. This"]
  #[doc = " means, if you want to draw a COLRv1 glyph at a particular font size, the"]
  #[doc = " canvas needs to have a transformation matrix applied so that it scales down"]
  #[doc = " the drawing operations to `font_size / upem`."]
  #[doc = ""]
  #[doc = " # Arguments"]
  #[doc = ""]
  #[doc = " * `glyph_id` the `GlyphId` to be drawn."]
  #[doc = " * `location` coordinates for specifying a variation instance. This can be empty."]
  #[doc = " * `painter` a client-provided [`ColorPainter`] implementation receiving drawing callbacks."]
  #[doc = ""]
  pub fn paint(
    &self,
    location: impl Into<LocationRef<'a>>,
    painter: &mut impl ColorPainter,
  ) -> Result<(), PaintError> {
    let Ok(instance) = instance::ColrInstance::new(self.colr.clone(), {
      let Ok(explicit_value) =
        <_ as ::core::convert::Into<crate::instance::LocationRef<'_>>>::into(location)
          .effective_coords();
      explicit_value
    });
    let mut resolved_stops = traversal::ColorStopVec::default();

    match &self.root_paint_ref {
      ColorGlyphRoot::V1Paint(paint, paint_id, glyph_id, _) => {
        let Ok(clipbox) = get_clipbox_font_units(&instance, *glyph_id);

        match clipbox {
          Some(rect) => {
            painter.push_clip_box(rect);
          }
          None => {}
        }

        let mut decycler = PaintDecycler::default();
        let mut cycle_guard = decycler.enter(*paint_id)?;
        let resolved = resolve_paint(&instance, paint)?;
        let mut walk = TraverseWalk {
          instance: &instance,
          painter,
          decycler: &mut cycle_guard,
          resolved_stops: &mut resolved_stops,
        };
        traverse_with_callbacks(&resolved, &mut walk)?;

        match crate::explicit_answers::Presence::from(clipbox.is_some()) {
          crate::explicit_answers::Presence::Present => {
            painter.pop_clip();
          }
          crate::explicit_answers::Presence::Absent => {}
        }

        Ok(())
      }
      ColorGlyphRoot::V0Range(range) => {
        traverse_v0_range(range, &instance, painter)?;
        Ok(())
      }
    }
  }
}

#[doc = " Collection of color glyphs."]
#[derive(Clone)]
pub struct ColorGlyphCollection<'a> {
  colr: Option<colr::Colr<'a>>,
  upem: Result<u16, ReadError>,
}

impl<'a> ColorGlyphCollection<'a> {
  #[doc = " Creates a new collection of paintable color glyphs for the given font."]
  #[must_use]
  pub fn new(font: &FontRef<'a>) -> core::result::Result<Self, console_core_never::Never> {
    let colr = match font.colr() {
      Ok(value) => Some(value),
      Err(_missing_colr_table) => None,
    };
    let upem = font.head().map(|h| {
      let Ok(value) = h.units_per_em();
      value
    });

    Ok(Self { colr, upem })
  }

  #[doc = " Returns the color glyph representation for the given glyph identifier,"]
  #[doc = " given a specific format."]
  #[must_use]
  pub fn get_with_format(
    &self,
    glyph_id: GlyphId,
    glyph_format: ColorGlyphFormat,
  ) -> core::result::Result<Option<ColorGlyph<'a>>, console_core_never::Never> {
    let colr = match self.colr.clone() {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };

    let root_paint_ref = match glyph_format {
      ColorGlyphFormat::ColrV0 => {
        let layer_range = match match match colr.v0_base_glyph(glyph_id) {
          ::core::result::Result::Ok(value_) => ::core::option::Option::Some(value_),
          ::core::result::Result::Err(_unreadable_font_data) => ::core::option::Option::None,
        } {
          Some(explicit_value) => explicit_value,
          None => return Ok(None),
        } {
          Some(explicit_value) => explicit_value,
          None => return Ok(None),
        };
        ColorGlyphRoot::V0Range(layer_range)
      }
      ColorGlyphFormat::ColrV1 => {
        let (paint, paint_id) = match match match colr.v1_base_glyph(glyph_id) {
          ::core::result::Result::Ok(value_) => ::core::option::Option::Some(value_),
          ::core::result::Result::Err(_unreadable_font_data) => ::core::option::Option::None,
        } {
          Some(explicit_value) => explicit_value,
          None => return Ok(None),
        } {
          Some(explicit_value) => explicit_value,
          None => return Ok(None),
        };
        ColorGlyphRoot::V1Paint(paint, paint_id, glyph_id, self.upem.clone())
      }
    };

    Ok(Some(ColorGlyph {
      colr,
      root_paint_ref,
    }))
  }

  #[doc = " Returns a color glyph representation for the given glyph identifier if"]
  #[doc = " available, preferring a COLRv1 representation over a COLRv0"]
  #[doc = " representation."]
  #[must_use]
  pub fn get(
    &self,
    glyph_id: GlyphId,
  ) -> core::result::Result<Option<ColorGlyph<'a>>, console_core_never::Never> {
    Ok(
      ({
        let Ok(explicit_value) = self.get_with_format(glyph_id, ColorGlyphFormat::ColrV1);
        explicit_value
      })
      .or_else(|| {
        let Ok(explicit_value) = self.get_with_format(glyph_id, ColorGlyphFormat::ColrV0);
        explicit_value
      }),
    )
  }
}

#[doc = " A single color palette."]
pub struct ColorPalette<'a> {
  cpal: cpal::Cpal<'a>,
  #[doc = " Preparsed subarray of color records for just this palette."]
  sub_array: &'a [ColorRecord],
  #[doc = " This palette's index in the CPAL table."]
  index: u16,
}

fn palette_types_array<'a>(
  cpal: &cpal::Cpal<'a>,
) -> core::result::Result<Option<&'a [BigEndian<cpal::PaletteType>]>, console_core_never::Never> {
  Ok(match cpal.palette_types_array() {
    Ok(types) => types,
    Err(_unreadable_font_data) => None,
  })
}

fn palette_labels_array<'a>(
  cpal: &cpal::Cpal<'a>,
) -> core::result::Result<Option<&'a [BigEndian<NameId>]>, console_core_never::Never> {
  Ok(match cpal.palette_labels_array() {
    Ok(labels) => labels,
    Err(_unreadable_font_data) => None,
  })
}

fn usable_palette_label(name_id: NameId) -> Result<Option<NameId>, console_core_never::Never> {
  let Ok(value) = name_id.to_u16();

  Ok(match value {
    0xFFFF => None,
    _ => Some(name_id),
  })
}

impl ColorPalette<'_> {
  #[doc = " Returns the colors contained within this palette."]
  #[must_use]
  pub fn colors(&self) -> core::result::Result<&[ColorRecord], console_core_never::Never> {
    Ok(self.sub_array)
  }

  #[doc = " Returns this palette's type flags (currently, whether this palette is appropriate for use on"]
  #[doc = " a light and/or dark background). This may not always be present."]
  #[must_use]
  pub fn palette_type(
    &self,
  ) -> core::result::Result<Option<cpal::PaletteType>, console_core_never::Never> {
    let Ok(types) = palette_types_array(&self.cpal);
    let types_2 = match types {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };

    Ok(
      types_2
        .get({
          let Ok(position) = console_core_number_conversion::index({
            let Ok(converted_position) =
              ::console_core_number_conversion::index::<::core::primitive::u16>(self.index);
            converted_position
          });
          position
        })
        .map(|p| {
          let Ok(value) = p.get();
          value
        }),
    )
  }

  #[doc = " Returns this palette's label/name, if present."]
  #[must_use]
  pub fn label(&self) -> core::result::Result<Option<NameId>, console_core_never::Never> {
    let Ok(labels) = palette_labels_array(&self.cpal);
    let labels_2 = match labels {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };
    let label = match labels_2.get({
      let Ok(position) = console_core_number_conversion::index({
        let Ok(converted_position) =
          ::console_core_number_conversion::index::<::core::primitive::u16>(self.index);
        converted_position
      });
      position
    }) {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };
    let Ok(name_id) = label.get();

    usable_palette_label(name_id)
  }

  #[doc = " Returns this palette's index in the CPAL table."]
  #[must_use]
  pub fn index(&self) -> core::result::Result<u16, console_core_never::Never> {
    Ok(self.index)
  }
}

#[doc = " Collection of color palettes for color glyphs."]
pub struct ColorPalettes<'a> {
  cpal: Option<cpal::Cpal<'a>>,
}

impl<'a> ColorPalettes<'a> {
  #[doc = " Creates a new collection of color palettes for the given font."]
  #[must_use]
  pub fn new(font: &FontRef<'a>) -> core::result::Result<Self, console_core_never::Never> {
    Ok(Self {
      cpal: match font.cpal() {
        Ok(value) => Some(value),
        Err(_missing_cpal_table) => None,
      },
    })
  }

  #[doc = " Returns the total number of palettes in this collection (0 if this collection's font has no"]
  #[doc = " CPAL table)."]
  #[must_use]
  #[expect(
    clippy::len_without_is_empty,
    reason = "is_empty returns the named Emptiness outcome"
  )]
  pub fn len(&self) -> core::result::Result<u16, console_core_never::Never> {
    Ok(self.cpal.as_ref().map_or(0, |cpal| {
      let Ok(num_palettes) = cpal.num_palettes();

      num_palettes
    }))
  }

  #[doc = " Returns true if the collection is empty."]
  #[must_use]
  pub fn is_empty(
    &self,
  ) -> core::result::Result<crate::explicit_answers::Emptiness, console_core_never::Never> {
    Ok(crate::explicit_answers::Emptiness::from(
      ({
        let Ok(explicit_value) = self.len();
        explicit_value
      }) == 0,
    ))
  }

  #[doc = " Returns the color palette at the given index. The palette at index 0 is the default palette."]
  #[must_use]
  pub fn get(
    &self,
    index: u16,
  ) -> core::result::Result<Option<ColorPalette<'_>>, console_core_never::Never> {
    let cpal = match self.cpal.clone() {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };

    let Ok(color_record_indices) = cpal.color_record_indices();
    let start_index: &BigEndian<u16> = match color_record_indices.get({
      let Ok(position) = console_core_number_conversion::index({
        let Ok(converted_position) =
          ::console_core_number_conversion::index::<::core::primitive::u16>(index);
        converted_position
      });
      position
    }) {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };
    let ::core::result::Result::Ok(start_index_2) =
      ::console_core_number_conversion::index::<::core::primitive::u16>({
        let Ok(value) = start_index.get();
        value
      });
    let Ok(cpal_num_palette_entries) = cpal.num_palette_entries();
    let ::core::result::Result::Ok(num_palette_entries) =
      ::console_core_number_conversion::index::<::core::primitive::u16>(cpal_num_palette_entries);

    let color_records_array = match match match cpal.color_records_array() {
      ::core::result::Result::Ok(value_) => ::core::option::Option::Some(value_),
      ::core::result::Result::Err(_unreadable_font_data) => ::core::option::Option::None,
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };
    let sub_array = match color_records_array
      .get(start_index_2..start_index_2.wrapping_add(num_palette_entries))
    {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };

    Ok(Some(ColorPalette {
      cpal,
      sub_array,
      index,
    }))
  }

  #[doc = " Returns the label/name for a given color, if present (labels are per-color, but shared"]
  #[doc = " across all palettes)."]
  #[must_use]
  pub fn color_label(
    &self,
    color_index: u16,
  ) -> core::result::Result<Option<NameId>, console_core_never::Never> {
    let name_id = {
      let checked_value = match self.cpal.as_ref() {
        Some(explicit_value) => explicit_value,
        None => return Ok(None),
      };
      let Ok(value) = (match (match match match checked_value.palette_entry_labels_array() {
        Ok(value) => Some(value),
        Err(_missing_palette_labels) => None,
      } {
        Some(explicit_value) => explicit_value,
        None => return Ok(None),
      } {
        Some(explicit_value) => explicit_value,
        None => return Ok(None),
      })
      .get({
        let Ok(position) = console_core_number_conversion::index({
          let Ok(converted_position) =
            ::console_core_number_conversion::index::<::core::primitive::u16>(color_index);
          converted_position
        });
        position
      }) {
        Some(explicit_value) => explicit_value,
        None => return Ok(None),
      })
      .get();
      value
    };

    Ok(Some(name_id).reject(|name_id_2| {
      ({
        let Ok(value) = name_id_2.to_u16();
        value
      }) == 0xFFFF
    }))
  }
}

#[cfg(test)]
mod tests {

  use crate::{
    MetadataProvider,
    color::traversal_tests::test_glyph_defs::PAINTCOLRGLYPH_CYCLE,
    prelude::{LocationRef, Size},
  };

  use console_core_font_reading::tables::cpal;
  use console_core_font_reading::{FontRef, types::BoundingBox};

  use super::{Brush, ColorPainter, CompositeMode, GlyphId, Transform};
  use crate::color::traversal_tests::test_glyph_defs::{COLORED_CIRCLES_V0, COLORED_CIRCLES_V1};

  #[test]
  fn has_colrv1_glyph_test() -> ::core::result::Result<(), console_core_font_reading::ReadError> {
    let colr_font = console_core_font_fixtures::COLRV0V1_VARIABLE;
    let font = FontRef::new(colr_font)?;
    let get_colrv1_glyph = |codepoint: &[char]| {
      ({
        let Ok(explicit_value) = font.charmap().map(*match codepoint.first() {
          Some(item) => item,
          None => return None,
        });
        explicit_value
      })
      .and_then(|glyph_id| {
        let Ok(explicit_value) = font
          .color_glyphs()
          .get_with_format(glyph_id, crate::color::ColorGlyphFormat::ColrV1);
        explicit_value
      })
    };

    assert!(get_colrv1_glyph(COLORED_CIRCLES_V0).is_none());
    assert!(get_colrv1_glyph(COLORED_CIRCLES_V1).is_some());
    ::core::result::Result::Ok(())
  }

  struct DummyColorPainter {}

  impl DummyColorPainter {
    #[must_use]
    pub fn new() -> core::result::Result<Self, console_core_never::Never> {
      Ok(Self {})
    }
  }

  impl Default for DummyColorPainter {
    fn default() -> Self {
      let Ok(explicit_value) = Self::new();
      explicit_value
    }
  }

  impl ColorPainter for DummyColorPainter {
    fn push_transform(&mut self, _transform: Transform) {}

    fn pop_transform(&mut self) {}

    fn push_clip_glyph(&mut self, _glyph: GlyphId) {}

    fn push_clip_box(&mut self, _clip_box: BoundingBox<f32>) {}

    fn pop_clip(&mut self) {}

    fn fill(&mut self, _brush: Brush) {}

    fn push_layer(&mut self, _composite_mode: CompositeMode) {}

    fn pop_layer(&mut self) -> core::result::Result<(), console_core_never::Never> {
      {};

      Ok(())
    }
  }

  #[test]
  fn paintcolrglyph_cycle_test() -> ::core::result::Result<(), &'static str> {
    let colr_font = console_core_font_fixtures::COLRV0V1_VARIABLE;
    let font =
      FontRef::new(colr_font).map_err(|_unreadable_fixture| "could not read glyph fixture")?;
    let cycle_glyph_id = match font.charmap().map(*match PAINTCOLRGLYPH_CYCLE.first() {
      Some(item) => item,
      None => return Err("missing cycle test glyph"),
    }) {
      Ok(::core::option::Option::Some(read_value)) => read_value,
      Ok(::core::option::Option::None) => {
        return ::core::result::Result::Err(::core::concat!(
          ::core::file!(),
          ":",
          ::core::line!(),
          ": expected Some, found None"
        ));
      }
    };
    let Ok(colrv1_glyph) = font
      .color_glyphs()
      .get_with_format(cycle_glyph_id, crate::color::ColorGlyphFormat::ColrV1);

    assert!(colrv1_glyph.is_some());
    let Ok(mut color_painter) = DummyColorPainter::new();

    let result = match colrv1_glyph {
      ::core::option::Option::Some(read_value) => read_value,
      ::core::option::Option::None => {
        return ::core::result::Result::Err(::core::concat!(
          ::core::file!(),
          ":",
          ::core::line!(),
          ": expected Some, found None"
        ));
      }
    }
    .paint(LocationRef::default(), &mut color_painter);

    assert!(matches!(
      result,
      Err(crate::color::PaintError::PaintCycleDetected)
    ));
    ::core::result::Result::Ok(())
  }

  #[test]
  fn no_cliplist_test() -> ::core::result::Result<(), console_core_font_reading::ReadError> {
    let colr_font = console_core_font_fixtures::COLRV1_NO_CLIPLIST;
    let font = FontRef::new(colr_font)?;
    let Ok(cycle_glyph_id) = GlyphId::new(1);
    let Ok(colrv1_glyph) = font
      .color_glyphs()
      .get_with_format(cycle_glyph_id, crate::color::ColorGlyphFormat::ColrV1);

    assert!(colrv1_glyph.is_some());
    let Ok(mut color_painter) = DummyColorPainter::new();

    let color_glyph = colrv1_glyph.ok_or(console_core_font_reading::ReadError::MalformedData(
      "missing glyph fixture data",
    ))?;
    let result = color_glyph.paint(LocationRef::default(), &mut color_painter);
    assert!(matches!(result, Ok(())));
    ::core::result::Result::Ok(())
  }

  #[test]
  fn colrv0_no_bbox_test() -> ::core::result::Result<(), console_core_font_reading::ReadError> {
    let colr_font = console_core_font_fixtures::COLRV0V1;
    let font = FontRef::new(colr_font)?;
    let Ok(colrv0_glyph_id) = GlyphId::new(168);
    let colrv0_glyph = ({
      let Ok(explicit_value) = font
        .color_glyphs()
        .get_with_format(colrv0_glyph_id, super::ColorGlyphFormat::ColrV0);
      explicit_value
    })
    .ok_or(console_core_font_reading::ReadError::MalformedData(
      "missing glyph fixture data",
    ))?;
    assert!(
      ({
        let Ok(explicit_value) = colrv0_glyph.bounding_box(LocationRef::default(), {
          let Ok(explicit_value) = Size::unscaled();
          explicit_value
        });
        explicit_value
      })
      .is_none()
    );
    ::core::result::Result::Ok(())
  }

  #[test]
  fn cpal_test() -> ::core::result::Result<(), &'static str> {
    use crate::color::ColorRecord;
    let cpal_font = console_core_font_fixtures::COLRV0V1;
    let font =
      FontRef::new(cpal_font).map_err(|_unreadable_fixture| "could not read glyph fixture")?;
    let palettes = font.color_palettes();
    let Ok(count) = palettes.len();
    assert_eq!(count, 3);

    let Ok(first) = palettes.get(0);
    let first_palette = first.ok_or("missing first palette")?;
    let Ok(colors) = first_palette.colors();
    assert_eq!(colors.len(), 14);
    assert_eq!(colors.get(14), None);

    let Ok(empty) = cpal::PaletteType::empty();

    let cases = [
      (0, [0, 0, 255], empty),
      (
        1,
        [74, 41, 42],
        cpal::PaletteType::USABLE_WITH_DARK_BACKGROUND,
      ),
      (
        2,
        [24, 113, 252],
        cpal::PaletteType::USABLE_WITH_LIGHT_BACKGROUND,
      ),
    ];
    for (index, [blue, green, red], expected_type) in cases {
      let Ok(found) = palettes.get(index);
      let palette = found.ok_or("missing color palette")?;
      let Ok(records) = palette.colors();
      let Ok(kind) = palette.palette_type();
      assert_eq!(
        records.first(),
        Some(&ColorRecord {
          blue,
          green,
          red,
          alpha: 255
        })
      );
      assert_eq!(kind, Some(expected_type));
    }

    let Ok(past_end) = palettes.get(3);
    assert!(past_end.is_none());
    ::core::result::Result::Ok(())
  }
}
