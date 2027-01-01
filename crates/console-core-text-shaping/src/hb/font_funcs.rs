use console_core_never::Never;
use core::mem::size_of;
use core::ptr;
use core::slice;

use console_core_font_reading::types::F2Dot14;
use console_core_font_reading::types::GlyphId;

use crate::hb::charmap::Charmap;
use crate::hb::face::FontKind;
use crate::hb::face::Scale;
use crate::hb::glyph_metrics::GlyphMetrics;

use super::buffer::{GlyphInfo, GlyphPosition, hb_buffer_t};
use super::face::{GlyphExtents, Shaper};

#[doc = " Raw C-style view over a batch of glyph ids and advance widths."]
#[derive(Clone, Copy, Debug)]
pub struct RawAdvanceWidthBatch {
  #[doc = " Number of batch entries."]
  pub len: u64,
  #[doc = " Pointer to glyph ids (read-only)."]
  pub gids: *const u32,
  #[doc = " Pointer to horizontal advances (writable)."]
  #[doc = ""]
  #[doc = " See \"Metrics scaling\" in the [FontFuncs] for details"]
  #[doc = " on what value this method should return."]
  pub advances: *mut i32,
  #[doc = " Byte stride between successive glyph ids."]
  pub gid_stride: i64,
  #[doc = " Byte stride between successive advances."]
  pub advance_stride: i64,
}

#[doc = " Safe batch view for glyph id / horizontal-advance updates."]
pub struct AdvanceWidthBatch<'a> {
  infos: &'a [GlyphInfo],
  positions: &'a mut [GlyphPosition],
}

impl<'a> AdvanceWidthBatch<'a> {
  pub(crate) fn new(buffer: &'a mut hb_buffer_t) -> Result<Self, crate::BufferLimit> {
    let Ok(range) = console_core_number_conversion::indices_to(..buffer.len);
    let infos = buffer
      .info
      .get(range)
      .ok_or(crate::BufferLimit::GlyphIndex)?;
    let positions = buffer
      .pos
      .get_mut(range)
      .ok_or(crate::BufferLimit::GlyphIndex)?;

    Ok(Self { infos, positions })
  }

  #[doc = " Returns the number of entries in the batch."]
  #[must_use]
  #[expect(
    clippy::len_without_is_empty,
    reason = "is_empty returns the named Emptiness outcome"
  )]
  pub fn len(&self) -> Result<u64, Never> {
    console_core_number_conversion::fixed_index(self.infos.len())
  }

  #[doc = " Returns true if the batch is empty."]
  #[must_use]
  pub fn is_empty(&self) -> Result<crate::explicit_answers::Emptiness, Never> {
    Ok(crate::explicit_answers::Emptiness::from(
      self.infos.is_empty(),
    ))
  }

  #[doc = " Returns a raw C-style view over this batch."]
  #[must_use]
  pub fn into_raw(self) -> Result<RawAdvanceWidthBatch, Never> {
    let Ok(len) = console_core_number_conversion::fixed_index(self.infos.len());
    let Ok(gid_stride) =
      console_core_number_conversion::wrapped::<_, i64>(size_of::<GlyphInfo>());
    let Ok(advance_stride) =
      console_core_number_conversion::wrapped::<_, i64>(size_of::<GlyphPosition>());
    let (gids, advances) = match len {
      0 => (ptr::null(), ptr::null_mut()),
      _ => (
        self.infos.as_ptr().cast::<u32>(),
        self.positions.as_mut_ptr().cast::<i32>(),
      ),
    };
    Ok(RawAdvanceWidthBatch {
      len,
      gids,
      advances,
      gid_stride,
      advance_stride,
    })
  }
}

pub struct AdvanceWidthBatchIter<'a> {
  infos: slice::Iter<'a, GlyphInfo>,
  positions: slice::IterMut<'a, GlyphPosition>,
}

