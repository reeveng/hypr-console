use console_core_iteration::reject::*;
use console_core_arithmetic::WithinLimitsSubtract;
use crate::explicit_answers::{
  Alternatives, Flag, GlyphMatch, LowerBound, Movement, PatternMatch, Presence, UpperBound,
};
use console_core_computer_concepts::Equality;
use console_core_font_reading::array::FontSlice;
use console_core_never::Never;

use super::{coverage_binary_cached, coverage_index, covered, glyph_class};
use crate::hb::buffer::GlyphInfo;
use crate::hb::ot::{ClassDefInfo, CoverageInfo};
use crate::hb::ot_layout_gsubgpos::OT::hb_ot_apply_context_t;
use crate::hb::ot_layout_gsubgpos::{
  Apply, BinaryCache, ChainContextFormat2Cache, ContextFormat2Cache, SubtableExternalCache,
  SubtableExternalCacheMode, WouldApply, WouldApplyContext, apply_lookup, match_always,
  match_backtrack, match_glyph, match_input, match_lookahead, may_skip_t, skipping_iterator_t,
};
use console_core_font_reading::tables::gsub::ClassDef;
use console_core_font_reading::tables::layout::{
  ChainedClassSequenceRule, ChainedSequenceContextFormat1, ChainedSequenceContextFormat2,
  ChainedSequenceContextFormat3, ChainedSequenceRule, ClassSequenceRule, SequenceContextFormat1,
  SequenceContextFormat2, SequenceContextFormat3, SequenceLookupRecord, SequenceRule,
};
use console_core_font_reading::types::{BigEndian, FixedSize, GlyphId, Offset16};
use console_core_font_reading::{ArrayOfOffsets, FontData, FontRead};

impl WouldApply for SequenceContextFormat1<'_> {
  fn would_apply(&self, ctx: &WouldApplyContext) -> GlyphMatch {
    GlyphMatch::from(
      ({
        let Ok(explicit_value) = coverage_index(
          self.coverage(),
          *match ctx.glyphs.first() {
            Some(element) => element,
            None => return GlyphMatch::Mismatched,
          },
        );
        explicit_value
      })
      .and_then(|index| {
        let Ok(seq_rule_sets) = self.seq_rule_sets();

        let Ok(index_u64) = console_core_number_conversion::wrapped::<_, u64>(index);
        match seq_rule_sets.get(index_u64) {
          Ok(value_) => Some(value_),
          Err(_unreadable_font_data) => None,
        }
        .flatten()
      })
      .is_some_and(|set| {
        ({
          let items = {
            let Ok(array) = set.seq_rules();
            let Ok(items) = array.iter();
            items
          };
          items
        })
        .any(|rule| {
          rule.is_ok_and(|rule_2| {
            let Ok(input) = rule_2.input_sequence();
            let Ok(fixed_index) = console_core_number_conversion::fixed_index(ctx.glyphs.len());

            let Ok(len_count) = console_core_number_conversion::fixed_index(input.len());
            fixed_index == len_count.wrapping_add(1)
              && input.iter().enumerate().all(|(i, value)| {
                let mut info = GlyphInfo {
                  glyph_id: <u32 as ::core::convert::From<
                    ::console_core_font_reading::types::GlyphId,
                  >>::from(*match ctx.glyphs.get({
                    let Ok(i_count) = console_core_number_conversion::fixed_index(i);
                    let Ok(position) =
                      console_core_number_conversion::index(u64::wrapping_add(i_count, 1));
                    position
                  }) {
                    Some(item) => item,
                    None => return false,
                  }),
                  ..GlyphInfo::default()
                };

                matches!(
                  {
                    let Ok(explicit_value) = match_glyph(&mut info, {
                      let Ok(value_3) = ({
                        let Ok(value_2) = value.get();
                        value_2
                      })
                      .to_u32();
                      value_3
                    });
                    explicit_value
                  },
                  GlyphMatch::Matched
                )
              })
          })
        })
      }),
    )
  }
}

impl Apply for SequenceContextFormat1<'_> {
  fn apply_with_external_cache(
    &self,
    ctx: &mut hb_ot_apply_context_t,
    _cache: &crate::hb::ot_layout_gsubgpos::SubtableExternalCache,
  ) -> Result<Option<()>, Never> {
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
        match (match match self.coverage() {
          Ok(value_) => Some(value_),
          Err(_unreadable_font_data) => None,
        } {
          Some(explicit_value) => explicit_value,
          None => return Ok(None),
        })
        .get(glyph)
        {
          Some(explicit_value) => explicit_value,
          None => return Ok(None),
        },
      );
      migrated_value
    };
    let Ok(seq_rule_sets) = self.seq_rule_sets();
    let set = match match match seq_rule_sets.get(index) {
      Ok(value) => Some(value),
      Err(_invalid_rule_data) => None,
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };
    let Ok(seq_rules) = set.seq_rules();

    apply_context_rules(
      ctx,
      &seq_rules,
      |explicit_argument_0, explicit_argument_1| {
        matches!(
          {
            let Ok(explicit_value) = match_glyph(explicit_argument_0, explicit_argument_1);
            explicit_value
          },
          GlyphMatch::Matched
        )
      },
    )
  }
}

impl WouldApply for SequenceContextFormat2<'_> {
  fn would_apply(&self, ctx: &WouldApplyContext) -> GlyphMatch {
    let class_def = match self.class_def() {
      Ok(value) => Some(value),
      Err(_invalid_class_definition) => None,
    };
    let match_fn = &({
      let Ok(explicit_value) = match_class(&class_def);
      explicit_value
    });
    let Ok(class) = glyph_class(
      self.class_def(),
      *match ctx.glyphs.first() {
        Some(element) => element,
        None => return GlyphMatch::Mismatched,
      },
    );
    let Ok(class_seq_rule_sets) = self.class_seq_rule_sets();

    GlyphMatch::from(
      match class_seq_rule_sets.get({
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(class);
        migrated_value
      }) {
        Ok(value) => Some(value),
        Err(_invalid_rule_data) => None,
      }
      .flatten()
      .is_some_and(|set| {
        ({
          let items = {
            let Ok(array) = set.class_seq_rules();
            let Ok(items) = array.iter();
            items
          };
          items
        })
        .any(|rule| {
          rule.is_ok_and(|rule_2| {
            let Ok(input) = rule_2.input_sequence();
            let Ok(fixed_index) = console_core_number_conversion::fixed_index(ctx.glyphs.len());

            fixed_index == {
              let Ok(length) = console_core_number_conversion::fixed_index(input.len());
              length
            }
            .wrapping_add(1)
              && input.iter().enumerate().all(|(i, value)| {
                let mut info = GlyphInfo {
                  glyph_id: <u32 as ::core::convert::From<
                    ::console_core_font_reading::types::GlyphId,
                  >>::from(*match ctx.glyphs.get({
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
                  }),
                  ..GlyphInfo::default()
                };
                match_fn(&mut info, {
                  let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>({
                    let Ok(value_2) = value.get();
                    value_2
                  });
                  migrated_value
                })
              })
          })
        })
      }),
    )
  }
}

