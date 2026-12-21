//! Scaling support for TrueType outlines.

mod deltas;
mod memory;
mod outline;

use crate::explicit_answers::{Flag, HintPreference, HintValidation, Requirements, UpperBound};
use console_core_computer_concepts::Equality;
use console_core_font_hinting::{FontProgram, GlyphKind};
pub use console_core_font_hinting::{HintError, HintInstance, HintOutline};
use console_core_font_reading::{FontRef, ReadError};
use console_core_never::Never;
pub use outline::{Outline, ScaledOutline};

use super::{DrawError, GlyphHMetrics, Hinting};
use crate::GLYF_COMPOSITE_RECURSION_LIMIT;
use memory::{FreeTypeOutlineMemory, HarfBuzzOutlineMemory};

use console_core_font_reading::{
  TableProvider,
  tables::{
    glyf::{Anchor, CompositeGlyph, CompositeGlyphFlags, Glyf, Glyph, PointMarker, SimpleGlyph},
    gvar::Gvar,
    hdmx::Hdmx,
    loca::Loca,
  },
  types::{F2Dot14, F26Dot6, Fixed, GlyphId, Point},
};

#[doc = " Number of phantom points generated at the end of an outline."]
pub const PHANTOM_POINT_COUNT: u64 = 4;

#[doc = " Scaler state for TrueType outlines."]
#[derive(Clone)]
#[cfg_attr(
  dylint_lib = "explicit048_no_unreal_state",
  expect(
    explicit048_no_unreal_state,
    reason = "Variation and device metric tables are optional independently of interpreter preference and fractional sizing"
  )
)]
pub struct Outlines<'a> {
  pub(crate) font: FontRef<'a>,
  pub(crate) glyph_metrics: GlyphHMetrics<'a>,
  loca: Loca<'a>,
  glyf: Glyf<'a>,
  gvar: Option<Gvar<'a>>,
  hdmx: Option<Hdmx<'a>>,
  pub(crate) program: FontProgram<'a>,
  glyph_count: u16,
  units_per_em: u16,
  os2_vmetrics: [i16; 2],
  prefer_interpreter: bool,
  pub(crate) fractional_size_hinting: bool,
}

impl<'a> Outlines<'a> {
  #[must_use]
  pub fn new(font: &FontRef<'a>) -> Result<Option<Self>, Never> {
    let head = match match font.head() {
      Ok(value_) => Some(value_),
      Err(_unreadable_font_data) => None,
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };

    let Ok(flags) = head.flags();
    let Ok(integer_ppem) =
      flags.contains(console_core_font_reading::tables::head::Flags::FORCE_INTEGER_PPEM);
    let fractional_size_hinting =
      matches!(integer_ppem, console_core_font_reading::Presence::Absent);
    let loca_format = match head.index_to_loc_format() {
      Ok(1) => console_core_font_reading::tables::loca::OffsetFormat::Long,
      Ok(_) => console_core_font_reading::tables::loca::OffsetFormat::Short,
    };
    let loca = match match font.loca(loca_format) {
      Ok(value_) => Some(value_),
      Err(_unreadable_font_data) => None,
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };
    let glyf = match match font.glyf() {
      Ok(value_) => Some(value_),
      Err(_unreadable_font_data) => None,
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };
    let glyph_metrics = {
      let Ok(explicit_value) = GlyphHMetrics::new(font);

      match explicit_value {
        Some(explicit_value_2) => explicit_value_2,
        None => return Ok(None),
      }
    };
    let glyph_count = match font.maxp().map(|maxp| {
      let Ok(value) = maxp.num_glyphs();
      value
    }) {
      Ok(value) => value,
      Err(_missing_maxp_table) => Default::default(),
    };
    let os2_vmetrics = match font.os2().map(|os2| {
      let Ok(s_typo_ascender) = os2.s_typo_ascender();
      let Ok(s_typo_descender) = os2.s_typo_descender();

      [s_typo_ascender, s_typo_descender]
    }) {
      Ok(value) => value,
      Err(_missing_os2_table) => Default::default(),
    };
    let program = match FontProgram::new(font) {
      Ok(program) => program,
      Err(_malformed_program) => return Ok(None),
    };
    let Ok(instructions) = program.instruction_presence();
    let prefer_interpreter = matches!(
      instructions,
      console_core_font_hinting::InstructionPresence::Present
    );

    Ok(Some(Self {
      font: font.clone(),
      glyph_metrics,
      loca,
      glyf,
      gvar: match font.gvar() {
        Ok(value_) => Some(value_),
        Err(_unreadable_font_data) => None,
      },
      hdmx: match font.hdmx() {
        Ok(value_) => Some(value_),
        Err(_unreadable_font_data) => None,
      },
      program,
      glyph_count: (glyph_count),
      units_per_em: ({
        let Ok(value) = (match match font.head() {
          Ok(value_) => Some(value_),
          Err(_unreadable_font_data) => None,
        } {
          Some(explicit_value) => explicit_value,
          None => return Ok(None),
        })
        .units_per_em();
        value
      }),
      os2_vmetrics,
      prefer_interpreter,
      fractional_size_hinting,
    }))
  }

  #[must_use]
  pub fn units_per_em(&self) -> Result<u16, Never> {
    Ok(self.units_per_em)
  }

  #[must_use]
  pub fn glyph_count(&self) -> Result<u64, Never> {
    let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(self.glyph_count);

    Ok(migrated_value)
  }

  #[must_use]
  pub fn prefer_interpreter(&self) -> Result<HintPreference, Never> {
    Ok(HintPreference::from(self.prefer_interpreter))
  }

  pub fn outline(&self, glyph_id: GlyphId) -> Result<Outline<'a>, DrawError> {
    let mut outline = Outline {
      glyph_id,
      has_variations: self.gvar.is_some(),
      ..Default::default()
    };
    let glyph = self.loca.get_glyf(glyph_id, &self.glyf)?;

    match glyph.as_ref() {
      Some(glyph_2) => {
        self.outline_rec(
          glyph_2,
          &mut outline,
          crate::arguments::ComponentDepth {
            component_depth: 0,
            recurse_depth: 0,
          },
        )?;
      }
      None => {}
    }

    outline.points = outline.points.wrapping_add(PHANTOM_POINT_COUNT);
    let Ok(max_stack) = self.program.max_stack_elements();
    let Ok(max_stack_size) = console_core_number_conversion::fitted::<_, u64>(max_stack);
    outline.max_stack = max_stack_size;
    let Ok(cvt_count) = self.program.cvt_count();
    let Ok(cvt_count_size) = console_core_number_conversion::fitted::<_, u64>(cvt_count);
    outline.cvt_count = cvt_count_size;
    let Ok(storage_count) = self.program.storage_count();
    let Ok(storage_count_size) = console_core_number_conversion::fitted::<_, u64>(storage_count);
    outline.storage_count = storage_count_size;
    let Ok(max_twilight_points) = self.program.twilight_count();
    let Ok(max_twilight_points_size) =
      console_core_number_conversion::fitted::<_, u64>(max_twilight_points);
    outline.max_twilight_points = max_twilight_points_size;
    outline.glyph = glyph;
    Ok(outline)
  }

  #[must_use]
  pub fn compute_scale(&self, ppem: Option<f32>) -> Result<Scale26Dot6, Never> {
    let Ok(explicit_value) = Scale26Dot6::new(ppem, self.units_per_em);

    Ok(explicit_value)
  }

  #[must_use]
  pub fn compute_hinted_scale(&self, ppem: Option<f32>) -> Result<Scale26Dot6, Never> {
    match ppem {
      Some(ppem_2) => match Flag::from(self.fractional_size_hinting) {
        Flag::Clear => {
          return self.compute_scale(Some({
            let Ok(value) = ({
              let Ok(f26dot6_value) = F26Dot6::from_f64(f64::from(ppem_2));
              let Ok(value) = f26dot6_value.round();
              value
            })
            .to_f32();
            value
          }));
        }
        Flag::Set => {}
      },
      None => {}
    }

    self.compute_scale(ppem)
  }
}

