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

    GlyphMatch::from(
      fixed_index == 1
        && match self.coverage() {
          Ok(value) => Some(value),
          Err(_invalid_coverage) => None,
        }
        .and_then(|coverage| {
          let first = ctx.glyphs.first()?;
          coverage.get(*first)
        })
        .is_some(),
    )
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
    let coverage = match match self.coverage() {
      Ok(value_) => Some(value_),
      Err(_unreadable_font_data) => None,
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };
    let index = {
      let checked_value = match coverage.get(glyph) {
        Some(explicit_value) => explicit_value,
        None => return Ok(None),
      };
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(checked_value);
      migrated_value
    };
    let Ok(substitutes) = self.substitute_glyph_ids();

    let Ok(len_count) = console_core_number_conversion::fixed_index(substitutes.len());

    match crate::explicit_answers::Minimum::from((index) >= len_count) {
      crate::explicit_answers::Minimum::Reached => return Ok(None),
      crate::explicit_answers::Minimum::NotReached => {}
    }

    let subst = {
      let checked_value_2 = match substitutes.font_record(index) {
        Ok(explicit_value) => explicit_value,
        Err(_out_of_bounds) => return Ok(None),
      };
      let Ok(value) = checked_value_2.get();
      value
    };

    let Ok(backtrack_coverages) = self.backtrack_coverages();
    let Ok(lookahead_coverages) = self.lookahead_coverages();

    let f1 = |info: &mut GlyphInfo, index_2| {
      let Ok(index_2_u64) = console_core_number_conversion::wrapped::<_, u64>(index_2);
      match backtrack_coverages.get(index_2_u64) {
        Ok(value) => Some(value),
        Err(_invalid_context_coverage) => None,
      }
      .and_then(|coverage_2| coverage_2.get(info.glyph_id))
      .is_some()
    };

    let f2 = |info: &mut GlyphInfo, index_3| {
      let Ok(index_3_u64) = console_core_number_conversion::wrapped::<_, u64>(index_3);
      match lookahead_coverages.get(index_3_u64) {
        Ok(value) => Some(value),
        Err(_invalid_context_coverage) => None,
      }
      .and_then(|coverage_3| coverage_3.get(info.glyph_id))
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