impl Apply for SequenceContextFormat2<'_> {
  fn apply_with_external_cache(
    &self,
    ctx: &mut hb_ot_apply_context_t,
    external_cache: &SubtableExternalCache,
  ) -> Result<Option<()>, Never> {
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

    let cache = match context_cache(external_cache) {
      Ok(ContextCache::Simple(value)) => value,
      Ok(ContextCache::Chained(_) | ContextCache::Absent) => return Ok(None),
    };

    let Ok(offset_data) = self.offset_data();
    (match coverage_binary_cached(
      |gid| {
        let Ok(explicit_value) = cache.coverage.index(&offset_data, gid);
        explicit_value
      },
      glyph,
      &cache.coverage_cache,
    ) {
      Ok(Some(explicit_value)) => explicit_value,
      Ok(None) => return Ok(None),
    });
    let input_class = |gid| {
      let Ok(explicit_value) = cache.input.class(&offset_data, gid);
      explicit_value
    };
    let index = {
      let Ok(migrated_value) =
        console_core_number_conversion::wrapped::<_, u64>(input_class(glyph));
      migrated_value
    };
    let Ok(class_seq_rule_sets) = self.class_seq_rule_sets();
    let set = match match match class_seq_rule_sets.get(index) {
      Ok(value) => Some(value),
      Err(_invalid_rule_data) => None,
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };
    let Ok(class_seq_rules) = set.class_seq_rules();

    apply_context_rules(ctx, &class_seq_rules, |info, value| {
      u32::from(input_class({
        let Ok(explicit_value) = info.as_glyph();
        explicit_value
      }))
        == value
    })
  }

  fn apply_cached(
    &self,
    ctx: &mut hb_ot_apply_context_t,
    external_cache: &SubtableExternalCache,
  ) -> Result<Option<()>, Never> {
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

    let cache = match context_cache(external_cache) {
      Ok(ContextCache::Simple(value)) => value,
      Ok(ContextCache::Chained(_) | ContextCache::Absent) => return Ok(None),
    };

    let Ok(offset_data) = self.offset_data();
    (match coverage_binary_cached(
      |gid| {
        let Ok(explicit_value) = cache.coverage.index(&offset_data, gid);
        explicit_value
      },
      glyph,
      &cache.coverage_cache,
    ) {
      Ok(Some(explicit_value)) => explicit_value,
      Ok(None) => return Ok(None),
    });
    let input_class = |gid| {
      let Ok(explicit_value) = cache.input.class(&offset_data, gid);
      explicit_value
    };
    let index = {
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>({
        let Ok(explicit_value) = get_class_cached(
          &input_class,
          match ctx.buffer.info.font_record_mut(ctx.buffer.idx) {
            Ok(element) => element,
            Err(_out_of_bounds) => return Ok(None),
          },
        );
        explicit_value
      });
      migrated_value
    };
    let Ok(class_seq_rule_sets) = self.class_seq_rule_sets();
    let set = match match match class_seq_rule_sets.get(index) {
      Ok(value) => Some(value),
      Err(_invalid_rule_data) => None,
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };
    let Ok(class_seq_rules) = set.class_seq_rules();

    apply_context_rules(ctx, &class_seq_rules, {
      let Ok(explicit_value) = match_class_cached(&input_class);
      explicit_value
    })
  }

  fn cache_cost(&self) -> Result<u32, Never> {
    Ok(
      match self.class_def() {
        Ok(value) => Some(value),
        Err(_invalid_class_definition) => None,
      }
      .map_or(0, |class_def| class_def.cost()),
    )
  }

  fn external_cache_create(
    &self,
    _mode: SubtableExternalCacheMode,
  ) -> Result<SubtableExternalCache, Never> {
    let Ok(data) = self.offset_data();

    Ok(SubtableExternalCache::ContextFormat2Cache(
      ContextFormat2Cache {
        coverage_cache: ({
          let Ok(explicit_value) = BinaryCache::new();
          explicit_value
        }),
        coverage: {
          let Ok(explicit_value) = CoverageInfo::new(&data, {
            let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u16>({
              let Ok(coverage_offset) = self.coverage_offset();
              let Ok(value) = coverage_offset.to_u32();
              value
            });
            migrated_value
          });

          match explicit_value {
            Some(found_value) => found_value,
            None => Default::default(),
          }
        },
        input: {
          let Ok(explicit_value) = ClassDefInfo::new(&data, {
            let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u16>({
              let Ok(class_def_offset) = self.class_def_offset();
              let Ok(value) = class_def_offset.to_u32();
              value
            });
            migrated_value
          });

          match explicit_value {
            Some(found_value) => found_value,
            None => Default::default(),
          }
        },
      },
    ))
  }
}

impl WouldApply for SequenceContextFormat3<'_> {
  fn would_apply(&self, ctx: &WouldApplyContext) -> GlyphMatch {
    let Ok(coverages) = self.coverages();
    let Ok(fixed_index) = console_core_number_conversion::fixed_index(ctx.glyphs.len());

    GlyphMatch::from(
      fixed_index
        == (u64::wrapping_add(
          {
            let Ok(value) = coverages.len();
            value
          },
          1,
        ))
        && ({
          let Ok(value) = coverages.iter();
          value
        })
        .enumerate()
        .all(|(i, coverage)| {
          let glyph = match ctx.glyphs.get(i.wrapping_add(1)) {
            Some(glyph) => *glyph,
            None => return false,
          };
          let Ok(status) = covered(coverage, glyph);

          matches!(status, crate::explicit_answers::Coverage::Covered)
        }),
    )
  }
}

impl Apply for SequenceContextFormat3<'_> {
  fn apply_with_external_cache(
    &self,
    ctx: &mut hb_ot_apply_context_t,
    _cache: &crate::hb::ot_layout_gsubgpos::SubtableExternalCache,
  ) -> Result<Option<()>, Never> {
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
    let Ok(input_coverages) = self.coverages();
    (match (match match input_coverages.get(0) {
      Ok(value_) => Some(value_),
      Err(_unreadable_font_data) => None,
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    })
    .get(glyph)
    {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    });
    let input = |info: &mut GlyphInfo, index: u32| {
      input_coverages
        .get(
          ({
            let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(index);
            migrated_value
          })
          .wrapping_add(1),
        )
        .is_ok_and(|cov| cov.get(info.glyph_id).is_some())
    };
    let mut match_end = 0;

    Ok({
      let Ok(explicit_value) = match_input(
        ctx,
        u16::wrapping_sub(
          {
            let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u16>({
              let Ok(value) = input_coverages.len();
              value
            });
            migrated_value
          },
          1,
        ),
        input,
        &mut match_end,
        None,
      );

      match explicit_value {
        GlyphMatch::Matched => {
          let Ok(()) = ctx
            .buffer
            .unsafe_to_break(Some(ctx.buffer.idx), Some(match_end));
          let Ok(()) = apply_lookup(
            ctx,
            crate::arguments::LookupInput {
              input_len: u64::wrapping_sub(
                {
                  let Ok(value) = input_coverages.len();
                  value
                },
                1,
              ),
              match_end,
            },
            {
              let Ok(explicit_value_3) = self.seq_lookup_records();
              explicit_value_3
            },
          );
          Some(())
        }
        GlyphMatch::Mismatched => {
          let Ok(()) = ctx
            .buffer
            .unsafe_to_concat(Some(ctx.buffer.idx), Some(match_end));
          None
        }
      }
    })
  }
}

impl WouldApply for ChainedSequenceContextFormat1<'_> {
  fn would_apply(&self, ctx: &WouldApplyContext) -> GlyphMatch {
    let first = match ctx.glyphs.first() {
      Some(glyph) => *glyph,
      None => return GlyphMatch::Mismatched,
    };
    let Ok(coverage_location) = coverage_index(self.coverage(), first);
    GlyphMatch::from(
      coverage_location
        .and_then(|index| {
          let Ok(chained_seq_rule_sets) = self.chained_seq_rule_sets();

          let Ok(index_u64) = console_core_number_conversion::wrapped::<_, u64>(index);
          match chained_seq_rule_sets.get(index_u64) {
            Ok(value_) => Some(value_),
            Err(_unreadable_font_data) => None,
          }
          .flatten()
        })
        .is_some_and(|set| {
          ({
            let items = {
              let Ok(array) = set.chained_seq_rules();
              let Ok(items) = array.iter();
              items
            };
            items
          })
          .any(|rule| {
            rule.is_ok_and(|rule_2| {
              let Ok(input) = rule_2.input_sequence();
              (!ctx.zero_context
                || (({
                  let Ok(explicit_value) = rule_2.backtrack_glyph_count();
                  explicit_value
                }) == 0
                  && ({
                    let Ok(explicit_value) = rule_2.lookahead_glyph_count();
                    explicit_value
                  }) == 0))
                && {
                  let Ok(length) = console_core_number_conversion::fixed_index(ctx.glyphs.len());
                  length
                } == {
                  let Ok(length) = console_core_number_conversion::fixed_index(input.len());
                  length
                }
                .wrapping_add(1)
                && input
                  .iter()
                  .zip(ctx.glyphs.iter().skip(1))
                  .all(|(value, id)| {
                    let mut info = GlyphInfo {
                      glyph_id: u32::from(*id),
                      ..GlyphInfo::default()
                    };

                    matches!(
                      {
                        let Ok(explicit_value) = match_glyph(&mut info, {
                          let Ok(value_3) = ({
                            let Ok(value_2) = value.get();
                            value_2
                          })
                          .to_u32();
                          value_3
                        });
                        explicit_value
                      },
                      GlyphMatch::Matched
                    )
                  })
            })
          })
        }),
    )
  }
}

impl Apply for ChainedSequenceContextFormat1<'_> {
  fn apply_with_external_cache(
    &self,
    ctx: &mut hb_ot_apply_context_t,
    _cache: &crate::hb::ot_layout_gsubgpos::SubtableExternalCache,
  ) -> Result<Option<()>, Never> {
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
        match (match match self.coverage() {
          Ok(value_) => Some(value_),
          Err(_unreadable_font_data) => None,
        } {
          Some(explicit_value) => explicit_value,
          None => return Ok(None),
        })
        .get(glyph)
        {
          Some(explicit_value) => explicit_value,
          None => return Ok(None),
        },
      );
      migrated_value
    };
    let Ok(chained_seq_rule_sets) = self.chained_seq_rule_sets();
    let set = match match match chained_seq_rule_sets.get(index) {
      Ok(value) => Some(value),
      Err(_invalid_rule_data) => None,
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };
    let Ok(chained_seq_rules) = set.chained_seq_rules();

    apply_chain_context_rules(
      ctx,
      &chained_seq_rules,
      (
        (|explicit_argument_0, explicit_argument_1| {
          matches!(
            {
              let Ok(explicit_value) = match_glyph(explicit_argument_0, explicit_argument_1);
              explicit_value
            },
            GlyphMatch::Matched
          )
        }),
        (|explicit_argument_0, explicit_argument_1| {
          matches!(
            {
              let Ok(explicit_value) = match_glyph(explicit_argument_0, explicit_argument_1);
              explicit_value
            },
            GlyphMatch::Matched
          )
        }),
        (|explicit_argument_0, explicit_argument_1| {
          matches!(
            {
              let Ok(explicit_value) = match_glyph(explicit_argument_0, explicit_argument_1);
              explicit_value
            },
            GlyphMatch::Matched
          )
        }),
      ),
    )
  }
}