impl Outlines<'_> {
  #[cfg_attr(
    dylint_lib = "explicit049_no_recursion",
    expect(
      explicit049_no_recursion,
      reason = "Every composite child increments recurse_depth and the GLYF limit is checked before decoding"
    )
  )]
  fn outline_rec(
    &self,
    glyph: &Glyph,
    outline: &mut Outline,
    crate::arguments::ComponentDepth {
      component_depth,
      recurse_depth,
    }: crate::arguments::ComponentDepth,
  ) -> Result<(), DrawError> {
    match UpperBound::from(recurse_depth > GLYF_COMPOSITE_RECURSION_LIMIT) {
      UpperBound::Above => {
        return Err(DrawError::RecursionLimitExceeded(outline.glyph_id));
      }
      UpperBound::NotAbove => {}
    }

    match glyph {
      Glyph::Simple(simple) => {
        let num_points = simple.num_points();
        let num_points_with_phantom = u64::wrapping_add(num_points, PHANTOM_POINT_COUNT);
        outline.max_simple_points = outline.max_simple_points.max(num_points_with_phantom);

        {
          let amount = num_points;
          outline.points = outline.points.wrapping_add(amount);
        };

        {
          let Ok(fixed_index) = console_core_number_conversion::fixed_index(
            ({
              let Ok(explicit_value) = simple.end_pts_of_contours();
              explicit_value
            })
            .len(),
          );
          let amount = fixed_index;
          outline.contours = outline.contours.wrapping_add(amount);
        };

        outline.has_hinting = outline.has_hinting
          || ({
            let Ok(explicit_value) = simple.instruction_length();
            explicit_value
          }) != 0;
        outline.max_other_points = outline.max_other_points.max(num_points_with_phantom);
        outline.has_overlaps |= matches!(
          simple.overlap_flag(),
          console_core_font_reading::Presence::Present
        );
      }
      Glyph::Composite(composite) => {
        let (mut count, instructions) = composite.count_and_instructions();

        {
          let amount = PHANTOM_POINT_COUNT;
          count = u64::wrapping_add(count, amount);
        };

        let point_base = outline.points;

        for (component, flags) in composite.component_glyphs_and_flags() {
          let Ok(overlap) = flags.contains(CompositeGlyphFlags::OVERLAP_COMPOUND);
          outline.has_overlaps |= overlap == console_core_font_reading::Presence::Present;
          let component_glyph = self.loca.get_glyf(
            <::console_core_font_reading::types::GlyphId as ::core::convert::From<
              ::console_core_font_reading::types::GlyphId16,
            >>::from(component),
            &self.glyf,
          )?;
          let component_glyph_3 = match component_glyph {
            Some(component_glyph_2) => component_glyph_2,
            None => continue,
          };
          self.outline_rec(
            &component_glyph_3,
            outline,
            crate::arguments::ComponentDepth {
              component_depth: component_depth.wrapping_add(count),
              recurse_depth: recurse_depth.wrapping_add(1),
            },
          )?;
        }

        let has_hinting = !match instructions {
          Some(present) => present,
          None => &[],
        }
        .is_empty();

        match crate::explicit_answers::Presence::from(has_hinting) {
          crate::explicit_answers::Presence::Present => {
            let num_points_in_composite = outline
              .points
              .wrapping_sub(point_base)
              .wrapping_add(PHANTOM_POINT_COUNT);
            outline.max_other_points = outline.max_other_points.max(num_points_in_composite);
          }
          crate::explicit_answers::Presence::Absent => {}
        }

        outline.max_component_delta_stack = outline
          .max_component_delta_stack
          .max(component_depth.wrapping_add(count));
        outline.has_hinting = outline.has_hinting || has_hinting;
      }
    }

    Ok(())
  }

  #[must_use]
  fn hdmx_width(
    &self,
    crate::instance::PixelsPerEm(ppem): crate::instance::PixelsPerEm,
    glyph_id: GlyphId,
  ) -> Result<Option<u8>, Never> {
    let hdmx = match self.hdmx.as_ref() {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };
    let Ok(ppem_u8) = console_core_number_conversion::toward_zero_u8(f64::from(ppem));

    Ok(
      match Equality::from(matches!(
        f32::from(ppem_u8).partial_cmp(&ppem),
        Some(core::cmp::Ordering::Equal)
      )) {
        Equality::Equal => ((match hdmx.record_for_size(ppem_u8) {
          Some(explicit_value) => explicit_value,
          None => return Ok(None),
        })
        .widths
        .get({
          let Ok(position) = console_core_number_conversion::index({
            let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>({
              let Ok(value) = glyph_id.to_u32();
              value
            });
            migrated_value
          });
          position
        }))
        .copied(),
        Equality::Unequal => None,
      },
    )
  }
}

trait Scaler {
  fn outlines(&self) -> &Outlines<'_>;

  fn setup_phantom_points(
    &mut self,
    bounds: [i16; 4],
    lsb: i32,
    advance: i32,
    tsb: i32,
    vadvance: i32,
  );

  fn load_empty(&mut self, glyph_id: GlyphId) -> Result<(), DrawError>;

  fn load_simple(&mut self, glyph: &SimpleGlyph, glyph_id: GlyphId) -> Result<(), DrawError>;

  fn load_composite(
    &mut self,
    glyph: &CompositeGlyph,
    glyph_id: GlyphId,
    recurse_depth: u64,
  ) -> Result<(), DrawError>;

  fn load(
    &mut self,
    glyph: &Option<Glyph>,
    glyph_id: GlyphId,
    recurse_depth: u64,
  ) -> Result<(), DrawError> {
    match UpperBound::from(recurse_depth > GLYF_COMPOSITE_RECURSION_LIMIT) {
      UpperBound::Above => {
        return Err(DrawError::RecursionLimitExceeded(glyph_id));
      }
      UpperBound::NotAbove => {}
    }

    let bounds = match &glyph {
      Some(glyph_2) => {
        let Ok(x_min) = glyph_2.x_min();
        let Ok(x_max) = glyph_2.x_max();
        let Ok(y_min) = glyph_2.y_min();
        let Ok(y_max) = glyph_2.y_max();

        [x_min, x_max, y_min, y_max]
      }
      None => [0; 4],
    };
    let outlines = self.outlines();
    let Ok(lsb) = outlines.glyph_metrics.lsb(glyph_id, &[]);
    let Ok(advance) = outlines.glyph_metrics.advance_width(glyph_id, &[]);
    let [ascent, descent] = outlines.os2_vmetrics.map(|x| {
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, i32>(x);
      migrated_value
    });
    let tsb = i32::wrapping_sub(ascent, {
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, i32>(match bounds {
        [_, _, _, _explicit_element, ..] => _explicit_element,
      });
      migrated_value
    });
    let vadvance = i32::wrapping_sub(ascent, descent);
    self.setup_phantom_points(bounds, lsb, advance, tsb, vadvance);

    match glyph {
      Some(Glyph::Simple(simple)) => self.load_simple(simple, glyph_id),
      Some(Glyph::Composite(composite)) => {
        self.load_composite(composite, glyph_id, recurse_depth)
      }
      None => self.load_empty(glyph_id),
    }
  }
}

#[doc = " f32 all the things. Hold your rounding. No hinting."]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "The scale factor is the ratio of the target size to units per em"
  )
)]
pub(crate) struct HarfBuzzScaler<'a> {
  outlines: &'a Outlines<'a>,
  memory: HarfBuzzOutlineMemory<'a>,
  coords: &'a [F2Dot14],
  point_count: u64,
  contour_count: u64,
  component_delta_count: u64,
  ppem: crate::instance::PixelsPerEm,
  scale: f32,
  #[doc = " Phantom points. These are 4 extra points appended to the end of an"]
  #[doc = " outline that allow the bytecode interpreter to produce hinted"]
  #[doc = " metrics."]
  #[doc = ""]
  #[doc = " See <https://learn.microsoft.com/en-us/typography/opentype/spec/tt_instructing_glyphs#phantom-points>"]
  phantom: [Point<f32>; 4],
}

impl<'a> HarfBuzzScaler<'a> {
  pub(crate) fn unhinted(
    outlines: &'a Outlines<'a>,
    outline: &'a Outline,
    buf: &'a mut [u8],
    ppem: Option<f32>,
    coords: &'a [F2Dot14],
  ) -> Result<Self, DrawError> {
    outline.ensure_point_count_limit()?;
    let scale = match Equality::from(outlines.units_per_em == 0) {
      Equality::Equal => 1.0,
      Equality::Unequal => match ppem.map(|ppem_2| ppem_2 / f32::from(outlines.units_per_em)) {
        Some(present) => present,
        None => 1.0,
      },
    };
    let memory = ({
      let Ok(explicit_value) = HarfBuzzOutlineMemory::new(outline, buf);
      explicit_value
    })
    .ok_or(DrawError::InsufficientMemory)?;
    Ok(Self {
      outlines,
      memory,
      coords,
      point_count: 0,
      contour_count: 0,
      component_delta_count: 0,
      ppem: crate::instance::PixelsPerEm(match ppem {
        Some(present) => present,
        None => 0.0,
      }),
      scale,
      phantom: Default::default(),
    })
  }

  pub(crate) fn scale(
    mut self,
    glyph: &Option<Glyph>,
    glyph_id: GlyphId,
  ) -> Result<ScaledOutline<'a, f32>, DrawError> {
    self.load(glyph, glyph_id, 0)?;
    Ok({
      let point = self
        .memory
        .points
        .get_mut({
          let Ok(position) = console_core_number_conversion::indices_to(..self.point_count);
          position
        })
        .ok_or(console_core_font_reading::ReadError::OutOfBounds)?;
      let outline_contours = self
        .memory
        .contours
        .get_mut({
          let Ok(position) = console_core_number_conversion::indices_to(..self.contour_count);
          position
        })
        .ok_or(console_core_font_reading::ReadError::OutOfBounds)?;
      let outline_flags = self
        .memory
        .flags
        .get_mut({
          let Ok(position) = console_core_number_conversion::indices_to(..self.point_count);
          position
        })
        .ok_or(console_core_font_reading::ReadError::OutOfBounds)?;
      let Ok(explicit_value) =
        ScaledOutline::new(point, self.phantom, outline_flags, outline_contours, {
          let Ok(explicit_value) = self.outlines.hdmx_width(self.ppem, glyph_id);
          explicit_value
        });
      explicit_value
    })
  }
}

#[doc = " Scales from font units to 26.6 fixed point with the given size."]
#[derive(Copy, Clone)]
pub(crate) struct Scale26Dot6 {
  scale: Fixed,
  #[doc = " True if we're actually applying a scale factor."]
  is_scaled: bool,
}

impl Scale26Dot6 {
  #[must_use]
  fn new(ppem: Option<f32>, units_per_em: u16) -> Result<Self, Never> {
    match ppem {
      Some(ppem_2) => match ::core::cmp::Ord::cmp(
        &::core::convert::identity(units_per_em),
        &::core::convert::identity(0),
      ) {
        ::core::cmp::Ordering::Greater => {
          return Ok(Self {
            scale: ({
              let Ok(value) = Fixed::from_bits({
                let Ok(migrated_value) =
                  console_core_number_conversion::toward_zero_i32(f64::from(ppem_2 * 64.));
                migrated_value
              });
              value
            }) / ({
              let Ok(value) = Fixed::from_bits({
                let Ok(migrated_value) =
                  console_core_number_conversion::wrapped::<_, i32>(units_per_em);
                migrated_value
              });
              value
            }),
            is_scaled: true,
          });
        }
        ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal => {}
      },
      None => {}
    }

    Ok(Self {
      scale: ({
        let Ok(value) = Fixed::from_bits(0x10000);
        value
      }),
      is_scaled: false,
    })
  }

  #[must_use]
  fn apply(&self, value: i32) -> Result<F26Dot6, Never> {
    let Ok(value_4) = F26Dot6::from_bits({
      let Ok(value_3) = ({
        let Ok(value_2) = Fixed::from_bits(value);
        value_2
      } * self.scale)
        .to_bits();
      value_3
    });

    Ok(value_4)
  }

  #[must_use]
  fn apply_point(&self, value: Point<i32>) -> Result<Point<F26Dot6>, Never> {
    let Ok(value_2) = Point::new(
      {
        let Ok(explicit_value) = self.apply(value.x);
        explicit_value
      },
      {
        let Ok(explicit_value) = self.apply(value.y);
        explicit_value
      },
    );

    Ok(value_2)
  }

