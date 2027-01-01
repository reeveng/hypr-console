use console_core_font_reading::array::FontSlice;

use crate::hb::ot_layout_gsubgpos::OT::hb_ot_apply_context_t;
use crate::hb::ot_layout_gsubgpos::{Apply, WouldApply, WouldApplyContext};
use console_core_font_reading::tables::gsub::{AlternateSet, AlternateSubstFormat1};

impl Apply for AlternateSet<'_> {
  fn apply_with_external_cache(
    &self,
    ctx: &mut hb_ot_apply_context_t,
    _cache: &crate::hb::ot_layout_gsubgpos::SubtableExternalCache,
  ) -> core::result::Result<Option<()>, console_core_never::Never> {
    let Ok(alternates) = self.alternate_glyph_ids();
    let len = {
      let Ok(fixed_index) = console_core_number_conversion::fixed_index(alternates.len());
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u16>(fixed_index);
      migrated_value
    };

    match len {
      0 => return Ok(None),
      _ => {}
    }

    let glyph_mask = ({
      let explicit_value = match ctx.buffer.cur(0) {
        Ok(glyph) => glyph,
        Err(limit) => {
          let Ok(()) = ctx.buffer.record_limit(limit);
          return Ok(None);
        }
      };
      explicit_value
    })
    .mask;

    let shift = ({
      let Ok(explicit_value) = ctx.lookup_mask();
      explicit_value
    })
    .trailing_zeros();
    let mut alt_index = u32::wrapping_shr(
      ({
        let Ok(explicit_value) = ctx.lookup_mask();
        explicit_value
      }) & glyph_mask,
      shift,
    );

    match (
      crate::explicit_answers::Requirements::from(
        alt_index == crate::hb::ot_map::hb_ot_map_t::MAX_VALUE,
      ),
      crate::explicit_answers::Requirements::from(ctx.random),
    ) {
      (
        crate::explicit_answers::Requirements::Met,
        crate::explicit_answers::Requirements::Met,
      ) => {
        let Ok(()) = ctx.buffer.unsafe_to_break(Some(0), Some(ctx.buffer.len));
        let Ok(random) = ctx.random_number();
        alt_index = match random.checked_rem(u32::from(len)) {
          Some(slot) => slot.wrapping_add(1),
          None => return Ok(None),
        };
      }
      (crate::explicit_answers::Requirements::Unmet, _)
      | (_, crate::explicit_answers::Requirements::Unmet) => {}
    }

    let idx = match (match u16::try_from(alt_index) {
      ::core::result::Result::Ok(value_) => value_,
      ::core::result::Result::Err(_outside_integer_range) => return Ok(None),
    })
    .checked_sub(1)
    {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };
    let Ok(()) = ctx.replace_glyph(
      <::console_core_font_reading::types::GlyphId as ::core::convert::From<
        ::console_core_font_reading::types::GlyphId16,
      >>::from({
        let checked_value_2 = match alternates.font_record(u64::from(idx)) {
          Ok(explicit_value) => explicit_value,
          Err(_out_of_bounds) => return Ok(None),
        };
        let Ok(value) = checked_value_2.get();
        value
      }),
    );

    Ok(Some(()))
  }
}

impl WouldApply for AlternateSubstFormat1<'_> {
  fn would_apply(&self, ctx: &WouldApplyContext) -> crate::explicit_answers::GlyphMatch {
    let Ok(fixed_index) = console_core_number_conversion::fixed_index(ctx.glyphs.len());

    match crate::explicit_answers::GlyphMatch::from(fixed_index == 1) {
      crate::explicit_answers::GlyphMatch::Matched => {
        crate::explicit_answers::GlyphMatch::from(match self.coverage() {
          Ok(cov) => {
            let Ok(parsed) = cov.get(*match ctx.glyphs.first() {
              Some(element) => element,
              None => return crate::explicit_answers::GlyphMatch::Mismatched,
            });
            parsed
          }
          .is_some(),
          Err(_invalid_coverage) => false,
        })
      }
      crate::explicit_answers::GlyphMatch::Mismatched => {
        crate::explicit_answers::GlyphMatch::Mismatched
      }
    }
  }
}

impl Apply for AlternateSubstFormat1<'_> {
  fn apply_with_external_cache(
    &self,
    ctx: &mut hb_ot_apply_context_t,
    _cache: &crate::hb::ot_layout_gsubgpos::SubtableExternalCache,
  ) -> core::result::Result<Option<()>, console_core_never::Never> {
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
    let index = match (match self.coverage() {
      ::core::result::Result::Ok(value_) => value_,
      ::core::result::Result::Err(_unreadable_font_data) => return Ok(None),
    })
    .get(glyph)
    {
      Ok(Some(explicit_value)) => explicit_value,
      Ok(None) => return Ok(None),
    };
    let Ok(alternate_sets) = self.alternate_sets();
    let set = match alternate_sets.get({
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(index);
      migrated_value
    }) {
      ::core::result::Result::Ok(value_) => value_,
      ::core::result::Result::Err(_unreadable_font_data) => return Ok(None),
    };

    set.apply(ctx)
  }
}