impl WouldApply for ChainedSequenceContextFormat2<'_> {
  fn would_apply(&self, ctx: &WouldApplyContext) -> GlyphMatch {
    let class_def = match self.input_class_def() {
      Ok(value) => Some(value),
      Err(_invalid_class_definition) => None,
    };
    let Ok(match_class_2) = match_class(&class_def);
    let match_fn = &match_class_2;
    let Ok(class) = glyph_class(
      self.input_class_def(),
      *match ctx.glyphs.first() {
        Some(element) => element,
        None => return GlyphMatch::Mismatched,
      },
    );
    let Ok(chained_class_seq_rule_sets) = self.chained_class_seq_rule_sets();

    let Ok(class_u64) = console_core_number_conversion::wrapped::<_, u64>(class);
    GlyphMatch::from(
      match chained_class_seq_rule_sets.get(class_u64) {
        Ok(value) => Some(value),
        Err(_invalid_rule_data) => None,
      }
      .flatten()
      .is_some_and(|set| {
        ({
          let items = {
            let Ok(array) = set.chained_class_seq_rules();
            let Ok(items) = array.iter();
            items
          };
          items
        })
        .any(|rule| {
          rule.is_ok_and(|rule_2| {
            let Ok(input) = rule_2.input_sequence();
            (!ctx.zero_context
              || (({
                let Ok(explicit_value) = rule_2.backtrack_glyph_count();
                explicit_value
              }) == 0
                && ({
                  let Ok(explicit_value) = rule_2.lookahead_glyph_count();
                  explicit_value
                }) == 0))
              && {
                let Ok(length) = console_core_number_conversion::fixed_index(ctx.glyphs.len());
                length
              } == {
                let Ok(length) = console_core_number_conversion::fixed_index(input.len());
                length
              }
              .wrapping_add(1)
              && input.iter().enumerate().all(|(i, value)| {
                let Ok(fixed_index) = console_core_number_conversion::fixed_index(i);
                let mut info = GlyphInfo {
                  glyph_id: <u32 as ::core::convert::From<
                    ::console_core_font_reading::types::GlyphId,
                  >>::from(*match ctx
                    .glyphs
                    .font_record(u64::wrapping_add(fixed_index, 1))
                  {
                    Ok(item) => item,
                    Err(_out_of_bounds) => {
                      return false;
                    }
                  }),
                  ..GlyphInfo::default()
                };
                match_fn(&mut info, {
                  let Ok(value_3) = value.get();
                  let Ok(migrated_value) =
                    console_core_number_conversion::wrapped::<_, u32>(value_3);
                  migrated_value
                })
              })
          })
        })
      }),
    )
  }
}

#[doc = " Value represents glyph class."]
fn match_class<'a>(
  class_def: &'a Option<ClassDef<'a>>,
) -> Result<impl Fn(&mut GlyphInfo, u32) -> bool + 'a, Never> {
  Ok(|&mut info: &mut GlyphInfo, value: u32| {
    class_def.as_ref().is_some_and(|class_def_2| {
      u32::from(class_def_2.get({
        let Ok(explicit_value) = info.as_glyph();
        explicit_value
      }))
        == value
    })
  })
}

fn get_class_cached(
  class_def: &impl Fn(GlyphId) -> u16,
  info: &mut GlyphInfo,
) -> Result<u16, Never> {
  let Ok(mut klass) = console_core_number_conversion::wrapped::<_, u16>(info.layout.syllable);

  match LowerBound::from(klass < 255) {
    LowerBound::Below => return Ok(klass),
    LowerBound::NotBelow => {}
  }

  klass = class_def({
    let Ok(explicit_value) = info.as_glyph();
    explicit_value
  });

  match LowerBound::from(klass < 255) {
    LowerBound::Below => {
      info.layout.syllable = {
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u8>(klass);
        migrated_value
      };
    }
    LowerBound::NotBelow => {}
  }

  Ok(klass)
}

fn match_class_cached<'a>(
  class_def: impl Fn(GlyphId) -> u16 + 'a,
) -> Result<impl Fn(&mut GlyphInfo, u32) -> bool + 'a, Never> {
  Ok(move |info: &mut GlyphInfo, value| {
    u32::from({
      let Ok(explicit_value) = get_class_cached(&class_def, info);
      explicit_value
    }) == value
  })
}

fn get_class_cached1(
  class_def: &impl Fn(GlyphId) -> u16,
  info: &mut GlyphInfo,
) -> Result<u16, Never> {
  let Ok(mut klass) =
    console_core_number_conversion::wrapped::<_, u16>(info.layout.syllable & 0x0F);

  match LowerBound::from(klass < 15) {
    LowerBound::Below => return Ok(klass),
    LowerBound::NotBelow => {}
  }

  klass = class_def({
    let Ok(explicit_value) = info.as_glyph();
    explicit_value
  });

  match LowerBound::from(klass < 15) {
    LowerBound::Below => {
      info.layout.syllable = (info.layout.syllable & 0xF0)
        | ({
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u8>(klass);
          migrated_value
        });
    }
    LowerBound::NotBelow => {}
  }

  Ok(klass)
}

fn match_class_cached1<'a>(
  class_def: impl Fn(GlyphId) -> u16 + 'a,
) -> Result<impl Fn(&mut GlyphInfo, u32) -> bool + 'a, Never> {
  Ok(move |info: &mut GlyphInfo, value| {
    u32::from({
      let Ok(explicit_value) = get_class_cached1(&class_def, info);
      explicit_value
    }) == value
  })
}

fn get_class_cached2(
  class_def: &impl Fn(GlyphId) -> u16,
  info: &mut GlyphInfo,
) -> Result<u16, Never> {
  let mut klass = u16::wrapping_shr(
    {
      let Ok(migrated_value) =
        console_core_number_conversion::wrapped::<_, u16>(info.layout.syllable & 0xF0);
      migrated_value
    },
    4_u32,
  );

  match LowerBound::from(klass < 15) {
    LowerBound::Below => return Ok(klass),
    LowerBound::NotBelow => {}
  }

  klass = class_def({
    let Ok(explicit_value) = info.as_glyph();
    explicit_value
  });

  match LowerBound::from(klass < 15) {
    LowerBound::Below => {
      info.layout.syllable = (info.layout.syllable & 0x0F)
        | u8::wrapping_shl(
          {
            let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u8>(klass);
            migrated_value
          },
          4_u32,
        );
    }
    LowerBound::NotBelow => {}
  }

  Ok(klass)
}

fn match_class_cached2<'a>(
  class_def: impl Fn(GlyphId) -> u16 + 'a,
) -> Result<impl Fn(&mut GlyphInfo, u32) -> bool + 'a, Never> {
  Ok(move |info: &mut GlyphInfo, value| {
    u32::from({
      let Ok(explicit_value) = get_class_cached2(&class_def, info);
      explicit_value
    }) == value
  })
}