  #[must_use]
  fn mul(&self, value: F26Dot6) -> Result<F26Dot6, Never> {
    let Ok(value_5) = F26Dot6::from_bits({
      let Ok(value_4) = (({
        let Ok(value_3) = Fixed::from_bits({
          let Ok(value_2) = value.to_bits();
          value_2
        });
        value_3
      }) * self.scale)
        .to_bits();
      value_4
    });

    Ok(value_5)
  }

  #[must_use]
  fn mul_point(&self, value: Point<F26Dot6>) -> Result<Point<F26Dot6>, Never> {
    let Ok(value_2) = Point::new(
      {
        let Ok(explicit_value) = self.mul(value.x);
        explicit_value
      },
      {
        let Ok(explicit_value) = self.mul(value.y);
        explicit_value
      },
    );

    Ok(value_2)
  }

  #[must_use]
  pub(crate) fn to_bits(self) -> Result<i32, Never> {
    let Ok(value) = self.scale.to_bits();

    Ok(value)
  }
}

#[doc = " F26Dot6 coords, Fixed deltas, and a penchant for rounding"]
pub(crate) struct FreeTypeScaler<'a> {
  outlines: &'a Outlines<'a>,
  memory: FreeTypeOutlineMemory<'a>,
  coords: &'a [F2Dot14],
  point_count: u64,
  contour_count: u64,
  component_delta_count: u64,
  ppem: crate::instance::PixelsPerEm,
  scale: Scale26Dot6,
  #[doc = " Phantom points. These are 4 extra points appended to the end of an"]
  #[doc = " outline that allow the bytecode interpreter to produce hinted"]
  #[doc = " metrics."]
  #[doc = ""]
  #[doc = " See <https://learn.microsoft.com/en-us/typography/opentype/spec/tt_instructing_glyphs#phantom-points>"]
  phantom: [Point<F26Dot6>; 4],
  hinter: Option<(&'a HintInstance, HintValidation)>,
}

impl<'a> FreeTypeScaler<'a> {
  pub(crate) fn unhinted(
    outlines: &'a Outlines<'a>,
    outline: &'a Outline,
    buf: &'a mut [u8],
    ppem: Option<f32>,
    coords: &'a [F2Dot14],
  ) -> Result<Self, DrawError> {
    Self::new(outlines, outline, buf, ppem, coords, None)
  }

  pub(crate) fn hinted(
    outlines: &'a Outlines<'a>,
    outline: &'a Outline,
    buf: &'a mut [u8],
    ppem: Option<f32>,
    coords: &'a [F2Dot14],
    hinter: &'a HintInstance,
    hint_validation: HintValidation,
  ) -> Result<Self, DrawError> {
    Self::new(
      outlines,
      outline,
      buf,
      ppem,
      coords,
      Some((hinter, hint_validation)),
    )
  }

  fn new(
    outlines: &'a Outlines<'a>,
    outline: &'a Outline,
    buf: &'a mut [u8],
    ppem: Option<f32>,
    coords: &'a [F2Dot14],
    hint: Option<(&'a HintInstance, HintValidation)>,
  ) -> Result<Self, DrawError> {
    outline.ensure_point_count_limit()?;
    let (scale, mode, hinter) = match hint {
      Some(settings) => {
        let Ok(scale) = outlines.compute_hinted_scale(ppem);
        (
          scale,
          Hinting::Embedded,
          scale.is_scaled.then_some(settings),
        )
      }
      None => {
        let Ok(scale) = outlines.compute_scale(ppem);
        (scale, Hinting::None, None)
      }
    };
    let Ok(storage) = FreeTypeOutlineMemory::new(outline, buf, mode);
    let memory = storage.ok_or(DrawError::InsufficientMemory)?;
    Ok(Self {
      outlines,
      memory,
      coords,
      point_count: 0,
      contour_count: 0,
      component_delta_count: 0,
      ppem: crate::instance::PixelsPerEm(match ppem {
        Some(present) => present,
        None => 0.0,
      }),
      scale,

      phantom: Default::default(),
      hinter,
    })
  }

  pub(crate) fn scale(
    mut self,
    glyph: &Option<Glyph>,
    glyph_id: GlyphId,
  ) -> Result<ScaledOutline<'a, F26Dot6>, DrawError> {
    self.load(glyph, glyph_id, 0)?;

    let hdmx_width = match self.hinter {
      Some((hinter, _)) => {
        let Ok(compatibility) = hinter.backward_compatibility();

        match compatibility {
          console_core_font_hinting::BackwardCompatibility::Enabled => None,
          console_core_font_hinting::BackwardCompatibility::Disabled => {
            let Ok(width) = self.outlines.hdmx_width(self.ppem, glyph_id);
            width
          }
        }
      }
      None => None,
    };
    Ok({
      let scaled = self
        .memory
        .scaled
        .get_mut({
          let Ok(position) = console_core_number_conversion::indices_to(..self.point_count);
          position
        })
        .ok_or(console_core_font_reading::ReadError::OutOfBounds)?;
      let outline_contours = self
        .memory
        .contours
        .get_mut({
          let Ok(position) = console_core_number_conversion::indices_to(..self.contour_count);
          position
        })
        .ok_or(console_core_font_reading::ReadError::OutOfBounds)?;
      let outline_flags = self
        .memory
        .flags
        .get_mut({
          let Ok(position) = console_core_number_conversion::indices_to(..self.point_count);
          position
        })
        .ok_or(console_core_font_reading::ReadError::OutOfBounds)?;
      let Ok(explicit_value) = ScaledOutline::new(
        scaled,
        self.phantom,
        outline_flags,
        outline_contours,
        hdmx_width,
      );
      explicit_value
    })
  }
}

