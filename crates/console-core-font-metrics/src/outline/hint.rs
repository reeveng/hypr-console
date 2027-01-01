//! Support for applying embedded hinting instructions.

use console_core_font_reading::array::FontSlice;
use console_core_never::Never;

use super::{
  AdjustedMetrics, DrawError, GlyphStyles, Hinting, LocationRef, NormalizedCoord,
  OutlineCollectionKind, OutlineGlyph, OutlineGlyphCollection, OutlineKind, OutlinePen, Size,
  autohint, cff,
  glyf::{self, FreeTypeScaler},
  pen::PathStyle,
};
use crate::alloc::{boxed::Box, vec::Vec};
use console_core_font_reading::types::Fixed;

#[doc = " Configuration settings for a hinting instance."]
#[derive(Clone, Default, Debug)]
pub struct HintingOptions {
  #[doc = " Specifies the hinting engine to use."]
  #[doc = ""]
  #[doc = " Defaults to [`Engine::AutoFallback`]."]
  pub engine: Engine,
  #[doc = " Defines the properties of the intended target of a hinted outline."]
  #[doc = ""]
  #[doc = " Defaults to a target with [`SmoothMode::Normal`] which is equivalent"]
  #[doc = " to `FT_RENDER_MODE_NORMAL` in FreeType."]
  pub target: Target,
}

impl From<Target> for HintingOptions {
  fn from(value: Target) -> Self {
    Self {
      engine: Engine::AutoFallback,
      target: value,
    }
  }
}

#[doc = " Specifies the backend to use when applying hints."]
#[derive(Clone, Default, Debug)]
pub enum Engine {
  #[doc = " The TrueType or PostScript interpreter."]
  Interpreter,
  #[doc = " The automatic hinter that performs just-in-time adjustment of"]
  #[doc = " outlines."]
  #[doc = ""]
  #[doc = " Glyph styles can be precomputed per font and may be provided here"]
  #[doc = " as an optimization to avoid recomputing them for each instance."]
  Auto(Option<GlyphStyles>),
  #[doc = " Selects the engine based on the same rules that FreeType uses when"]
  #[doc = " neither of the `FT_LOAD_NO_AUTOHINT` or `FT_LOAD_FORCE_AUTOHINT`"]
  #[doc = " load flags are specified."]
  #[doc = ""]
  #[doc = " Specifically, PostScript (CFF/CFF2) fonts will always use the hinting"]
  #[doc = " engine in the PostScript interpreter and TrueType fonts will use the"]
  #[doc = " interpreter for TrueType instructions if one of the `fpgm` or `prep`"]
  #[doc = " tables is non-empty, falling back to the automatic hinter otherwise."]
  #[doc = ""]
  #[doc = " This uses [`OutlineGlyphCollection::prefer_interpreter`] to make a"]
  #[doc = " selection."]
  #[default]
  AutoFallback,
}

impl Engine {
  #[doc = " Converts the `AutoFallback` variant into either `Interpreter` or"]
  #[doc = " `Auto` based on the given outline set's preference for interpreter"]
  #[doc = " mode."]
  #[must_use]
  fn resolve_auto_fallback(
    self,
    outlines: &OutlineGlyphCollection,
  ) -> core::result::Result<Engine, Never> {
    Ok(match self {
      Self::Interpreter => Self::Interpreter,
      Self::Auto(styles) => Self::Auto(styles),
      Self::AutoFallback => {
        let Ok(prefer_interpreter) = outlines.prefer_interpreter();

        match prefer_interpreter {
          crate::explicit_answers::HintPreference::PreferInterpreter => Self::Interpreter,
          crate::explicit_answers::HintPreference::PreferAutoHint => Self::Auto(None),
        }
      }
    })
  }
}

impl From<Engine> for HintingOptions {
  fn from(value: Engine) -> Self {
    Self {
      engine: value,
      target: Default::default(),
    }
  }
}

pub use console_core_font_hinting::{LinearMetrics, SmoothMode, SymmetricRendering, Target};

