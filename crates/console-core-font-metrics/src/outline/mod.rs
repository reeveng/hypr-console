//! Loading, scaling and hinting of glyph outlines.
//!
//! This module provides support for retrieving (optionally scaled and hinted)
//! glyph outlines in the form of vector paths.
//!
//! # Drawing a glyph
//!
//! Generating SVG [path commands](https://developer.mozilla.org/en-US/docs/Web/SVG/Attribute/d#path_commands)
//! for a character (this assumes a local variable `font` of type [`FontRef`]):
//!
//! ```rust
//! use console_core_font_metrics::{
//!     instance::{LocationRef, Size},
//!     outline::{DrawSettings, OutlinePen},
//!     FontRef, MetadataProvider,
//! };
//!
//! # fn wrapper(font: FontRef) {
//! // First, grab the set of outline glyphs from the font.
//! let outlines = font.outline_glyphs();
//!
//! // Find the glyph identifier for our character.
//! let Ok(glyph_id) = font.charmap().map('Q');
//!
//! // Grab the outline glyph.
//! let Ok(glyph) = outlines.get(glyph_id.expect("No Q in this font"));
//! let glyph = glyph.expect("No outline for Q");
//!
//! // Define how we want the glyph to be drawn. This creates
//! // settings for an instance without hinting at a size of
//! // 16px with no variations applied.
//! let Ok(size) = Size::new(16.0);
//! let Ok(settings) = DrawSettings::unhinted(size, LocationRef::default());
//!
//! // Alternatively, we can apply variations like so:
//! let Ok(var_location) = font.axes().location([("wght", 650.0), ("wdth", 100.0)]);
//! let Ok(settings) = DrawSettings::unhinted(size, &var_location);
//!
//! // At this point, we need a "sink" to receive the resulting path. This
//! // is done by creating an implementation of the OutlinePen trait.
//!
//! // Let's make one that generates SVG path data.
//! #[derive(Default)]
//! struct SvgPath(String);
//!
//! // Implement the OutlinePen trait for this type. This emits the appropriate
//! // SVG path commands for each element type.
//! impl OutlinePen for SvgPath {
//!     fn move_to(&mut self, x: f32, y: f32) {
//!         self.0.push_str(&format!("M{x:.1},{y:.1} "));
//!     }
//!
//!     fn line_to(&mut self, x: f32, y: f32) {
//!         self.0.push_str(&format!("L{x:.1},{y:.1} "));
//!     }
//!
//!     fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
//!         self.0
//!             .push_str(&format!("Q{cx0:.1},{cy0:.1} {x:.1},{y:.1} "));
//!     }
//!
//!     fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
//!         self.0.push_str(&format!(
//!             "C{cx0:.1},{cy0:.1} {cx1:.1},{cy1:.1} {x:.1},{y:.1} "
//!         ));
//!     }
//!
//!     fn close(&mut self) {
//!         self.0.push_str("Z ");
//!     }
//! }
//! // Now, construct an instance of our pen.
//! let mut svg_path = SvgPath::default();
//!
//! // And draw the glyph!
//! glyph.draw(settings, &mut svg_path).unwrap();
//!
//! // See what we've drawn.
//! println!("{}", svg_path.0);
//! # }
//! ```

pub mod autohint;
mod cff;
mod glyf;
mod hint;
mod hint_reliant;
mod memory;
mod metrics;
mod path;
mod unscaled;
mod varc;

#[cfg(test)]
mod testing;

pub mod error;
pub mod pen;

pub use autohint::GlyphStyles;
use console_core_font_reading::FontRef;
pub use hint::{
  Engine, HintingInstance, HintingMode, HintingOptions, LcdLayout, LinearMetrics, SmoothMode,
  SymmetricRendering, Target,
};
use metrics::GlyphHMetrics;
#[doc(inline)]
pub use {error::DrawError, pen::OutlinePen};

use self::glyf::{FreeTypeScaler, HarfBuzzScaler};
use super::{
  GLYF_COMPOSITE_RECURSION_LIMIT,
  instance::{LocationRef, NormalizedCoord, Size},
};
use console_core_font_reading::{TableProvider, types::GlyphId};
use core::fmt::Debug;
use pen::PathStyle;

#[doc = " Source format for an outline glyph."]
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum OutlineGlyphFormat {
  #[doc = " TrueType outlines sourced from the `glyf` table."]
  Glyf,
  #[doc = " PostScript outlines sourced from the `CFF` table."]
  Cff,
  #[doc = " PostScript outlines sourced from the `CFF2` table."]
  Cff2,
  #[doc = " Variable composites sourced from the `VARC` table."]
  Varc,
}

#[doc = " Specifies the hinting strategy for memory size calculations."]
#[derive(Copy, Clone, PartialEq, Eq, Default, Debug)]
pub enum Hinting {
  #[doc = " Hinting is disabled."]
  #[default]
  None,
  #[doc = " Application of hints that are embedded in the font."]
  #[doc = ""]
  #[doc = " For TrueType, these are bytecode instructions associated with each"]
  #[doc = " glyph outline. For PostScript (CFF/CFF2), these are stem hints"]
  #[doc = " encoded in the character string."]
  Embedded,
}

#[doc = " Information and adjusted metrics generated while drawing an outline glyph."]
#[doc = ""]
#[doc = " When applying hints to a TrueType glyph, the outline may be adjusted in"]
#[doc = " the horizontal direction, affecting the left side bearing and advance width"]
#[doc = " of the glyph. This captures those metrics."]
#[derive(Copy, Clone, Default, Debug)]
#[cfg_attr(
  dylint_lib = "explicit048_no_unreal_state",
  expect(
    explicit048_no_unreal_state,
    reason = "Overlaps describe the outline while either horizontal metric may be supplied independently"
  )
)]
pub struct AdjustedMetrics {
  #[doc = " True if the underlying glyph contains flags indicating the"]
  #[doc = " presence of overlapping contours or components."]
  pub has_overlaps: bool,
  #[doc = " If present, an adjusted left side bearing value generated by the"]
  #[doc = " scaler."]
  #[doc = ""]
  #[doc = " This is equivalent to the `horiBearingX` value in"]
  #[doc = " [`FT_Glyph_Metrics`](https://freetype.org/freetype2/docs/reference/ft2-glyph_retrieval.html#ft_glyph_metrics)."]
  pub lsb: Option<f32>,
  #[doc = " If present, an adjusted advance width value generated by the"]
  #[doc = " scaler."]
  #[doc = ""]
  #[doc = " Note that, like FreeType, this value is always rounded when hinting"]
  #[doc = " is requested even if the font does not contain any hinting"]
  #[doc = " instructions. This might be relevant for CFF where the hinter never"]
  #[doc = " adjusts outlines in the horizontal direction, in which case,"]
  #[doc = " using the linear advance width from [`GlyphMetrics`](crate::metrics::GlyphMetrics)"]
  #[doc = " may be desirable."]
  #[doc = ""]
  #[doc = " This is equivalent to the `advance.x` value in"]
  #[doc = " [`FT_GlyphSlotRec`](https://freetype.org/freetype2/docs/reference/ft2-glyph_retrieval.html#ft_glyphslotrec)."]
  pub advance_width: Option<f32>,
}

#[doc = " Options that define how a [glyph](OutlineGlyph) is drawn to a"]
#[doc = " [pen](OutlinePen)."]
pub struct DrawSettings<'a> {
  instance: DrawInstance<'a>,
  memory: Option<&'a mut [u8]>,
  path_style: PathStyle,
}

impl<'a> DrawSettings<'a> {
  #[doc = " Creates settings for an unhinted draw operation with the given size and"]
  #[doc = " location in variation space."]
  #[must_use]
  pub fn unhinted(
    size: Size,
    location: impl Into<LocationRef<'a>>,
  ) -> core::result::Result<Self, console_core_never::Never> {
    Ok(Self {
      instance: DrawInstance::Unhinted(
        size,
        <_ as ::core::convert::Into<crate::instance::LocationRef<'_>>>::into(location),
      ),
      memory: None,
      path_style: PathStyle::default(),
    })
  }

  #[doc = " Creates settings for a hinted draw operation using hinting data"]
  #[doc = " contained in the font."]
  #[doc = ""]
  #[doc = " If `is_pedantic` is true then any error that occurs during hinting will"]
  #[doc = " cause drawing to fail. This is equivalent to the `FT_LOAD_PEDANTIC` flag"]
  #[doc = " in FreeType."]
  #[doc = ""]
  #[doc = " The font size, location in variation space and hinting mode are"]
  #[doc = " defined by the current configuration of the given hinting instance."]
  #[must_use]
  pub fn hinted(
    instance: &'a HintingInstance,
    hint_validation: crate::explicit_answers::HintValidation,
  ) -> core::result::Result<Self, console_core_never::Never> {
    let is_pedantic = matches!(
      hint_validation,
      crate::explicit_answers::HintValidation::Pedantic
    );

    Ok(Self {
      instance: DrawInstance::Hinted {
        instance,
        is_pedantic,
      },
      memory: None,
      path_style: PathStyle::default(),
    })
  }

  #[doc = " Builder method to associate a user memory buffer to be used for"]
  #[doc = " temporary allocations during drawing."]
  #[doc = ""]
  #[doc = " The required size of this buffer can be computed using the"]
  #[doc = " [`OutlineGlyph::draw_memory_size`] method."]
  #[doc = ""]
  #[doc = " If not provided, any necessary memory will be allocated internally."]
  #[must_use]
  pub fn with_memory(
    mut self,
    memory: Option<&'a mut [u8]>,
  ) -> core::result::Result<Self, console_core_never::Never> {
    self.memory = memory;

    Ok(self)
  }

  #[doc = " Builder method to control nuances of [`glyf`](https://learn.microsoft.com/en-us/typography/opentype/spec/glyf) pointstream interpretation."]
  #[doc = ""]
  #[doc = " Meant for use when trying to match legacy code behavior in Rust."]
  #[must_use]
  pub fn with_path_style(
    mut self,
    path_style: PathStyle,
  ) -> core::result::Result<Self, console_core_never::Never> {
    self.path_style = path_style;

    Ok(self)
  }
}

enum DrawInstance<'a> {
  Unhinted(Size, LocationRef<'a>),
  Hinted {
    instance: &'a HintingInstance,
    is_pedantic: bool,
  },
}

impl<'a, L> From<(Size, L)> for DrawSettings<'a>
where
  L: Into<LocationRef<'a>>,
{
  fn from(value: (Size, L)) -> Self {
    let Ok(explicit_value) =
      DrawSettings::unhinted(value.0, <L as Into<LocationRef<'a>>>::into(value.1));
    explicit_value
  }
}

impl From<Size> for DrawSettings<'_> {
  fn from(value: Size) -> Self {
    let Ok(explicit_value) = DrawSettings::unhinted(value, LocationRef::default());
    explicit_value
  }
}

impl<'a> From<&'a HintingInstance> for DrawSettings<'a> {
  fn from(value: &'a HintingInstance) -> Self {
    let Ok(explicit_value) =
      DrawSettings::hinted(value, crate::explicit_answers::HintValidation::Lenient);
    explicit_value
  }
}