impl Scaler for FreeTypeScaler<'_> {
  fn setup_phantom_points(
    &mut self,
    bounds: [i16; 4],
    lsb: i32,
    advance: i32,
    tsb: i32,
    vadvance: i32,
  ) {
    match &mut self.phantom {
      [element_2, ..] => element_2,
    }
    .x = {
      let Ok(value) = F26Dot6::from_bits(i32::wrapping_sub(
        {
          let Ok(migrated_value) =
            console_core_number_conversion::wrapped::<_, i32>(match bounds {
              [_explicit_element, ..] => _explicit_element,
            });
          migrated_value
        },
        lsb,
      ));
      value
    };
    match &mut self.phantom {
      [element_2, ..] => element_2,
    }
    .y = F26Dot6::ZERO;
    match &mut self.phantom {
      [_, element_2, ..] => element_2,
    }
    .x = match &self.phantom {
      [element_2, ..] => element_2,
    }
    .x + ({
      let Ok(value) = F26Dot6::from_bits(advance);
      value
    });
    match &mut self.phantom {
      [_, element_2, ..] => element_2,
    }
    .y = F26Dot6::ZERO;

    match &mut self.phantom {
      [_, _, element_2, ..] => element_2,
    }
    .x = F26Dot6::ZERO;
    match &mut self.phantom {
      [_, _, element_2, ..] => element_2,
    }
    .y = {
      let Ok(value) = F26Dot6::from_bits(i32::wrapping_add(
        {
          let Ok(migrated_value) =
            console_core_number_conversion::wrapped::<_, i32>(match bounds {
              [_, _, _, _explicit_element, ..] => _explicit_element,
            });
          migrated_value
        },
        tsb,
      ));
      value
    };
    match &mut self.phantom {
      [_, _, _, element_2, ..] => element_2,
    }
    .x = F26Dot6::ZERO;
    match &mut self.phantom {
      [_, _, _, element_2, ..] => element_2,
    }
    .y = match &self.phantom {
      [_, _, element_2, ..] => element_2,
    }
    .y - ({
      let Ok(value) = F26Dot6::from_bits(vadvance);
      value
    });
  }

  fn outlines(&self) -> &Outlines<'_> {
    self.outlines
  }

  fn load_empty(&mut self, glyph_id: GlyphId) -> Result<(), DrawError> {
    let scale = self.scale;
    let mut unscaled = self.phantom.map(|point| {
      let Ok(mapped) = point.map(|x| {
        let Ok(bits) = x.to_bits();
        bits
      });
      mapped
    });

    match (self.outlines.gvar.as_ref(), self.coords) {
      (Some(gvar), [_, ..]) => {
        let adjustments = match gvar.phantom_point_deltas(
          &self.outlines.glyf,
          &self.outlines.loca,
          self.coords,
          glyph_id,
        ) {
          Ok(values) => values,
          Err(_unavailable_phantoms) => None,
        };

        match adjustments {
          Some(deltas) => {
            for (point, delta) in unscaled.iter_mut().zip(deltas).take(2) {
              let Ok(offset) = delta.map(|input| {
                let Ok(value) = Fixed::to_i32(input);
                value
              });
              *point += offset;
            }
          }
          None => {}
        }
      }
      _ => {}
    }

    match Flag::from(self.scale.is_scaled) {
      Flag::Set => {
        for (phantom, unscaled_2) in self.phantom.iter_mut().zip(&unscaled) {
          *phantom = {
            let Ok(explicit_value) = scale.apply_point(*unscaled_2);
            explicit_value
          };
        }
      }
      Flag::Clear => {
        for (phantom, unscaled_3) in self.phantom.iter_mut().zip(&unscaled) {
          *phantom = {
            let Ok(value) = unscaled_3.map(|input| {
              let Ok(value) = F26Dot6::from_i32(input);
              value
            });
            value
          };
        }
      }
    }

    Ok(())
  }

  fn load_simple(&mut self, glyph: &SimpleGlyph, glyph_id: GlyphId) -> Result<(), DrawError> {
    use DrawError::InsufficientMemory;

    let points_start = self.point_count;
    let point_count = glyph.num_points();
    let phantom_start = point_count;
    let points_end = points_start
      .wrapping_add(point_count)
      .wrapping_add(PHANTOM_POINT_COUNT);
    let point_range = points_start..points_end;
    let other_points_end = point_count.wrapping_add(PHANTOM_POINT_COUNT);

    let Ok(indices) = console_core_number_conversion::indices(point_range.clone());
    let scaled = self
      .memory
      .scaled
      .get_mut(indices)
      .ok_or(InsufficientMemory)?;
    let Ok(point_range_range) = console_core_number_conversion::indices(point_range);
    let flags = self
      .memory
      .flags
      .get_mut(point_range_range)
      .ok_or(InsufficientMemory)?;

    let Ok(indices_to) = console_core_number_conversion::indices_to(..other_points_end);
    let unscaled = self
      .memory
      .unscaled
      .get_mut(indices_to)
      .ok_or(InsufficientMemory)?;

    let phantom = self.phantom.map(|point| {
      let Ok(raw) = point.map(|x| {
        let Ok(value) = x.to_bits();
        value
      });
      raw
    });
    read_simple_points(glyph, unscaled, flags, phantom)?;
    let contours = read_contours(glyph, self.memory.contours, &mut self.contour_count)?;
    self.point_count = self.point_count.wrapping_add(point_count);

    let mut have_deltas = false;

    match (self.outlines.gvar.as_ref(), self.coords) {
      (Some(gvar), [_, ..]) => {
        let glyph_2 = deltas::SimpleGlyph {
          points: &mut *unscaled,
          flags: &mut *flags,
          contours,
        };
        let Ok(wrapping_add_prefix) = console_core_number_conversion::indices_to(
          ..point_count.wrapping_add(PHANTOM_POINT_COUNT),
        );
        let deltas = self
          .memory
          .deltas
          .get_mut(wrapping_add_prefix)
          .ok_or(InsufficientMemory)?;
        let Ok(wrapping_add_prefix_2) = console_core_number_conversion::indices_to(
          ..point_count.wrapping_add(PHANTOM_POINT_COUNT),
        );
        let iup_buffer = self
          .memory
          .iup_buffer
          .get_mut(wrapping_add_prefix_2)
          .ok_or(InsufficientMemory)?;

        match deltas::simple_glyph(gvar, glyph_id, self.coords, glyph_2, iup_buffer, deltas) {
          Ok(_) => {
            have_deltas = true;
          }
          Err(_invalid_variation_data) => have_deltas = false,
        }
      }
      _ => {}
    }

    let Ok(ins) = glyph.instructions();
    let is_hinted = self.hinter.is_some();

    let scale = self.scale;

    match (
      Flag::from(scale.is_scaled),
      crate::explicit_answers::Presence::from(have_deltas),
    ) {
      (Flag::Set, crate::explicit_answers::Presence::Present) => {
        let phantom_2 = self
          .outlines
          .glyph_metrics
          .hvar
          .is_some()
          .then_some(phantom_start);
        scale_varied_points(scale, scaled, unscaled, self.memory.deltas, phantom_2)?;

        match Flag::from(is_hinted) {
          Flag::Set => {
            let Ok(()) = add_unscaled_deltas(unscaled, self.memory.deltas);
          }
          Flag::Clear => {}
        }
      }
      (Flag::Set, crate::explicit_answers::Presence::Absent) => {
        for (point, unscaled_5) in scaled.iter_mut().zip(unscaled.iter_mut()) {
          let Ok(scale_apply_point) = scale.apply_point(*unscaled_5);
          *point = scale_apply_point;
        }
      }
      (Flag::Clear, _) => {
        match crate::explicit_answers::Presence::from(have_deltas) {
          crate::explicit_answers::Presence::Present => {
            let Ok(()) = add_unscaled_deltas(unscaled, self.memory.deltas);
          }
          crate::explicit_answers::Presence::Absent => {}
        }

        for (point, unscaled_7) in scaled.iter_mut().zip(unscaled.iter()) {
          *point = {
            let Ok(value) = unscaled_7.map(|input| {
              let Ok(value) = F26Dot6::from_i32(input);
              value
            });
            value
          };
        }
      }
    }

    let Ok(range) = console_core_number_conversion::indices_from(phantom_start..);
    let phantom_3 = scaled
      .get(range)
      .ok_or(console_core_font_reading::ReadError::OutOfBounds)?;
    let checked_value_5 = phantom_3
      .try_into()
      .map_err(|_point_count| console_core_font_reading::ReadError::OutOfBounds)?;
    self.phantom = checked_value_5;

    match (self.hinter, ins) {
      (Some((hinter, validation)), [_, ..]) => {
        let pedantic = matches!(validation, HintValidation::Pedantic);
        let Ok(other_points_end_prefix) =
          console_core_number_conversion::indices_to(..other_points_end);
        let original_scaled = self
          .memory
          .original_scaled
          .get_mut(other_points_end_prefix)
          .ok_or(InsufficientMemory)?;

        match original_scaled.len().cmp(&scaled.len()) {
          core::cmp::Ordering::Equal => {}
          core::cmp::Ordering::Less | core::cmp::Ordering::Greater => {
            return Err(InsufficientMemory);
          }
        }

        for (original, &point) in original_scaled.iter_mut().zip(scaled.iter()) {
          *original = point;
        }

        let Ok(indices_from) = console_core_number_conversion::indices_from(phantom_start..);

        let active_points = scaled
          .get_mut(indices_from)
          .ok_or(console_core_font_reading::ReadError::OutOfBounds)?;

        for point in active_points {
          let Ok(x_round) = point.x.round();
          point.x = x_round;
          let Ok(y_round) = point.y.round();
          point.y = y_round;
        }

        let mut input = HintOutline {
          glyph_id,
          unscaled,
          scaled,
          original_scaled,
          flags,
          contours,
          bytecode: ins,
          phantom: &mut self.phantom,
          stack: self.memory.stack,
          cvt: self.memory.cvt,
          storage: self.memory.storage,
          twilight_scaled: self.memory.twilight_scaled,
          twilight_original_scaled: self.memory.twilight_original_scaled,
          twilight_flags: self.memory.twilight_flags,
          glyph_kind: GlyphKind::Simple,
          coords: self.coords,
        };
        let hint_res = hinter.hint(
          &self.outlines.program,
          &mut input,
          console_core_font_hinting::Validation::from(pedantic),
        );

        match (hint_res, pedantic) {
          (Err(e), true) => return Err(DrawError::from(e)),
          _ => {}
        }
      }
      (Some((hinter, _validation)), []) => {
        let Ok(compatibility) = hinter.backward_compatibility();

        match compatibility {
          console_core_font_hinting::BackwardCompatibility::Enabled => {}
          console_core_font_hinting::BackwardCompatibility::Disabled => {
            for phantom_4 in &mut self.phantom {
              let Ok(rounded) = phantom_4.map(|x| {
                let Ok(value) = x.round();
                value
              });
              *phantom_4 = rounded;
            }
          }
        }
      }
      (None, _) => {}
    }

    match points_start {
      0 => {}
      _ => {
        for contour_end in contours.iter_mut() {
          let Ok(amount) = console_core_number_conversion::wrapped::<_, u16>(points_start);
          *contour_end = u16::wrapping_add(*contour_end, amount);
        }
      }
    }

    Ok(())
  }

  fn load_composite(
    &mut self,
    glyph: &CompositeGlyph,
    glyph_id: GlyphId,
    recurse_depth: u64,
  ) -> Result<(), DrawError> {
    use DrawError::InsufficientMemory;
    let scale = self.scale;

    let point_base = self.point_count;
    let contour_base = self.contour_count;

    let mut have_deltas = false;
    let delta_base = self.component_delta_count;

    match (self.outlines.gvar.as_ref(), self.coords) {
      (Some(gvar), [_, ..]) => {
        let Ok(fixed_index) =
          console_core_number_conversion::fixed_index(glyph.components().count());
        let count = fixed_index.wrapping_add(PHANTOM_POINT_COUNT);
        let Ok(indices) =
          console_core_number_conversion::indices(delta_base..delta_base.wrapping_add(count));
        let deltas = self
          .memory
          .composite_deltas
          .get_mut(indices)
          .ok_or(InsufficientMemory)?;

        match deltas::composite_glyph(gvar, glyph_id, self.coords, &mut *deltas) {
          Ok(_) => {
            let Ok(range) = indices_from(fixed_index..);
            let offsets = deltas.get(range).ok_or(ReadError::OutOfBounds)?;

            for (phantom, delta) in self.phantom.iter_mut().zip(offsets) {
              let Ok(value) = delta.map(|coordinate| {
                let Ok(bits) = coordinate.to_i32();
                let Ok(value) = F26Dot6::from_bits(bits);
                value
              });
              *phantom += value;
            }

            have_deltas = true;
          }
          Err(_invalid_variation_data) => have_deltas = false,
        }

        self.component_delta_count = self.component_delta_count.wrapping_add(count);
      }
      _ => {}
    }

    match Flag::from(self.scale.is_scaled) {
      Flag::Set => {
        for point in self.phantom.iter_mut() {
          let Ok(scale_mul_point) = scale.mul_point(*point);
          *point = scale_mul_point;
        }
      }
      Flag::Clear => {
        for point in self.phantom.iter_mut() {
          *point = {
            let Ok(value) = point.map(|x| {
              let Ok(x_bits) = x.to_bits();
              let Ok(value) = F26Dot6::from_i32(x_bits);
              value
            });
            value
          };
        }
      }
    }

    for (i, component) in glyph.components().enumerate() {
      let phantom = self.phantom;

      let start_point = self.point_count;
      let component_glyph = self.outlines.loca.get_glyf(
        <::console_core_font_reading::types::GlyphId as ::core::convert::From<
          ::console_core_font_reading::types::GlyphId16,
        >>::from(component.glyph),
        &self.outlines.glyf,
      )?;
      self.load(
        &component_glyph,
        <::console_core_font_reading::types::GlyphId as ::core::convert::From<
          ::console_core_font_reading::types::GlyphId16,
        >>::from(component.glyph),
        recurse_depth.wrapping_add(1),
      )?;
      let end_point = self.point_count;
      let Ok(contains) = component
        .flags
        .contains(CompositeGlyphFlags::USE_MY_METRICS);

      match Flag::from(contains == console_core_font_reading::Presence::Present) {
        Flag::Clear => {
          self.phantom = phantom;
        }
        Flag::Set => {}
      }

      #[must_use]
      fn scale_component(x: F2Dot14) -> Result<Fixed, Never> {
        let Ok(value) = Fixed::from_bits(i32::wrapping_mul(
          {
            let Ok(x_bits_2) = x.to_bits();
            let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, i32>(x_bits_2);
            migrated_value
          },
          4,
        ));

        Ok(value)
      }

      let xform = &component.transform;
      let Ok(xx) = scale_component(xform.xx);
      let Ok(yx) = scale_component(xform.yx);
      let Ok(xy) = scale_component(xform.xy);
      let Ok(yy) = scale_component(xform.yy);
      let Ok(have_xform) = component.flags.intersects(
        CompositeGlyphFlags::WE_HAVE_A_SCALE
          | CompositeGlyphFlags::WE_HAVE_AN_X_AND_Y_SCALE
          | CompositeGlyphFlags::WE_HAVE_A_TWO_BY_TWO,
      );

      match Equality::from(({ have_xform }) == console_core_font_reading::Overlap::Intersecting) {
        Equality::Equal => {
          let Ok(indices) = console_core_number_conversion::indices(start_point..end_point);
          let scaled = self
            .memory
            .scaled
            .get_mut(indices)
            .ok_or(console_core_font_reading::ReadError::OutOfBounds)?;

          let Ok(()) =
            transform_component(scaled, [xx, xy, yx, yy], Flag::from(self.scale.is_scaled));
        }
        Equality::Unequal => {}
      }

      let anchor_offset = match component.anchor {
        Anchor::Offset { x, y } => {
          let Ok(component_index) = fixed_index(i);
          let delta_index = have_deltas.then_some(delta_base.wrapping_add(component_index));
          let Ok(offset) = self.component_offset(
            Point { x, y },
            &component,
            [xx, xy, yx, yy],
            have_xform,
            delta_index,
          );
          offset
        }
        Anchor::Point {
          base,
          component: component_2,
        } => {
          let Ok(base_u64) = console_core_number_conversion::wrapped::<_, u64>(base);
          let Ok(component_2_u64) =
            console_core_number_conversion::wrapped::<_, u64>(component_2);
          let (base_offset, component_offset) = (base_u64, component_2_u64);
          let Ok(base_offset_index) =
            console_core_number_conversion::index(point_base.wrapping_add(base_offset));
          let base_point = (self.memory.scaled.get(base_offset_index))
            .ok_or(DrawError::InvalidAnchorPoint(glyph_id, base))?;
          let Ok(index_2) = console_core_number_conversion::index(
            (::core::num::Wrapping(start_point) + ::core::num::Wrapping(component_offset)).0,
          );
          let component_point = (self.memory.scaled.get(index_2))
            .ok_or(DrawError::InvalidAnchorPoint(glyph_id, component_2))?;
          *base_point - *component_point
        }
      };

      match crate::explicit_answers::Alternatives::from(
        anchor_offset.x != F26Dot6::ZERO || anchor_offset.y != F26Dot6::ZERO,
      ) {
        crate::explicit_answers::Alternatives::Any => {
          let Ok(indices) = console_core_number_conversion::indices(start_point..end_point);
          let own_scaled = self
            .memory
            .scaled
            .get_mut(indices)
            .ok_or(console_core_font_reading::ReadError::OutOfBounds)?;

          for point in own_scaled {
            *point += anchor_offset;
          }
        }
        crate::explicit_answers::Alternatives::None => {}
      }
    }

    match crate::explicit_answers::Presence::from(have_deltas) {
      crate::explicit_answers::Presence::Present => {
        self.component_delta_count = delta_base;
      }
      crate::explicit_answers::Presence::Absent => {}
    }

    match (self.hinter, glyph.instructions()) {
      (Some((hinter, validation)), Some(ins @ [_, ..])) => self.hint_composite(
        glyph_id,
        (point_base, contour_base),
        hinter,
        validation,
        ins,
      )?,
      _ => {}
    }

    Ok(())
  }
}