impl Apply for ChainedSequenceContextFormat2<'_> {
  fn apply_with_external_cache(
    &self,
    ctx: &mut hb_ot_apply_context_t,
    external_cache: &SubtableExternalCache,
  ) -> Result<Option<()>, Never> {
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

    let cache = match context_cache(external_cache) {
      Ok(ContextCache::Chained(value)) => value,
      Ok(ContextCache::Simple(_) | ContextCache::Absent) => return Ok(None),
    };

    let Ok(offset_data) = self.offset_data();
    (match coverage_binary_cached(
      |gid| {
        let Ok(explicit_value) = cache.coverage.index(&offset_data, gid);
        explicit_value
      },
      glyph,
      &cache.coverage_cache,
    ) {
      Ok(Some(explicit_value)) => explicit_value,
      Ok(None) => return Ok(None),
    });
    let index = {
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>({
        let Ok(explicit_value) = cache.input.class(&offset_data, glyph);
        explicit_value
      });
      migrated_value
    };
    let Ok(chained_class_seq_rule_sets) = self.chained_class_seq_rule_sets();
    let set = match match match chained_class_seq_rule_sets.get(index) {
      Ok(value) => Some(value),
      Err(_invalid_rule_data) => None,
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };
    let Ok(chained_class_seq_rules) = set.chained_class_seq_rules();

    apply_chain_context_rules(
      ctx,
      &chained_class_seq_rules,
      (
        |info, val| {
          u32::from({
            let Ok(explicit_value) = cache.backtrack.class(&offset_data, {
              let Ok(explicit_value) = info.as_glyph();
              explicit_value
            });
            explicit_value
          }) == val
        },
        |info, val| {
          u32::from({
            let Ok(explicit_value) = cache.input.class(&offset_data, {
              let Ok(explicit_value) = info.as_glyph();
              explicit_value
            });
            explicit_value
          }) == val
        },
        |info, val| {
          u32::from({
            let Ok(explicit_value) = cache.lookahead.class(&offset_data, {
              let Ok(explicit_value) = info.as_glyph();
              explicit_value
            });
            explicit_value
          }) == val
        },
      ),
    )
  }

  fn apply_cached(
    &self,
    ctx: &mut hb_ot_apply_context_t,
    external_cache: &SubtableExternalCache,
  ) -> Result<Option<()>, Never> {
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

    let cache = match context_cache(external_cache) {
      Ok(ContextCache::Chained(value)) => value,
      Ok(ContextCache::Simple(_) | ContextCache::Absent) => return Ok(None),
    };

    let Ok(offset_data) = self.offset_data();
    (match coverage_binary_cached(
      |gid| {
        let Ok(explicit_value) = cache.coverage.index(&offset_data, gid);
        explicit_value
      },
      glyph,
      &cache.coverage_cache,
    ) {
      Ok(Some(explicit_value)) => explicit_value,
      Ok(None) => return Ok(None),
    });
    let input_class = |gid| {
      let Ok(explicit_value) = cache.input.class(&offset_data, gid);
      explicit_value
    };
    let lookahead_class = |gid| {
      let Ok(explicit_value) = cache.lookahead.class(&offset_data, gid);
      explicit_value
    };
    let index = {
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>({
        let Ok(explicit_value) = get_class_cached2(
          &input_class,
          match ctx.buffer.info.font_record_mut(ctx.buffer.idx) {
            Ok(element) => element,
            Err(_out_of_bounds) => return Ok(None),
          },
        );
        explicit_value
      });
      migrated_value
    };
    let Ok(chained_class_seq_rule_sets) = self.chained_class_seq_rule_sets();
    let set = match match match chained_class_seq_rule_sets.get(index) {
      Ok(value) => Some(value),
      Err(_invalid_rule_data) => None,
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };
    let Ok(chained_class_seq_rules) = set.chained_class_seq_rules();

    apply_chain_context_rules(
      ctx,
      &chained_class_seq_rules,
      (
        |info, val| {
          u32::from({
            let Ok(explicit_value) = cache.backtrack.class(&offset_data, {
              let Ok(explicit_value) = info.as_glyph();
              explicit_value
            });
            explicit_value
          }) == val
        },
        ({
          let Ok(explicit_value) = match_class_cached2(&input_class);
          explicit_value
        }),
        ({
          let Ok(explicit_value) = match_class_cached1(&lookahead_class);
          explicit_value
        }),
      ),
    )
  }

  fn cache_cost(&self) -> Result<u32, Never> {
    Ok(u32::wrapping_add(
      match self.input_class_def() {
        Ok(value) => Some(value),
        Err(_invalid_class_definition) => None,
      }
      .map_or(0, |class_def| class_def.cost()),
      match self.lookahead_class_def() {
        Ok(value) => Some(value),
        Err(_invalid_class_definition) => None,
      }
      .map_or(0, |class_def| class_def.cost()),
    ))
  }

  fn external_cache_create(
    &self,
    _mode: SubtableExternalCacheMode,
  ) -> Result<SubtableExternalCache, Never> {
    let Ok(data) = self.offset_data();

    Ok(SubtableExternalCache::ChainContextFormat2Cache(
      ChainContextFormat2Cache {
        coverage_cache: ({
          let Ok(explicit_value) = BinaryCache::new();
          explicit_value
        }),
        coverage: {
          let Ok(explicit_value) = CoverageInfo::new(&data, {
            let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u16>({
              let Ok(coverage_offset) = self.coverage_offset();
              let Ok(value) = coverage_offset.to_u32();
              value
            });
            migrated_value
          });

          match explicit_value {
            Some(found_value) => found_value,
            None => Default::default(),
          }
        },
        backtrack: {
          let Ok(explicit_value) = ClassDefInfo::new(&data, {
            let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u16>({
              let Ok(backtrack_class_def_offset) = self.backtrack_class_def_offset();
              let Ok(value) = backtrack_class_def_offset.to_u32();
              value
            });
            migrated_value
          });

          match explicit_value {
            Some(found_value) => found_value,
            None => Default::default(),
          }
        },
        input: {
          let Ok(explicit_value) = ClassDefInfo::new(&data, {
            let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u16>({
              let Ok(input_class_def_offset) = self.input_class_def_offset();
              let Ok(value) = input_class_def_offset.to_u32();
              value
            });
            migrated_value
          });

          match explicit_value {
            Some(found_value) => found_value,
            None => Default::default(),
          }
        },
        lookahead: {
          let Ok(explicit_value) = ClassDefInfo::new(&data, {
            let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u16>({
              let Ok(lookahead_class_def_offset) = self.lookahead_class_def_offset();
              let Ok(value) = lookahead_class_def_offset.to_u32();
              value
            });
            migrated_value
          });

          match explicit_value {
            Some(found_value) => found_value,
            None => Default::default(),
          }
        },
      },
    ))
  }
}

impl WouldApply for ChainedSequenceContextFormat3<'_> {
  fn would_apply(&self, ctx: &WouldApplyContext) -> GlyphMatch {
    let Ok(input_coverages) = self.input_coverages();
    GlyphMatch::from(
      (!ctx.zero_context
        || (({
          let Ok(explicit_value) = self.backtrack_coverage_offsets();
          explicit_value
        })
        .is_empty()
          && ({
            let Ok(explicit_value) = self.lookahead_coverage_offsets();
            explicit_value
          })
          .is_empty()))
        && ({
          let Ok(length) = console_core_number_conversion::fixed_index(ctx.glyphs.len());
          length
        } == ({
          let Ok(value) = input_coverages.len();

          value
        }) && ({
          let Ok(value) = input_coverages.iter();
          value
        })
        .skip(1)
        .enumerate()
        .all(|(i, coverage)| {
          coverage.is_ok_and(|cov| {
            let Ok(fixed_index) = console_core_number_conversion::fixed_index(i);

            cov
              .get(
                *match ctx.glyphs.font_record(u64::wrapping_add(fixed_index, 1)) {
                  Ok(item) => item,
                  Err(_out_of_bounds) => return false,
                },
              )
              .is_some()
          })
        })),
    )
  }
}

impl Apply for ChainedSequenceContextFormat3<'_> {
  fn apply_with_external_cache(
    &self,
    ctx: &mut hb_ot_apply_context_t,
    _cache: &crate::hb::ot_layout_gsubgpos::SubtableExternalCache,
  ) -> Result<Option<()>, Never> {
    let Ok(glyph) = (match ctx.buffer.cur(0) {
      Ok(glyph) => glyph,
      Err(limit) => {
        let Ok(()) = ctx.buffer.record_limit(limit);
        return Ok(None);
      }
    })
    .as_glyph();

    let Ok(input_coverages) = self.input_coverages();
    let first = match input_coverages.get(0) {
      Ok(value) => value,
      Err(_unreadable_font_data) => return Ok(None),
    };

    match crate::explicit_answers::Presence::from(first.get(glyph).is_some()) {
      crate::explicit_answers::Presence::Present => {}
      crate::explicit_answers::Presence::Absent => return Ok(None),
    }

    let Ok(lookahead_coverages) = self.lookahead_coverages();

    let ahead = |info: &mut GlyphInfo, index: u32| {
      let Ok(index_u64_2) = console_core_number_conversion::wrapped::<_, u64>(index);
      lookahead_coverages
        .get(index_u64_2)
        .is_ok_and(|cov| cov.get(info.glyph_id).is_some())
    };

    let input = |info: &mut GlyphInfo, index: u32| {
      let Ok(index_u64_3) = console_core_number_conversion::wrapped::<_, u64>(index);
      input_coverages
        .get(index_u64_3.wrapping_add(1))
        .is_ok_and(|cov| cov.get(info.glyph_id).is_some())
    };

    let mut end_index = ctx.buffer.idx;
    let mut match_end = 0;

    let Ok(input_length) = input_coverages.len();
    let Ok(input_count) = console_core_number_conversion::wrapped::<_, u16>(input_length);
    let Ok(input_match) = match_input(
      ctx,
      input_count.wrapping_sub(1),
      input,
      &mut match_end,
      None,
    );

    match input_match {
      GlyphMatch::Matched => end_index = match_end,
      GlyphMatch::Mismatched => {
        let Ok(()) = ctx
          .buffer
          .unsafe_to_concat(Some(ctx.buffer.idx), Some(end_index));
        return Ok(None);
      }
    }

    let Ok(ahead_length) = lookahead_coverages.len();
    let Ok(ahead_count) = console_core_number_conversion::wrapped::<_, u16>(ahead_length);
    let Ok(after) = match_lookahead(ctx, ahead_count, ahead, match_end, &mut end_index);

    match after {
      GlyphMatch::Matched => {}
      GlyphMatch::Mismatched => {
        let Ok(()) = ctx
          .buffer
          .unsafe_to_concat(Some(ctx.buffer.idx), Some(end_index));
        return Ok(None);
      }
    }

    apply_backtrack_coverage(
      self,
      ctx,
      MatchedSequence {
        match_end,
        end_index,
      },
    )
  }
}

