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

const MAX_LIGATURE_CACHE_WORK: usize = 16_384;

impl WouldApply for Ligature<'_> {
  fn would_apply(&self, ctx: &WouldApplyContext) -> bool {
    let Ok(components) = self.component_glyph_ids();
    ctx.glyphs.len() == components.len() + 1
      && components
        .iter()
        .map(|comp| {
          GlyphId::from(
            ({
              let Ok(value) = comp.get();
              value
            }),
          )
        })
        .enumerate()
        .all(|(i, comp)| ctx.glyphs[i + 1] == comp)
  }
}

impl Apply for Ligature<'_> {
  fn apply(&self, ctx: &mut hb_ot_apply_context_t) -> Option<()> {
    let Ok(components) = self.component_glyph_ids();
    match components.is_empty() {
      true => {
        let Ok(ligature_glyph) = self.ligature_glyph();
        ctx.replace_glyph(ligature_glyph.into());
        Some(())
      }
      false => {
        let f = |info: &mut GlyphInfo, index| {
          let value = ({
            let Ok(value) = ({
              let Ok(value) = components
                .get(
                  ({
                    let Ok(migrated_value) = console_core_number_conversion::wrapped_index(index);
                    migrated_value
                  }),
                )
                .unwrap()
                .get();
              value
            })
            .to_u32();
            value
          });
          match_glyph(info, (value))
        };

        let mut match_end = 0;
        let mut total_component_count = 0;

        match !match_input(
          ctx,
          ({
            let Ok(migrated_value) =
              console_core_number_conversion::wrapped::<_, u16>(components.len());
            migrated_value
          }),
          f,
          &mut match_end,
          Some(&mut total_component_count),
        ) {
          true => {
            ctx
              .buffer
              .unsafe_to_concat(Some(ctx.buffer.idx), Some(match_end));
            return None;
          }
          false => {}
        }
        let count = components.len() + 1;
        ligate_input(
          ({
            let explicit_value = ({
              let explicit_value = ctx;
              explicit_value
            });
            explicit_value
          }),
          count,
          match_end,
          total_component_count,
          ({
            let Ok(value) = self.ligature_glyph();
            value
          })
          .into(),
        );
        Some(())
      }
    }
  }
}

impl WouldApply for LigatureSet<'_> {
  fn would_apply(&self, ctx: &WouldApplyContext) -> bool {
    ({
      let value = ({
        let Ok(array) = self.ligatures();
        let Ok(items) = array.iter();
        items
      });
      value
    })
    .filter_map(Result::ok)
    .any(|lig| lig.would_apply(ctx))
  }
}

pub trait ApplyLigatureSet {
  fn apply(&self, ctx: &mut hb_ot_apply_context_t, seconds: &hb_set_digest_t) -> Option<()>;
}

impl ApplyLigatureSet for LigatureSet<'_> {
  fn apply(&self, ctx: &mut hb_ot_apply_context_t, seconds: &hb_set_digest_t) -> Option<()> {
    let mut second = ({
      let Ok(value) = GlyphId::new(u32::MAX);
      value
    });
    let mut unsafe_to = 0;
    let Ok(ligatures) = self.ligatures();
    let slow_path = if ({
      let Ok(value) = ligatures.len();
      value
    }) <= 1
    {
      true
    } else {
      let mut iter = skipping_iterator_t::with_match_fn(ctx, true, Some(match_always));
      iter.reset(iter.buffer.idx);
      let matched = iter.next(Some(&mut unsafe_to));
      match !matched {
        true => true,
        false => {
          second = iter.buffer.info[iter.index()].glyph_id.into();
          unsafe_to = iter.index() + 1;

          iter.may_skip(&iter.buffer.info[iter.index()]) != may_skip_t::SKIP_NO
        }
      }
    };

    match slow_path {
      true => {
        for lig in ({
          let Ok(value) = ligatures.iter();
          value
        })
        .filter_map(Result::ok)
        {
          match lig.apply(ctx).is_some() {
            true => {
              return Some(());
            }
            false => {}
          }
        }
      }
      false => {
        match !seconds.may_have(second.into()) {
          true => {
            return None;
          }
          false => {}
        }
        let mut unsafe_to_concat = false;
        for lig in ({
          let Ok(value) = ligatures.iter();
          value
        })
        .filter_map(|lig| lig.ok())
        {
          let Ok(components) = lig.component_glyph_ids();
          if components.is_empty()
            || ({
              let Ok(value) = components[0].get();
              value
            }) == second
          {
            match lig.apply(ctx).is_some() {
              true => {
                match unsafe_to_concat {
                  true => {
                    ctx
                      .buffer
                      .unsafe_to_concat(Some(ctx.buffer.idx), Some(unsafe_to));
                  }
                  false => {}
                }
                return Some(());
              }
              false => {}
            }
          } else {
            match !components.is_empty() {
              true => {
                unsafe_to_concat = true;
              }
              false => {}
            }
          }
        }
        match unsafe_to_concat {
          true => {
            ctx
              .buffer
              .unsafe_to_concat(Some(ctx.buffer.idx), Some(unsafe_to));
          }
          false => {}
        }
      }
    }
    None
  }
}