impl Scaler for HarfBuzzScaler<'_> {
  fn setup_phantom_points(
    &mut self,
    bounds: [i16; 4],
    lsb: i32,
    advance: i32,
    tsb: i32,
    vadvance: i32,
  ) {
    match &mut self.phantom {
      [element_2, ..] => element_2,
    }
    .x = f32::from(match bounds {
      [_explicit_element, ..] => _explicit_element,
    }) - {
      let Ok(_converted_number) =
        ::console_core_number_conversion::nearest_f32_from_i64(<i64 as ::core::convert::From<
          i32,
        >>::from(lsb));
      _converted_number
    };
    match &mut self.phantom {
      [element_2, ..] => element_2,
    }
    .y = 0.0;
    match &mut self.phantom {
      [_, element_2, ..] => element_2,
    }
    .x = match &self.phantom {
      [element_2, ..] => element_2,
    }
    .x + {
      let Ok(_converted_number) =
        ::console_core_number_conversion::nearest_f32_from_i64(<i64 as ::core::convert::From<
          i32,
        >>::from(advance));
      _converted_number
    };
    match &mut self.phantom {
      [_, element_2, ..] => element_2,
    }
    .y = 0.0;

    match &mut self.phantom {
      [_, _, element_2, ..] => element_2,
    }
    .x = 0.0;
    match &mut self.phantom {
      [_, _, element_2, ..] => element_2,
    }
    .y = f32::from(match bounds {
      [_, _, _, _explicit_element, ..] => _explicit_element,
    }) + {
      let Ok(_converted_number) =
        ::console_core_number_conversion::nearest_f32_from_i64(<i64 as ::core::convert::From<
          i32,
        >>::from(tsb));
      _converted_number
    };
    match &mut self.phantom {
      [_, _, _, element_2, ..] => element_2,
    }
    .x = 0.0;
    match &mut self.phantom {
      [_, _, _, element_2, ..] => element_2,
    }
    .y = match &self.phantom {
      [_, _, element_2, ..] => element_2,
    }
    .y - {
      let Ok(_converted_number) =
        ::console_core_number_conversion::nearest_f32_from_i64(<i64 as ::core::convert::From<
          i32,
        >>::from(vadvance));
      _converted_number
    };
  }

  fn outlines(&self) -> &Outlines<'_> {
    self.outlines
  }

  fn load_empty(&mut self, glyph_id: GlyphId) -> Result<(), DrawError> {
    let scale = self.scale;
    let mut unscaled = self.phantom;

    match (
      self.outlines.gvar.as_ref(),
      self.coords,
      self.outlines.glyph_metrics.hvar.as_ref(),
    ) {
      (Some(gvar), [_, ..], None) => {
        let adjustments = match gvar.phantom_point_deltas(
          &self.outlines.glyf,
          &self.outlines.loca,
          self.coords,
          glyph_id,
        ) {
          Ok(values) => values,
          Err(_unavailable_phantoms) => None,
        };

        match adjustments {
          Some(deltas) => {
            for (point, delta) in unscaled.iter_mut().zip(deltas).take(2) {
              let Ok(offset) = delta.map(|input| {
                let Ok(value) = Fixed::to_f32(input);
                value
              });
              *point += offset;
            }
          }
          None => {}
        }
      }
      _ => {}
    }

    for (phantom, unscaled_2) in self.phantom.iter_mut().zip(&unscaled) {
      *phantom = *unscaled_2 * scale;
    }

    Ok(())
  }

  fn load_simple(&mut self, glyph: &SimpleGlyph, glyph_id: GlyphId) -> Result<(), DrawError> {
    use DrawError::InsufficientMemory;

    let points_start = self.point_count;
    let point_count = glyph.num_points();

    let points_end = points_start
      .wrapping_add(point_count)
      .wrapping_add(PHANTOM_POINT_COUNT);
    let point_range = points_start..points_end;

    let Ok(indices) = console_core_number_conversion::indices(point_range.clone());
    let points = self
      .memory
      .points
      .get_mut(indices)
      .ok_or(InsufficientMemory)?;
    let Ok(point_range_range) = console_core_number_conversion::indices(point_range);
    let flags = self
      .memory
      .flags
      .get_mut(point_range_range)
      .ok_or(InsufficientMemory)?;
    let phantom = self.phantom;
    read_simple_points(glyph, points, flags, phantom)?;
    let contours = read_contours(glyph, self.memory.contours, &mut self.contour_count)?;
    self.point_count = self.point_count.wrapping_add(point_count);

    match (self.outlines.gvar.as_ref(), self.coords) {
      (Some(gvar), [_, ..]) => {
        let glyph_2 = deltas::SimpleGlyph {
          points: &mut *points,
          flags: &mut *flags,
          contours,
        };
        let Ok(wrapping_add_prefix) = console_core_number_conversion::indices_to(
          ..point_count.wrapping_add(PHANTOM_POINT_COUNT),
        );
        let deltas = self
          .memory
          .deltas
          .get_mut(wrapping_add_prefix)
          .ok_or(InsufficientMemory)?;
        let Ok(wrapping_add_prefix_2) = console_core_number_conversion::indices_to(
          ..point_count.wrapping_add(PHANTOM_POINT_COUNT),
        );
        let iup_buffer = self
          .memory
          .iup_buffer
          .get_mut(wrapping_add_prefix_2)
          .ok_or(InsufficientMemory)?;

        match deltas::simple_glyph(gvar, glyph_id, self.coords, glyph_2, iup_buffer, deltas) {
          Ok(_) => {
            for (point, delta) in points.iter_mut().zip(deltas) {
              *point += *delta;
            }
          }
          Err(_invalid_variation_data) => deltas.fill(Default::default()),
        }
      }
      _ => {}
    }

    match Equality::from(f32::to_bits(self.scale) == f32::to_bits(1.0)) {
      Equality::Unequal => {
        for point in points.iter_mut() {
          *point *= self.scale;
        }
      }
      Equality::Equal => {}
    }

    match points_start {
      0 => {}
      _ => {
        for contour_end in contours.iter_mut() {
          let Ok(amount) = console_core_number_conversion::wrapped::<_, u16>(points_start);
          *contour_end = u16::wrapping_add(*contour_end, amount);
        }
      }
    }

    Ok(())
  }

  fn load_composite(
    &mut self,
    glyph: &CompositeGlyph,
    glyph_id: GlyphId,
    recurse_depth: u64,
  ) -> Result<(), DrawError> {
    use DrawError::InsufficientMemory;
    let scale = self.scale;

    let point_base = self.point_count;

    let mut have_deltas = false;
    let delta_base = self.component_delta_count;

    match (self.outlines.gvar.as_ref(), self.coords) {
      (Some(gvar), [_, ..]) => {
        let Ok(fixed_index) =
          console_core_number_conversion::fixed_index(glyph.components().count());
        let count = fixed_index.wrapping_add(PHANTOM_POINT_COUNT);
        let Ok(indices) =
          console_core_number_conversion::indices(delta_base..delta_base.wrapping_add(count));
        let deltas = self
          .memory
          .composite_deltas
          .get_mut(indices)
          .ok_or(InsufficientMemory)?;

        match deltas::composite_glyph(gvar, glyph_id, self.coords, &mut *deltas) {
          Ok(_) => {
            let Ok(range) = indices_from(fixed_index..);
            let offsets = deltas.get(range).ok_or(ReadError::OutOfBounds)?;

            for (phantom, delta) in self.phantom.iter_mut().zip(offsets) {
              *phantom += *delta;
            }

            have_deltas = true;
          }
          Err(_invalid_variation_data) => have_deltas = false,
        }

        self.component_delta_count = self.component_delta_count.wrapping_add(count);
      }
      _ => {}
    }

    match Equality::from(f32::to_bits(scale) == f32::to_bits(1.0)) {
      Equality::Unequal => {
        for point in self.phantom.iter_mut() {
          *point *= scale;
        }
      }
      Equality::Equal => {}
    }

    for (i, component) in glyph.components().enumerate() {
      let phantom = self.phantom;

      let start_point = self.point_count;
      let component_glyph = self.outlines.loca.get_glyf(
        <::console_core_font_reading::types::GlyphId as ::core::convert::From<
          ::console_core_font_reading::types::GlyphId16,
        >>::from(component.glyph),
        &self.outlines.glyf,
      )?;
      self.load(
        &component_glyph,
        <::console_core_font_reading::types::GlyphId as ::core::convert::From<
          ::console_core_font_reading::types::GlyphId16,
        >>::from(component.glyph),
        recurse_depth.wrapping_add(1),
      )?;
      let end_point = self.point_count;
      let Ok(contains) = component
        .flags
        .contains(CompositeGlyphFlags::USE_MY_METRICS);

      match Flag::from(contains == console_core_font_reading::Presence::Present) {
        Flag::Clear => {
          self.phantom = phantom;
        }
        Flag::Set => {}
      }

      let Ok(have_xform) = component.flags.intersects(
        CompositeGlyphFlags::WE_HAVE_A_SCALE
          | CompositeGlyphFlags::WE_HAVE_AN_X_AND_Y_SCALE
          | CompositeGlyphFlags::WE_HAVE_A_TWO_BY_TWO,
      );
      let mut transform = match Equality::from(
        ({ have_xform }) == console_core_font_reading::Overlap::Intersecting,
      ) {
        Equality::Equal => {
          let xform = &component.transform;
          [
            xform.xx,
            xform.yx,
            xform.xy,
            xform.yy,
            F2Dot14::ZERO,
            F2Dot14::ZERO,
          ]
          .map(|x| {
            let Ok(value) = x.to_f32();
            value
          })
        }
        Equality::Unequal => [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
      };

      let anchor_offset = match component.anchor {
        Anchor::Offset { x, y } => {
          let (mut x_2, mut y_2) = (f32::from(x), f32::from(y));

          match Requirements::from(
            ({
              let explicit_value = have_xform;
              explicit_value == console_core_font_reading::Overlap::Intersecting
            }) && component.flags
              & (CompositeGlyphFlags::SCALED_COMPONENT_OFFSET
                | CompositeGlyphFlags::UNSCALED_COMPONENT_OFFSET)
              == CompositeGlyphFlags::SCALED_COMPONENT_OFFSET,
          ) {
            Requirements::Met => {
              let [xx, yx, xy, yy, ..] = transform;
              let Ok(x_scale) = hypot(Point { x: xx, y: xy });
              let Ok(y_scale) = hypot(Point { x: yx, y: yy });
              x_2 *= x_scale;
              y_2 *= y_scale;
            }
            Requirements::Unmet => {}
          }

          let Ok(point_value) = Point::new(x_2, y_2);
          point_value
            + match (self.memory.composite_deltas.get({
              let Ok(i_count) = console_core_number_conversion::fixed_index(i);
              let Ok(position) =
                console_core_number_conversion::index(delta_base.wrapping_add(i_count));
              position
            }))
            .copied()
            {
              Some(found_value) => found_value,
              None => Default::default(),
            }
        }
        Anchor::Point {
          base,
          component: component_2,
        } => {
          let Ok(base_u64) = console_core_number_conversion::wrapped::<_, u64>(base);
          let Ok(component_2_u64) =
            console_core_number_conversion::wrapped::<_, u64>(component_2);
          let (base_offset, component_offset) = (base_u64, component_2_u64);
          let Ok(index_2) = console_core_number_conversion::index(
            (::core::num::Wrapping(point_base) + ::core::num::Wrapping(base_offset)).0,
          );
          let base_point = (self.memory.points.get(index_2))
            .ok_or(DrawError::InvalidAnchorPoint(glyph_id, base))?;
          let Ok(index_3) = console_core_number_conversion::index(
            (::core::num::Wrapping(start_point) + ::core::num::Wrapping(component_offset)).0,
          );
          let component_point = (self.memory.points.get(index_3))
            .ok_or(DrawError::InvalidAnchorPoint(glyph_id, component_2))?;
          *base_point - *component_point
        }
      };
      *{
        let [_, _, _, _, _explicit_part, ..] = &mut transform;
        _explicit_part
      } = anchor_offset.x;
      *{
        let [_, _, _, _, _, _explicit_part, ..] = &mut transform;
        _explicit_part
      } = anchor_offset.y;

      let Ok(indices) = console_core_number_conversion::indices(start_point..end_point);
      let points = self
        .memory
        .points
        .get_mut(indices)
        .ok_or(console_core_font_reading::ReadError::OutOfBounds)?;

      for point in points.iter_mut() {
        let Ok(map_point_2) = map_point(transform, *point);
        *point = map_point_2;
      }
    }

    match crate::explicit_answers::Presence::from(have_deltas) {
      crate::explicit_answers::Presence::Present => {
        self.component_delta_count = delta_base;
      }
      crate::explicit_answers::Presence::Absent => {}
    }

    Ok(())
  }
}

