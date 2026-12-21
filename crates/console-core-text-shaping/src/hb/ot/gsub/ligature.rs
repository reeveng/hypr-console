use crate::explicit_answers::{Flag, GlyphMatch, PossibleMember, Presence, UpperBound};
use console_core_font_reading::array::FontSlice;

use crate::hb::buffer::GlyphInfo;
use crate::hb::ot::{CoverageInfo, coverage_index, coverage_index_cached};
use crate::hb::ot_layout_gsubgpos::OT::hb_ot_apply_context_t;
use crate::hb::ot_layout_gsubgpos::{
  Apply, LigatureSubstFormat1Cache, LigatureSubstFormat1SmallCache, SubtableExternalCache,
  SubtableExternalCacheMode, WouldApply, WouldApplyContext, ligate_input, match_always,
  match_glyph, match_input, may_skip_t, skipping_iterator_t,
};
use crate::hb::set_digest::hb_set_digest_t;
use alloc::boxed::Box;
use console_core_font_reading::tables::gsub::{Ligature, LigatureSet, LigatureSubstFormat1};
use console_core_font_reading::types::GlyphId;

const MAX_LIGATURE_CACHE_WORK: u64 = 16_384;

impl WouldApply for Ligature<'_> {
  fn would_apply(&self, ctx: &WouldApplyContext) -> GlyphMatch {
    let Ok(components) = self.component_glyph_ids();
    let Ok(fixed_index) = console_core_number_conversion::fixed_index(ctx.glyphs.len());

    GlyphMatch::from(
      fixed_index == {
        let Ok(length) = console_core_number_conversion::fixed_index(components.len());
        length
      }
      .wrapping_add(1)
        && components
          .iter()
          .map(|comp| {
            GlyphId::from({
              let Ok(value) = comp.get();
              value
            })
          })
          .enumerate()
          .all(|(i, comp)| {
            *match ctx.glyphs.get({
              let Ok(position) = console_core_number_conversion::index(u64::wrapping_add(
                {
                  let Ok(converted) = console_core_number_conversion::fixed_index(i);
                  converted
                },
                1,
              ));
              position
            }) {
              Some(item) => item,
              None => return false,
            } == comp
          }),
    )
  }
}

impl Apply for Ligature<'_> {
  fn apply_with_external_cache(
    &self,
    ctx: &mut hb_ot_apply_context_t,
    _cache: &crate::hb::ot_layout_gsubgpos::SubtableExternalCache,
  ) -> Result<Option<()>, console_core_never::Never> {
    let Ok(components) = self.component_glyph_ids();

    Ok(match components {
      [] => {
        let Ok(ligature_glyph) = self.ligature_glyph();
        let Ok(()) = ctx.replace_glyph(
          <::console_core_font_reading::types::GlyphId as ::core::convert::From<
            ::console_core_font_reading::types::GlyphId16,
          >>::from(ligature_glyph),
        );
        Some(())
      }
      [_, ..] => {
        let f = |info: &mut GlyphInfo, index| {
          let Ok(value) = ({
            let Ok(value) = match components.font_record(u64::from(index)) {
              Ok(component) => component.get(),
              Err(_out_of_bounds) => return false,
            };
            value
          })
          .to_u32();

          matches!(
            {
              let Ok(explicit_value) = match_glyph(info, value);
              explicit_value
            },
            GlyphMatch::Matched
          )
        };

        let mut match_end = 0;
        let mut total_component_count = 0;

        {
          let Ok(explicit_value) = match_input(
            ctx,
            {
              let Ok(fixed_index) = console_core_number_conversion::fixed_index(components.len());
              let Ok(migrated_value) =
                console_core_number_conversion::wrapped::<_, u16>(fixed_index);
              migrated_value
            },
            f,
            &mut match_end,
            Some(&mut total_component_count),
          );

          match explicit_value {
            GlyphMatch::Mismatched => {
              let Ok(()) = ctx
                .buffer
                .unsafe_to_concat(Some(ctx.buffer.idx), Some(match_end));
              return Ok(None);
            }
            GlyphMatch::Matched => {}
          }
        }

        let Ok(fixed_index) = console_core_number_conversion::fixed_index(components.len());
        let count = fixed_index.wrapping_add(1);
        let Ok(()) = ligate_input(
          ctx,
          crate::arguments::LigatureInput { count, match_end },
          total_component_count,
          <::console_core_font_reading::types::GlyphId as ::core::convert::From<
            ::console_core_font_reading::types::GlyphId16,
          >>::from({
            let Ok(value) = self.ligature_glyph();
            value
          }),
        );
        Some(())
      }
    })
  }
}