impl<'a> Iterator for AdvanceWidthBatchIter<'a> {
  type Item = (GlyphId, &'a mut i32);

  fn next(&mut self) -> Option<Self::Item> {
    let info = self.infos.next()?;
    let pos = self.positions.next()?;
    Some((
      ({
        let Ok(explicit_value) = info.as_glyph();
        explicit_value
      }),
      &mut pos.x_advance,
    ))
  }
}

impl<'a> IntoIterator for AdvanceWidthBatch<'a> {
  type Item = (GlyphId, &'a mut i32);
  type IntoIter = AdvanceWidthBatchIter<'a>;

  fn into_iter(self) -> Self::IntoIter {
    AdvanceWidthBatchIter {
      infos: self.infos.iter(),
      positions: self.positions.iter_mut(),
    }
  }
}

#[doc = " Default implementations backed by font tables."]
pub struct BuiltinFontFuncs<'a> {
  face: &'a Shaper<'a>,
  glyph_metrics: core::cell::OnceCell<GlyphMetrics<'a>>,
  charmap: core::cell::OnceCell<Charmap<'a>>,
}

impl<'a> BuiltinFontFuncs<'a> {
  #[must_use]
  pub(crate) fn new(face: &'a Shaper<'a>) -> Result<Self, Never> {
    Ok(Self {
      face,
      glyph_metrics: core::cell::OnceCell::new(),
      charmap: core::cell::OnceCell::new(),
    })
  }

  #[must_use]
  fn coords(&self) -> Result<&[F2Dot14], Never> {
    Ok(self.face.ot_tables.coords)
  }

  #[must_use]
  fn charmap(&self) -> Result<&Charmap<'a>, Never> {
    Ok(self.charmap.get_or_init(|| match &self.face.font {
      FontKind::FontRef(font) => font.charmap.clone(),
      FontKind::FontInstance(instance, _) => {
        let Ok(parsed_tables) = instance.tables();
        let Ok(explicit_value) = Charmap::from_tables(&parsed_tables);
        explicit_value
      }
    }))
  }

  #[must_use]
  fn glyph_metrics(&self) -> Result<&GlyphMetrics<'a>, Never> {
    Ok(self.glyph_metrics.get_or_init(|| match &self.face.font {
      FontKind::FontRef(font) => font.glyph_metrics.clone(),
      FontKind::FontInstance(instance, metrics) => {
        let Ok(parsed_tables_2) = instance.tables();
        let Ok(explicit_value) = GlyphMetrics::from_tables(&parsed_tables_2, metrics);
        explicit_value
      }
    }))
  }

  #[doc = " Maps a Unicode scalar value to a nominal glyph."]
  #[must_use]
  pub fn nominal_glyph(&self, c: u32) -> Result<Option<GlyphId>, Never> {
    let Ok(explicit_value) = ({
      let Ok(explicit_value) = self.charmap();
      explicit_value
    })
    .map(c);

    Ok(explicit_value)
  }

  #[doc = " Maps a Unicode scalar value and variation selector to a glyph."]
  #[must_use]
  pub fn variant_glyph(
    &self,
    crate::arguments::VariationGlyph {
      codepoint: c,
      selector: vs,
    }: crate::arguments::VariationGlyph,
  ) -> Result<Option<GlyphId>, Never> {
    let Ok(explicit_value) = ({
      let Ok(explicit_value) = self.charmap();
      explicit_value
    })
    .map_variant(crate::arguments::VariationGlyph {
      codepoint: c,
      selector: vs,
    });

    Ok(explicit_value)
  }

  #[doc = " Returns the horizontal advance for a glyph."]
  #[must_use]
  pub fn advance_width(&self, glyph: GlyphId) -> Result<i32, Never> {
    let Ok(explicit_value) = ({
      let Ok(explicit_value) = self.glyph_metrics();
      explicit_value
    })
    .advance_width(glyph, {
      let Ok(explicit_value) = self.coords();
      explicit_value
    });

    Ok(match explicit_value {
      Some(present) => present,
      None => 0,
    })
  }

  #[doc = " Returns the vertical advance for a glyph."]
  #[must_use]
  pub fn advance_height(&self, glyph: GlyphId) -> Result<i32, Never> {
    let Ok(metrics) = self.glyph_metrics();
    let Ok(coords) = self.coords();
    let Ok(height) = metrics.advance_height(glyph, coords);

    Ok(
      (match height {
        Some(found_value) => found_value,
        None => {
          let Ok(migrated_value) =
            console_core_number_conversion::wrapped::<_, i32>(self.face.units_per_em);
          migrated_value
        }
      })
      .wrapping_neg(),
    )
  }

  #[doc = " Returns the vertical origin for a glyph."]
  #[must_use]
  pub fn vertical_origin(&self, glyph: GlyphId) -> Result<(i32, i32), Never> {
    let v_origin_y = {
      let Ok(explicit_value) = ({
        let Ok(explicit_value) = self.glyph_metrics();
        explicit_value
      })
      .v_origin(glyph, {
        let Ok(explicit_value) = self.coords();
        explicit_value
      });

      match explicit_value {
        Some(present) => present,
        None => 0,
      }
    };

    Ok((
      i32::wrapping_div(
        {
          let Ok(explicit_value) = self.advance_width(glyph);
          explicit_value
        },
        2,
      ),
      v_origin_y,
    ))
  }

  #[doc = " Returns extents for a glyph if available."]
  #[must_use]
  pub fn extents(&self, glyph: GlyphId) -> Result<Option<GlyphExtents>, Never> {
    let Ok(explicit_value) = ({
      let Ok(explicit_value) = self.glyph_metrics();
      explicit_value
    })
    .extents(glyph, {
      let Ok(explicit_value) = self.coords();
      explicit_value
    });

    Ok(explicit_value)
  }

  #[doc = " Populates horizontal advances for all entries in the batch."]
  pub fn populate_advance_widths(&self, batch: AdvanceWidthBatch<'_>) -> Result<(), Never> {
    for (glyph, advance) in batch {
      *advance = {
        let Ok(explicit_value) = self.advance_width(glyph);
        explicit_value
      };
    }

    Ok(())
  }
}