#[doc = " All of a context rule's fields, parsed in a single pass."]
#[doc = ""]
#[doc = " The generated getters re-derive the positions of all preceding fields on"]
#[doc = " every call, so fetching fields individually in the rule-matching loops"]
#[doc = " re-reads the leading counts many times over; this parses the whole rule"]
#[doc = " once instead. Glyph ids and classes are both read as raw u16s."]
#[derive(Clone, Copy, Default)]
struct ParsedRule<'a> {
  backtrack: &'a [BigEndian<u16>],
  input: &'a [BigEndian<u16>],
  lookahead: &'a [BigEndian<u16>],
  records: &'a [SequenceLookupRecord],
}

impl<'a> ParsedRule<'a> {
  #[doc = " Parse a SequenceRule or ClassSequenceRule."]
  #[must_use]
  fn from_rule_data(data: FontData<'a>) -> Result<Option<Self>, Never> {
    let glyph_count: u16 = match match data.read_at(0) {
      Ok(value_) => Some(value_),
      Err(_unreadable_font_data) => None,
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };
    let record_count: u16 = match match data.read_at(2) {
      Ok(value_) => Some(value_),
      Err(_unreadable_font_data) => None,
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };
    let input_end = ({
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(glyph_count);
      migrated_value
    })
    .within_limits_subtract(1)
    .wrapping_mul(u16::RAW_BYTE_LEN)
    .wrapping_add(4);
    let records_end = (::core::num::Wrapping(input_end)
      + ::core::num::Wrapping(
        ({
          let Ok(migrated_value) =
            console_core_number_conversion::wrapped::<_, u64>(record_count);
          migrated_value
        })
        .wrapping_mul(SequenceLookupRecord::RAW_BYTE_LEN),
      ))
    .0;

    Ok(Some(ParsedRule {
      input: (match match data.read_array(4..(input_end)) {
        Ok(value) => Some(value),
        Err(_invalid_rule_data) => None,
      } {
        Some(explicit_value) => explicit_value,
        None => return Ok(None),
      }),
      records: (match match data.read_array((input_end)..(records_end)) {
        Ok(value) => Some(value),
        Err(_invalid_rule_data) => None,
      } {
        Some(explicit_value) => explicit_value,
        None => return Ok(None),
      }),
      ..ParsedRule::default()
    }))
  }

  #[doc = " Parse a ChainedSequenceRule or ChainedClassSequenceRule."]
  #[must_use]
  fn from_chain_rule_data(data: FontData<'a>) -> Result<Option<Self>, Never> {
    let backtrack_count: u16 = match match data.read_at(0) {
      Ok(value_) => Some(value_),
      Err(_unreadable_font_data) => None,
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };
    let backtrack_end = ({
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(backtrack_count);
      migrated_value
    })
    .wrapping_mul(u16::RAW_BYTE_LEN)
    .wrapping_add(2);
    let input_count: u16 = match match data.read_at(backtrack_end) {
      Ok(value) => Some(value),
      Err(_invalid_rule_data) => None,
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };
    let input_end = u64::wrapping_add(backtrack_end, 2).wrapping_add(
      ({
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(input_count);
        migrated_value
      })
      .within_limits_subtract(1)
      .wrapping_mul(u16::RAW_BYTE_LEN),
    );
    let lookahead_count: u16 = match match data.read_at(input_end) {
      Ok(value_) => Some(value_),
      Err(_unreadable_font_data) => None,
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };
    let lookahead_end = u64::wrapping_add(input_end, 2).wrapping_add(
      ({
        let Ok(migrated_value) =
          console_core_number_conversion::wrapped::<_, u64>(lookahead_count);
        migrated_value
      })
      .wrapping_mul(u16::RAW_BYTE_LEN),
    );
    let record_count: u16 = match match data.read_at(lookahead_end) {
      Ok(value) => Some(value),
      Err(_invalid_rule_data) => None,
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };
    let records_end = u64::wrapping_add(lookahead_end, 2).wrapping_add(
      ({
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(record_count);
        migrated_value
      })
      .wrapping_mul(SequenceLookupRecord::RAW_BYTE_LEN),
    );

    Ok(Some(ParsedRule {
      backtrack: (match match data.read_array(2..(backtrack_end)) {
        Ok(value) => Some(value),
        Err(_invalid_rule_data) => None,
      } {
        Some(explicit_value) => explicit_value,
        None => return Ok(None),
      }),
      input: (match match data.read_array((u64::wrapping_add(backtrack_end, 2))..(input_end)) {
        Ok(value) => Some(value),
        Err(_invalid_rule_data) => None,
      } {
        Some(explicit_value) => explicit_value,
        None => return Ok(None),
      }),
      lookahead: (match match data.read_array((u64::wrapping_add(input_end, 2))..(lookahead_end))
      {
        Ok(value) => Some(value),
        Err(_invalid_rule_data) => None,
      } {
        Some(explicit_value) => explicit_value,
        None => return Ok(None),
      }),
      records: (match match data.read_array((u64::wrapping_add(lookahead_end, 2))..(records_end))
      {
        Ok(value) => Some(value),
        Err(_invalid_rule_data) => None,
      } {
        Some(explicit_value) => explicit_value,
        None => return Ok(None),
      }),
    }))
  }

  #[doc = " Match this rule's input sequence and apply its lookup records."]
  #[doc = ""]
  #[doc = " Backtrack/lookahead are not consulted; chain rules go through"]
  #[doc = " [`apply_chain_with_sequences`] instead."]
  fn apply(
    &self,
    ctx: &mut hb_ot_apply_context_t,
    match_func: &impl Fn(&mut GlyphInfo, u32) -> bool,
  ) -> Result<Option<()>, Never> {
    let inputs = self.input;
    let match_func_2 = |info: &mut GlyphInfo, index| match inputs.font_record(index) {
      Ok(record) => {
        let Ok(glyph) = record.get();
        match_func(info, u32::from(glyph))
      }
      Err(_missing_glyph) => false,
    };

    let mut match_end = 0;

    {
      let Ok(explicit_value) = match_input(
        ctx,
        {
          let Ok(fixed_index) = console_core_number_conversion::fixed_index(inputs.len());
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u16>(fixed_index);
          migrated_value
        },
        match_func_2,
        &mut match_end,
        None,
      );

      match explicit_value {
        GlyphMatch::Matched => {
          let Ok(()) = ctx
            .buffer
            .unsafe_to_break(Some(ctx.buffer.idx), Some(match_end));
          ({
            let Ok(fixed_index) = console_core_number_conversion::fixed_index(inputs.len());
            let Ok(explicit_value_3) = apply_lookup(
              ctx,
              crate::arguments::LookupInput {
                input_len: fixed_index,
                match_end,
              },
              self.records,
            );
            explicit_value_3
          });
          return Ok(Some(()));
        }
        GlyphMatch::Mismatched => {}
      }
    }

    Ok(None)
  }
}

trait ContextRule<'a>: FontRead<'a> {
  #[doc = " Parse all of the rule's fields in one pass."]
  fn parse(&self) -> ParsedRule<'a>;

  #[doc = " The first glyph/class of the input sequence, or `None` if the input"]
  #[doc = " sequence is empty."]
  #[doc = ""]
  #[doc = " Much cheaper than a full parse; used by the skip-ahead loops, which"]
  #[doc = " discard most of the rules they visit."]
  fn first_input(&self) -> Option<u16>;
}

#[doc = " `first_input` for SequenceRule/ClassSequenceRule."]
#[doc = ""]
#[doc = " The glyph count is at offset 0 and the input sequence starts at offset 4,"]
#[doc = " after the lookup record count. (The input sequence's first entry covers"]
#[doc = " the *second* glyph of the matched sequence.)"]
#[must_use]
fn plain_rule_first_input(data: &FontData) -> Result<Option<u16>, Never> {
  let glyph_count: u16 = match match data.read_at(0) {
    Ok(value_) => Some(value_),
    Err(_unreadable_font_data) => None,
  } {
    Some(explicit_value) => explicit_value,
    None => return Ok(None),
  };

  match ::core::cmp::Ord::cmp(
    &::core::convert::identity(glyph_count),
    &::core::convert::identity(1),
  ) {
    ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal => return Ok(None),
    ::core::cmp::Ordering::Greater => {}
  }

  Ok(match data.read_at(4) {
    Ok(value_) => Some(value_),
    Err(_unreadable_font_data) => None,
  })
}