impl WouldApply for LigatureSet<'_> {
  fn would_apply(&self, ctx: &WouldApplyContext) -> GlyphMatch {
    GlyphMatch::from(
      ({
        let value = {
          let Ok(array) = self.ligatures();
          let Ok(items) = array.iter();
          items
        };
        value
      })
      .filter_map(Result::ok)
      .any(|lig| lig.would_apply(ctx) == GlyphMatch::Matched),
    )
  }
}

pub trait ApplyLigatureSet {
  fn apply(&self, ctx: &mut hb_ot_apply_context_t, seconds: &hb_set_digest_t) -> Option<()>;
}

impl ApplyLigatureSet for LigatureSet<'_> {
  fn apply(&self, ctx: &mut hb_ot_apply_context_t, seconds: &hb_set_digest_t) -> Option<()> {
    let Ok(mut second) = GlyphId::new(u32::MAX);
    let mut unsafe_to = 0;
    let Ok(ligatures) = self.ligatures();
    let slow_path = match crate::explicit_answers::Maximum::from(
      ({
        let Ok(value) = ligatures.len();
        value
      }) <= 1,
    ) {
      crate::explicit_answers::Maximum::Within => true,
      crate::explicit_answers::Maximum::Outside => {
        let Ok(mut iter) = skipping_iterator_t::with_match_fn(
          ctx,
          crate::explicit_answers::MatchScope::Context,
          Some(|info: &mut GlyphInfo, index| {
            let Ok(found) = match_always(info, index);

            matches!(found, GlyphMatch::Matched)
          }),
        );
        let Ok(()) = iter.reset(iter.buffer.idx);
        let Ok(next) = iter.next(Some(&mut unsafe_to));
        let matched = matches!(next, crate::explicit_answers::Movement::Moved);

        match crate::explicit_answers::PatternMatch::from(matched) {
          crate::explicit_answers::PatternMatch::Mismatched => true,
          crate::explicit_answers::PatternMatch::Matched => {
            let checked_value = iter.buffer.info.get({
              let Ok(index_2) = iter.index();
              let Ok(position) = console_core_number_conversion::index(index_2);
              position
            })?;
            second = <::console_core_font_reading::types::GlyphId as ::core::convert::From<
              u32,
            >>::from(checked_value.glyph_id);
            let Ok(index_3) = iter.index();
            unsafe_to = index_3.wrapping_add(1);

            ({
              let Ok(skip) = iter.may_skip(checked_value);
              skip
            }) != may_skip_t::SKIP_NO
          }
        }
      }
    };

    match Flag::from(slow_path) {
      Flag::Set => {
        let Ok(ligatures_items) = ligatures.iter();

        for lig in ligatures_items.filter_map(Result::ok) {
          let Ok(lig_apply) = lig.apply(ctx);

          match Presence::from(lig_apply.is_some()) {
            Presence::Present => {
              return Some(());
            }
            Presence::Absent => {}
          }
        }
      }
      Flag::Clear => {
        let Ok(may_have) = seconds.may_have(<u32 as ::core::convert::From<
          ::console_core_font_reading::types::GlyphId,
        >>::from(second));

        match may_have {
          PossibleMember::Excluded => return None,
          PossibleMember::Possible => {}
        }

        let mut unsafe_to_concat = false;

        let Ok(ligatures_items_2) = ligatures.iter();

        for lig in ligatures_items_2.filter_map(|lig| match lig {
          Ok(value_) => Some(value_),
          Err(_unreadable_font_data) => None,
        }) {
          let Ok(components) = lig.component_glyph_ids();

          match crate::explicit_answers::Alternatives::from(
            components.is_empty()
              || ({
                let checked_value_3 = components.first()?;
                let Ok(value) = (*checked_value_3).get();
                value
              }) == second,
          ) {
            crate::explicit_answers::Alternatives::Any => {}
            crate::explicit_answers::Alternatives::None => {
              unsafe_to_concat = true;
              continue;
            }
          }

          let Ok(lig_apply_2) = lig.apply(ctx);

          match Presence::from(lig_apply_2.is_some()) {
            Presence::Absent => continue,
            Presence::Present => {}
          }

          match Flag::from(unsafe_to_concat) {
            Flag::Set => {
              let Ok(()) = ctx
                .buffer
                .unsafe_to_concat(Some(ctx.buffer.idx), Some(unsafe_to));
            }
            Flag::Clear => {}
          }

          return Some(());
        }

        match Flag::from(unsafe_to_concat) {
          Flag::Set => {
            let Ok(()) = ctx
              .buffer
              .unsafe_to_concat(Some(ctx.buffer.idx), Some(unsafe_to));
          }
          Flag::Clear => {}
        }
      }
    }

    None
  }
}