#[doc = " Customizable font callback surface."]
#[doc = ""]
#[doc = " # Metrics scaling"]
#[doc = ""]
#[doc = " All font metrics returned by these callbacks must be consistent with the"]
#[doc = " scale factor configured via"]
#[doc = " [`ShapeOptions::scale`](crate::ShapeOptions::scale)."]
#[doc = ""]
#[doc = " If no scale is set, values must be in unscaled font units (i.e. the same"]
#[doc = " coordinate space as the font's `units_per_em`). If a scale is set —"]
#[doc = " for example `font_size * 64` for FreeType-style 26.6 — then all returned"]
#[doc = " values must already be in that scaled coordinate space."]
pub trait FontFuncs {
  #[doc = " Nominal character-to-glyph mapping callback."]
  fn nominal_glyph(
    &mut self,
    builtin: &BuiltinFontFuncs,
    c: u32,
  ) -> Result<Option<GlyphId>, Never> {
    let Ok(explicit_value) = builtin.nominal_glyph(c);

    Ok(explicit_value)
  }

  #[doc = " Variation-selector mapping callback."]
  fn variant_glyph(
    &mut self,
    builtin: &BuiltinFontFuncs,
    crate::arguments::VariationGlyph {
      codepoint: c,
      selector: vs,
    }: crate::arguments::VariationGlyph,
  ) -> Result<Option<GlyphId>, Never> {
    let Ok(explicit_value) = builtin.variant_glyph(crate::arguments::VariationGlyph {
      codepoint: c,
      selector: vs,
    });

    Ok(explicit_value)
  }

  #[doc = " Horizontal advance callback."]
  #[doc = ""]
  #[doc = " See \"Metrics scaling\" in the [trait-level docs](FontFuncs) for details"]
  #[doc = " on what value this method should return."]
  fn advance_width(&mut self, builtin: &BuiltinFontFuncs, glyph: GlyphId) -> Result<i32, Never> {
    let Ok(explicit_value) = builtin.advance_width(glyph);

    Ok(explicit_value)
  }

  #[doc = " Batch horizontal-advance callback."]
  #[doc = ""]
  #[doc = " See \"Metrics scaling\" in the [trait-level docs](FontFuncs) for details"]
  #[doc = " on what value this method should return."]
  fn populate_advance_widths(
    &mut self,
    builtin: &BuiltinFontFuncs,
    batch: AdvanceWidthBatch<'_>,
  ) -> Result<(), Never> {
    for (glyph, advance) in batch {
      *advance = {
        let Ok(explicit_value) = self.advance_width(builtin, glyph);
        explicit_value
      };
    }

    Ok(())
  }