#[doc = " A scalable glyph outline."]
#[doc = ""]
#[doc = " This can be sourced from the [`glyf`](https://learn.microsoft.com/en-us/typography/opentype/spec/glyf),"]
#[doc = " [`CFF`](https://learn.microsoft.com/en-us/typography/opentype/spec/cff) or"]
#[doc = " [`CFF2`](https://learn.microsoft.com/en-us/typography/opentype/spec/cff2)"]
#[doc = " tables. Use the [`format`](OutlineGlyph::format) method to determine which"]
#[doc = " was chosen for this glyph."]
#[derive(Clone)]
pub struct OutlineGlyph<'a> {
  kind: OutlineKind<'a>,
}

impl<'a> OutlineGlyph<'a> {
  #[doc = " Returns the underlying source format for this outline."]
  #[must_use]
  pub fn format(&self) -> core::result::Result<OutlineGlyphFormat, console_core_never::Never> {
    Ok(match &self.kind {
      OutlineKind::Glyf(..) => OutlineGlyphFormat::Glyf,
      OutlineKind::Cff(cff, ..) => {
        let Ok(is_cff2) = cff.is_cff2();

        match is_cff2 {
          crate::explicit_answers::Cff2Class::Cff2 => OutlineGlyphFormat::Cff2,
          crate::explicit_answers::Cff2Class::Other => OutlineGlyphFormat::Cff,
        }
      }
      OutlineKind::Varc(..) => OutlineGlyphFormat::Varc,
    })
  }

  #[doc = " Returns the glyph identifier for this outline."]
  #[must_use]
  pub fn glyph_id(&self) -> core::result::Result<GlyphId, console_core_never::Never> {
    Ok(match &self.kind {
      OutlineKind::Glyf(_, glyph) => glyph.glyph_id,
      OutlineKind::Cff(_, gid, _) => *gid,
      OutlineKind::Varc(_, outline) => outline.glyph_id,
    })
  }

  #[doc = " Returns a value indicating if the outline may contain overlapping"]
  #[doc = " contours or components."]
  #[doc = ""]
  #[doc = " For CFF outlines, returns `None` since this information is unavailable."]
  #[must_use]
  pub fn has_overlaps(
    &self,
  ) -> core::result::Result<Option<crate::explicit_answers::Overlap>, console_core_never::Never>
  {
    Ok(match &self.kind {
      OutlineKind::Glyf(_, outline) => {
        Some(crate::explicit_answers::Overlap::from(outline.has_overlaps))
      }
      OutlineKind::Cff(..) | OutlineKind::Varc(..) => None,
    })
  }

  #[doc = " Returns a value indicating whether the outline has hinting"]
  #[doc = " instructions."]
  #[doc = ""]
  #[doc = " For CFF outlines, returns `None` since this is unknown prior"]
  #[doc = " to loading the outline."]
  #[must_use]
  pub fn has_hinting(
    &self,
  ) -> core::result::Result<Option<crate::explicit_answers::HintBit>, console_core_never::Never>
  {
    Ok(match &self.kind {
      OutlineKind::Glyf(_, outline) => {
        Some(crate::explicit_answers::HintBit::from(outline.has_hinting))
      }
      OutlineKind::Varc(..) => Some(crate::explicit_answers::HintBit::Clear),
      OutlineKind::Cff(..) => None,
    })
  }

  #[doc = " Returns the size (in bytes) of the temporary memory required to draw"]
  #[doc = " this outline."]
  #[doc = ""]
  #[doc = " This is used to compute the size of the memory buffer required for the"]
  #[doc = " [`DrawSettings::with_memory`] method."]
  #[doc = ""]
  #[doc = " The `hinting` parameter determines which hinting method, if any, will"]
  #[doc = " be used for drawing which has an effect on memory requirements."]
  #[doc = ""]
  #[doc = " The appropriate hinting types are as follows:"]
  #[doc = ""]
  #[doc = " | For draw settings                  | Use hinting           |"]
  #[doc = " |------------------------------------|-----------------------|"]
  #[doc = " | [`DrawSettings::unhinted`]         | [`Hinting::None`]     |"]
  #[doc = " | [`DrawSettings::hinted`]           | [`Hinting::Embedded`] |"]
  #[must_use]
  pub fn draw_memory_size(
    &self,
    hinting: Hinting,
  ) -> core::result::Result<
    ::console_core_application_programming_interface_compatibility::NativeSize,
    console_core_never::Never,
  > {
    Ok(match &self.kind {
      OutlineKind::Glyf(_, outline) => {
        let Ok(length) = outline.required_buffer_size(hinting);
        let Ok(size) = console_core_number_conversion::index(length);
        size
      }
      OutlineKind::Varc(_, outline) => {
        let Ok(length) = outline.required_buffer_size();
        let Ok(size) = console_core_number_conversion::index(length);
        size
      }
      OutlineKind::Cff(..) => 0,
    })
  }

  #[doc = " Draws the outline glyph with the given settings and emits the resulting"]
  #[doc = " path commands to the specified pen."]
  pub fn draw<'s>(
    &self,
    settings: impl Into<DrawSettings<'a>>,
    pen: &mut impl OutlinePen,
  ) -> Result<AdjustedMetrics, DrawError> {
    let draw_settings: DrawSettings<'a> =
      <_ as ::core::convert::Into<crate::outline::DrawSettings<'_>>>::into(settings);

    match (draw_settings.instance, draw_settings.path_style) {
      (DrawInstance::Unhinted(size, location), PathStyle::FreeType) => self.draw_unhinted(
        size,
        location,
        draw_settings.memory,
        draw_settings.path_style,
        pen,
      ),
      (DrawInstance::Unhinted(size, location), PathStyle::HarfBuzz) => self.draw_unhinted(
        size,
        location,
        draw_settings.memory,
        draw_settings.path_style,
        pen,
      ),
      (
        DrawInstance::Hinted {
          instance: hinting_instance,
          is_pedantic,
        },
        PathStyle::FreeType,
      ) => {
        let Ok(is_enabled) = hinting_instance.is_enabled();

        match is_enabled {
          crate::explicit_answers::Switch::Enabled => hinting_instance.draw(
            self,
            draw_settings.memory,
            draw_settings.path_style,
            pen,
            crate::explicit_answers::HintValidation::from(is_pedantic),
          ),
          crate::explicit_answers::Switch::Disabled => {
            let Ok(hinting_instance_size) = hinting_instance.size();
            let mut metrics = self.draw_unhinted(
              hinting_instance_size,
              {
                let Ok(explicit_value) = hinting_instance.location();
                explicit_value
              },
              draw_settings.memory,
              draw_settings.path_style,
              pen,
            )?;

            let Ok(()) = metrics.round_advance();

            Ok(metrics)
          }
        }
      }
      (DrawInstance::Hinted { .. }, PathStyle::HarfBuzz) => {
        Err(DrawError::HarfBuzzHintingUnsupported)
      }
    }
  }

  fn draw_unhinted(
    &self,
    size: Size,
    location: impl Into<LocationRef<'a>>,
    user_memory: Option<&mut [u8]>,
    path_style: PathStyle,
    pen: &mut impl OutlinePen,
  ) -> Result<AdjustedMetrics, DrawError> {
    let Ok(coords) =
      <_ as ::core::convert::Into<crate::instance::LocationRef<'_>>>::into(location)
        .effective_coords();

    match &self.kind {
      OutlineKind::Glyf(..) | OutlineKind::Cff(..) => {
        self.draw_base(size, coords, user_memory, path_style, pen)
      }
      OutlineKind::Varc(varc, outline) => {
        let Ok(explicit_value) =
          with_temporary_memory(self, Hinting::None, user_memory, pen, |buf, pen_3| {
            varc.draw(crate::outline::varc::VarcDraw {
              outline,
              buf,
              size,
              coords,
              path_style,
              pen: pen_3,
            })?;
            Ok(AdjustedMetrics::default())
          });
        explicit_value
      }
    }
  }

  fn draw_base(
    &self,
    size: Size,
    coords: &[console_core_font_reading::types::F2Dot14],
    user_memory: Option<&mut [u8]>,
    path_style: PathStyle,
    pen: &mut impl OutlinePen,
  ) -> Result<AdjustedMetrics, DrawError> {
    let Ok(ppem) = size.ppem();

    match &self.kind {
      OutlineKind::Glyf(glyf, outline) => {
        let Ok(explicit_value) =
          with_temporary_memory(self, Hinting::None, user_memory, pen, |buf, pen_2| {
            let (lsb, advance_width) = match path_style {
              PathStyle::FreeType => {
                let unhinted = FreeTypeScaler::unhinted(glyf, outline, buf, ppem, coords)?;
                let scaled_outline = unhinted.scale(&outline.glyph, outline.glyph_id)?;
                scaled_outline.to_path(path_style, pen_2)?;
                (
                  ({
                    let Ok(value) = ({
                      let Ok(explicit_value) = scaled_outline.adjusted_lsb();
                      explicit_value
                    })
                    .to_f32();
                    value
                  }),
                  ({
                    let Ok(value) = ({
                      let Ok(explicit_value) = scaled_outline.adjusted_advance_width();
                      explicit_value
                    })
                    .to_f32();
                    value
                  }),
                )
              }
              PathStyle::HarfBuzz => {
                let unhinted = HarfBuzzScaler::unhinted(glyf, outline, buf, ppem, coords)?;
                let scaled_outline = unhinted.scale(&outline.glyph, outline.glyph_id)?;
                scaled_outline.to_path(path_style, pen_2)?;
                (
                  ({
                    let Ok(explicit_value) = scaled_outline.adjusted_lsb();
                    explicit_value
                  }),
                  ({
                    let Ok(explicit_value) = scaled_outline.adjusted_advance_width();
                    explicit_value
                  }),
                )
              }
            };

            Ok(AdjustedMetrics {
              has_overlaps: outline.has_overlaps,
              lsb: Some(lsb),
              advance_width: Some(advance_width),
            })
          });
        explicit_value
      }
      OutlineKind::Cff(cff, glyph_id, subfont_ix) => {
        let subfont = cff.subfont(*subfont_ix, ppem, coords)?;
        let advance_width = cff.draw(
          &subfont,
          *glyph_id,
          coords,
          crate::explicit_answers::OutlineHinting::Unhinted,
          pen,
        )?;
        Ok(AdjustedMetrics {
          has_overlaps: false,
          lsb: None,
          advance_width,
        })
      }
      OutlineKind::Varc(..) => Err(DrawError::Read(
        console_core_font_reading::ReadError::MalformedData("VARC cannot be a base outline"),
      )),
    }
  }

  #[doc = " Internal drawing API for autohinting that offers unified compact"]
  #[doc = " storage for unscaled outlines."]
  fn draw_unscaled(
    &self,
    location: impl Into<LocationRef<'a>>,
    user_memory: Option<&mut [u8]>,
    sink: &mut impl unscaled::UnscaledOutlineSink,
  ) -> Result<i32, DrawError> {
    let Ok(coords) =
      <_ as ::core::convert::Into<crate::instance::LocationRef<'_>>>::into(location)
        .effective_coords();
    let ppem = None;

    match &self.kind {
      OutlineKind::Glyf(glyf, outline) => {
        let Ok(explicit_value) =
          with_temporary_memory(self, Hinting::None, user_memory, sink, |buf, sink_2| {
            let unhinted = FreeTypeScaler::unhinted(glyf, outline, buf, ppem, coords)?;
            let outline_2 = unhinted.scale(&outline.glyph, outline.glyph_id)?;
            let Ok(fixed_index) =
              console_core_number_conversion::fixed_index(outline_2.points.len());
            sink_2.try_reserve(fixed_index)?;
            let mut contour_start = 0;

            for contour_end in outline_2.contours.iter().map(|contour| {
              let Ok(migrated_value) =
                console_core_number_conversion::wrapped::<_, u64>(*contour);
              migrated_value
            }) {
              let Ok(range) =
                console_core_number_conversion::indices_inclusive(contour_start..=contour_end);

              match outline_2.points.get(range.clone()) {
                Some(points) => {
                  let flags = outline_2
                    .flags
                    .get(range)
                    .ok_or(console_core_font_reading::ReadError::OutOfBounds)?;
                  sink_2.extend(points.iter().zip(flags).enumerate().map(
                    |(ix, (point, flags_2))| {
                      let Ok(explicit_value) = unscaled::UnscaledPoint::from_glyf_point(
                        *point,
                        *flags_2,
                        crate::explicit_answers::PointLocation::from(ix == 0),
                      );
                      explicit_value
                    },
                  ))?;
                }
                None => {}
              }

              contour_start = u64::wrapping_add(contour_end, 1);
            }

            Ok(::core::primitive::i32::wrapping_shr(
              {
                let Ok(outline_2_adjusted_advance_width) = outline_2.adjusted_advance_width();
                let Ok(value) = outline_2_adjusted_advance_width.to_bits();
                value
              },
              6_u32,
            ))
          });
        explicit_value
      }
      OutlineKind::Cff(cff, glyph_id, subfont_ix) => {
        let subfont = cff.subfont(*subfont_ix, ppem, coords)?;
        let Ok(mut adapter) = unscaled::UnscaledPenAdapter::new(sink);
        cff.draw(
          &subfont,
          *glyph_id,
          coords,
          crate::explicit_answers::OutlineHinting::Unhinted,
          &mut adapter,
        )?;
        adapter.finish()?;
        let Ok(advance) = cff.glyph_metrics.advance_width(*glyph_id, coords);
        Ok(advance)
      }
      OutlineKind::Varc(varc, outline) => {
        let Ok(explicit_value) =
          with_temporary_memory(self, Hinting::None, user_memory, sink, |buf, sink_3| {
            let Ok(mut adapter) = unscaled::UnscaledPenAdapter::new(sink_3);
            let advance = varc.draw_unscaled(outline, buf, coords, &mut adapter)?;
            adapter.finish()?;
            Ok(advance)
          });
        explicit_value
      }
    }
  }

  #[doc = " Pass a raw scaled outline to a callback with direct point access."]
  pub fn with_scaled_glyf_outline<R>(
    &self,
    size: Size,
    location: impl Into<LocationRef<'a>>,
    user_memory: Option<&mut [u8]>,
    callback: impl FnMut(
      &glyf::ScaledOutline<'_, console_core_font_reading::types::F26Dot6>,
    ) -> Result<R, DrawError>,
  ) -> Result<R, DrawError> {
    let Ok(ppem) = size.ppem();
    let Ok(coords) =
      <_ as ::core::convert::Into<crate::instance::LocationRef<'_>>>::into(location)
        .effective_coords();

    match &self.kind {
      OutlineKind::Glyf(glyf, outline) => {
        let Ok(explicit_value) = with_temporary_memory(
          self,
          Hinting::None,
          user_memory,
          callback,
          |buf, mut callback_2| {
            let unhinted = FreeTypeScaler::unhinted(glyf, outline, buf, ppem, coords)?;
            let scaled = unhinted.scale(&outline.glyph, outline.glyph_id)?;
            callback_2(&scaled)
          },
        );
        explicit_value
      }
      OutlineKind::Cff(..) | OutlineKind::Varc(..) => Err(DrawError::NoSources),
    }
  }

  #[must_use]
  pub(crate) fn font(&self) -> core::result::Result<&FontRef<'a>, console_core_never::Never> {
    Ok(match &self.kind {
      OutlineKind::Glyf(glyf, ..) => &glyf.font,
      OutlineKind::Cff(cff, ..) => &cff.font,
      OutlineKind::Varc(varc, ..) => {
        let Ok(explicit_value) = varc.font();
        explicit_value
      }
    })
  }

  #[must_use]
  fn units_per_em(&self) -> core::result::Result<u16, console_core_never::Never> {
    Ok(match &self.kind {
      OutlineKind::Cff(cff, ..) => {
        let Ok(explicit_value) = cff.units_per_em();
        explicit_value
      }
      OutlineKind::Glyf(glyf, ..) => {
        let Ok(explicit_value) = glyf.units_per_em();
        explicit_value
      }
      OutlineKind::Varc(varc, ..) => {
        let Ok(explicit_value) = varc.units_per_em();
        explicit_value
      }
    })
  }
}