impl WouldApply for LigatureSubstFormat1<'_> {
  fn would_apply(&self, ctx: &WouldApplyContext) -> GlyphMatch {
    GlyphMatch::from(
      match self.coverage() {
        Ok(value) => Some(value),
        Err(_invalid_coverage) => None,
      }
      .and_then(|coverage| {
        let first = ctx.glyphs.first()?;
        coverage.get(*first)
      })
      .and_then(|index| {
        let Ok(ligature_sets) = self.ligature_sets();

        match ligature_sets.get({
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(index);
          migrated_value
        }) {
          Ok(value_) => Some(value_),
          Err(_unreadable_font_data) => None,
        }
      })
      .is_some_and(|set| set.would_apply(ctx) == GlyphMatch::Matched),
    )
  }
}

impl Apply for LigatureSubstFormat1<'_> {
  fn apply_with_external_cache(
    &self,
    ctx: &mut hb_ot_apply_context_t,
    external_cache: &SubtableExternalCache,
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

    let (index, seconds) = match external_cache {
      SubtableExternalCache::LigatureSubstFormat1Cache(cache) => (
        (match coverage_index_cached(
          |gid| {
            let coverage = match self.coverage() {
              Ok(value_) => Some(value_),
              Err(_unreadable_font_data) => None,
            }?;
            coverage.get(gid)
          },
          glyph,
          &cache.coverage,
        ) {
          Ok(Some(explicit_value)) => explicit_value,
          Ok(None) => return Ok(None),
        }),
        &cache.seconds,
      ),
      SubtableExternalCache::LigatureSubstFormat1SmallCache(cache) => (
        (match cache.coverage.index(
          &({
            let Ok(data) = self.offset_data();
            data
          }),
          glyph,
        ) {
          Ok(Some(explicit_value)) => explicit_value,
          Ok(None) => return Ok(None),
        }),
        &cache.seconds,
      ),
      SubtableExternalCache::None
      | SubtableExternalCache::PairPosFormat1Cache(_)
      | SubtableExternalCache::PairPosFormat1SmallCache(_)
      | SubtableExternalCache::PairPosFormat2Cache(_)
      | SubtableExternalCache::PairPosFormat2SmallCache(_)
      | SubtableExternalCache::ContextFormat2Cache(_)
      | SubtableExternalCache::ChainContextFormat2Cache(_) => (
        {
          let checked_value = {
            let Ok(explicit_value) = coverage_index(self.coverage(), glyph);

            match explicit_value {
              Some(explicit_value_2) => explicit_value_2,
              None => return Ok(None),
            }
          };
          checked_value
        },
        &({
          let Ok(explicit_value) = hb_set_digest_t::full();
          explicit_value
        }),
      ),
    };
    let Ok(ligature_sets) = self.ligature_sets();

    let Ok(record) = console_core_number_conversion::wrapped::<_, u64>(index);

    Ok(match ligature_sets.get(record) {
      Ok(set) => set.apply(ctx, seconds),
      Err(_unreadable_set) => None,
    })
  }

  fn external_cache_create(
    &self,
    mode: SubtableExternalCacheMode,
  ) -> Result<SubtableExternalCache, console_core_never::Never> {
    Ok(match mode {
      SubtableExternalCacheMode::Full => {
        SubtableExternalCache::LigatureSubstFormat1Cache(Box::new({
          let Ok(explicit_value) = LigatureSubstFormat1Cache::new({
            let Ok(explicit_value) = collect_seconds(self);
            explicit_value
          });
          explicit_value
        }))
      }
      SubtableExternalCacheMode::Small => {
        let Ok(explicit_value) = CoverageInfo::new(
          &({
            let Ok(data) = self.offset_data();
            data
          }),
          {
            let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u16>({
              let Ok(coverage_offset) = self.coverage_offset();
              let Ok(value) = coverage_offset.to_u32();
              value
            });
            migrated_value
          },
        );

        match explicit_value {
          Some(coverage) => SubtableExternalCache::LigatureSubstFormat1SmallCache(
            LigatureSubstFormat1SmallCache {
              coverage,
              seconds: ({
                let Ok(explicit_value_2) = collect_seconds(self);
                explicit_value_2
              }),
            },
          ),
          None => SubtableExternalCache::None,
        }
      }
    })
  }
}