#[doc = " Modes that control hinting when using embedded instructions."]
#[doc = ""]
#[doc = " Only the TrueType interpreter supports all hinting modes."]
#[doc = ""]
#[doc = " # FreeType compatibility"]
#[doc = ""]
#[doc = " The following table describes how to map FreeType hinting modes:"]
#[doc = ""]
#[doc = " | FreeType mode         | Variant                                                                              |"]
#[doc = " |-----------------------|--------------------------------------------------------------------------------------|"]
#[doc = " | FT_LOAD_TARGET_MONO   | Strong                                                                               |"]
#[doc = " | FT_LOAD_TARGET_NORMAL | Smooth { lcd_subpixel: None, linear_metrics: LinearMetrics::Hint }                        |"]
#[doc = " | FT_LOAD_TARGET_LCD    | Smooth { lcd_subpixel: Some(LcdLayout::Horizontal), linear_metrics: LinearMetrics::Hint } |"]
#[doc = " | FT_LOAD_TARGET_LCD_V  | Smooth { lcd_subpixel: Some(LcdLayout::Vertical), linear_metrics: LinearMetrics::Hint }   |"]
#[doc = ""]
#[doc = " Note: `FT_LOAD_TARGET_LIGHT` is equivalent to `FT_LOAD_TARGET_NORMAL` since"]
#[doc = " FreeType 2.7."]
#[doc = ""]
#[doc = " The default value of this type is equivalent to `FT_LOAD_TARGET_NORMAL`."]
#[doc(hidden)]
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum HintingMode {
  #[doc = " Strong hinting mode that should only be used for aliased, monochromatic"]
  #[doc = " rasterization."]
  #[doc = ""]
  #[doc = " Corresponds to `FT_LOAD_TARGET_MONO` in FreeType."]
  Strong,
  #[doc = " Lighter hinting mode that is intended for anti-aliased rasterization."]
  Smooth {
    #[doc = " If set, enables support for optimized hinting that takes advantage"]
    #[doc = " of subpixel layouts in LCD displays and corresponds to"]
    #[doc = " `FT_LOAD_TARGET_LCD` or `FT_LOAD_TARGET_LCD_V` in FreeType."]
    #[doc = ""]
    #[doc = " If unset, corresponds to `FT_LOAD_TARGET_NORMAL` in FreeType."]
    lcd_subpixel: Option<LcdLayout>,
    #[doc = " Preserving linear metrics prevents adjustment of the outline in the horizontal"]
    #[doc = " direction and preserves inter-glyph spacing."]
    #[doc = ""]
    #[doc = " This is useful for performing layout without concern that hinting"]
    #[doc = " will modify the advance width of a glyph. Specifically, it means"]
    #[doc = " that layout will not require evaluation of glyph outlines."]
    #[doc = ""]
    #[doc = " FreeType has no corresponding setting."]
    linear_metrics: LinearMetrics,
  },
}

impl Default for HintingMode {
  fn default() -> Self {
    Self::Smooth {
      lcd_subpixel: None,
      linear_metrics: LinearMetrics::Hint,
    }
  }
}

impl From<HintingMode> for HintingOptions {
  fn from(value: HintingMode) -> Self {
    let target = match value {
      HintingMode::Strong => Target::Mono,
      HintingMode::Smooth {
        lcd_subpixel,
        linear_metrics,
      } => {
        let mode = match lcd_subpixel {
          Some(LcdLayout::Horizontal) => SmoothMode::Lcd,
          Some(LcdLayout::Vertical) => SmoothMode::VerticalLcd,
          None => SmoothMode::Normal,
        };
        Target::Smooth {
          mode,
          linear_metrics,
          symmetric_rendering: SymmetricRendering::Enabled,
        }
      }
    };
    <crate::outline::hint::HintingOptions as ::core::convert::From<
      ::console_core_font_hinting::Target,
    >>::from(target)
  }
}

#[doc = " Specifies direction of pixel layout for LCD based subpixel hinting."]
#[doc(hidden)]
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum LcdLayout {
  #[doc = " Subpixels are ordered horizontally."]
  #[doc = ""]
  #[doc = " Corresponds to `FT_LOAD_TARGET_LCD` in FreeType."]
  Horizontal,
  #[doc = " Subpixels are ordered vertically."]
  #[doc = ""]
  #[doc = " Corresponds to `FT_LOAD_TARGET_LCD_V` in FreeType."]
  Vertical,
}

#[doc = " Hinting instance that uses information embedded in the font to perform"]
#[doc = " grid-fitting."]
#[derive(Clone)]
pub struct HintingInstance {
  size: Size,
  coords: Vec<NormalizedCoord>,
  target: Target,
  kind: HinterKind,
}