#[derive(Clone)]
enum OutlineKind<'a> {
  Glyf(glyf::Outlines<'a>, glyf::Outline<'a>),

  Cff(cff::Outlines<'a>, GlyphId, u32),
  Varc(varc::Outlines<'a>, varc::Outline),
}

impl Debug for OutlineKind<'_> {
  fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    match self {
      Self::Glyf(_, outline) => f.debug_tuple("Glyf").field(&outline.glyph_id).finish(),
      Self::Cff(_, gid, subfont_index) => f
        .debug_tuple("Cff")
        .field(gid)
        .field(subfont_index)
        .finish(),
      Self::Varc(_, outline) => f.debug_tuple("Varc").field(&outline.glyph_id).finish(),
    }
  }
}

#[doc = " Collection of scalable glyph outlines."]
#[derive(Debug, Clone)]
pub struct OutlineGlyphCollection<'a> {
  kind: OutlineCollectionKind<'a>,
}

impl<'a> OutlineGlyphCollection<'a> {
  #[doc = " Creates a new outline collection for the given font."]
  #[must_use]
  pub fn new(font: &FontRef<'a>) -> core::result::Result<Self, console_core_never::Never> {
    let Ok(variations) = varc::Outlines::new(font);

    match variations {
      Some(varc) => {
        return Ok(Self {
          kind: OutlineCollectionKind::Varc(varc),
        });
      }
      None => {}
    }

    let Ok(truetype) = glyf::Outlines::new(font);

    match truetype {
      Some(glyf) => {
        return Ok(Self {
          kind: OutlineCollectionKind::Glyf(glyf),
        });
      }
      None => {}
    }

    let Ok(compact) = cff::Outlines::new(font);
    let kind = match compact {
      Some(cff) => OutlineCollectionKind::Cff(cff),
      None => OutlineCollectionKind::None,
    };

    Ok(Self { kind })
  }

  #[doc = " Creates a new outline collection for the given font and outline"]
  #[doc = " format."]
  #[doc = ""]
  #[doc = " Returns `None` if the font does not contain outlines in the requested"]
  #[doc = " format."]
  #[must_use]
  pub fn with_format(
    font: &FontRef<'a>,
    format: OutlineGlyphFormat,
  ) -> core::result::Result<Option<Self>, console_core_never::Never> {
    let kind = match format {
      OutlineGlyphFormat::Glyf => OutlineCollectionKind::Glyf({
        let Ok(explicit_value) = glyf::Outlines::new(font);

        match explicit_value {
          Some(explicit_value_2) => explicit_value_2,
          None => return Ok(None),
        }
      }),
      OutlineGlyphFormat::Cff => {
        let Ok(upem) = (match match font.head() {
          ::core::result::Result::Ok(value_) => ::core::option::Option::Some(value_),
          ::core::result::Result::Err(_unreadable_font_data) => ::core::option::Option::None,
        } {
          Some(explicit_value) => explicit_value,
          None => return Ok(None),
        })
        .units_per_em();
        OutlineCollectionKind::Cff({
          let Ok(explicit_value) = cff::Outlines::from_cff(font, upem);

          match explicit_value {
            Some(explicit_value_3) => explicit_value_3,
            None => return Ok(None),
          }
        })
      }
      OutlineGlyphFormat::Cff2 => {
        let Ok(upem) = (match match font.head() {
          ::core::result::Result::Ok(value_) => ::core::option::Option::Some(value_),
          ::core::result::Result::Err(_unreadable_font_data) => ::core::option::Option::None,
        } {
          Some(explicit_value) => explicit_value,
          None => return Ok(None),
        })
        .units_per_em();
        OutlineCollectionKind::Cff({
          let Ok(explicit_value) = cff::Outlines::from_cff2(font, upem);

          match explicit_value {
            Some(explicit_value_4) => explicit_value_4,
            None => return Ok(None),
          }
        })
      }
      OutlineGlyphFormat::Varc => OutlineCollectionKind::Varc({
        let Ok(explicit_value) = varc::Outlines::new(font);

        match explicit_value {
          Some(explicit_value_5) => explicit_value_5,
          None => return Ok(None),
        }
      }),
    };

    Ok(Some(Self { kind }))
  }

  #[doc = " Returns the underlying format of the source outline tables."]
  #[must_use]
  pub fn format(
    &self,
  ) -> core::result::Result<Option<OutlineGlyphFormat>, console_core_never::Never> {
    Ok(match &self.kind {
      OutlineCollectionKind::Glyf(..) => Some(OutlineGlyphFormat::Glyf),
      OutlineCollectionKind::Cff(cff) => {
        let Ok(is_cff2) = cff.is_cff2();

        matches!(is_cff2, crate::explicit_answers::Cff2Class::Cff2)
          .then_some(OutlineGlyphFormat::Cff2)
          .or(Some(OutlineGlyphFormat::Cff))
      }
      OutlineCollectionKind::Varc(..) => Some(OutlineGlyphFormat::Varc),
      OutlineCollectionKind::None => None,
    })
  }