#[doc = " Magnitude of the vector (x, y)"]
#[must_use]
fn hypot(
  console_core_font_reading::types::Point { x, y }: console_core_font_reading::types::Point<f32>,
) -> Result<f32, Never> {
  #[cfg(feature = "libm")]
  let length = libm::hypotf(x, y);
  #[cfg(not(feature = "libm"))]
  let length = x.hypot(y);

  Ok(length)
}

#[must_use]
fn map_point(transform: [f32; 6], p: Point<f32>) -> Result<Point<f32>, Never> {
  Ok(Point {
    x: (match transform {
      [_explicit_element, ..] => _explicit_element,
    }) * p.x
      + (match transform {
        [_, _, _explicit_element, ..] => _explicit_element,
      }) * p.y
      + (match transform {
        [_, _, _, _, _explicit_element, ..] => _explicit_element,
      }),
    y: (match transform {
      [_, _explicit_element, ..] => _explicit_element,
    }) * p.x
      + (match transform {
        [_, _, _, _explicit_element, ..] => _explicit_element,
      }) * p.y
      + (match transform {
        [_, _, _, _, _, _explicit_element, ..] => _explicit_element,
      }),
  })
}

use console_core_font_reading::tables::glyf::{PointCoord, PointFlags};
use console_core_number_conversion::{fixed_index, indices, indices_from, indices_to};

fn read_simple_points<C: PointCoord>(
  glyph: &SimpleGlyph,
  points: &mut [Point<C>],
  flags: &mut [PointFlags],
  phantom: [Point<C>; 4],
) -> Result<(), ReadError> {
  let Ok(prefix) = indices_to(..glyph.num_points());
  let raw_flags = flags.get_mut(prefix).ok_or(ReadError::OutOfBounds)?;
  let raw_points = points.get_mut(prefix).ok_or(ReadError::OutOfBounds)?;
  glyph.read_points_fast(raw_points, raw_flags)?;
  write_phantom_points(points, flags, phantom, glyph.num_points())
}

fn write_phantom_points<C: Copy>(
  points: &mut [Point<C>],
  flags: &mut [PointFlags],
  phantom: [Point<C>; 4],
  start: u64,
) -> Result<(), ReadError> {
  let Ok(suffix) = indices_from(start..);
  let remaining = points
    .get_mut(suffix.clone())
    .ok_or(ReadError::OutOfBounds)?;
  let extra = flags.get_mut(suffix).ok_or(ReadError::OutOfBounds)?;

  match Requirements::from(remaining.len() == phantom.len() && extra.len() == phantom.len()) {
    Requirements::Met => {
      for (target, source) in remaining.iter_mut().zip(phantom) {
        *target = source;
      }

      extra.fill(PointFlags::default());
    }
    Requirements::Unmet => return Err(ReadError::OutOfBounds),
  }

  Ok(())
}

fn read_contours<'a>(
  glyph: &SimpleGlyph,
  storage: &'a mut [u16],
  count: &mut u64,
) -> Result<&'a mut [u16], DrawError> {
  let Ok(contour_end_pts) = glyph.end_pts_of_contours();
  let Ok(len) = fixed_index(contour_end_pts.len());
  let end = count
    .checked_add(len)
    .ok_or(DrawError::InsufficientMemory)?;
  let Ok(range) = indices(*count..end);
  let contours = storage
    .get_mut(range)
    .ok_or(DrawError::InsufficientMemory)?;
  let mut last_end_pt = 0;

  for (end_pt, contour) in contour_end_pts.iter().zip(contours.iter_mut()) {
    let Ok(index) = end_pt.get();

    match crate::explicit_answers::LowerBound::from(index < last_end_pt) {
      crate::explicit_answers::LowerBound::Below => {
        return Err(DrawError::from(ReadError::MalformedData(
          "unordered contour end points in TrueType glyph",
        )));
      }
      crate::explicit_answers::LowerBound::NotBelow => {}
    }

    last_end_pt = index;
    *contour = index;
  }

  *count = end;
  Ok(contours)
}

