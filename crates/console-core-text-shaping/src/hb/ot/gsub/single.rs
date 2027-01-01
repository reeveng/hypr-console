use crate::explicit_answers::GlyphMatch;
use console_core_font_reading::array::FontSlice;

use crate::hb::ot_layout_gsubgpos::OT::hb_ot_apply_context_t;
use crate::hb::ot_layout_gsubgpos::{Apply, WouldApply, WouldApplyContext};
use console_core_font_reading::tables::gsub::{SingleSubstFormat1, SingleSubstFormat2};

impl WouldApply for SingleSubstFormat1<'_> {
  fn would_apply(&self, ctx: &WouldApplyContext) -> GlyphMatch {
    let gid = *match ctx.glyphs.first() {
      Some(element) => element,
      None => return GlyphMatch::Mismatched,
    };
    let Ok(fixed_index) = console_core_number_conversion::fixed_index(ctx.glyphs.len());

    match GlyphMatch::from(fixed_index == 1) {
      GlyphMatch::Matched => GlyphMatch::from(match self.coverage() {
        Ok(cov) => {
          let Ok(parsed) = cov.get(gid);
          parsed
        }
        .is_some(),
        Err(_invalid_coverage) => false,
      }),
      GlyphMatch::Mismatched => GlyphMatch::Mismatched,
    }
  }
}

impl Apply for SingleSubstFormat1<'_> {
  fn apply_with_external_cache(
    &self,
    ctx: &mut hb_ot_apply_context_t,
    _cache: &crate::hb::ot_layout_gsubgpos::SubtableExternalCache,
  ) -> Result<Option<()>, console_core_never::Never> {
    let Ok(glyph) = ({
      let explicit_value = match ctx.buffer.cur(0) {
        Ok(glyph) => glyph,
        Err(limit) => {
          let Ok(()) = ctx.buffer.record_limit(limit);
          return Ok(None);
        }
      };
      explicit_value
    })
    .as_glyph();
    (match (match self.coverage() {
      Ok(value_) => value_,
      Err(_unreadable_font_data) => return Ok(None),
    })
    .get(glyph)
    {
      Ok(Some(explicit_value)) => explicit_value,
      Ok(None) => return Ok(None),
    });
    let Ok(subst) = console_core_number_conversion::wrapped::<_, u16>(i32::wrapping_add(
      {
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, i32>({
          let Ok(value) = glyph.to_u32();
          value
        });
        migrated_value
      },
      {
        let Ok(delta_glyph_id) = self.delta_glyph_id();
        let Ok(migrated_value) =
          console_core_number_conversion::wrapped::<_, i32>(delta_glyph_id);
        migrated_value
      },
    ));
    let Ok(()) = ctx.replace_glyph(
      <::console_core_font_reading::types::GlyphId as ::core::convert::From<u16>>::from(subst),
    );

    Ok(Some(()))
  }
}

impl WouldApply for SingleSubstFormat2<'_> {
  fn would_apply(&self, ctx: &WouldApplyContext) -> GlyphMatch {
    let Ok(fixed_index) = console_core_number_conversion::fixed_index(ctx.glyphs.len());

    match GlyphMatch::from(fixed_index == 1) {
      GlyphMatch::Matched => GlyphMatch::from(match self.coverage() {
        Ok(cov) => {
          let Ok(parsed) = cov.get(*match ctx.glyphs.first() {
            Some(element) => element,
            None => return GlyphMatch::Mismatched,
          });
          parsed
        }
        .is_some(),
        Err(_invalid_coverage) => false,
      }),
      GlyphMatch::Mismatched => GlyphMatch::Mismatched,
    }
  }
}

impl Apply for SingleSubstFormat2<'_> {
  fn apply_with_external_cache(
    &self,
    ctx: &mut hb_ot_apply_context_t,
    _cache: &crate::hb::ot_layout_gsubgpos::SubtableExternalCache,
  ) -> Result<Option<()>, console_core_never::Never> {
    let Ok(glyph) = ({
      let explicit_value = match ctx.buffer.cur(0) {
        Ok(glyph) => glyph,
        Err(limit) => {
          let Ok(()) = ctx.buffer.record_limit(limit);
          return Ok(None);
        }
      };
      explicit_value
    })
    .as_glyph();
    let index = {
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(
        match (match self.coverage() {
          Ok(value_) => value_,
          Err(_unreadable_font_data) => return Ok(None),
        })
        .get(glyph)
        {
          Ok(Some(explicit_value)) => explicit_value,
          Ok(None) => return Ok(None),
        },
      );
      migrated_value
    };
    let Ok(subst) = ({
      let Ok(substitute_glyph_ids) = self.substitute_glyph_ids();
      let Ok(value) = (match substitute_glyph_ids.font_record(index) {
        Ok(explicit_value) => explicit_value,
        Err(_out_of_bounds) => return Ok(None),
      })
      .get();
      value
    })
    .to_u16();
    let Ok(()) = ctx.replace_glyph(
      <::console_core_font_reading::types::GlyphId as ::core::convert::From<u16>>::from(subst),
    );

    Ok(Some(()))
  }
}