  #[doc = " Returns the outline for the given glyph identifier."]
  #[must_use]
  pub fn get(
    &self,
    glyph_id: GlyphId,
  ) -> core::result::Result<Option<OutlineGlyph<'a>>, console_core_never::Never> {
    Ok(match &self.kind {
      OutlineCollectionKind::None => None,
      OutlineCollectionKind::Glyf(glyf) => Some(OutlineGlyph {
        kind: OutlineKind::Glyf(
          glyf.clone(),
          match match glyf.outline(glyph_id) {
            Ok(value) => Some(value),
            Err(_missing_glyph_outline) => None,
          } {
            Some(explicit_value) => explicit_value,
            None => return Ok(None),
          },
        ),
      }),
      OutlineCollectionKind::Cff(cff) => Some(OutlineGlyph {
        kind: OutlineKind::Cff(cff.clone(), glyph_id, {
          let Ok(explicit_value) = cff.subfont_index(glyph_id);
          explicit_value
        }),
      }),
      OutlineCollectionKind::Varc(varc) => Some(OutlineGlyph {
        kind: match match match varc.outline(glyph_id) {
          ::core::result::Result::Ok(value_) => ::core::option::Option::Some(value_),
          ::core::result::Result::Err(_unreadable_font_data) => ::core::option::Option::None,
        } {
          Some(explicit_value) => explicit_value,
          None => return Ok(None),
        } {
          Some(outline) => OutlineKind::Varc(varc.clone(), outline),
          None => {
            let Ok(explicit_value) = varc.fallback_outline_kind(glyph_id);

            match explicit_value {
              Some(explicit_value_2) => explicit_value_2,
              None => return Ok(None),
            }
          }
        },
      }),
    })
  }

  #[doc = " Returns an iterator over all of the outline glyphs in the collection."]
  #[must_use = "iterators are lazy and must be consumed"]
  pub fn iter(
    &self,
  ) -> core::result::Result<
    impl Iterator<Item = (GlyphId, OutlineGlyph<'a>)> + 'a + Clone,
    console_core_never::Never,
  > {
    let len = match &self.kind {
      OutlineCollectionKind::Glyf(glyf) => {
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>({
          let Ok(explicit_value) = glyf.glyph_count();
          explicit_value
        });
        migrated_value
      }
      OutlineCollectionKind::Cff(cff) => {
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>({
          let Ok(explicit_value) = cff.glyph_count();
          explicit_value
        });
        migrated_value
      }
      OutlineCollectionKind::Varc(varc) => {
        let Ok(explicit_value) = varc.glyph_count();
        explicit_value
      }
      OutlineCollectionKind::None => 0,
    };
    let copy = self.clone();

    Ok((0..len).flat_map(move |gid| {
      let gid_2 = GlyphId::from(gid);
      let glyph = ({
        let Ok(explicit_value) = copy.get(gid_2);
        explicit_value
      })?;
      Some((gid_2, glyph))
    }))
  }

  #[doc = " Returns true if the interpreter engine should be used for hinting this"]
  #[doc = " set of outlines."]
  #[doc = ""]
  #[doc = " When this returns false, you likely want to use the automatic hinter"]
  #[doc = " instead."]
  #[doc = ""]
  #[doc = " This matches the logic used in FreeType when neither of the"]
  #[doc = " `FT_LOAD_FORCE_AUTOHINT` or `FT_LOAD_NO_AUTOHINT` load flags are"]
  #[doc = " specified."]
  #[doc = ""]
  #[doc = " When setting [`HintingOptions::engine`] to [`Engine::AutoFallback`],"]
  #[doc = " this is used to determine whether to use the interpreter or automatic"]
  #[doc = " hinter."]
  #[must_use]
  pub fn prefer_interpreter(
    &self,
  ) -> core::result::Result<crate::explicit_answers::HintPreference, console_core_never::Never>
  {
    Ok(crate::explicit_answers::HintPreference::from(
      match &self.kind {
        OutlineCollectionKind::Glyf(glyf) => {
          let Ok(prefer_interpreter) = glyf.prefer_interpreter();

          matches!(
            prefer_interpreter,
            crate::explicit_answers::HintPreference::PreferInterpreter
          )
        }
        OutlineCollectionKind::Varc(varc) => {
          let Ok(prefer_interpreter) = varc.prefer_interpreter();

          matches!(
            prefer_interpreter,
            crate::explicit_answers::HintPreference::PreferInterpreter
          )
        }
        OutlineCollectionKind::None | OutlineCollectionKind::Cff(_) => true,
      },
    ))
  }

  #[doc = " Returns true when the interpreter engine _must_ be used for hinting"]
  #[doc = " this set of outlines to produce correct results."]
  #[doc = ""]
  #[doc = " This corresponds so FreeType's `FT_FACE_FLAG_TRICKY` face flag. See"]
  #[doc = " the documentation for that [flag](https://freetype.org/freetype2/docs/reference/ft2-face_creation.html#ft_face_flag_xxx)"]
  #[doc = " for more detail."]
  #[doc = ""]
  #[doc = " When this returns `true`, you should construct a [`HintingInstance`]"]
  #[doc = " with [`HintingOptions::engine`] set to [`Engine::Interpreter`] and"]
  #[doc = " [`HintingOptions::target`] set to [`Target::Mono`]."]
  #[doc = ""]
  #[doc = " # Performance"]
  #[doc = " This digs through the name table and potentially computes checksums"]
  #[doc = " so it may be slow. You should cache the result of this function if"]
  #[doc = " possible."]
  #[must_use]
  pub fn require_interpreter(
    &self,
  ) -> core::result::Result<crate::explicit_answers::HintRequirement, console_core_never::Never>
  {
    Ok(crate::explicit_answers::HintRequirement::from(
      match ({
        let Ok(explicit_value) = self.font();
        explicit_value
      })
      .map(|font| {
        let Ok(require_interpreter) = hint_reliant::require_interpreter(font);

        matches!(
          require_interpreter,
          crate::explicit_answers::HintRequirement::Required
        )
      }) {
        ::core::option::Option::Some(option_value) => option_value,
        ::core::option::Option::None => false,
      },
    ))
  }

  #[doc = " Returns true when the font supports hinting at fractional sizes."]
  #[doc = ""]
  #[doc = " When this returns false, the requested size will be rounded before"]
  #[doc = " computing the scale factor for hinted glyphs."]
  #[must_use]
  pub fn fractional_size_hinting(
    &self,
  ) -> core::result::Result<crate::explicit_answers::Switch, console_core_never::Never> {
    Ok(crate::explicit_answers::Switch::from(match &self.kind {
      OutlineCollectionKind::Glyf(glyf) => glyf.fractional_size_hinting,
      OutlineCollectionKind::Varc(varc) => {
        let Ok(fractional_size_hinting) = varc.fractional_size_hinting();

        matches!(
          fractional_size_hinting,
          crate::explicit_answers::Switch::Enabled
        )
      }
      OutlineCollectionKind::None | OutlineCollectionKind::Cff(_) => true,
    }))
  }

  #[must_use]
  pub(crate) fn font(
    &self,
  ) -> core::result::Result<Option<&FontRef<'a>>, console_core_never::Never> {
    Ok(match &self.kind {
      OutlineCollectionKind::Glyf(glyf) => Some(&glyf.font),
      OutlineCollectionKind::Cff(cff) => Some(&cff.font),
      OutlineCollectionKind::Varc(varc) => Some({
        let Ok(explicit_value) = varc.font();
        explicit_value
      }),
      OutlineCollectionKind::None => None,
    })
  }
}

#[derive(Clone)]
enum OutlineCollectionKind<'a> {
  None,
  Glyf(glyf::Outlines<'a>),
  Cff(cff::Outlines<'a>),
  Varc(varc::Outlines<'a>),
}

impl Debug for OutlineCollectionKind<'_> {
  fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    match self {
      Self::None => write!(f, "None"),
      Self::Glyf(..) => f.debug_tuple("Glyf").finish(),
      Self::Cff(..) => f.debug_tuple("Cff").finish(),
      Self::Varc(..) => f.debug_tuple("Varc").finish(),
    }
  }
}

#[doc = " Invokes the callback with a memory buffer suitable for drawing"]
#[doc = " the given outline."]
#[must_use]
pub(super) fn with_temporary_memory<T, R>(
  outline: &OutlineGlyph<'_>,
  hinting: Hinting,
  memory: Option<&mut [u8]>,
  target: T,
  draw: impl FnOnce(&mut [u8], T) -> R,
) -> core::result::Result<R, console_core_never::Never> {
  match memory {
    Some(buf) => Ok(draw(buf, target)),
    None => {
      let Ok(length) =
        console_core_number_conversion::fixed_index(match outline.draw_memory_size(hinting) {
          Ok(size) => size,
        });

      memory::with_temporary_memory(length, |buf| draw(buf, target))
    }
  }
}

