use crate::explicit_answers::GlyphMatch;
use console_core_font_reading::array::FontSlice;

use crate::hb::buffer::GlyphInfo;
use crate::hb::ot_layout::MAX_NESTING_LEVEL;
use crate::hb::ot_layout_gsubgpos::OT::hb_ot_apply_context_t;
use crate::hb::ot_layout_gsubgpos::{
  Apply, WouldApply, WouldApplyContext, match_backtrack, match_lookahead,
};
use console_core_font_reading::tables::gsub::ReverseChainSingleSubstFormat1;

impl WouldApply for ReverseChainSingleSubstFormat1<'_> {
  fn would_apply(&self, ctx: &WouldApplyContext) -> GlyphMatch {
    let Ok(fixed_index) = console_core_number_conversion::fixed_index(ctx.glyphs.len());

    match GlyphMatch::from(fixed_index == 1) {
      GlyphMatch::Matched => GlyphMatch::from(
        match self.coverage() {
          Ok(value) => Some(value),
          Err(_invalid_coverage) => None,
        }
        .and_then(|coverage| {
          let first = ctx.glyphs.first()?;
          let Ok(parsed_get) = coverage.get(*first);
          parsed_get
        })
        .is_some(),
      ),
      GlyphMatch::Mismatched => GlyphMatch::Mismatched,
    }
  }
}

impl Apply for ReverseChainSingleSubstFormat1<'_> {
  fn apply_with_external_cache(
    &self,
    ctx: &mut hb_ot_apply_context_t,
    _cache: &crate::hb::ot_layout_gsubgpos::SubtableExternalCache,
  ) -> Result<Option<()>, console_core_never::Never> {
    match console_core_computer_concepts::Equality::from(
      ctx.nesting_level_left == u64::from(MAX_NESTING_LEVEL),
    ) {
      console_core_computer_concepts::Equality::Unequal => return Ok(None),
      console_core_computer_concepts::Equality::Equal => {}
    }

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
    let coverage = match self.coverage() {
      Ok(value_) => value_,
      Err(_unreadable_font_data) => return Ok(None),
    };
    let index = match coverage.get(glyph) {
      Ok(Some(index)) => index,
      Ok(None) => return Ok(None),
    };
    let Ok(substitutes) = self.substitute_glyph_ids();
    let substitute = match substitutes.font_record(index) {
      Ok(record) => record,
      Err(_out_of_bounds) => return Ok(None),
    };
    let Ok(subst) = substitute.get();

    let Ok(backtrack_coverages) = self.backtrack_coverages();
    let Ok(lookahead_coverages) = self.lookahead_coverages();

    let f1 = |info: &mut GlyphInfo, index_2| {
      let Ok(index_2_u64) = console_core_number_conversion::wrapped::<_, u64>(index_2);
      backtrack_coverages
        .get(index_2_u64)
        .map_or_else(|_invalid_context_coverage| None, Some)
        .and_then(|coverage_2| {
          let Ok(parsed) = coverage_2.get(info.glyph_id);
          parsed
        })
        .is_some()
    };

    let f2 = |info: &mut GlyphInfo, index_3| {
      let Ok(index_3_u64) = console_core_number_conversion::wrapped::<_, u64>(index_3);
      lookahead_coverages
        .get(index_3_u64)
        .map_or_else(|_invalid_context_coverage| None, Some)
        .and_then(|coverage_3| {
          let Ok(parsed) = coverage_3.get(info.glyph_id);
          parsed
        })
        .is_some()
    };

    let mut start_index = 0;
    let mut end_index = 0;

    {
      let Ok(explicit_value) = match_backtrack(
        ctx,
        {
          let Ok(backtrack_coverages_len) = backtrack_coverages.len();
          let Ok(migrated_value) =
            console_core_number_conversion::wrapped::<_, u16>(backtrack_coverages_len);
          migrated_value
        },
        f1,
        &mut start_index,
      );

      match explicit_value {
        GlyphMatch::Matched => {
          let Ok(explicit_value_2) = match_lookahead(
            ctx,
            {
              let Ok(lookahead_coverages_len) = lookahead_coverages.len();
              let Ok(migrated_value) =
                console_core_number_conversion::wrapped::<_, u16>(lookahead_coverages_len);
              migrated_value
            },
            f2,
            ctx.buffer.idx.wrapping_add(1),
            &mut end_index,
          );

          match explicit_value_2 {
            GlyphMatch::Matched => {
              let Ok(()) = ctx
                .buffer
                .unsafe_to_break_from_outbuffer(Some(start_index), Some(end_index));
              let Ok(()) = ctx.replace_glyph_inplace(
                <::console_core_font_reading::types::GlyphId as ::core::convert::From<
                  ::console_core_font_reading::types::GlyphId16,
                >>::from(subst),
              );

              return Ok(Some(()));
            }
            GlyphMatch::Mismatched => {}
          }
        }
        GlyphMatch::Mismatched => {}
      }
    }

    let Ok(()) = ctx
      .buffer
      .unsafe_to_concat_from_outbuffer(Some(start_index), Some(end_index));

    Ok(None)
  }
}