fn add_unscaled_deltas(
  unscaled: &mut [Point<i32>],
  deltas: &[Point<Fixed>],
) -> Result<(), Never> {
  for (point, delta) in unscaled.iter_mut().zip(deltas) {
    let Ok(value) = delta.map(|input| {
      let Ok(value) = Fixed::to_i32(input);
      value
    });
    *point += value;
  }

  Ok(())
}

fn scale_varied_points(
  scale: Scale26Dot6,
  scaled: &mut [Point<F26Dot6>],
  unscaled: &[Point<i32>],
  deltas: &[Point<Fixed>],
  phantom: Option<u64>,
) -> Result<(), ReadError> {
  for ((point, unscaled_2), delta) in scaled.iter_mut().zip(unscaled.iter()).zip(deltas.iter()) {
    let delta_2 = delta.map(|coordinate| {
      let Ok(value) = coordinate.to_f26dot6();
      value
    });
    let Ok(scaled_2) = scale.mul_point(
      ({
        let Ok(value) = unscaled_2.map(|input| {
          let Ok(value) = F26Dot6::from_i32(input);
          value
        });
        value
      }) + ({
        let Ok(value) = delta_2;
        value
      }),
    );

    *point = {
      let Ok(value) = scaled_2.map(|v| {
        let Ok(v_i32) = v.to_i32();
        let Ok(value) = F26Dot6::from_bits(v_i32);
        value
      });
      value
    };
  }

  let phantom_start = match phantom {
    Some(start) => start,
    None => return Ok(()),
  };
  let Ok(suffix) = indices_from(phantom_start..);
  let active_points = scaled
    .get_mut(suffix.clone())
    .ok_or(ReadError::OutOfBounds)?;
  let raw = unscaled.get(suffix.clone()).ok_or(ReadError::OutOfBounds)?;
  let offsets = deltas.get(suffix).ok_or(ReadError::OutOfBounds)?;

  for ((point, unscaled_3), delta) in active_points.iter_mut().zip(raw).zip(offsets) {
    let delta_3 = delta.map(|coordinate| {
      let Ok(bits) = coordinate.to_i32();
      let Ok(value) = F26Dot6::from_i32(bits);
      value
    });
    let Ok(scaled_3) = scale.mul_point(
      ({
        let Ok(value) = unscaled_3.map(|input| {
          let Ok(value) = F26Dot6::from_i32(input);
          value
        });
        value
      }) + ({
        let Ok(value) = delta_3;
        value
      }),
    );
    *point = {
      let Ok(value) = scaled_3.map(|v| {
        let Ok(v_i32_2) = v.to_i32();
        let Ok(value) = F26Dot6::from_bits(v_i32_2);
        value
      });
      value
    };
  }

  Ok(())
}

fn transform_component(
  points: &mut [Point<F26Dot6>],
  [xx, xy, yx, yy]: [Fixed; 4],
  scaled: Flag,
) -> Result<(), Never> {
  for point in points {
    let Ok(p) = point.map(|coordinate| {
      let Ok(bits) = match scaled {
        Flag::Set => coordinate.to_bits(),
        Flag::Clear => coordinate.to_i32(),
      };
      let Ok(value) = Fixed::from_bits(bits);
      value
    });
    let x = p.x * xx + p.y * xy;
    let y = p.x * yx + p.y * yy;
    let [tx, ty] = [x, y].map(|coordinate| {
      let Ok(bits) = coordinate.to_bits();
      let Ok(value) = match scaled {
        Flag::Set => F26Dot6::from_bits(bits),
        Flag::Clear => F26Dot6::from_i32(bits),
      };
      value
    });
    point.x = tx;
    point.y = ty;
  }

  Ok(())
}

impl FreeTypeScaler<'_> {
  fn component_offset(
    &self,
    Point { x, y }: Point<i16>,
    component: &console_core_font_reading::tables::glyf::Component,
    [xx, xy, yx, yy]: [Fixed; 4],
    have_xform: console_core_font_reading::Overlap,
    delta_index: Option<u64>,
  ) -> Result<Point<F26Dot6>, Never> {
    let scale = self.scale;
    let Ok(x_i32) = console_core_number_conversion::wrapped::<_, i32>(x);
    let Ok(y_i32) = console_core_number_conversion::wrapped::<_, i32>(y);
    let (mut x_3, mut y_3) = (x_i32, y_i32);

    match Requirements::from(
      ({
        let explicit_value = have_xform;
        explicit_value == console_core_font_reading::Overlap::Intersecting
      }) && component.flags
        & (CompositeGlyphFlags::SCALED_COMPONENT_OFFSET
          | CompositeGlyphFlags::UNSCALED_COMPONENT_OFFSET)
        == CompositeGlyphFlags::SCALED_COMPONENT_OFFSET,
    ) {
      Requirements::Met => {
        #[must_use]
        fn hypot(a: Fixed, b: Fixed) -> Result<Fixed, Never> {
          let Ok(a_bits) = a.to_bits();
          let abs_a = a_bits.abs();
          let Ok(b_bits) = b.to_bits();
          let abs_b = b_bits.abs();

          Fixed::from_bits(match UpperBound::from(abs_a > abs_b) {
            UpperBound::Above => {
              i32::wrapping_add(abs_a, i32::wrapping_shr(i32::wrapping_mul(3, abs_b), 3_u32))
            }
            UpperBound::NotAbove => {
              i32::wrapping_add(abs_b, i32::wrapping_shr(i32::wrapping_mul(3, abs_a), 3_u32))
            }
          })
        }

        x_3 = {
          let Ok(fixed_value) = Fixed::from_bits(x_3);
          let Ok(value) = (fixed_value
            * ({
              let Ok(explicit_value) = hypot(xx, xy);
              explicit_value
            }))
          .to_bits();
          value
        };
        y_3 = {
          let Ok(fixed_value_2) = Fixed::from_bits(y_3);
          let Ok(value) = (fixed_value_2
            * ({
              let Ok(explicit_value) = hypot(yy, yx);
              explicit_value
            }))
          .to_bits();
          value
        };
      }
      Requirements::Unmet => {}
    }

    match delta_index {
      Some(index) => {
        let Ok(position) = console_core_number_conversion::index(index);
        let delta = match self.memory.composite_deltas.get(position).copied() {
          Some(found) => found,
          None => Default::default(),
        };
        let Ok(dx) = delta.x.to_i32();
        let Ok(dy) = delta.y.to_i32();
        x_3 = x_3.wrapping_add(dx);
        y_3 = y_3.wrapping_add(dy);
      }
      None => {}
    }

    Ok(match Flag::from(scale.is_scaled) {
      Flag::Set => {
        let Ok(point_value_2) = Point::new(x_3, y_3);
        let Ok(mut offset) = scale.apply_point(point_value_2);

        match Requirements::from(
          self.hinter.is_some()
            && ({
              let Ok(explicit_value) = component
                .flags
                .contains(CompositeGlyphFlags::ROUND_XY_TO_GRID);
              explicit_value == console_core_font_reading::Presence::Present
            }),
        ) {
          Requirements::Met => {
            let Ok(y_round) = offset.y.round();
            offset.y = y_round;
          }
          Requirements::Unmet => {}
        }

        offset
      }
      Flag::Clear => {
        let Ok(point_value_3) = Point::new(x_3, y_3);
        let Ok(value) = point_value_3.map(|input| {
          let Ok(value) = F26Dot6::from_i32(input);
          value
        });
        value
      }
    })
  }

  fn hint_composite(
    &mut self,
    glyph_id: GlyphId,
    bases: (u64, u64),
    hinter: &HintInstance,
    validation: HintValidation,
    ins: &[u8],
  ) -> Result<(), DrawError> {
    use DrawError::InsufficientMemory;
    let (point_base, contour_base) = bases;
    let pedantic = matches!(validation, HintValidation::Pedantic);

    let end = self
      .point_count
      .checked_add(PHANTOM_POINT_COUNT)
      .ok_or(InsufficientMemory)?;
    let phantom_start = self
      .point_count
      .checked_sub(point_base)
      .ok_or(InsufficientMemory)?;
    let Ok(point_range) = indices(point_base..end);
    let memory = &mut self.memory;
    let scaled = memory
      .scaled
      .get_mut(point_range.clone())
      .ok_or(InsufficientMemory)?;
    let flags = memory
      .flags
      .get_mut(point_range)
      .ok_or(InsufficientMemory)?;
    write_phantom_points(scaled, flags, self.phantom, phantom_start)?;
    let Ok(point_count) = fixed_index(scaled.len());
    let Ok(prefix) = indices_to(..point_count);
    let unscaled = memory.unscaled.get_mut(prefix).ok_or(InsufficientMemory)?;

    let original_scaled = memory
      .original_scaled
      .get_mut(prefix)
      .ok_or(InsufficientMemory)?;
    prepare_composite_points(scaled, unscaled, original_scaled)?;

    let Ok(contour_count_range) = indices(contour_base..self.contour_count);
    let contours = memory
      .contours
      .get_mut(contour_count_range)
      .ok_or(InsufficientMemory)?;

    prepare_composite_hint(scaled, flags, contours, (phantom_start, point_base))?;

    let mut input = HintOutline {
      glyph_id,
      unscaled,
      scaled,
      original_scaled,
      flags,
      contours,
      bytecode: ins,
      phantom: &mut self.phantom,
      stack: memory.stack,
      cvt: memory.cvt,
      storage: memory.storage,
      twilight_scaled: memory.twilight_scaled,
      twilight_original_scaled: memory.twilight_original_scaled,
      twilight_flags: memory.twilight_flags,
      glyph_kind: GlyphKind::Composite,
      coords: self.coords,
    };
    let hint_res = hinter.hint(
      &self.outlines.program,
      &mut input,
      console_core_font_hinting::Validation::from(pedantic),
    );

    match point_base {
      0 => {}
      _ => {
        let Ok(delta) = console_core_number_conversion::wrapped::<_, u16>(point_base);

        for contour in contours.iter_mut() {
          *contour = u16::wrapping_add(*contour, delta);
        }
      }
    }

    match (hint_res, pedantic) {
      (Err(e), true) => return Err(DrawError::from(e)),
      _ => {}
    }

    Ok(())
  }
}