  #[doc = " Vertical advance callback."]
  #[doc = ""]
  #[doc = " See \"Metrics scaling\" in the [trait-level docs](FontFuncs) for details"]
  #[doc = " on what value this method should return."]
  fn advance_height(&mut self, builtin: &BuiltinFontFuncs, glyph: GlyphId) -> Result<i32, Never> {
    let Ok(explicit_value) = builtin.advance_height(glyph);

    Ok(explicit_value)
  }

  #[doc = " Vertical origin callback."]
  #[doc = ""]
  #[doc = " Returns the (x, y) coordinates of the vertical origin for the given glyph."]
  #[doc = ""]
  #[doc = " See \"Metrics scaling\" in the [trait-level docs](FontFuncs) for details"]
  #[doc = " on what values this method should return."]
  fn vertical_origin(
    &mut self,
    builtin: &BuiltinFontFuncs,
    glyph: GlyphId,
  ) -> Result<(i32, i32), Never> {
    let Ok(explicit_value) = builtin.vertical_origin(glyph);

    Ok(explicit_value)
  }

  #[doc = " Glyph extents callback."]
  #[doc = ""]
  #[doc = " See \"Metrics scaling\" in the [trait-level docs](FontFuncs) for details"]
  #[doc = " on what values this method should return."]
  fn extents(
    &mut self,
    builtin: &BuiltinFontFuncs,
    glyph: GlyphId,
  ) -> Result<Option<GlyphExtents>, Never> {
    let Ok(explicit_value) = builtin.extents(glyph);

    Ok(explicit_value)
  }
}

pub(crate) struct FontFuncsDispatch<'a, 'u> {
  builtin: BuiltinFontFuncs<'a>,
  scale: Scale,
  funcs: Option<&'u mut (dyn FontFuncs + 'u)>,
}