#[doc = " `first_input` for ChainedSequenceRule/ChainedClassSequenceRule."]
#[doc = ""]
#[doc = " The input glyph count follows the variable-length backtrack sequence, and"]
#[doc = " the input sequence follows it directly."]
#[must_use]
fn chain_rule_first_input(data: &FontData) -> Result<Option<u16>, Never> {
  let backtrack_count: u16 = match match data.read_at(0) {
    Ok(value_) => Some(value_),
    Err(_unreadable_font_data) => None,
  } {
    Some(explicit_value) => explicit_value,
    None => return Ok(None),
  };
  let count_pos = ({
    let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(backtrack_count);
    migrated_value
  })
  .wrapping_mul(u16::RAW_BYTE_LEN)
  .wrapping_add(2);
  let input_count: u16 = match match data.read_at(count_pos) {
    Ok(value) => Some(value),
    Err(_invalid_rule_data) => None,
  } {
    Some(explicit_value) => explicit_value,
    None => return Ok(None),
  };

  match ::core::cmp::Ord::cmp(
    &::core::convert::identity(input_count),
    &::core::convert::identity(1),
  ) {
    ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal => return Ok(None),
    ::core::cmp::Ordering::Greater => {}
  }

  Ok(match data.read_at(u64::wrapping_add(count_pos, 2)) {
    Ok(value) => Some(value),
    Err(_invalid_rule_data) => None,
  })
}

impl<'a> ContextRule<'a> for SequenceRule<'a> {
  fn parse(&self) -> ParsedRule<'a> {
    {
      let Ok(explicit_value) = ParsedRule::from_rule_data({
        let Ok(value) = self.offset_data();
        value
      });

      match explicit_value {
        Some(found_value) => found_value,
        None => Default::default(),
      }
    }
  }

  fn first_input(&self) -> Option<u16> {
    let Ok(explicit_value) = plain_rule_first_input(
      &({
        let Ok(data) = self.offset_data();
        data
      }),
    );
    explicit_value
  }
}

impl<'a> ContextRule<'a> for ClassSequenceRule<'a> {
  fn parse(&self) -> ParsedRule<'a> {
    {
      let Ok(explicit_value) = ParsedRule::from_rule_data({
        let Ok(value) = self.offset_data();
        value
      });

      match explicit_value {
        Some(found_value) => found_value,
        None => Default::default(),
      }
    }
  }

  fn first_input(&self) -> Option<u16> {
    let Ok(explicit_value) = plain_rule_first_input(
      &({
        let Ok(data) = self.offset_data();
        data
      }),
    );
    explicit_value
  }
}

impl<'a> ContextRule<'a> for ChainedSequenceRule<'a> {
  fn parse(&self) -> ParsedRule<'a> {
    {
      let Ok(explicit_value) = ParsedRule::from_chain_rule_data({
        let Ok(value) = self.offset_data();
        value
      });

      match explicit_value {
        Some(found_value) => found_value,
        None => Default::default(),
      }
    }
  }

  fn first_input(&self) -> Option<u16> {
    let Ok(explicit_value) = chain_rule_first_input(
      &({
        let Ok(data) = self.offset_data();
        data
      }),
    );
    explicit_value
  }
}

impl<'a> ContextRule<'a> for ChainedClassSequenceRule<'a> {
  fn parse(&self) -> ParsedRule<'a> {
    {
      let Ok(explicit_value) = ParsedRule::from_chain_rule_data({
        let Ok(value) = self.offset_data();
        value
      });

      match explicit_value {
        Some(found_value) => found_value,
        None => Default::default(),
      }
    }
  }

  fn first_input(&self) -> Option<u16> {
    let Ok(explicit_value) = chain_rule_first_input(
      &({
        let Ok(data) = self.offset_data();
        data
      }),
    );
    explicit_value
  }
}

fn apply_context_rules<'a, 'b, R: ContextRule<'a>>(
  ctx: &mut hb_ot_apply_context_t,
  rules: &'b ArrayOfOffsets<'a, R, Offset16>,
  match_func: impl Fn(&mut GlyphInfo, u32) -> bool,
) -> Result<Option<()>, Never> {
  let Ok(mut skippy_iter) = skipping_iterator_t::with_match_fn(
    ctx,
    crate::explicit_answers::MatchScope::Context,
    Some(|info: &mut GlyphInfo, index| {
      let Ok(found) = match_always(info, index);

      matches!(found, GlyphMatch::Matched)
    }),
  );
  let Ok(()) = skippy_iter.reset(skippy_iter.buffer.idx);
  let Ok(()) = skippy_iter.set_glyph_data(0);
  let mut unsafe_to = None;
  let unsafe_to1;
  let mut unsafe_to2 = 0;
  let mut second = None;
  let Ok(next) = skippy_iter.next(None);
  let first = match next {
    Movement::Moved => {
      let Ok(g1) = skippy_iter.index();

      match Equality::from(
        ({
          let Ok(explicit_value) =
            skippy_iter.may_skip(match skippy_iter.buffer.info.font_record(g1) {
              Ok(element) => element,
              Err(_out_of_bounds) => return Ok(None),
            });
          explicit_value
        }) == may_skip_t::SKIP_NO,
      ) {
        Equality::Unequal => {
          return try_context_rules(ctx, rules, match_func);
        }
        Equality::Equal => {}
      }

      unsafe_to1 = ({
        let Ok(explicit_value) = skippy_iter.index();
        explicit_value
      })
      .wrapping_add(1);
      g1
    }
    Movement::Stopped => {
      let Ok(rules_items_3) = rules.iter();

      for rule in rules_items_3
        .flat_map(|r| {
          match r {
            Ok(value_) => Some(value_),
            Err(_unreadable_font_data) => None,
          }
          .map(|r_2| r_2.parse())
        })
        .reject(|r| {
          let Ok(fixed_index) = console_core_number_conversion::fixed_index(r.input.len());

          !(fixed_index <= 1)
        })
      {
        let Ok(rule_apply) = rule.apply(ctx, &match_func);

        match Presence::from(rule_apply.is_some()) {
          Presence::Present => {
            return Ok(Some(()));
          }
          Presence::Absent => {}
        }
      }

      return Ok(None);
    }
  };
  let Ok(next_glyph) = skippy_iter.next(None);

  match next_glyph {
    Movement::Stopped => {}
    Movement::Moved => {
      let Ok(g2) = skippy_iter.index();
      second = Some(g2);
      unsafe_to2 = g2.wrapping_add(1);
      let item = match skippy_iter.buffer.info.font_record(g2) {
        Ok(item) => item,
        Err(_out_of_bounds) => return Ok(None),
      };
      let Ok(skip) = skippy_iter.may_skip(item);

      match Equality::from(skip == may_skip_t::SKIP_NO) {
        Equality::Unequal => return try_context_rules(ctx, rules, match_func),
        Equality::Equal => {}
      }
    }
  }

  let rules_iter = ({
    let Ok(value) = rules.iter();
    value
  })
  .flat_map(|r| match r {
    Ok(value_) => Some(value_),
    Err(_unreadable_font_data) => None,
  });
  let mut rejected = None;

  for candidate in rules_iter {
    match Flag::from(rejected.is_some() && candidate.first_input() == rejected) {
      Flag::Set => continue,
      Flag::Clear => rejected = None,
    }

    let rule = candidate.parse();
    let inputs = rule.input;
    let match_func2 = |info: &mut GlyphInfo, index: u32| match inputs.font_record(index) {
      Ok(record) => {
        let Ok(value) = record.get();
        match_func(info, u32::from(value))
      }
      Err(_missing_input) => false,
    };
    let Ok(fixed_index) = console_core_number_conversion::fixed_index(inputs.len());

    match Alternatives::from(
      fixed_index <= 1
        || match_func2(
          match ctx.buffer.info.font_record_mut(first) {
            Ok(element) => element,
            Err(_out_of_bounds) => return Ok(None),
          },
          0,
        ),
    ) {
      Alternatives::Any => {}
      Alternatives::None => {
        match Presence::from(unsafe_to.is_some()) {
          Presence::Absent => {
            unsafe_to = Some(unsafe_to1);
          }
          Presence::Present => {}
        }

        let Ok(first_glyph_value) = match inputs.first() {
          Some(glyph) => glyph.get(),
          None => return Ok(None),
        };

        rejected = Some(first_glyph_value);
        continue;
      }
    }

    match Alternatives::from(
      second.is_none()
        || ({
          let Ok(length) = console_core_number_conversion::fixed_index(inputs.len());
          length
        } <= 2
          || match_func2(
            match ctx.buffer.info.font_record_mut(match second {
              Some(offset) => offset,
              None => return Ok(None),
            }) {
              Ok(element) => element,
              Err(_out_of_bounds) => return Ok(None),
            },
            1,
          )),
    ) {
      Alternatives::Any => {}
      Alternatives::None => {
        unsafe_to = Some(unsafe_to2);
        continue;
      }
    }

    let Ok(rule_apply_2) = rule.apply(ctx, &match_func);

    match Presence::from(rule_apply_2.is_some()) {
      Presence::Absent => continue,
      Presence::Present => {}
    }

    match unsafe_to {
      Some(unsafe_to_2) => {
        let Ok(()) = ctx
          .buffer
          .unsafe_to_concat(Some(ctx.buffer.idx), Some(unsafe_to_2));
      }
      None => {}
    }

    return Ok(Some(()));
  }

  match unsafe_to {
    Some(unsafe_to_3) => {
      let Ok(()) = ctx
        .buffer
        .unsafe_to_concat(Some(ctx.buffer.idx), Some(unsafe_to_3));
    }
    None => {}
  }

  Ok(None)
}