impl WouldApply for LigatureSubstFormat1<'_> {
  fn would_apply(&self, ctx: &WouldApplyContext) -> bool {
    self
      .coverage()
      .ok()
      .and_then(|coverage| coverage.get(ctx.glyphs[0]))
      .and_then(|index| {
        let Ok(ligature_sets) = self.ligature_sets();

        ligature_sets
          .get(
            ({
              let Ok(value) = console_core_number_conversion::fitted::<_, u64>(
                ({
                  let Ok(migrated_value) = console_core_number_conversion::wrapped_index(index);
                  migrated_value
                }),
              );
              value
            }),
          )
          .ok()
      })
      .is_some_and(|set| set.would_apply(ctx))
  }
}

impl Apply for LigatureSubstFormat1<'_> {
  fn apply_with_external_cache(
    &self,
    ctx: &mut hb_ot_apply_context_t,
    external_cache: &SubtableExternalCache,
  ) -> Option<()> {
    let glyph = ctx.buffer.cur(0).as_glyph();

    let (index, seconds) = match external_cache {
      SubtableExternalCache::LigatureSubstFormat1Cache(cache) => (
        coverage_index_cached(|gid| self.coverage().ok()?.get(gid), glyph, &cache.coverage)?,
        &cache.seconds,
      ),
      SubtableExternalCache::LigatureSubstFormat1SmallCache(cache) => (
        cache.coverage.index(
          &({
            let Ok(data) = self.offset_data();
            data
          }),
          glyph,
        )?,
        &cache.seconds,
      ),
      _ => (
        coverage_index(self.coverage(), glyph)?,
        &hb_set_digest_t::full(),
      ),
    };
    let Ok(ligature_sets) = self.ligature_sets();

    ligature_sets
      .get(
        ({
          let Ok(value) = console_core_number_conversion::fitted::<_, u64>(
            ({
              let Ok(migrated_value) = console_core_number_conversion::wrapped_index(index);
              migrated_value
            }),
          );
          value
        }),
      )
      .ok()
      .and_then(|set| set.apply(ctx, seconds))
  }

  fn external_cache_create(&self, mode: SubtableExternalCacheMode) -> SubtableExternalCache {
    match mode {
      SubtableExternalCacheMode::Full => SubtableExternalCache::LigatureSubstFormat1Cache(
        Box::new(LigatureSubstFormat1Cache::new(collect_seconds(self))),
      ),
      SubtableExternalCacheMode::Small => {
        match CoverageInfo::new(
          &({
            let Ok(data) = self.offset_data();
            data
          }),
          ({
            let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u16>(
              ({
                let Ok(coverage_offset) = self.coverage_offset();
                let Ok(value) = coverage_offset.to_u32();
                value
              }),
            );
            migrated_value
          }),
        ) {
          Some(coverage) => SubtableExternalCache::LigatureSubstFormat1SmallCache(
            LigatureSubstFormat1SmallCache {
              coverage,
              seconds: collect_seconds(self),
            },
          ),
          None => SubtableExternalCache::None,
        }
      }
      SubtableExternalCacheMode::None => SubtableExternalCache::None,
    }
  }
}