impl HintingInstance {
  #[doc = " Creates a new embedded hinting instance for the given outline"]
  #[doc = " collection, size, location in variation space and hinting mode."]
  pub fn new<'a>(
    outline_glyphs: &OutlineGlyphCollection,
    size: Size,
    location: impl Into<LocationRef<'a>>,
    options: impl Into<HintingOptions>,
  ) -> Result<Self, DrawError> {
    let options_2 =
      <_ as ::core::convert::Into<crate::outline::hint::HintingOptions>>::into(options);
    let mut hinter = Self {
      size: ({
        let Ok(explicit_value) = Size::unscaled();
        explicit_value
      }),
      coords: vec![],
      target: options_2.target,
      kind: HinterKind::None,
    };
    hinter.reconfigure(outline_glyphs, size, location, options_2)?;
    Ok(hinter)
  }

  #[doc = " Returns the currently configured size."]
  #[must_use]
  pub fn size(&self) -> core::result::Result<Size, Never> {
    Ok(self.size)
  }

  #[doc = " Returns the currently configured normalized location in variation space."]
  #[must_use]
  pub fn location(&self) -> core::result::Result<LocationRef<'_>, Never> {
    let Ok(explicit_value) = LocationRef::new(&self.coords);

    Ok(explicit_value)
  }

  #[doc = " Returns the currently configured hinting target."]
  #[must_use]
  pub fn target(&self) -> core::result::Result<Target, Never> {
    Ok(self.target)
  }

  #[doc = " Resets the hinter state for a new font instance with the given"]
  #[doc = " outline collection and settings."]
  pub fn reconfigure<'a>(
    &mut self,
    outlines: &OutlineGlyphCollection,
    size: Size,
    location: impl Into<LocationRef<'a>>,
    options: impl Into<HintingOptions>,
  ) -> Result<(), DrawError> {
    self.size = size;
    self.coords.clear();
    self.coords.extend_from_slice({
      let Ok(explicit_value) =
        <_ as ::core::convert::Into<crate::instance::LocationRef<'_>>>::into(location)
          .effective_coords();
      explicit_value
    });
    let options_2 =
      <_ as ::core::convert::Into<crate::outline::hint::HintingOptions>>::into(options);
    self.target = options_2.target;
    let Ok(engine) = options_2.engine.resolve_auto_fallback(outlines);

    let current_kind = core::mem::replace(&mut self.kind, HinterKind::None);

    match engine {
      Engine::Interpreter => match &outlines.kind {
        OutlineCollectionKind::Glyf(glyf) => {
          let mut hint_instance = match current_kind {
            HinterKind::Glyf(instance) => instance,
            HinterKind::None | HinterKind::Cff(_) | HinterKind::Varc | HinterKind::Auto(_) => {
              Box::<glyf::HintInstance>::default()
            }
          };
          let Ok(ppem) = size.ppem();
          let Ok(glyf_compute_hinted_scale) = glyf.compute_hinted_scale(ppem);
          let Ok(scale) = glyf_compute_hinted_scale.to_bits();

          let rounded_ppem = i32::wrapping_shr(
            i32::wrapping_add(
              {
                let Ok(fixed_value) = Fixed::from_bits(scale);
                let Ok(units) = glyf.units_per_em();
                let Ok(em) = Fixed::from_bits(i32::from(units));
                let Ok(value) = (fixed_value * em).to_bits();
                value
              },
              32,
            ),
            6_u32,
          );
          let Ok(fixed_value_2) = Fixed::from_bits(scale);
          hint_instance.reconfigure(
            &glyf.program,
            console_core_font_hinting::Scale {
              factor: fixed_value_2,
              ppem: rounded_ppem,
            },
            self.target,
            &self.coords,
          )?;
          self.kind = HinterKind::Glyf(hint_instance);
        }
        OutlineCollectionKind::Cff(cff) => {
          let mut subfonts = match current_kind {
            HinterKind::Cff(subfonts) => subfonts,
            HinterKind::None | HinterKind::Glyf(_) | HinterKind::Varc | HinterKind::Auto(_) => {
              vec![]
            }
          };
          subfonts.clear();
          let Ok(ppem) = size.ppem();

          let Ok(cff_subfont_count) = cff.subfont_count();

          for i in 0..(cff_subfont_count) {
            let subfont = cff.subfont(i, ppem, &self.coords)?;
            subfonts.push(subfont);
          }

          self.kind = HinterKind::Cff(subfonts);
        }
        OutlineCollectionKind::Varc(..) => {
          self.kind = HinterKind::Varc;
        }
        OutlineCollectionKind::None => {}
      },
      Engine::Auto(styles) => {
        let font = {
          let Ok(explicit_value) = outlines.font();

          match explicit_value {
            Some(font) => font,
            None => return Ok(()),
          }
        };
        let Ok(instance) = autohint::Instance::new(
          font,
          outlines,
          #[cfg(not(feature = "std"))]
          &self.coords,
          self.target,
          styles,
        );
        self.kind = HinterKind::Auto(instance);
      }
      Engine::AutoFallback => {}
    }

    Ok(())
  }

  #[doc = " Returns true if hinting should actually be applied for this instance."]
  #[doc = ""]
  #[doc = " Some TrueType fonts disable hinting dynamically based on the instance"]
  #[doc = " configuration."]
  #[must_use]
  pub fn is_enabled(&self) -> core::result::Result<crate::explicit_answers::Switch, Never> {
    Ok(crate::explicit_answers::Switch::from(match &self.kind {
      HinterKind::Glyf(instance) => {
        let Ok(execution) = instance.execution();

        matches!(execution, console_core_font_hinting::Execution::Enabled)
      }
      HinterKind::Cff(_) | HinterKind::Auto(_) | HinterKind::Varc => true,
      HinterKind::None => false,
    }))
  }

  pub(super) fn draw(
    &self,
    glyph: &OutlineGlyph,
    memory: Option<&mut [u8]>,
    path_style: PathStyle,
    pen: &mut impl OutlinePen,
    hint_validation: crate::explicit_answers::HintValidation,
  ) -> Result<AdjustedMetrics, DrawError> {
    let is_pedantic = matches!(
      hint_validation,
      crate::explicit_answers::HintValidation::Pedantic
    );

    let Ok(ppem) = self.size.ppem();
    let coords = self.coords.as_slice();

    match (&self.kind, &glyph.kind) {
      (HinterKind::Auto(instance), _) => instance.draw(self.size, coords, glyph, path_style, pen),
      (HinterKind::Glyf(instance), OutlineKind::Glyf(glyf, outline)) => {
        match crate::explicit_answers::PatternMatch::from(matches!(
          path_style,
          PathStyle::HarfBuzz
        )) {
          crate::explicit_answers::PatternMatch::Matched => {
            return Err(DrawError::HarfBuzzHintingUnsupported);
          }
          crate::explicit_answers::PatternMatch::Mismatched => {}
        }

        {
          let Ok(explicit_value) =
            super::with_temporary_memory(glyph, Hinting::Embedded, memory, pen, |buf, pen_2| {
              let hinted = FreeTypeScaler::hinted(
                glyf,
                outline,
                buf,
                ppem,
                coords,
                instance,
                crate::explicit_answers::HintValidation::from(is_pedantic),
              )?;
              let scaled_outline = hinted.scale(&outline.glyph, outline.glyph_id)?;
              scaled_outline.to_path(path_style, pen_2)?;
              Ok(AdjustedMetrics {
                has_overlaps: outline.has_overlaps,
                lsb: Some({
                  let Ok(value) = ({
                    let Ok(explicit_value) = scaled_outline.adjusted_lsb();
                    explicit_value
                  })
                  .to_f32();
                  value
                }),

                advance_width: Some({
                  let Ok(value) = ({
                    let Ok(value) = ({
                      let Ok(explicit_value) = scaled_outline.adjusted_advance_width();
                      explicit_value
                    })
                    .round();
                    value
                  })
                  .to_f32();
                  value
                }),
              })
            });
          explicit_value
        }
      }
      (HinterKind::Cff(subfonts), OutlineKind::Cff(cff, glyph_id, subfont_ix)) => {
        let subfont = match subfonts.font_record(u64::from(*subfont_ix)) {
          Ok(subfont) => subfont,
          Err(_out_of_bounds) => return Err(DrawError::NoSources),
        };
        let advance_width = cff.draw(
          subfont,
          *glyph_id,
          &self.coords,
          crate::explicit_answers::OutlineHinting::Hinted,
          pen,
        )?;
        Ok(AdjustedMetrics {
          has_overlaps: false,
          lsb: None,
          advance_width,
        })
      }
      (HinterKind::Varc, OutlineKind::Varc(varc, outline)) => {
        let Ok(explicit_value) =
          super::with_temporary_memory(glyph, Hinting::None, memory, pen, |buf, pen_3| {
            varc.draw(super::varc::VarcDraw {
              outline,
              buf,
              size: self.size,
              coords: &self.coords,
              path_style,
              pen: pen_3,
            })?;
            Ok(AdjustedMetrics::default())
          });
        explicit_value
      }
      _ => Err(DrawError::NoSources),
    }
  }
}