impl<'a, 'u> FontFuncsDispatch<'a, 'u> {
  #[must_use]
  pub(crate) fn new(
    face: &'a Shaper<'a>,
    scale: Scale,
    funcs: Option<&'u mut (dyn FontFuncs + 'u)>,
  ) -> Result<Self, Never> {
    Ok(Self {
      builtin: ({
        let Ok(explicit_value) = BuiltinFontFuncs::new(face);
        explicit_value
      }),
      scale,
      funcs,
    })
  }

  #[inline(always)]
  #[must_use]
  pub(crate) fn font(&self) -> Result<&'a Shaper<'a>, Never> {
    Ok(self.builtin.face)
  }

  #[inline(always)]
  #[must_use]
  pub(crate) fn scale(&self) -> Result<&Scale, Never> {
    Ok(&self.scale)
  }

  #[inline(always)]
  #[must_use]
  fn scale_x(&self, value: i32) -> Result<i32, Never> {
    let Ok(explicit_value) = self.scale.scale_x(value);

    Ok(explicit_value)
  }

  #[inline(always)]
  #[must_use]
  fn scale_y(&self, value: i32) -> Result<i32, Never> {
    let Ok(explicit_value) = self.scale.scale_y(value);

    Ok(explicit_value)
  }

  #[inline(always)]
  #[must_use]
  fn scale_point(&self, point: (i32, i32)) -> Result<(i32, i32), Never> {
    Ok((
      ({
        let Ok(explicit_value) = self.scale_x(point.0);
        explicit_value
      }),
      ({
        let Ok(explicit_value) = self.scale_y(point.1);
        explicit_value
      }),
    ))
  }

  #[inline(always)]
  #[must_use]
  fn scale_extents(&self, extents: GlyphExtents) -> Result<GlyphExtents, Never> {
    let Ok(explicit_value) = self.scale.scale_extents(extents);

    Ok(explicit_value)
  }

  #[inline(always)]
  pub(crate) fn nominal_glyph(&mut self, c: u32) -> Result<Option<GlyphId>, Never> {
    Ok(match &mut self.funcs {
      Some(funcs) => {
        let Ok(explicit_value) = funcs.nominal_glyph(&self.builtin, c);
        explicit_value
      }
      None => {
        let Ok(explicit_value) = self.builtin.face.cmap_cache.get(c);

        match explicit_value {
          Some(gid) => Some(
            <::console_core_font_reading::types::GlyphId as ::core::convert::From<u32>>::from(
              gid,
            ),
          ),
          None => {
            let Ok(explicit_value_2) = self.builtin.nominal_glyph(c);

            explicit_value_2.inspect(|gid| {
              let cache = self.builtin.face.cmap_cache;
              let Ok(value) = gid.to_u32();
              let Ok(()) = cache.set(crate::arguments::CacheMapping { key: c, value });
            })
          }
        }
      }
    })
  }

  #[inline(always)]
  pub(crate) fn has_glyph(&mut self, c: u32) -> Result<crate::explicit_answers::Presence, Never> {
    Ok(crate::explicit_answers::Presence::from(
      ({
        let Ok(explicit_value) = self.nominal_glyph(c);
        explicit_value
      })
      .is_some(),
    ))
  }

  #[inline(always)]
  pub(crate) fn variant_glyph(
    &mut self,
    crate::arguments::VariationGlyph {
      codepoint: c,
      selector: vs,
    }: crate::arguments::VariationGlyph,
  ) -> Result<Option<GlyphId>, Never> {
    Ok(match &mut self.funcs {
      Some(funcs) => {
        let Ok(explicit_value) = funcs.variant_glyph(
          &self.builtin,
          crate::arguments::VariationGlyph {
            codepoint: c,
            selector: vs,
          },
        );
        explicit_value
      }
      None => {
        let Ok(explicit_value) = self
          .builtin
          .variant_glyph(crate::arguments::VariationGlyph {
            codepoint: c,
            selector: vs,
          });
        explicit_value
      }
    })
  }

  #[inline(always)]
  pub(crate) fn advance_width(&mut self, glyph: GlyphId) -> Result<i32, Never> {
    Ok(match &mut self.funcs {
      Some(funcs) => {
        let Ok(explicit_value) = funcs.advance_width(&self.builtin, glyph);
        explicit_value
      }
      None => {
        let Ok(explicit_value) = self.scale_x({
          let Ok(explicit_value) = self.builtin.advance_width(glyph);
          explicit_value
        });
        explicit_value
      }
    })
  }

  #[inline(always)]
  pub(crate) fn advance_height(&mut self, glyph: GlyphId) -> Result<i32, Never> {
    Ok(match &mut self.funcs {
      Some(funcs) => {
        let Ok(explicit_value) = funcs.advance_height(&self.builtin, glyph);
        explicit_value
      }
      None => {
        let Ok(explicit_value) = self.scale_y({
          let Ok(explicit_value) = self.builtin.advance_height(glyph);
          explicit_value
        });
        explicit_value
      }
    })
  }

  #[inline(always)]
  pub(crate) fn vertical_origin(&mut self, glyph: GlyphId) -> Result<(i32, i32), Never> {
    Ok(match &mut self.funcs {
      Some(funcs) => {
        let Ok(explicit_value) = funcs.vertical_origin(&self.builtin, glyph);
        explicit_value
      }
      None => {
        let Ok(explicit_value) = self.scale_point({
          let Ok(explicit_value) = self.builtin.vertical_origin(glyph);
          explicit_value
        });
        explicit_value
      }
    })
  }

  #[inline(always)]
  pub(crate) fn extents(&mut self, glyph: GlyphId) -> Result<Option<GlyphExtents>, Never> {
    Ok(match &mut self.funcs {
      Some(funcs) => {
        let Ok(explicit_value) = funcs.extents(&self.builtin, glyph);
        explicit_value
      }
      None => Some({
        let Ok(explicit_value) = self.scale_extents({
          {
            let Ok(explicit_value) = self.builtin.extents(glyph);

            match explicit_value {
              Some(explicit_value_2) => explicit_value_2,
              None => return Ok(None),
            }
          }
        });
        explicit_value
      }),
    })
  }

  pub(crate) fn populate_advance_widths(
    &mut self,
    batch: AdvanceWidthBatch<'_>,
  ) -> Result<(), Never> {
    match &mut self.funcs {
      Some(funcs) => {
        let Ok(()) = funcs.populate_advance_widths(&self.builtin, batch);
      }
      None => {
        let Ok(()) = ({
          let Ok(explicit_value) = self.builtin.glyph_metrics();
          explicit_value
        })
        .populate_advance_widths(
          batch.infos,
          batch.positions,
          {
            let Ok(explicit_value) = self.builtin.coords();
            explicit_value
          },
          self.scale,
        );
      }
    };

    Ok(())
  }
}