impl AdjustedMetrics {
  fn round_advance(&mut self) -> Result<(), console_core_never::Never> {
    match self.advance_width.as_mut() {
      Some(advance) => {
        #[cfg(feature = "libm")]
        let rounded = libm::roundf(*advance);
        #[cfg(not(feature = "libm"))]
        let rounded = advance.round();
        *advance = rounded;
      }
      None => {}
    }

    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::{MetadataProvider, instance::Location, outline::pen::SvgPen};
  use console_core_font_reading::{FontRef, TableProvider, types::GlyphId};
  use kurbo::{Affine, BezPath, PathEl, Point};

  const PERIOD: u32 = 0x2E_u32;
  const COMMA: u32 = 0x2C_u32;

  #[test]
  fn outline_glyph_formats() -> Result<(), crate::outline::error::DrawError> {
    let font_format_pairs = [
      (
        console_core_font_fixtures::VAZIRMATN_VAR,
        OutlineGlyphFormat::Glyf,
      ),
      (
        console_core_font_fixtures::CANTARELL_VF_TRIMMED,
        OutlineGlyphFormat::Cff2,
      ),
      (
        console_core_font_fixtures::NOTO_SERIF_DISPLAY_TRIMMED,
        OutlineGlyphFormat::Cff,
      ),
      (
        console_core_font_fixtures::COLRV0V1_VARIABLE,
        OutlineGlyphFormat::Glyf,
      ),
    ];
    for (font_data, format) in font_format_pairs {
      assert_eq!(
        ({
          let font_ref = FontRef::new(font_data)?;
          let Ok(explicit_value) = font_ref.outline_glyphs().format();
          explicit_value
        }),
        Some(format)
      );
    }

    Ok(())
  }

  #[test]
  fn vazirmatin_var() -> Result<(), crate::outline::error::DrawError> {
    compare_glyphs(
      console_core_font_fixtures::VAZIRMATN_VAR,
      console_core_font_fixtures::VAZIRMATN_VAR_GLYPHS,
    )
  }

  #[test]
  fn cantarell_vf() -> Result<(), crate::outline::error::DrawError> {
    compare_glyphs(
      console_core_font_fixtures::CANTARELL_VF_TRIMMED,
      console_core_font_fixtures::CANTARELL_VF_TRIMMED_GLYPHS,
    )
  }

  #[test]
  fn noto_serif_display() -> Result<(), crate::outline::error::DrawError> {
    compare_glyphs(
      console_core_font_fixtures::NOTO_SERIF_DISPLAY_TRIMMED,
      console_core_font_fixtures::NOTO_SERIF_DISPLAY_TRIMMED_GLYPHS,
    )
  }

  #[test]
  fn overlap_flags() -> ::core::result::Result<(), console_core_font_reading::ReadError> {
    let font = FontRef::new(console_core_font_fixtures::VAZIRMATN_VAR)?;
    let outlines = font.outline_glyphs();
    let glyph_count = {
      let maxp = font.maxp()?;
      let Ok(value) = maxp.num_glyphs();
      value
    };

    let mut overlaps = Vec::new();

    for gid in 0..glyph_count {
      let Ok(entry) = outlines.get(GlyphId::from(gid));
      let outline = entry.ok_or(console_core_font_reading::ReadError::MalformedData(
        "fixture glyph lacks an outline",
      ))?;

      match outline.has_overlaps() {
        Ok(Some(crate::explicit_answers::Overlap::Overlapping)) => overlaps.push(gid),
        Ok(Some(crate::explicit_answers::Overlap::Disjoint) | None) => {}
      }
    }

    assert_eq!(overlaps, [2, 3]);
    ::core::result::Result::Ok(())
  }

  fn compare_glyphs(
    font_data: &[u8],
    expected_outlines: &str,
  ) -> Result<(), crate::outline::error::DrawError> {
    let font = FontRef::new(font_data)?;
    let expected_outlines_2 = testing::parse_glyph_outlines(expected_outlines)?;
    let mut path = testing::Path::default();

    for expected_outline in &expected_outlines_2 {
      match crate::explicit_answers::Requirements::from(
        ::core::matches!(
          ::core::primitive::f32::classify(expected_outline.size.0),
          ::core::num::FpCategory::Zero
        ) && !expected_outline.coords.is_empty(),
      ) {
        crate::explicit_answers::Requirements::Met => continue,
        crate::explicit_answers::Requirements::Unmet => {}
      }

      let size = match crate::explicit_answers::PatternMatch::from(::core::matches!(
        ::core::primitive::f32::classify(expected_outline.size.0),
        ::core::num::FpCategory::Zero
      )) {
        crate::explicit_answers::PatternMatch::Mismatched => {
          let Ok(explicit_value) = Size::new(expected_outline.size.0);
          explicit_value
        }
        crate::explicit_answers::PatternMatch::Matched => {
          let Ok(explicit_value) = Size::unscaled();
          explicit_value
        }
      };
      path.elements.clear();
      let outline_glyph = ({
        let Ok(explicit_value) = font.outline_glyphs().get(expected_outline.glyph_id);
        explicit_value
      })
      .ok_or(console_core_font_reading::ReadError::MalformedData(
        "fixture has no outline for the glyph",
      ))?;
      outline_glyph.draw(
        {
          let Ok(explicit_value) =
            DrawSettings::unhinted(size, expected_outline.coords.as_slice());
          explicit_value
        },
        &mut path,
      )?;
      assert_eq!(
        path.elements,
        expected_outline.path,
        "mismatch in glyph path for id {} (size: {}, coords: {:?}): path: {:?} expected_path: {:?}",
        expected_outline.glyph_id,
        expected_outline.size.0,
        expected_outline.coords,
        path.elements,
        expected_outline.path
      );
    }

    Ok(())
  }

  #[derive(Copy, Clone, Debug, PartialEq)]
  enum GlyphPoint {
    On { x: f32, y: f32 },
    Off { x: f32, y: f32 },
  }

  impl GlyphPoint {
    #[must_use]
    fn implied_oncurve(
      &self,
      other: Self,
    ) -> core::result::Result<Self, console_core_never::Never> {
      let (x1, y1) = {
        let Ok(explicit_value) = self.xy();
        explicit_value
      };
      let (x2, y2) = {
        let Ok(explicit_value) = other.xy();
        explicit_value
      };

      Ok(Self::On {
        x: (x1 + x2) / 2.0,
        y: (y1 + y2) / 2.0,
      })
    }

    #[must_use]
    fn xy(&self) -> core::result::Result<(f32, f32), console_core_never::Never> {
      Ok(match self {
        GlyphPoint::On { x, y } | GlyphPoint::Off { x, y } => (*x, *y),
      })
    }
  }

  #[derive(Debug)]
  struct PointPen {
    points: Vec<GlyphPoint>,
  }

  impl PointPen {
    #[must_use]
    fn new() -> core::result::Result<Self, console_core_never::Never> {
      Ok(Self { points: Vec::new() })
    }

    #[must_use]
    fn into_points(self) -> core::result::Result<Vec<GlyphPoint>, console_core_never::Never> {
      Ok(self.points)
    }
  }

  impl OutlinePen for PointPen {
    fn move_to(&mut self, x: f32, y: f32) {
      self.points.push(GlyphPoint::On { x, y });
    }

    fn line_to(&mut self, x: f32, y: f32) {
      self.points.push(GlyphPoint::On { x, y });
    }

    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
      self.points.push(GlyphPoint::Off { x: cx0, y: cy0 });
      self.points.push(GlyphPoint::On { x, y });
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
      self.points.push(GlyphPoint::Off { x: cx0, y: cy0 });
      self.points.push(GlyphPoint::Off { x: cx1, y: cy1 });
      self.points.push(GlyphPoint::On { x, y });
    }

    fn close(&mut self) {
      match self.points.as_slice() {
        [
          first @ GlyphPoint::On { .. },
          ..,
          GlyphPoint::Off { .. },
          last,
        ] => match console_core_computer_concepts::Equality::from(first == last) {
          console_core_computer_concepts::Equality::Equal => {
            self.points.pop();
          }
          console_core_computer_concepts::Equality::Unequal => {}
        },
        _ => {}
      }
    }
  }

  const STARTING_OFF_CURVE_POINTS: [GlyphPoint; 4] = [
    GlyphPoint::Off { x: 278.0, y: 710.0 },
    GlyphPoint::On { x: 278.0, y: 470.0 },
    GlyphPoint::On { x: 998.0, y: 470.0 },
    GlyphPoint::On { x: 998.0, y: 710.0 },
  ];

  const MOSTLY_OFF_CURVE_POINTS: [GlyphPoint; 5] = [
    GlyphPoint::Off { x: 278.0, y: 710.0 },
    GlyphPoint::Off { x: 278.0, y: 470.0 },
    GlyphPoint::On { x: 998.0, y: 470.0 },
    GlyphPoint::Off { x: 998.0, y: 710.0 },
    GlyphPoint::Off { x: 750.0, y: 500.0 },
  ];

  #[doc = " Captures the svg drawing command sequence, e.g. MLLZ."]
  #[doc = ""]
  #[doc = " Intended use is to confirm the command sequence pushed to the pen is interpolation compatible."]
  #[derive(Default, Debug)]
  struct CommandPen {
    commands: String,
  }

  impl OutlinePen for CommandPen {
    fn move_to(&mut self, _x: f32, _y: f32) {
      self.commands.push('M');
    }

    fn line_to(&mut self, _x: f32, _y: f32) {
      self.commands.push('L');
    }

    fn quad_to(&mut self, _cx0: f32, _cy0: f32, _x: f32, _y: f32) {
      self.commands.push('Q');
    }

    fn curve_to(&mut self, _cx0: f32, _cy0: f32, _cx1: f32, _cy1: f32, _x: f32, _y: f32) {
      self.commands.push('C');
    }

    fn close(&mut self) {
      self.commands.push('Z');
    }
  }

  fn draw_to_pen(
    font: &[u8],
    codepoint: u32,
    settings: DrawSettings,
    pen: &mut impl OutlinePen,
  ) -> core::result::Result<(), crate::outline::error::DrawError> {
    let font_2 = FontRef::new(font)?;
    let cmap = font_2.cmap()?;
    let gid = cmap.map_codepoint(codepoint).ok_or(
      console_core_font_reading::ReadError::MalformedData("fixture codepoint has no glyph"),
    )?;
    let outlines = font_2.outline_glyphs();
    let Ok(glyph) = outlines.get(gid);
    let outline = glyph.ok_or(console_core_font_reading::ReadError::MalformedData(
      "fixture glyph has no outline",
    ))?;
    outline.draw(settings, pen)?;

    Ok(())
  }

  fn draw_commands(
    font: &[u8],
    codepoint: u32,
    settings: DrawSettings,
  ) -> core::result::Result<String, crate::outline::error::DrawError> {
    let mut pen = CommandPen::default();
    draw_to_pen(font, codepoint, settings, &mut pen)?;

    Ok(pen.commands)
  }

  fn drawn_points(
    font: &[u8],
    codepoint: u32,
    settings: DrawSettings,
  ) -> core::result::Result<Vec<GlyphPoint>, crate::outline::error::DrawError> {
    let Ok(mut pen) = PointPen::new();
    draw_to_pen(font, codepoint, settings, &mut pen)?;

    let Ok(points) = pen.into_points();
    Ok(points)
  }

  fn insert_implicit_oncurve(
    pointstream: &[GlyphPoint],
  ) -> core::result::Result<Vec<GlyphPoint>, crate::outline::error::DrawError> {
    let mut expanded_points = Vec::new();

    let mut points = pointstream.iter().copied();
    let mut previous =
      points
        .next()
        .ok_or(console_core_font_reading::ReadError::MalformedData(
          "empty point stream",
        ))?;

    for current in points {
      expanded_points.push(previous);

      match (previous, current) {
        (GlyphPoint::Off { .. }, GlyphPoint::Off { .. }) => {
          let Ok(implied) = previous.implied_oncurve(current);
          expanded_points.push(implied);
        }
        _ => {}
      }

      previous = current;
    }

    expanded_points.push(previous);

    Ok(expanded_points)
  }