fn prepare_composite_points(
  scaled: &[Point<F26Dot6>],
  unscaled: &mut [Point<i32>],
  original_scaled: &mut [Point<F26Dot6>],
) -> Result<(), DrawError> {
  for (scaled_2, unscaled_2) in scaled.iter().zip(unscaled.iter_mut()) {
    *unscaled_2 = {
      let Ok(value) = scaled_2.map(|x| {
        let Ok(bits) = x.to_bits();
        bits
      });
      value
    };
  }

  for (original, &point) in original_scaled.iter_mut().zip(scaled.iter()) {
    *original = point;
  }

  Ok(())
}

fn prepare_composite_hint(
  scaled: &mut [Point<F26Dot6>],
  flags: &mut [PointFlags],
  contours: &mut [u16],
  (phantom_start, point_base): (u64, u64),
) -> Result<(), DrawError> {
  use DrawError::InsufficientMemory;
  let Ok(suffix) = indices_from(phantom_start..);
  let active_points = scaled.get_mut(suffix).ok_or(InsufficientMemory)?;

  for p in active_points {
    let Ok(x_round) = p.x.round();
    p.x = x_round;
    let Ok(y_round_2) = p.y.round();
    p.y = y_round_2;
  }

  for flag in flags.iter_mut() {
    flag.clear_marker(PointMarker::TOUCHED);
  }

  match point_base {
    0 => {}
    _ => {
      let Ok(delta) = console_core_number_conversion::wrapped::<_, u16>(point_base);

      for contour in contours.iter_mut() {
        *contour = u16::wrapping_sub(*contour, delta);
      }
    }
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::MetadataProvider;
  use console_core_font_reading::{
    FontRead, FontRef, TableProvider,
    tables::{
      glyf::{CompositeGlyphFlags, Glyf, SimpleGlyphFlags},
      loca::Loca,
    },
  };

  #[test]
  fn overlap_flags() -> Result<(), crate::outline::error::DrawError> {
    let font = FontRef::new(console_core_font_fixtures::VAZIRMATN_VAR)?;
    let scaler = ({
      let Ok(explicit_value) = Outlines::new(&font);
      explicit_value
    })
    .ok_or(console_core_font_reading::ReadError::MalformedData(
      "missing glyph fixture data",
    ))?;
    let glyph_count = {
      let maxp = font.maxp()?;
      let Ok(value) = maxp.num_glyphs();
      value
    };

    let mut overlapping = Vec::new();

    for gid in 0..glyph_count {
      let outline = scaler.outline(GlyphId::from(gid))?;

      match Flag::from(outline.has_overlaps) {
        Flag::Set => overlapping.push(gid),
        Flag::Clear => {}
      }
    }

    assert_eq!(overlapping, [2, 3]);
    Ok(())
  }

  #[test]
  fn interpreter_preference() -> Result<(), console_core_font_reading::ReadError> {
    let font = FontRef::new(console_core_font_fixtures::COLRV0V1)?;
    let outlines = ({
      let Ok(explicit_value) = Outlines::new(&font);
      explicit_value
    })
    .ok_or(console_core_font_reading::ReadError::MalformedData(
      "missing glyph fixture data",
    ))?;

    let Ok(prefer_interpreter) = outlines.prefer_interpreter();
    assert!(!matches!(
      prefer_interpreter,
      HintPreference::PreferInterpreter
    ));

    let font_2 = FontRef::new(console_core_font_fixtures::TTHINT_SUBSET)?;
    let outlines_2 = ({
      let Ok(explicit_value) = Outlines::new(&font_2);
      explicit_value
    })
    .ok_or(console_core_font_reading::ReadError::MalformedData(
      "missing glyph fixture data",
    ))?;

    let Ok(outlines_prefer_interpreter) = outlines_2.prefer_interpreter();
    assert!(matches!(
      outlines_prefer_interpreter,
      HintPreference::PreferInterpreter
    ));
    Ok(())
  }

  #[test]
  fn empty_glyph_advance() -> Result<(), crate::outline::error::DrawError> {
    let font = FontRef::new(console_core_font_fixtures::HVAR_WITH_TRUNCATED_ADVANCE_INDEX_MAP)?;
    let outlines = ({
      let Ok(explicit_value) = Outlines::new(&font);
      explicit_value
    })
    .ok_or(console_core_font_reading::ReadError::MalformedData(
      "missing glyph fixture data",
    ))?;
    let coords = [({
      let Ok(value) = F2Dot14::from_f32(0.5);
      value
    })];
    let ppem = Some(24.0);
    let gid = ({
      let Ok(explicit_value) = font.charmap().map(' ');
      explicit_value
    })
    .ok_or(console_core_font_reading::ReadError::MalformedData(
      "fixture character has no glyph",
    ))?;
    let outline = outlines.outline(gid)?;

    assert!(outline.glyph.is_none());
    let mut buf = [0u8; 128];
    let scaler = FreeTypeScaler::unhinted(&outlines, &outline, &mut buf, ppem, &coords)?;
    let scaled = scaler.scale(&outline.glyph, gid)?;
    let Ok(advance) = scaled.adjusted_advance_width();
    assert!(advance != F26Dot6::ZERO);
    Ok(())
  }

  #[test]
  fn empty_glyphs_have_phantom_points_too() -> Result<(), crate::outline::error::DrawError> {
    let font = FontRef::new(console_core_font_fixtures::HVAR_WITH_TRUNCATED_ADVANCE_INDEX_MAP)?;
    let outlines = ({
      let Ok(explicit_value) = Outlines::new(&font);
      explicit_value
    })
    .ok_or(console_core_font_reading::ReadError::MalformedData(
      "missing glyph fixture data",
    ))?;
    let gid = ({
      let Ok(explicit_value) = font.charmap().map(' ');
      explicit_value
    })
    .ok_or(console_core_font_reading::ReadError::MalformedData(
      "fixture character has no glyph",
    ))?;
    let outline = outlines.outline(gid)?;
    assert!(outline.glyph.is_none());
    assert_eq!(outline.points, PHANTOM_POINT_COUNT);
    Ok(())
  }

  #[test]
  #[cfg_attr(
    dylint_lib = "explicit088_no_arriving_length",
    expect(
      explicit088_no_arriving_length,
      reason = "The regression fixture needs its exact measured scratch size to exercise the composite point limit"
    )
  )]
  fn composite_with_too_many_points() -> Result<(), crate::outline::error::DrawError> {
    let font = FontRef::new(console_core_font_fixtures::GLYF_COMPONENTS)?;
    let Ok(outlines_value) = Outlines::new(&font);
    let mut outlines = outlines_value.ok_or(
      console_core_font_reading::ReadError::MalformedData("missing glyph fixture data"),
    )?;

    let mut glyf_buf = console_core_font_fixtures::bebuffer::BeBuffer::default();

    let simple_glyph_point_count = 40000;
    glyf_buf.extend([1u16]);
    glyf_buf.extend([0i16; 4]);
    glyf_buf.extend([({
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u16>(
        i32::wrapping_sub(simple_glyph_point_count, 1),
      );
      migrated_value
    })]);
    glyf_buf.extend([0u16]);

    for _ in 0..simple_glyph_point_count {
      glyf_buf.extend([SimpleGlyphFlags::X_SHORT_VECTOR | SimpleGlyphFlags::Y_SHORT_VECTOR]);
    }

    for _ in 0..i32::wrapping_mul(simple_glyph_point_count, 2) {
      glyf_buf.extend([0u8]);
    }

    let Ok(glyph0_end) = glyf_buf.len();

    glyf_buf.extend([-1i16]);
    glyf_buf.extend([0i16; 4]);

    for i in 0..2 {
      let flags = match i {
        0 => CompositeGlyphFlags::MORE_COMPONENTS | CompositeGlyphFlags::ARGS_ARE_XY_VALUES,
        _ => CompositeGlyphFlags::ARGS_ARE_XY_VALUES,
      };
      glyf_buf.extend([flags]);
      glyf_buf.extend([0u16]);
      glyf_buf.extend([0u8; 2]);
    }

    let Ok(glyph1_end) = glyf_buf.len();
    let Ok(glyf_data) = glyf_buf.data();
    let read = Glyf::read(
      <::console_core_font_reading::FontData<'_> as ::core::convert::From<&[u8]>>::from(
        glyf_data,
      ),
    )?;
    outlines.glyf = read;

    let mut loca_buf = console_core_font_fixtures::bebuffer::BeBuffer::default();
    let Ok(glyph0_end_u32) = console_core_number_conversion::wrapped::<_, u32>(glyph0_end);
    let Ok(glyph1_end_u32) = console_core_number_conversion::wrapped::<_, u32>(glyph1_end);
    loca_buf.extend([0u32, glyph0_end_u32, glyph1_end_u32]);
    let Ok(loca_data) = loca_buf.data();
    let loca_read = Loca::read(
      <::console_core_font_reading::FontData<'_> as ::core::convert::From<&[u8]>>::from(
        loca_data,
      ),
      console_core_font_reading::tables::loca::OffsetFormat::Long,
    )?;
    outlines.loca = loca_read;
    let Ok(gid) = GlyphId::new(1);
    let outline = outlines.outline(gid)?;
    let Ok(length) = outline.required_buffer_size(Default::default());
    let Ok(size) = console_core_number_conversion::index(length);
    let mut mem_buf = vec![0u8; size];
    assert!(outline.points > u64::from(u16::MAX));
    let result = FreeTypeScaler::unhinted(&outlines, &outline, &mut mem_buf, None, &[]);

    assert!(matches!(result, Err(DrawError::TooManyPoints(_))));
    Ok(())
  }

  #[test]
  fn fractional_size_hinting() -> Result<(), crate::outline::error::DrawError> {
    let font = FontRef::from_index(console_core_font_fixtures::TINOS_SUBSET, 0)?;
    let outlines = ({
      let Ok(explicit_value) = Outlines::new(&font);
      explicit_value
    })
    .ok_or(console_core_font_reading::ReadError::MalformedData(
      "missing glyph fixture data",
    ))?;

    assert!(!outlines.fractional_size_hinting);

    for size in [10.0, 10.2, 10.5, 10.8, 11.0] {
      assert_eq!(
        ({
          let Ok(explicit_value) = outlines.compute_hinted_scale(Some(size));
          explicit_value
        })
        .scale,
        ({
          let Ok(explicit_value) = outlines.compute_hinted_scale(Some(size.round()));
          explicit_value
        })
        .scale
      );
    }

    Ok(())
  }
}