#[must_use]
fn collect_seconds(
  lig_subst: &LigatureSubstFormat1,
) -> Result<hb_set_digest_t, console_core_never::Never> {
  let Ok(mut seconds) = hb_set_digest_t::new();
  let mut remaining_work = MAX_LIGATURE_CACHE_WORK;
  let Ok(ligature_sets) = lig_subst.ligature_sets();

  match UpperBound::from(
    ({
      let Ok(value) = ligature_sets.len();
      value
    }) > (remaining_work),
  ) {
    UpperBound::Above => {
      return hb_set_digest_t::full();
    }
    UpperBound::NotAbove => {}
  }

  let Ok(count) = ligature_sets.len();
  let count_2 = count;
  remaining_work = remaining_work.wrapping_sub(count_2);

  for lig_set in ({
    let Ok(value) = ligature_sets.iter();
    value
  })
  .filter_map(Result::ok)
  {
    let Ok(ligatures) = lig_set.ligatures();

    match UpperBound::from(
      ({
        let Ok(value) = ligatures.len();
        value
      }) > (remaining_work),
    ) {
      UpperBound::Above => {
        return hb_set_digest_t::full();
      }
      UpperBound::NotAbove => {}
    }

    let Ok(count_3) = ligatures.len();
    let count_4 = count_3;
    remaining_work = remaining_work.wrapping_sub(count_4);

    for lig in ({
      let Ok(value) = ligatures.iter();
      value
    })
    .filter_map(Result::ok)
    {
      let Ok(component_glyph_ids) = lig.component_glyph_ids();

      match component_glyph_ids.first() {
        Some(gid) => {
          let Ok(()) = seconds.add(<u32 as ::core::convert::From<
            ::console_core_font_reading::types::GlyphId16,
          >>::from({
            let Ok(value) = gid.get();
            value
          }));
        }
        None => {
          return hb_set_digest_t::full();
        }
      }
    }
  }

  Ok(seconds)
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_font_reading::{FontData, FontRead};

  fn assert_full_digest(digest: hb_set_digest_t) -> Result<(), ::console_core_never::Never> {
    let Ok(may_have) = digest.may_have(0);
    assert!(matches!(may_have, PossibleMember::Possible));
    let Ok(digest_may_have) = digest.may_have(12345);
    assert!(matches!(digest_may_have, PossibleMember::Possible));
    assert!(matches!(
      {
        let Ok(explicit_value) = digest.may_have({
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(u16::MAX);
          migrated_value
        });
        explicit_value
      },
      PossibleMember::Possible
    ));
    Ok(())
  }

  #[test]
  fn collect_seconds_bails_on_too_many_ligature_sets()
  -> Result<(), console_core_font_reading::ReadError> {
    let ligature_set_count = MAX_LIGATURE_CACHE_WORK.wrapping_add(1);
    let Ok(count) = console_core_number_conversion::wrapped::<_, u16>(ligature_set_count);
    let [high, low] = count.to_be_bytes();
    let mut data = vec![0, 1, 0, 0, high, low];
    let Ok(length) =
      console_core_number_conversion::index(ligature_set_count.wrapping_mul(2).wrapping_add(6));
    data.resize(length.min(131_080), 0);

    let lig_subst = LigatureSubstFormat1::read({
      let Ok(value) = FontData::new(&data);
      value
    })?;
    let Ok(()) = assert_full_digest({
      let Ok(explicit_value) = collect_seconds(&lig_subst);
      explicit_value
    });
    Ok(())
  }

  #[test]
  fn collect_seconds_bails_on_too_many_ligatures()
  -> Result<(), console_core_font_reading::ReadError> {
    let ligature_count = MAX_LIGATURE_CACHE_WORK;
    let Ok(count) = console_core_number_conversion::wrapped::<_, u16>(ligature_count);
    let [high, low] = count.to_be_bytes();
    let mut data = vec![0, 1, 0, 0, 0, 1, 0, 8, high, low];
    let Ok(length) =
      console_core_number_conversion::index(ligature_count.wrapping_mul(2).wrapping_add(10));
    data.resize(length.min(131_080), 0);

    let lig_subst = LigatureSubstFormat1::read({
      let Ok(value) = FontData::new(&data);
      value
    })?;
    let Ok(()) = assert_full_digest({
      let Ok(explicit_value) = collect_seconds(&lig_subst);
      explicit_value
    });
    Ok(())
  }
}