  #[must_use]
  fn as_on_off_sequence(
    points: &[GlyphPoint],
  ) -> core::result::Result<Vec<&'static str>, console_core_never::Never> {
    Ok(
      points
        .iter()
        .map(|p| match p {
          GlyphPoint::On { .. } => "On",
          GlyphPoint::Off { .. } => "Off",
        })
        .collect(),
    )
  }

  #[test]
  fn always_get_closing_lines() -> Result<(), crate::outline::error::DrawError> {
    let period = draw_commands(
      console_core_font_fixtures::INTERPOLATE_THIS,
      PERIOD,
      <crate::outline::DrawSettings<'_> as ::core::convert::From<crate::instance::Size>>::from({
        let Ok(explicit_value) = Size::unscaled();
        explicit_value
      }),
    )?;
    let comma = draw_commands(
      console_core_font_fixtures::INTERPOLATE_THIS,
      COMMA,
      <crate::outline::DrawSettings<'_> as ::core::convert::From<crate::instance::Size>>::from({
        let Ok(explicit_value) = Size::unscaled();
        explicit_value
      }),
    )?;

    assert_eq!(
      period, comma,
      "Incompatible\nperiod\n{period:#?}\ncomma\n{comma:#?}\n"
    );
    assert_eq!(
      "MLLLZ", period,
      "We should get an explicit L for close even when it's a nop"
    );
    Ok(())
  }

  #[test]
  fn triangle_and_square_retain_compatibility() -> Result<(), crate::outline::error::DrawError> {
    let period = drawn_points(
      console_core_font_fixtures::INTERPOLATE_THIS,
      PERIOD,
      <crate::outline::DrawSettings<'_> as ::core::convert::From<crate::instance::Size>>::from({
        let Ok(explicit_value) = Size::unscaled();
        explicit_value
      }),
    )?;
    let comma = drawn_points(
      console_core_font_fixtures::INTERPOLATE_THIS,
      COMMA,
      <crate::outline::DrawSettings<'_> as ::core::convert::From<crate::instance::Size>>::from({
        let Ok(explicit_value) = Size::unscaled();
        explicit_value
      }),
    )?;

    assert_ne!(period, comma);
    assert_eq!(
      ({
        let Ok(explicit_value) = as_on_off_sequence(&period);
        explicit_value
      }),
      ({
        let Ok(explicit_value) = as_on_off_sequence(&comma);
        explicit_value
      }),
      "Incompatible\nperiod\n{period:#?}\ncomma\n{comma:#?}\n"
    );
    let Ok(fixed_index) = console_core_number_conversion::fixed_index(period.len());
    assert_eq!(
      4, fixed_index,
      "we should have the same # of points we started with"
    );
    Ok(())
  }

  fn assert_walked_backwards_like_freetype(
    pointstream: &[GlyphPoint],
    font: &[u8],
  ) -> core::result::Result<(), crate::outline::error::DrawError> {
    assert!(
      matches!(pointstream.first(), Some(GlyphPoint::Off { .. })),
      "Bad testdata, should start off curve"
    );

    let mut expected_points = pointstream.to_vec();
    let last = ::core::result::Result::<&_, _>::copied(expected_points.last().ok_or(
      console_core_font_reading::ReadError::MalformedData("empty point stream"),
    ))?;
    let first_move =
      match crate::explicit_answers::PatternMatch::from(matches!(last, GlyphPoint::Off { .. })) {
        crate::explicit_answers::PatternMatch::Matched => {
          let Ok(explicit_value) = (*match expected_points.first() {
            Some(item) => item,
            None => {
              return Err(
                <crate::outline::error::DrawError as ::core::convert::From<
                  ::console_core_font_reading::ReadError,
                >>::from(console_core_font_reading::ReadError::OutOfBounds),
              );
            }
          })
          .implied_oncurve(last);
          explicit_value
        }
        crate::explicit_answers::PatternMatch::Mismatched => {
          expected_points
            .pop()
            .ok_or(console_core_font_reading::ReadError::MalformedData(
              "empty point stream",
            ))?
        }
      };
    expected_points.insert(0, first_move);

    let expanded_points = insert_implicit_oncurve(&expected_points)?;
    expected_points = expanded_points;
    let actual = {
      let Ok(unscaled) = Size::unscaled();

      drawn_points(
        font,
        PERIOD,
        <crate::outline::DrawSettings<'_> as ::core::convert::From<crate::instance::Size>>::from(
          unscaled,
        ),
      )?
    };
    assert_eq!(
      expected_points, actual,
      "expected\n{expected_points:#?}\nactual\n{actual:#?}"
    );

    Ok(())
  }

  fn assert_walked_forwards_like_harfbuzz(
    pointstream: &[GlyphPoint],
    font: &[u8],
  ) -> core::result::Result<(), crate::outline::error::DrawError> {
    assert!(
      matches!(pointstream.first(), Some(GlyphPoint::Off { .. })),
      "Bad testdata, should start off curve"
    );

    let mut expected_points = pointstream.to_vec();
    let first = ::core::result::Result::<&_, _>::copied(expected_points.first().ok_or(
      console_core_font_reading::ReadError::MalformedData("empty point stream"),
    ))?;
    expected_points.rotate_left(1);

    match crate::explicit_answers::PatternMatch::from(matches!(
      expected_points.first(),
      Some(GlyphPoint::Off { .. })
    )) {
      crate::explicit_answers::PatternMatch::Matched => expected_points.insert(0, {
        let Ok(explicit_value) = first.implied_oncurve(*match expected_points.first() {
          Some(item) => item,
          None => {
            return Err(
              <crate::outline::error::DrawError as ::core::convert::From<
                ::console_core_font_reading::ReadError,
              >>::from(console_core_font_reading::ReadError::OutOfBounds),
            );
          }
        });
        explicit_value
      }),
      crate::explicit_answers::PatternMatch::Mismatched => {}
    };

    let expanded_points = insert_implicit_oncurve(&expected_points)?;
    expected_points = expanded_points;

    let settings: DrawSettings =
      <crate::outline::DrawSettings<'_> as ::core::convert::From<crate::instance::Size>>::from({
        let Ok(explicit_value) = Size::unscaled();
        explicit_value
      });
    let Ok(settings_2) = settings.with_path_style(PathStyle::HarfBuzz);
    let actual = drawn_points(font, PERIOD, settings_2)?;
    assert_eq!(
      expected_points, actual,
      "expected\n{expected_points:#?}\nactual\n{actual:#?}"
    );

    Ok(())
  }

  #[test]
  fn starting_off_curve_walk_backwards_like_freetype()
  -> Result<(), crate::outline::error::DrawError> {
    assert_walked_backwards_like_freetype(
      &STARTING_OFF_CURVE_POINTS,
      console_core_font_fixtures::STARTING_OFF_CURVE,
    )?;
    Ok(())
  }

  #[test]
  fn mostly_off_curve_walk_backwards_like_freetype()
  -> Result<(), crate::outline::error::DrawError> {
    assert_walked_backwards_like_freetype(
      &MOSTLY_OFF_CURVE_POINTS,
      console_core_font_fixtures::MOSTLY_OFF_CURVE,
    )?;
    Ok(())
  }

  #[test]
  fn starting_off_curve_walk_forwards_like_hbdraw() -> Result<(), crate::outline::error::DrawError>
  {
    assert_walked_forwards_like_harfbuzz(
      &STARTING_OFF_CURVE_POINTS,
      console_core_font_fixtures::STARTING_OFF_CURVE,
    )?;
    Ok(())
  }

  #[test]
  fn mostly_off_curve_walk_forwards_like_hbdraw() -> Result<(), crate::outline::error::DrawError>
  {
    assert_walked_forwards_like_harfbuzz(
      &MOSTLY_OFF_CURVE_POINTS,
      console_core_font_fixtures::MOSTLY_OFF_CURVE,
    )?;
    Ok(())
  }

  #[must_use]
  fn icon_loc_off_default(
    font: &FontRef,
  ) -> core::result::Result<Location, console_core_never::Never> {
    let Ok(explicit_value) = ({
      let value = font.axes();
      value
    })
    .location(&[
      ("wght", 700.0),
      ("opsz", 48.0),
      ("GRAD", 200.0),
      ("FILL", 1.0),
    ]);

    Ok(explicit_value)
  }

  #[must_use]
  fn pt(
    console_core_font_reading::types::Point { x, y }: console_core_font_reading::types::Point<
      f32,
    >,
  ) -> core::result::Result<Point, console_core_never::Never> {
    Ok(<::kurbo::Point as ::core::convert::From<(
      ::core::primitive::f64,
      ::core::primitive::f64,
    )>>::from((f64::from(x), f64::from(y))))
  }

  #[must_use]
  fn svg_commands(
    elements: &[PathEl],
  ) -> core::result::Result<Vec<String>, console_core_never::Never> {
    Ok(
      elements
        .iter()
        .map(|e| match e {
          PathEl::MoveTo(p) => format!("M{:.2},{:.2}", p.x, p.y),
          PathEl::LineTo(p) => format!("L{:.2},{:.2}", p.x, p.y),
          PathEl::QuadTo(c0, p) => format!("Q{:.2},{:.2} {:.2},{:.2}", c0.x, c0.y, p.x, p.y),
          PathEl::CurveTo(c0, c1, p) => format!(
            "C{:.2},{:.2} {:.2},{:.2} {:.2},{:.2}",
            c0.x, c0.y, c1.x, c1.y, p.x, p.y
          ),
          PathEl::ClosePath => "Z".to_string(),
        })
        .collect(),
    )
  }

  #[derive(Default)]
  struct BezPen {
    path: BezPath,
  }

  impl OutlinePen for BezPen {
    fn move_to(&mut self, x: f32, y: f32) {
      self.path.move_to({
        let Ok(explicit_value) = pt(console_core_font_reading::types::Point { x, y });
        explicit_value
      });
    }

    fn line_to(&mut self, x: f32, y: f32) {
      self.path.line_to({
        let Ok(explicit_value) = pt(console_core_font_reading::types::Point { x, y });
        explicit_value
      });
    }

    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
      self.path.quad_to(
        {
          let Ok(explicit_value) = pt(console_core_font_reading::types::Point { x: cx0, y: cy0 });
          explicit_value
        },
        {
          let Ok(explicit_value) = pt(console_core_font_reading::types::Point { x, y });
          explicit_value
        },
      );
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
      self.path.curve_to(
        {
          let Ok(explicit_value) = pt(console_core_font_reading::types::Point { x: cx0, y: cy0 });
          explicit_value
        },
        {
          let Ok(explicit_value) = pt(console_core_font_reading::types::Point { x: cx1, y: cy1 });
          explicit_value
        },
        {
          let Ok(explicit_value) = pt(console_core_font_reading::types::Point { x, y });
          explicit_value
        },
      );
    }

    fn close(&mut self) {
      self.path.close_path();
    }
  }

  fn assert_glyph_path_start_with(
    font: &FontRef,
    gid: GlyphId,
    loc: Location,
    path_style: PathStyle,
    expected_path_start: &[PathEl],
  ) -> core::result::Result<(), crate::outline::error::DrawError> {
    let Ok(outline) = font.outline_glyphs().get(gid);
    let glyph = outline.ok_or(console_core_font_reading::ReadError::MalformedData(
      "fixture glyph has no path",
    ))?;
    let mut pen = BezPen::default();
    let Ok(size) = Size::unscaled();
    let Ok(settings) = DrawSettings::unhinted(size, &loc);
    let Ok(styled) = settings.with_path_style(path_style);
    glyph.draw(styled, &mut pen)?;
    let bez = Affine::FLIP_Y * pen.path;
    let actual_path_start = bez
      .elements()
      .get(..expected_path_start.len())
      .ok_or(console_core_font_reading::ReadError::OutOfBounds)?;

    assert_eq!(
      ({
        let Ok(explicit_value) = svg_commands(expected_path_start);
        explicit_value
      }),
      ({
        let Ok(explicit_value) = svg_commands(actual_path_start);
        explicit_value
      })
    );

    Ok(())
  }

  const MATERIAL_SYMBOL_GID_MAIL_AT_DEFAULT: GlyphId = {
    let Ok(value) = GlyphId::new(1);
    value
  };
  const MATERIAL_SYMBOL_GID_MAIL_OFF_DEFAULT: GlyphId = {
    let Ok(value) = GlyphId::new(2);
    value
  };

  #[test]
  fn draw_icon_freetype_style_at_default()
  -> ::core::result::Result<(), crate::outline::error::DrawError> {
    let font = FontRef::new(console_core_font_fixtures::MATERIAL_SYMBOLS_SUBSET)?;
    assert_glyph_path_start_with(
      &font,
      MATERIAL_SYMBOL_GID_MAIL_AT_DEFAULT,
      Location::default(),
      PathStyle::FreeType,
      &[
        PathEl::MoveTo(<::kurbo::Point as ::core::convert::From<(
          ::core::primitive::f64,
          ::core::primitive::f64,
        )>>::from((160.0, -160.0))),
        PathEl::QuadTo(
          <::kurbo::Point as ::core::convert::From<(
            ::core::primitive::f64,
            ::core::primitive::f64,
          )>>::from((127.0, -160.0)),
          <::kurbo::Point as ::core::convert::From<(
            ::core::primitive::f64,
            ::core::primitive::f64,
          )>>::from((103.5, -183.5)),
        ),
        PathEl::QuadTo(
          <::kurbo::Point as ::core::convert::From<(
            ::core::primitive::f64,
            ::core::primitive::f64,
          )>>::from((80.0, -207.0)),
          <::kurbo::Point as ::core::convert::From<(
            ::core::primitive::f64,
            ::core::primitive::f64,
          )>>::from((80.0, -240.0)),
        ),
      ],
    )?;
    ::core::result::Result::Ok(())
  }

  #[test]
  fn draw_icon_harfbuzz_style_at_default()
  -> ::core::result::Result<(), crate::outline::error::DrawError> {
    let font = FontRef::new(console_core_font_fixtures::MATERIAL_SYMBOLS_SUBSET)?;
    assert_glyph_path_start_with(
      &font,
      MATERIAL_SYMBOL_GID_MAIL_AT_DEFAULT,
      Location::default(),
      PathStyle::HarfBuzz,
      &[
        PathEl::MoveTo(<::kurbo::Point as ::core::convert::From<(
          ::core::primitive::f64,
          ::core::primitive::f64,
        )>>::from((160.0, -160.0))),
        PathEl::QuadTo(
          <::kurbo::Point as ::core::convert::From<(
            ::core::primitive::f64,
            ::core::primitive::f64,
          )>>::from((127.0, -160.0)),
          <::kurbo::Point as ::core::convert::From<(
            ::core::primitive::f64,
            ::core::primitive::f64,
          )>>::from((103.5, -183.5)),
        ),
        PathEl::QuadTo(
          <::kurbo::Point as ::core::convert::From<(
            ::core::primitive::f64,
            ::core::primitive::f64,
          )>>::from((80.0, -207.0)),
          <::kurbo::Point as ::core::convert::From<(
            ::core::primitive::f64,
            ::core::primitive::f64,
          )>>::from((80.0, -240.0)),
        ),
      ],
    )?;
    ::core::result::Result::Ok(())
  }

  #[test]
  fn draw_icon_freetype_style_off_default()
  -> ::core::result::Result<(), crate::outline::error::DrawError> {
    let font = FontRef::new(console_core_font_fixtures::MATERIAL_SYMBOLS_SUBSET)?;
    assert_glyph_path_start_with(
      &font,
      MATERIAL_SYMBOL_GID_MAIL_OFF_DEFAULT,
      {
        let Ok(explicit_value) = icon_loc_off_default(&font);
        explicit_value
      },
      PathStyle::FreeType,
      &[
        PathEl::MoveTo(<::kurbo::Point as ::core::convert::From<(
          ::core::primitive::f64,
          ::core::primitive::f64,
        )>>::from((150.0, -138.0))),
        PathEl::QuadTo(
          <::kurbo::Point as ::core::convert::From<(
            ::core::primitive::f64,
            ::core::primitive::f64,
          )>>::from((113.0, -138.0)),
          <::kurbo::Point as ::core::convert::From<(
            ::core::primitive::f64,
            ::core::primitive::f64,
          )>>::from((86.0, -165.5)),
        ),
        PathEl::QuadTo(
          <::kurbo::Point as ::core::convert::From<(
            ::core::primitive::f64,
            ::core::primitive::f64,
          )>>::from((59.0, -193.0)),
          <::kurbo::Point as ::core::convert::From<(
            ::core::primitive::f64,
            ::core::primitive::f64,
          )>>::from((59.0, -229.0)),
        ),
      ],
    )?;
    ::core::result::Result::Ok(())
  }

  #[test]
  fn draw_icon_harfbuzz_style_off_default()
  -> ::core::result::Result<(), crate::outline::error::DrawError> {
    let font = FontRef::new(console_core_font_fixtures::MATERIAL_SYMBOLS_SUBSET)?;
    assert_glyph_path_start_with(
      &font,
      MATERIAL_SYMBOL_GID_MAIL_OFF_DEFAULT,
      {
        let Ok(explicit_value) = icon_loc_off_default(&font);
        explicit_value
      },
      PathStyle::HarfBuzz,
      &[
        PathEl::MoveTo(<::kurbo::Point as ::core::convert::From<(
          ::core::primitive::f64,
          ::core::primitive::f64,
        )>>::from((150.0, -138.0))),
        PathEl::QuadTo(
          <::kurbo::Point as ::core::convert::From<(
            ::core::primitive::f64,
            ::core::primitive::f64,
          )>>::from((113.22, -138.0)),
          <::kurbo::Point as ::core::convert::From<(
            ::core::primitive::f64,
            ::core::primitive::f64,
          )>>::from((86.11, -165.61)),
        ),
        PathEl::QuadTo(
          <::kurbo::Point as ::core::convert::From<(
            ::core::primitive::f64,
            ::core::primitive::f64,
          )>>::from((59.0, -193.22)),
          <::kurbo::Point as ::core::convert::From<(
            ::core::primitive::f64,
            ::core::primitive::f64,
          )>>::from((59.0, -229.0)),
        ),
      ],
    )?;
    ::core::result::Result::Ok(())
  }

  const GLYF_COMPONENT_GID_NON_UNIFORM_SCALE: GlyphId = {
    let Ok(value) = GlyphId::new(3);
    value
  };
  const GLYF_COMPONENT_GID_SCALED_COMPONENT_OFFSET: GlyphId = {
    let Ok(value) = GlyphId::new(7);
    value
  };
  const GLYF_COMPONENT_GID_NO_SCALED_COMPONENT_OFFSET: GlyphId = {
    let Ok(value) = GlyphId::new(8);
    value
  };

  #[test]
  fn draw_nonuniform_scale_component_freetype()
  -> ::core::result::Result<(), crate::outline::error::DrawError> {
    let font = FontRef::new(console_core_font_fixtures::GLYF_COMPONENTS)?;
    assert_glyph_path_start_with(
      &font,
      GLYF_COMPONENT_GID_NON_UNIFORM_SCALE,
      Location::default(),
      PathStyle::FreeType,
      &[
        PathEl::MoveTo(<::kurbo::Point as ::core::convert::From<(
          ::core::primitive::f64,
          ::core::primitive::f64,
        )>>::from((-138.0, -185.0))),
        PathEl::LineTo(<::kurbo::Point as ::core::convert::From<(
          ::core::primitive::f64,
          ::core::primitive::f64,
        )>>::from((-32.0, -259.0))),
        PathEl::LineTo(<::kurbo::Point as ::core::convert::From<(
          ::core::primitive::f64,
          ::core::primitive::f64,
        )>>::from((26.0, -175.0))),
        PathEl::LineTo(<::kurbo::Point as ::core::convert::From<(
          ::core::primitive::f64,
          ::core::primitive::f64,
        )>>::from((-80.0, -101.0))),
        PathEl::ClosePath,
      ],
    )?;
    ::core::result::Result::Ok(())
  }

  #[test]
  fn draw_nonuniform_scale_component_harfbuzz()
  -> ::core::result::Result<(), crate::outline::error::DrawError> {
    let font = FontRef::new(console_core_font_fixtures::GLYF_COMPONENTS)?;
    assert_glyph_path_start_with(
      &font,
      GLYF_COMPONENT_GID_NON_UNIFORM_SCALE,
      Location::default(),
      PathStyle::HarfBuzz,
      &[
        PathEl::MoveTo(<::kurbo::Point as ::core::convert::From<(
          ::core::primitive::f64,
          ::core::primitive::f64,
        )>>::from((-137.8, -184.86))),
        PathEl::LineTo(<::kurbo::Point as ::core::convert::From<(
          ::core::primitive::f64,
          ::core::primitive::f64,
        )>>::from((-32.15, -258.52))),
        PathEl::LineTo(<::kurbo::Point as ::core::convert::From<(
          ::core::primitive::f64,
          ::core::primitive::f64,
        )>>::from((25.9, -175.24))),
        PathEl::LineTo(<::kurbo::Point as ::core::convert::From<(
          ::core::primitive::f64,
          ::core::primitive::f64,
        )>>::from((-79.75, -101.58))),
        PathEl::ClosePath,
      ],
    )?;
    ::core::result::Result::Ok(())
  }

  #[test]
  fn draw_scaled_component_offset_freetype()
  -> ::core::result::Result<(), crate::outline::error::DrawError> {
    let font = FontRef::new(console_core_font_fixtures::GLYF_COMPONENTS)?;
    assert_glyph_path_start_with(
      &font,
      GLYF_COMPONENT_GID_SCALED_COMPONENT_OFFSET,
      Location::default(),
      PathStyle::FreeType,
      &[PathEl::MoveTo(<::kurbo::Point as ::core::convert::From<
        (::core::primitive::f64, ::core::primitive::f64),
      >>::from((715.0, -360.0)))],
    )?;
    ::core::result::Result::Ok(())
  }

  #[test]
  fn draw_no_scaled_component_offset_freetype()
  -> ::core::result::Result<(), crate::outline::error::DrawError> {
    let font = FontRef::new(console_core_font_fixtures::GLYF_COMPONENTS)?;
    assert_glyph_path_start_with(
      &font,
      GLYF_COMPONENT_GID_NO_SCALED_COMPONENT_OFFSET,
      Location::default(),
      PathStyle::FreeType,
      &[PathEl::MoveTo(<::kurbo::Point as ::core::convert::From<
        (::core::primitive::f64, ::core::primitive::f64),
      >>::from((705.0, -340.0)))],
    )?;
    ::core::result::Result::Ok(())
  }

  #[test]
  fn draw_scaled_component_offset_harfbuzz()
  -> ::core::result::Result<(), crate::outline::error::DrawError> {
    let font = FontRef::new(console_core_font_fixtures::GLYF_COMPONENTS)?;
    assert_glyph_path_start_with(
      &font,
      GLYF_COMPONENT_GID_SCALED_COMPONENT_OFFSET,
      Location::default(),
      PathStyle::HarfBuzz,
      &[PathEl::MoveTo(<::kurbo::Point as ::core::convert::From<
        (::core::primitive::f64, ::core::primitive::f64),
      >>::from((714.97, -360.0)))],
    )?;
    ::core::result::Result::Ok(())
  }

  #[test]
  fn draw_no_scaled_component_offset_harfbuzz()
  -> ::core::result::Result<(), crate::outline::error::DrawError> {
    let font = FontRef::new(console_core_font_fixtures::GLYF_COMPONENTS)?;
    assert_glyph_path_start_with(
      &font,
      GLYF_COMPONENT_GID_NO_SCALED_COMPONENT_OFFSET,
      Location::default(),
      PathStyle::HarfBuzz,
      &[PathEl::MoveTo(<::kurbo::Point as ::core::convert::From<
        (::core::primitive::f64, ::core::primitive::f64),
      >>::from((704.97, -340.0)))],
    )?;
    ::core::result::Result::Ok(())
  }

  #[cfg(feature = "spec_next")]
  const CUBIC_GLYPH: GlyphId = {
    let Ok(value) = GlyphId::new(2);
    value
  };

  #[test]
  #[cfg(feature = "spec_next")]
  fn draw_cubic() -> ::core::result::Result<(), crate::outline::error::DrawError> {
    let font = FontRef::new(console_core_font_fixtures::CUBIC_GLYF)?;
    assert_glyph_path_start_with(
      &font,
      CUBIC_GLYPH,
      Location::default(),
      PathStyle::FreeType,
      &[
        PathEl::MoveTo(<::kurbo::Point as ::core::convert::From<(
          ::core::primitive::f64,
          ::core::primitive::f64,
        )>>::from((278.0, -710.0))),
        PathEl::LineTo(<::kurbo::Point as ::core::convert::From<(
          ::core::primitive::f64,
          ::core::primitive::f64,
        )>>::from((278.0, -470.0))),
        PathEl::CurveTo(
          <::kurbo::Point as ::core::convert::From<(
            ::core::primitive::f64,
            ::core::primitive::f64,
          )>>::from((300.0, -500.0)),
          <::kurbo::Point as ::core::convert::From<(
            ::core::primitive::f64,
            ::core::primitive::f64,
          )>>::from((800.0, -500.0)),
          <::kurbo::Point as ::core::convert::From<(
            ::core::primitive::f64,
            ::core::primitive::f64,
          )>>::from((998.0, -470.0)),
        ),
        PathEl::LineTo(<::kurbo::Point as ::core::convert::From<(
          ::core::primitive::f64,
          ::core::primitive::f64,
        )>>::from((998.0, -710.0))),
      ],
    )?;
    ::core::result::Result::Ok(())
  }

  #[doc = " Case where a font subset caused hinting to fail because execution"]
  #[doc = " budget was derived from glyph count."]
  #[doc = " <https://github.com/googlefonts/fontations/issues/936>"]
  #[test]
  fn tthint_with_subset() -> ::core::result::Result<(), crate::outline::error::DrawError> {
    let font = FontRef::new(console_core_font_fixtures::TTHINT_SUBSET)?;
    let glyphs = font.outline_glyphs();
    let hinting = HintingInstance::new(
      &glyphs,
      {
        let Ok(explicit_value) = Size::new(16.0);
        explicit_value
      },
      LocationRef::default(),
      HintingOptions::default(),
    )?;
    let glyph = ({
      let Ok(explicit_value) = glyphs.get({
        let Ok(value) = GlyphId::new(1);
        value
      });
      explicit_value
    })
    .ok_or(console_core_font_reading::ReadError::MalformedData(
      "missing fixture entry",
    ))?;

    glyph.draw(
      {
        let Ok(explicit_value) =
          DrawSettings::hinted(&hinting, crate::explicit_answers::HintValidation::Pedantic);
        explicit_value
      },
      &mut BezPen::default(),
    )?;
    ::core::result::Result::Ok(())
  }

  #[test]
  fn empty_glyph_advance_unhinted() -> ::core::result::Result<(), &'static str> {
    let font = FontRef::new(console_core_font_fixtures::HVAR_WITH_TRUNCATED_ADVANCE_INDEX_MAP)
      .map_err(|_unreadable_fixture| "could not read glyph fixture")?;
    let outlines = font.outline_glyphs();
    let coords = [({
      let Ok(value) = NormalizedCoord::from_f32(0.5);
      value
    })];
    let gid = match font.charmap().map(' ') {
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
    let outline = match outlines.get(gid) {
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
    let map_err = outline
      .draw(
        (
          ({
            let Ok(explicit_value) = Size::new(24.0);
            explicit_value
          }),
          ({
            let Ok(explicit_value) = LocationRef::new(&coords);
            explicit_value
          }),
        ),
        &mut super::pen::NullPen,
      )
      .map_err(|_unreadable_fixture| "could not read glyph fixture")?;
    let advance = match map_err.advance_width {
      ::core::option::Option::Some(read_value) => read_value,
      ::core::option::Option::None => {
        return ::core::result::Result::Err(::core::concat!(
          ::core::file!(),
          ":",
          ::core::line!(),
          ": expected Some, found None"
        ));
      }
    };
    assert_eq!(advance, 10.796875);
    ::core::result::Result::Ok(())
  }

  #[test]
  fn empty_glyph_advance_hinted() -> ::core::result::Result<(), crate::outline::error::DrawError>
  {
    let font = FontRef::new(console_core_font_fixtures::HVAR_WITH_TRUNCATED_ADVANCE_INDEX_MAP)?;
    let outlines = font.outline_glyphs();
    let coords = [({
      let Ok(value) = NormalizedCoord::from_f32(0.5);
      value
    })];
    let hinter = HintingInstance::new(
      &outlines,
      {
        let Ok(explicit_value) = Size::new(24.0);
        explicit_value
      },
      {
        let Ok(explicit_value) = LocationRef::new(&coords);
        explicit_value
      },
      HintingOptions::default(),
    )?;
    let gid = ({
      let Ok(explicit_value) = font.charmap().map(' ');
      explicit_value
    })
    .ok_or(console_core_font_reading::ReadError::MalformedData(
      "fixture character has no glyph",
    ))?;
    let outline = ({
      let Ok(explicit_value) = outlines.get(gid);
      explicit_value
    })
    .ok_or(console_core_font_reading::ReadError::MalformedData(
      "fixture has no outline for the glyph",
    ))?;
    let draw = outline.draw(&hinter, &mut super::pen::NullPen)?;
    let advance =
      draw
        .advance_width
        .ok_or(console_core_font_reading::ReadError::MalformedData(
          "fixture has no outline for the glyph",
        ))?;
    assert_eq!(advance, 11.0);
    ::core::result::Result::Ok(())
  }

  #[doc = " Ensure we produce different TrueType outlines based on the"]
  #[doc = " fractional_size_hinting flag"]
  #[test]
  fn fractional_size_hinting_matters()
  -> ::core::result::Result<(), crate::outline::error::DrawError> {
    let font = FontRef::from_index(console_core_font_fixtures::TINOS_SUBSET, 0)?;
    let mut outlines = font.outline_glyphs();
    let instance = HintingInstance::new(
      &outlines,
      {
        let Ok(explicit_value) = Size::new(24.8);
        explicit_value
      },
      LocationRef::default(),
      HintingOptions::default(),
    )?;
    let Ok(gid) = GlyphId::new(2);
    let outline_with_fractional = {
      let glyf = match &mut outlines.kind {
        OutlineCollectionKind::Glyf(value) => value,
        OutlineCollectionKind::None
        | OutlineCollectionKind::Cff(_)
        | OutlineCollectionKind::Varc(_) => {
          return Err(
            <crate::outline::error::DrawError as ::core::convert::From<
              ::console_core_font_reading::ReadError,
            >>::from(console_core_font_reading::ReadError::MalformedData(
              "expected fixture OutlineCollectionKind::Glyf",
            )),
          );
        }
      };

      glyf.fractional_size_hinting = true;
      let mut pen = SvgPen::new();
      let outline = ({
        let Ok(explicit_value) = outlines.get(gid);
        explicit_value
      })
      .ok_or(console_core_font_reading::ReadError::MalformedData(
        "fixture has no outline for the glyph",
      ))?;

      match outline.draw(&instance, &mut pen) {
        ::core::result::Result::Ok(read_value) => read_value,
        ::core::result::Result::Err(read_error) => {
          return ::core::result::Result::Err(read_error);
        }
      };

      pen.to_string()
    };
    let outline_without_fractional = {
      let glyf = match &mut outlines.kind {
        OutlineCollectionKind::Glyf(value) => value,
        OutlineCollectionKind::None
        | OutlineCollectionKind::Cff(_)
        | OutlineCollectionKind::Varc(_) => {
          return Err(
            <crate::outline::error::DrawError as ::core::convert::From<
              ::console_core_font_reading::ReadError,
            >>::from(console_core_font_reading::ReadError::MalformedData(
              "expected fixture OutlineCollectionKind::Glyf",
            )),
          );
        }
      };

      glyf.fractional_size_hinting = false;
      let mut pen = SvgPen::new();
      let outline = ({
        let Ok(explicit_value) = outlines.get(gid);
        explicit_value
      })
      .ok_or(console_core_font_reading::ReadError::MalformedData(
        "fixture has no outline for the glyph",
      ))?;

      match outline.draw(&instance, &mut pen) {
        ::core::result::Result::Ok(read_value) => read_value,
        ::core::result::Result::Err(read_error) => {
          return ::core::result::Result::Err(read_error);
        }
      };

      pen.to_string()
    };
    assert_ne!(outline_with_fractional, outline_without_fractional);
    ::core::result::Result::Ok(())
  }

  #[test]
  fn cff2_advance_widths() -> Result<(), crate::outline::error::DrawError> {
    check_cff_hinted_and_unhinted_advance_widths(
      console_core_font_fixtures::CANTARELL_VF_TRIMMED,
      crate::explicit_answers::CompactFontVersion::Second,
    )?;
    Ok(())
  }

  #[test]
  fn cff_advance_widths() -> Result<(), crate::outline::error::DrawError> {
    check_cff_hinted_and_unhinted_advance_widths(
      console_core_font_fixtures::NOTO_SERIF_DISPLAY_TRIMMED,
      crate::explicit_answers::CompactFontVersion::First,
    )?;
    Ok(())
  }

  #[track_caller]
  fn check_cff_hinted_and_unhinted_advance_widths(
    font_data: &[u8],
    compact_font_version: crate::explicit_answers::CompactFontVersion,
  ) -> core::result::Result<(), crate::outline::error::DrawError> {
    let is_cff2 = matches!(
      compact_font_version,
      crate::explicit_answers::CompactFontVersion::Second
    );

    let font = FontRef::new(font_data)?;
    let outlines = font.outline_glyphs();

    let cff_outlines = match &outlines.kind {
      OutlineCollectionKind::Cff(value) => value,
      OutlineCollectionKind::None
      | OutlineCollectionKind::Glyf(_)
      | OutlineCollectionKind::Varc(_) => {
        return Err(
          <crate::outline::error::DrawError as ::core::convert::From<
            ::console_core_font_reading::ReadError,
          >>::from(console_core_font_reading::ReadError::MalformedData(
            "expected fixture OutlineCollectionKind::Cff",
          )),
        );
      }
    };

    let Ok(cff_outlines_is_cff2) = cff_outlines.is_cff2();
    assert_eq!(
      matches!(
        cff_outlines_is_cff2,
        crate::explicit_answers::Cff2Class::Cff2
      ),
      is_cff2
    );
    let Ok(size) = Size::new(16.0);
    let hinter = HintingInstance::new(
      &outlines,
      size,
      LocationRef::default(),
      HintingOptions::default(),
    )?;
    let Ok(num_glyphs) = console_core_number_conversion::wrapped::<_, u32>({
      let maximum = font.maxp()?;
      let Ok(value) = maximum.num_glyphs();
      value
    });
    assert!(num_glyphs > 0);

    for gid in 0..num_glyphs {
      let outline = ({
        let Ok(explicit_value) = outlines.get(
          <::console_core_font_reading::types::GlyphId as ::core::convert::From<
            ::core::primitive::u32,
          >>::from(gid),
        );
        explicit_value
      })
      .ok_or(console_core_font_reading::ReadError::MalformedData(
        "missing fixture glyph",
      ))?;
      let hinted_metrics = outline.draw(&hinter, &mut super::pen::NullPen)?;
      let hinted = hinted_metrics.advance_width.ok_or(
        console_core_font_reading::ReadError::MalformedData("missing advance width"),
      )?;
      let unhinted_metrics = outline.draw(
        {
          let Ok(explicit_value) = DrawSettings::unhinted(size, LocationRef::default());
          explicit_value
        },
        &mut super::pen::NullPen,
      )?;
      let unhinted = unhinted_metrics.advance_width.ok_or(
        console_core_font_reading::ReadError::MalformedData("missing advance width"),
      )?;
      assert_eq!(hinted.round(), hinted);
      assert!(
        (hinted - unhinted).abs() <= 0.5,
        "advance widths should be close, got hinted={hinted}, unhinted={unhinted} for gid {gid}"
      );
    }

    Ok(())
  }
}