fn collect_seconds(lig_subst: &LigatureSubstFormat1) -> hb_set_digest_t {
  let mut seconds = hb_set_digest_t::new();
  let mut remaining_work = MAX_LIGATURE_CACHE_WORK;
  let Ok(ligature_sets) = lig_subst.ligature_sets();
  if ({
    let Ok(value) = ligature_sets.len();
    value
  }) > ({
    let Ok(value) = console_core_number_conversion::fitted::<_, u64>(remaining_work);
    value
  }) {
    return hb_set_digest_t::full();
  }
  let Ok(count) = ligature_sets.len();
  let Ok(count) = console_core_number_conversion::index(count);
  remaining_work -= count;

  for lig_set in ({
    let Ok(value) = ligature_sets.iter();
    value
  })
  .filter_map(Result::ok)
  {
    let Ok(ligatures) = lig_set.ligatures();
    if ({
      let Ok(value) = ligatures.len();
      value
    }) > ({
      let Ok(value) = console_core_number_conversion::fitted::<_, u64>(remaining_work);
      value
    }) {
      return hb_set_digest_t::full();
    }
    let Ok(count) = ligatures.len();
    let Ok(count) = console_core_number_conversion::index(count);
    remaining_work -= count;

    for lig in ({
      let Ok(value) = ligatures.iter();
      value
    })
    .filter_map(Result::ok)
    {
      let Ok(component_glyph_ids) = lig.component_glyph_ids();

      match component_glyph_ids.first() {
        Some(gid) => {
          seconds.add(
            ({
              let Ok(value) = gid.get();
              value
            })
            .into(),
          );
        }
        None => {
          return hb_set_digest_t::full();
        }
      }
    }
  }
  seconds
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_font_reading::{FontData, FontRead};

  fn assert_full_digest(digest: hb_set_digest_t) {
    assert!(digest.may_have(0));
    assert!(digest.may_have(12345));
    assert!(digest.may_have(
      ({
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(u16::MAX);
        migrated_value
      })
    ));
  }

  #[test]
  fn collect_seconds_bails_on_too_many_ligature_sets() {
    let ligature_set_count = MAX_LIGATURE_CACHE_WORK + 1;
    let mut data = vec![0; 6 + ligature_set_count * 2];
    data[0..2].copy_from_slice(&(1u16.to_be_bytes()));
    data[4..6].copy_from_slice(
      &(({
        let Ok(migrated_value) =
          console_core_number_conversion::wrapped::<_, u16>(ligature_set_count);
        migrated_value
      })
      .to_be_bytes()),
    );

    let lig_subst = LigatureSubstFormat1::read(
      ({
        let Ok(value) = FontData::new(&data);
        value
      }),
    )
    .unwrap();
    assert_full_digest(collect_seconds(&lig_subst));
  }

  #[test]
  fn collect_seconds_bails_on_too_many_ligatures() {
    let ligature_count = MAX_LIGATURE_CACHE_WORK;
    let mut data = vec![0; 10 + ligature_count * 2];
    data[0..2].copy_from_slice(&(1u16.to_be_bytes()));
    data[4..6].copy_from_slice(&(1u16.to_be_bytes()));
    data[6..8].copy_from_slice(&(8u16.to_be_bytes()));
    data[8..10].copy_from_slice(
      &(({
        let Ok(migrated_value) =
          console_core_number_conversion::wrapped::<_, u16>(ligature_count);
        migrated_value
      })
      .to_be_bytes()),
    );

    let lig_subst = LigatureSubstFormat1::read(
      ({
        let Ok(value) = FontData::new(&data);
        value
      }),
    )
    .unwrap();
    assert_full_digest(collect_seconds(&lig_subst));
  }
}