fn apply_chain_with_sequences<
  F1: Fn(&mut GlyphInfo, u32) -> bool,
  F2: Fn(&mut GlyphInfo, u32) -> bool,
  F3: Fn(&mut GlyphInfo, u32) -> bool,
>(
  ctx: &mut hb_ot_apply_context_t,
  rule: &ParsedRule<'_>,
  match_funcs: &(F1, F2, F3),
) -> Result<Option<()>, Never> {
  let input = rule.input;
  let f3 = |info: &mut GlyphInfo, index| match input.font_record(index) {
    Ok(record) => {
      let Ok(glyph) = record.get();
      match_funcs.1(info, u32::from(glyph))
    }
    Err(_missing_glyph) => false,
  };

  let mut end_index = ctx.buffer.idx;
  let mut match_end = 0;

  let input_matches = matches!(
    {
      let Ok(explicit_value) = match_input(
        ctx,
        {
          let Ok(fixed_index) = console_core_number_conversion::fixed_index(input.len());
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u16>(fixed_index);
          migrated_value
        },
        f3,
        &mut match_end,
        None,
      );
      explicit_value
    },
    GlyphMatch::Matched
  );

  match PatternMatch::from(input_matches) {
    PatternMatch::Matched => {
      end_index = match_end;
    }
    PatternMatch::Mismatched => {
      let Ok(()) = ctx
        .buffer
        .unsafe_to_concat(Some(ctx.buffer.idx), Some(end_index));
      return Ok(None);
    }
  }

  let lookahead = rule.lookahead;
  let f2 = |info: &mut GlyphInfo, index| match lookahead.font_record(index) {
    Ok(record) => {
      let Ok(glyph) = record.get();
      match_funcs.2(info, u32::from(glyph))
    }
    Err(_missing_glyph) => false,
  };

  {
    let Ok(explicit_value) = match_lookahead(
      ctx,
      {
        let Ok(fixed_index) = console_core_number_conversion::fixed_index(lookahead.len());
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u16>(fixed_index);
        migrated_value
      },
      f2,
      match_end,
      &mut end_index,
    );

    match explicit_value {
      GlyphMatch::Mismatched => {
        let Ok(()) = ctx
          .buffer
          .unsafe_to_concat(Some(ctx.buffer.idx), Some(end_index));
        return Ok(None);
      }
      GlyphMatch::Matched => {}
    }
  }

  apply_chain_backtrack(
    ctx,
    rule,
    match_funcs,
    MatchedSequence {
      match_end,
      end_index,
    },
  )
}

fn apply_chain_context_rules<
  'a,
  'b,
  R: ContextRule<'a>,
  F1: Fn(&mut GlyphInfo, u32) -> bool,
  F2: Fn(&mut GlyphInfo, u32) -> bool,
  F3: Fn(&mut GlyphInfo, u32) -> bool,
>(
  ctx: &mut hb_ot_apply_context_t,
  rules: &'b ArrayOfOffsets<'a, R, Offset16>,
  match_funcs: (F1, F2, F3),
) -> Result<Option<()>, Never> {
  match crate::explicit_answers::Maximum::from(
    ({
      let Ok(value) = rules.len();
      value
    }) <= 4,
  ) {
    crate::explicit_answers::Maximum::Within => {
      return try_chain_rules(ctx, rules, match_funcs);
    }
    crate::explicit_answers::Maximum::Outside => {}
  }

  let Ok(mut skippy_iter) = skipping_iterator_t::with_match_fn(
    ctx,
    crate::explicit_answers::MatchScope::Context,
    Some(|info: &mut GlyphInfo, index| {
      let Ok(found) = match_always(info, index);

      matches!(found, GlyphMatch::Matched)
    }),
  );
  let Ok(()) = skippy_iter.reset(skippy_iter.buffer.idx);
  let Ok(()) = skippy_iter.set_glyph_data(0);
  let mut unsafe_to = None;
  let unsafe_to1;
  let mut unsafe_to2 = 0;
  let mut second = None;
  let Ok(next) = skippy_iter.next(None);
  let first = match next {
    Movement::Moved => {
      let Ok(g1) = skippy_iter.index();

      match Equality::from(
        ({
          let Ok(explicit_value) =
            skippy_iter.may_skip(match skippy_iter.buffer.info.font_record(g1) {
              Ok(element) => element,
              Err(_out_of_bounds) => return Ok(None),
            });
          explicit_value
        }) == may_skip_t::SKIP_NO,
      ) {
        Equality::Unequal => {
          return try_chain_rules(ctx, rules, match_funcs);
        }
        Equality::Equal => {}
      }

      unsafe_to1 = ({
        let Ok(explicit_value) = skippy_iter.index();
        explicit_value
      })
      .wrapping_add(1);
      g1
    }
    Movement::Stopped => {
      let Ok(rules_items_3) = rules.iter();

      for rule in rules_items_3
        .flat_map(|r| {
          match r {
            Ok(value_) => Some(value_),
            Err(_unreadable_font_data) => None,
          }
          .map(|r_2| r_2.parse())
        })
        .reject(|r| {
          let Ok(fixed_index) = console_core_number_conversion::fixed_index(r.input.len());

          !(fixed_index <= 1) || !r.lookahead.is_empty()
        })
      {
        let Ok(apply_chain_with_sequences_4) =
          apply_chain_with_sequences(ctx, &rule, &match_funcs);

        match Presence::from(apply_chain_with_sequences_4.is_some()) {
          Presence::Present => {
            return Ok(Some(()));
          }
          Presence::Absent => {}
        }
      }

      return Ok(None);
    }
  };
  let Ok(skippy_iter_next) = skippy_iter.next(None);
  let matched = matches!(skippy_iter_next, Movement::Moved);
  let g2 = {
    let Ok(explicit_value) = skippy_iter.index();
    explicit_value
  };

  match PatternMatch::from(matched) {
    PatternMatch::Matched => {
      second = Some(g2);
      unsafe_to2 = ({
        let Ok(explicit_value) = skippy_iter.index();
        explicit_value
      })
      .wrapping_add(1);

      match Equality::from(
        ({
          let Ok(explicit_value) =
            skippy_iter.may_skip(match skippy_iter.buffer.info.font_record(g2) {
              Ok(element) => element,
              Err(_out_of_bounds) => return Ok(None),
            });
          explicit_value
        }) == may_skip_t::SKIP_NO,
      ) {
        Equality::Unequal => {
          return try_chain_rules(ctx, rules, match_funcs);
        }
        Equality::Equal => {}
      }
    }
    PatternMatch::Mismatched => {}
  }

  let rules_iter = ({
    let Ok(value) = rules.iter();
    value
  })
  .flat_map(|r| match r {
    Ok(value_) => Some(value_),
    Err(_unreadable_font_data) => None,
  });
  let mut rejected = None;

  for candidate in rules_iter {
    match Flag::from(rejected.is_some() && candidate.first_input() == rejected) {
      Flag::Set => continue,
      Flag::Clear => rejected = None,
    }

    let rule = candidate.parse();
    let input = rule.input;
    let lookahead = rule.lookahead;
    let match_input = |info: &mut GlyphInfo, index: u64| match input.font_record(index) {
      Ok(record) => {
        let Ok(glyph) = record.get();
        match_funcs.1(info, u32::from(glyph))
      }
      Err(_missing_glyph) => false,
    };
    let match_lookahead = |info: &mut GlyphInfo, index: u64| match lookahead.font_record(index) {
      Ok(record) => {
        let Ok(glyph) = record.get();
        match_funcs.2(info, u32::from(glyph))
      }
      Err(_missing_glyph) => false,
    };
    let Ok(fixed_index) = console_core_number_conversion::fixed_index(input.len());
    let len_p1 = fixed_index.wrapping_add(1);
    let matched_first = match UpperBound::from((len_p1) > 1) {
      UpperBound::Above => match_input(
        match ctx.buffer.info.font_record_mut(first) {
          Ok(element) => element,
          Err(_out_of_bounds) => return Ok(None),
        },
        0,
      ),
      UpperBound::NotAbove => {
        lookahead.is_empty()
          || match_lookahead(
            match ctx.buffer.info.font_record_mut(first) {
              Ok(element) => element,
              Err(_out_of_bounds) => return Ok(None),
            },
            0,
          )
      }
    };

    match PatternMatch::from(matched_first) {
      PatternMatch::Matched => {}
      PatternMatch::Mismatched => {
        match Presence::from(unsafe_to.is_some()) {
          Presence::Absent => {
            unsafe_to = Some(unsafe_to1);
          }
          Presence::Present => {}
        }

        match crate::explicit_answers::UpperBound::from(len_p1 > 1) {
          crate::explicit_answers::UpperBound::Above => {
            rejected = input.first().map(|glyph| {
              let Ok(value) = glyph.get();
              value
            });
          }
          crate::explicit_answers::UpperBound::NotAbove => {}
        }

        continue;
      }
    }

    let matched_second = match second {
      Some(second_2) => match UpperBound::from((len_p1) > 2) {
        UpperBound::Above => match_input(
          match ctx.buffer.info.font_record_mut(second_2) {
            Ok(element) => element,
            Err(_out_of_bounds) => return Ok(None),
          },
          1,
        ),
        UpperBound::NotAbove => {
          let Ok(len_count) = console_core_number_conversion::fixed_index(lookahead.len());
          (len_count <= u64::wrapping_sub(2, len_p1))
            || match_lookahead(
              match ctx.buffer.info.font_record_mut(second_2) {
                Ok(element) => element,
                Err(_out_of_bounds) => return Ok(None),
              },
              u64::wrapping_sub(2, len_p1),
            )
        }
      },
      None => true,
    };

    match PatternMatch::from(matched_second) {
      PatternMatch::Matched => {
        let Ok(apply_chain_with_sequences_6) =
          apply_chain_with_sequences(ctx, &rule, &match_funcs);

        match Presence::from(apply_chain_with_sequences_6.is_some()) {
          Presence::Absent => continue,
          Presence::Present => {}
        }

        match unsafe_to {
          Some(unsafe_to_2) => {
            let Ok(()) = ctx
              .buffer
              .unsafe_to_concat(Some(ctx.buffer.idx), Some(unsafe_to_2));
          }
          None => {}
        }

        return Ok(Some(()));
      }
      PatternMatch::Mismatched => {
        unsafe_to = Some(unsafe_to2);
      }
    }
  }

  match unsafe_to {
    Some(unsafe_to_3) => {
      let Ok(()) = ctx
        .buffer
        .unsafe_to_concat(Some(ctx.buffer.idx), Some(unsafe_to_3));
    }
    None => {}
  }

  Ok(None)
}