#[derive(Clone)]
enum HinterKind {
  #[doc = " Represents a hinting instance that is associated with an empty outline"]
  #[doc = " collection."]
  None,
  Glyf(Box<glyf::HintInstance>),
  Cff(Vec<cff::Subfont>),
  Varc,
  Auto(autohint::Instance),
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::{
    FontRef, GlyphId, MetadataProvider,
    console_core_font_reading::TableProvider,
    outline::{
      DrawSettings,
      pen::{NullPen, SvgPen},
    },
  };

  #[test]
  fn ignore_hdmx_when_back_compat_enabled()
  -> ::core::result::Result<(), crate::outline::error::DrawError> {
    let font = FontRef::new(console_core_font_fixtures::TINOS_SUBSET)?;
    let outlines = font.outline_glyphs();

    let gid = ({
      let Ok(explicit_value) = font.charmap().map('"');
      explicit_value
    })
    .ok_or(console_core_font_reading::ReadError::MalformedData(
      "fixture character has no glyph",
    ))?;
    let font_size = 16;
    let metrics = prepare_metrics(&outlines, gid, font_size)?;

    let scaler_advance =
      metrics
        .advance_width
        .ok_or(console_core_font_reading::ReadError::MalformedData(
          "missing horizontal metric",
        ))?;
    assert_eq!(scaler_advance, 7.0);
    let hdmx_advance = prepare_hdmx_advance(&font, gid, font_size)?;
    assert_eq!(hdmx_advance, 5);
    ::core::result::Result::Ok(())
  }