enum ContextCache<'a> {
  Simple(&'a ContextFormat2Cache),
  Chained(&'a ChainContextFormat2Cache),
  Absent,
}

fn context_cache(cache: &SubtableExternalCache) -> Result<ContextCache<'_>, Never> {
  Ok(match cache {
    SubtableExternalCache::ContextFormat2Cache(value) => ContextCache::Simple(value),
    SubtableExternalCache::ChainContextFormat2Cache(value) => ContextCache::Chained(value),
    SubtableExternalCache::None
    | SubtableExternalCache::LigatureSubstFormat1Cache(_)
    | SubtableExternalCache::LigatureSubstFormat1SmallCache(_)
    | SubtableExternalCache::PairPosFormat1Cache(_)
    | SubtableExternalCache::PairPosFormat1SmallCache(_)
    | SubtableExternalCache::PairPosFormat2Cache(_)
    | SubtableExternalCache::PairPosFormat2SmallCache(_) => ContextCache::Absent,
  })
}

fn apply_backtrack_coverage(
  table: &ChainedSequenceContextFormat3,
  ctx: &mut hb_ot_apply_context_t,
  span: MatchedSequence,
) -> Result<Option<()>, Never> {
  let MatchedSequence {
    match_end,
    end_index,
  } = span;
  let Ok(input_coverages) = table.input_coverages();
  let Ok(backtrack_coverages) = table.backtrack_coverages();
  let back = |info: &mut GlyphInfo, index: u32| {
    let Ok(index_u64) = console_core_number_conversion::wrapped::<_, u64>(index);
    backtrack_coverages
      .get(index_u64)
      .is_ok_and(|cov| cov.get(info.glyph_id).is_some())
  };
  let mut start_index = ctx.buffer.out_len;

  {
    let Ok(explicit_value) = match_backtrack(
      ctx,
      {
        let Ok(backtrack_coverages_len) = backtrack_coverages.len();
        let Ok(migrated_value) =
          console_core_number_conversion::wrapped::<_, u16>(backtrack_coverages_len);
        migrated_value
      },
      back,
      &mut start_index,
    );

    match explicit_value {
      GlyphMatch::Mismatched => {
        let Ok(()) = ctx
          .buffer
          .unsafe_to_concat_from_outbuffer(Some(start_index), Some(end_index));
        return Ok(None);
      }
      GlyphMatch::Matched => {}
    }
  }

  let Ok(()) = ctx
    .buffer
    .unsafe_to_break_from_outbuffer(Some(start_index), Some(end_index));
  let Ok(()) = apply_lookup(
    ctx,
    crate::arguments::LookupInput {
      input_len: u64::wrapping_sub(
        {
          let Ok(value) = input_coverages.len();
          value
        },
        1,
      ),
      match_end,
    },
    {
      let Ok(explicit_value) = table.seq_lookup_records();
      explicit_value
    },
  );

  Ok(Some(()))
}

struct MatchedSequence {
  match_end: u64,
  end_index: u64,
}

fn try_context_rules<'a, 'b, R: ContextRule<'a>>(
  ctx: &mut hb_ot_apply_context_t,
  rules: &'b ArrayOfOffsets<'a, R, Offset16>,
  match_func: impl Fn(&mut GlyphInfo, u32) -> bool,
) -> Result<Option<()>, Never> {
  try_rules(ctx, rules, |ctx_2, rule| rule.apply(ctx_2, &match_func))
}

fn try_chain_rules<
  'a,
  'b,
  R: ContextRule<'a>,
  F1: Fn(&mut GlyphInfo, u32) -> bool,
  F2: Fn(&mut GlyphInfo, u32) -> bool,
  F3: Fn(&mut GlyphInfo, u32) -> bool,
>(
  ctx: &mut hb_ot_apply_context_t,
  rules: &'b ArrayOfOffsets<'a, R, Offset16>,
  match_funcs: (F1, F2, F3),
) -> Result<Option<()>, Never> {
  try_rules(ctx, rules, |ctx_2, rule| {
    apply_chain_with_sequences(ctx_2, rule, &match_funcs)
  })
}

fn try_rules<'a, R: ContextRule<'a>>(
  ctx: &mut hb_ot_apply_context_t,
  rules: &ArrayOfOffsets<'a, R, Offset16>,
  apply: impl Fn(&mut hb_ot_apply_context_t, &ParsedRule<'a>) -> Result<Option<()>, Never>,
) -> Result<Option<()>, Never> {
  let Ok(items) = rules.iter();

  for item in items {
    let rule = match item {
      Ok(value) => value,
      Err(_unreadable_font_data) => continue,
    };
    let Ok(matched) = apply(ctx, &rule.parse());

    match Presence::from(matched.is_some()) {
      Presence::Present => return Ok(Some(())),
      Presence::Absent => {}
    }
  }

  Ok(None)
}

fn apply_chain_backtrack<
  F1: Fn(&mut GlyphInfo, u32) -> bool,
  F2: Fn(&mut GlyphInfo, u32) -> bool,
  F3: Fn(&mut GlyphInfo, u32) -> bool,
>(
  ctx: &mut hb_ot_apply_context_t,
  rule: &ParsedRule<'_>,
  match_funcs: &(F1, F2, F3),
  span: MatchedSequence,
) -> Result<Option<()>, Never> {
  let MatchedSequence {
    match_end,
    end_index,
  } = span;
  let input = rule.input;
  let mut start_index = ctx.buffer.out_len;

  let backtrack = rule.backtrack;
  let f1 = |info: &mut GlyphInfo, index| match backtrack.font_record(index) {
    Ok(record) => {
      let Ok(glyph) = record.get();
      match_funcs.0(info, u32::from(glyph))
    }
    Err(_missing_glyph) => false,
  };

  {
    let Ok(explicit_value) = match_backtrack(
      ctx,
      {
        let Ok(fixed_index) = console_core_number_conversion::fixed_index(backtrack.len());
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u16>(fixed_index);
        migrated_value
      },
      f1,
      &mut start_index,
    );

    match explicit_value {
      GlyphMatch::Mismatched => {
        let Ok(()) = ctx
          .buffer
          .unsafe_to_concat_from_outbuffer(Some(start_index), Some(end_index));
        return Ok(None);
      }
      GlyphMatch::Matched => {}
    }
  }

  let Ok(()) = ctx
    .buffer
    .unsafe_to_break_from_outbuffer(Some(start_index), Some(end_index));
  ({
    let Ok(fixed_index) = console_core_number_conversion::fixed_index(input.len());
    let Ok(explicit_value) = apply_lookup(
      ctx,
      crate::arguments::LookupInput {
        input_len: fixed_index,
        match_end,
      },
      rule.records,
    );
    explicit_value
  });

  Ok(Some(()))
}