  #[cfg(test)]
  fn prepare_metrics(
    outlines: &OutlineGlyphCollection<'_>,
    gid: GlyphId,
    font_size: u8,
  ) -> ::core::result::Result<AdjustedMetrics, crate::outline::error::DrawError> {
    let hinter = HintingInstance::new(
      outlines,
      {
        let Ok(explicit_value) = Size::new(f32::from(font_size));
        explicit_value
      },
      LocationRef::default(),
      HintingOptions::default(),
    )?;

    let tt_hinter = match &hinter.kind {
      HinterKind::Glyf(value) => value,
      HinterKind::None | HinterKind::Cff(_) | HinterKind::Varc | HinterKind::Auto(_) => {
        return Err(
          <crate::outline::error::DrawError as ::core::convert::From<
            ::console_core_font_reading::ReadError,
          >>::from(console_core_font_reading::ReadError::MalformedData(
            "expected fixture HinterKind::Glyf",
          )),
        );
      }
    };

    assert_eq!(
      tt_hinter.backward_compatibility(),
      Ok(console_core_font_hinting::BackwardCompatibility::Enabled)
    );
    let outline = ({
      let Ok(explicit_value) = outlines.get(gid);
      explicit_value
    })
    .ok_or(console_core_font_reading::ReadError::MalformedData(
      "fixture has no outline for the glyph",
    ))?;
    outline.draw(&hinter, &mut NullPen)
  }

  #[cfg(test)]
  fn prepare_hdmx_advance(
    font: &FontRef<'_>,
    gid: GlyphId,
    font_size: u8,
  ) -> ::core::result::Result<u8, crate::outline::error::DrawError> {
    let hdmx = font.hdmx()?;
    let Ok(parsed_record_for_size) = hdmx.record_for_size(font_size);
    let record_for_size = parsed_record_for_size.ok_or(
      console_core_font_reading::ReadError::MalformedData("missing glyph fixture data"),
    )?;
    let Ok(parsed_widths) = record_for_size.widths();
    let hdmx_advance = ::core::result::Result::<&_, _>::copied(
      parsed_widths
        .get({
          let Ok(position) = console_core_number_conversion::index({
            let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>({
              let Ok(value) = gid.to_u32();
              value
            });
            migrated_value
          });
          position
        })
        .ok_or(console_core_font_reading::ReadError::OutOfBounds),
    )?;
    Ok(hdmx_advance)
  }

  #[test]
  fn round_advance_when_prep_disables_hinting()
  -> ::core::result::Result<(), crate::outline::error::DrawError> {
    let font = FontRef::new(console_core_font_fixtures::TINOS_SUBSET)?;
    let outlines = font.outline_glyphs();
    let gid = ({
      let Ok(explicit_value) = font.charmap().map('"');
      explicit_value
    })
    .ok_or(console_core_font_reading::ReadError::MalformedData(
      "fixture character has no glyph",
    ))?;
    let Ok(size) = Size::new(16.0);
    let location = LocationRef::default();
    let mut hinter = HintingInstance::new(&outlines, size, location, HintingOptions::default())?;

    let tt_hinter = match &mut hinter.kind {
      HinterKind::Glyf(value) => value,
      HinterKind::None | HinterKind::Cff(_) | HinterKind::Varc | HinterKind::Auto(_) => {
        return Err(
          <crate::outline::error::DrawError as ::core::convert::From<
            ::console_core_font_reading::ReadError,
          >>::from(console_core_font_reading::ReadError::MalformedData(
            "expected fixture HinterKind::Glyf",
          )),
        );
      }
    };

    let ::core::result::Result::Ok(()) = tt_hinter.simulate_prep_flag_suppress_hinting();
    check_hinter(&outlines, gid, size, location, &hinter)
  }

  #[cfg(test)]
  fn check_hinter(
    outlines: &OutlineGlyphCollection<'_>,
    gid: GlyphId,
    size: Size,
    location: LocationRef<'_>,
    hinter: &HintingInstance,
  ) -> ::core::result::Result<(), crate::outline::error::DrawError> {
    let outline = ({
      let Ok(explicit_value) = outlines.get(gid);
      explicit_value
    })
    .ok_or(console_core_font_reading::ReadError::MalformedData(
      "fixture has no outline for the glyph",
    ))?;

    let metrics = outline.draw(hinter, &mut NullPen)?;
    assert_eq!(metrics.advance_width, Some(7.0));

    let metrics_2 = outline.draw(
      {
        let Ok(explicit_value) = DrawSettings::unhinted(size, location);
        explicit_value
      },
      &mut NullPen,
    )?;
    assert_eq!(metrics_2.advance_width, Some(6.53125));
    ::core::result::Result::Ok(())
  }

  #[test]
  fn hint_fractional_font_size() -> ::core::result::Result<(), crate::outline::error::DrawError> {
    let font = FontRef::new(console_core_font_fixtures::COUSINE_HINT_SUBSET)?;
    let outlines = font.outline_glyphs();
    let Ok(gid) = GlyphId::new(1);
    let Ok(size) = Size::new(24.8);
    let location = LocationRef::default();
    let hinter = HintingInstance::new(&outlines, size, location, HintingOptions::default())?;
    let outline = ({
      let Ok(explicit_value) = outlines.get(gid);
      explicit_value
    })
    .ok_or(console_core_font_reading::ReadError::MalformedData(
      "fixture has no outline for the glyph",
    ))?;
    let Ok(mut pen) = SvgPen::new();
    outline.draw(&hinter, &mut pen)?;
    assert_eq!(
      pen.to_string(),
      "M12.65625,11.015625 Q11.296875,11.421875 10.078125,11.421875 Q8.140625,11.421875 6.9375,9.9375 Q5.734375,8.46875 5.734375,6.1875 L5.734375,0 L3.5625,0 L3.5625,8.421875 Q3.5625,9.328125 3.390625,10.5625 Q3.234375,11.8125 2.9375,13 L5,13 Q5.484375,11.34375 5.578125,10 L5.640625,10 Q6.25,11.25 6.828125,11.828125 Q7.40625,12.40625 8.203125,12.703125 Q9.015625,13 10.15625,13 Q11.421875,13 12.65625,13 Z"
    );
    ::core::result::Result::Ok(())
  }
}
