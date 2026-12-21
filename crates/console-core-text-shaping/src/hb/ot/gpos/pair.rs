use crate::explicit_answers::{Alternatives, Movement, Presence};
use console_core_font_reading::array::FontSlice;
use console_core_never::Never;

use crate::hb::ot::{ClassDefInfo, CoverageInfo, coverage_index, coverage_index_cached};
use crate::hb::ot::{glyph_class, glyph_class_cached};
use crate::hb::ot_layout_gsubgpos::OT::hb_ot_apply_context_t;
use crate::hb::ot_layout_gsubgpos::{
  Apply, PairPosFormat1Cache, PairPosFormat1SmallCache, PairPosFormat2Cache,
  PairPosFormat2SmallCache, SubtableExternalCache, SubtableExternalCacheMode,
  skipping_iterator_t,
};
use alloc::boxed::Box;
use console_core_font_reading::tables::gpos::{PairPosFormat1, PairPosFormat2};

impl Apply for PairPosFormat1<'_> {
  fn apply_with_external_cache(
    &self,
    ctx: &mut hb_ot_apply_context_t,
    external_cache: &SubtableExternalCache,
  ) -> Result<Option<()>, Never> {
    let Ok(first_glyph) = (match ctx.buffer.cur(0) {
      Ok(glyph) => glyph,
      Err(limit) => {
        let Ok(()) = ctx.buffer.record_limit(limit);
        return Ok(None);
      }
    })
    .as_glyph();

    let first_glyph_coverage_index = match external_cache {
      SubtableExternalCache::PairPosFormat1Cache(cache) => {
        let Ok(explicit_value) = coverage_index_cached(
          |gid| {
            let coverage = match self.coverage() {
              Ok(value__) => Some(value__),
              Err(_unreadable_font_data) => None,
            }?;
            coverage.get(gid)
          },
          first_glyph,
          &cache.coverage,
        );

        match explicit_value {
          Some(explicit_value_2) => explicit_value_2,
          None => return Ok(None),
        }
      }
      SubtableExternalCache::PairPosFormat1SmallCache(cache) => {
        let Ok(offset_data_2) = self.offset_data();
        let Ok(explicit_value) = cache.coverage.index(&offset_data_2, first_glyph);

        match explicit_value {
          Some(explicit_value_3) => explicit_value_3,
          None => return Ok(None),
        }
      }
      SubtableExternalCache::None
      | SubtableExternalCache::LigatureSubstFormat1Cache(_)
      | SubtableExternalCache::LigatureSubstFormat1SmallCache(_)
      | SubtableExternalCache::PairPosFormat2Cache(_)
      | SubtableExternalCache::PairPosFormat2SmallCache(_)
      | SubtableExternalCache::ContextFormat2Cache(_)
      | SubtableExternalCache::ChainContextFormat2Cache(_) => {
        let Ok(explicit_value) = coverage_index(self.coverage(), first_glyph);

        match explicit_value {
          Some(explicit_value_4) => explicit_value_4,
          None => return Ok(None),
        }
      }
    };

    let Ok(mut iter) = skipping_iterator_t::new(ctx, crate::explicit_answers::MatchScope::Input);
    let Ok(()) = iter.reset(iter.buffer.idx);

    let mut unsafe_to = 0;

    let Ok(next) = iter.next(Some(&mut unsafe_to));

    match next {
      Movement::Stopped => {
        let Ok(()) = ctx
          .buffer
          .unsafe_to_concat(Some(ctx.buffer.idx), Some(unsafe_to));
        return Ok(None);
      }
      Movement::Moved => {}
    }

    let Ok(second_glyph_index) = iter.index();
    let Ok(second_glyph) = (*match iter.buffer.info.font_record(second_glyph_index) {
      Ok(element) => element,
      Err(_out_of_bounds) => return Ok(None),
    })
    .as_glyph();

    let buf_idx = iter.buf_idx;
    let set_offset = {
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>({
        let Ok(value) = ({
          let Ok(pair_set_offsets) = self.pair_set_offsets();
          let checked_value =
            match pair_set_offsets.font_record(u64::from(first_glyph_coverage_index)) {
              Ok(explicit_value) => explicit_value,
              Err(_out_of_bounds) => return Ok(None),
            };
          let Ok(value) = checked_value.get();
          value
        })
        .to_u32();
        value
      });
      migrated_value
    };
    let Ok(format1) = self.value_format1();
    let format1_len = format1.record_byte_len();
    let Ok(format2) = self.value_format2();
    let record_size =
      u64::wrapping_add(u64::wrapping_add(format1_len, format2.record_byte_len()), 2);
    let Ok(data) = self.offset_data();
    let set_data = {
      let Ok(data_2) = (data).split_off(set_offset);

      match data_2 {
        Some(explicit_value) => explicit_value,
        None => return Ok(None),
      }
    };
    let Ok(pair_count) = console_core_number_conversion::wrapped::<_, u64>(
      match match set_data.read_at::<u16>(0) {
        Ok(value__) => Some(value__),
        Err(_unreadable_font_data) => None,
      } {
        Some(explicit_value) => explicit_value,
        None => return Ok(None),
      },
    );
    let mut hi = pair_count;
    let mut lo = 0;

    let lo_steps = lo..hi;

    for _lo_step in lo_steps {
      match crate::explicit_answers::Requirements::from(lo < hi) {
        crate::explicit_answers::Requirements::Met => {}
        crate::explicit_answers::Requirements::Unmet => break,
      }

      let mid = (::core::num::Wrapping(lo) + ::core::num::Wrapping(hi))
        .0
        .wrapping_div(2);
      let record_offset = mid.wrapping_mul(record_size).wrapping_add(2);
      let glyph_id = match match set_data
        .read_at::<console_core_font_reading::types::GlyphId16>(record_offset)
      {
        Ok(value) => Some(value),
        Err(_invalid_pair_data) => None,
      } {
        Some(explicit_value) => explicit_value,
        None => return Ok(None),
      };

      match crate::explicit_answers::LowerBound::from(glyph_id < second_glyph) {
        crate::explicit_answers::LowerBound::Below => {
          lo = mid.wrapping_add(1);
        }
        crate::explicit_answers::LowerBound::NotBelow => {
          match crate::explicit_answers::UpperBound::from(glyph_id > second_glyph) {
            crate::explicit_answers::UpperBound::Above => {
              hi = mid;
            }
            crate::explicit_answers::UpperBound::NotAbove => {
              return apply_pair_values(
                ctx,
                PairPosition {
                  second: second_glyph_index,
                  index: buf_idx,
                },
                &set_data,
                record_offset.wrapping_add(2),
                PairFormats {
                  first: format1,
                  second: format2,
                },
              );
            }
          }
        }
      }
    }

    Ok(None)
  }

  fn external_cache_create(
    &self,
    mode: SubtableExternalCacheMode,
  ) -> Result<SubtableExternalCache, Never> {
    Ok(match mode {
      SubtableExternalCacheMode::Full => SubtableExternalCache::PairPosFormat1Cache(Box::new({
        let Ok(explicit_value) = PairPosFormat1Cache::new();
        explicit_value
      })),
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
          Some(coverage) => {
            SubtableExternalCache::PairPosFormat1SmallCache(PairPosFormat1SmallCache { coverage })
          }
          None => SubtableExternalCache::None,
        }
      }
    })
  }
}

impl Apply for PairPosFormat2<'_> {
  fn apply_with_external_cache(
    &self,
    ctx: &mut hb_ot_apply_context_t,
    external_cache: &SubtableExternalCache,
  ) -> Result<Option<()>, Never> {
    let Ok(first_glyph) = (match ctx.buffer.cur(0) {
      Ok(glyph) => glyph,
      Err(limit) => {
        let Ok(()) = ctx.buffer.record_limit(limit);
        return Ok(None);
      }
    })
    .as_glyph();

    match external_cache {
      SubtableExternalCache::PairPosFormat2Cache(cache) => {
        let Ok(explicit_value) = coverage_index_cached(
          |gid| {
            let coverage = match self.coverage() {
              Ok(value__) => Some(value__),
              Err(_unreadable_font_data) => None,
            }?;
            coverage.get(gid)
          },
          first_glyph,
          &cache.coverage,
        );

        match explicit_value {
          Some(explicit_value_2) => explicit_value_2,
          None => return Ok(None),
        }
      }
      SubtableExternalCache::PairPosFormat2SmallCache(cache) => {
        let Ok(offset_data_2) = self.offset_data();
        let Ok(explicit_value) = cache.coverage.index(&offset_data_2, first_glyph);

        match explicit_value {
          Some(explicit_value_3) => explicit_value_3,
          None => return Ok(None),
        }
      }
      SubtableExternalCache::None
      | SubtableExternalCache::LigatureSubstFormat1Cache(_)
      | SubtableExternalCache::LigatureSubstFormat1SmallCache(_)
      | SubtableExternalCache::PairPosFormat1Cache(_)
      | SubtableExternalCache::PairPosFormat1SmallCache(_)
      | SubtableExternalCache::ContextFormat2Cache(_)
      | SubtableExternalCache::ChainContextFormat2Cache(_) => {
        let Ok(explicit_value) = coverage_index(self.coverage(), first_glyph);

        match explicit_value {
          Some(explicit_value_4) => explicit_value_4,
          None => return Ok(None),
        }
      }
    };

    let Ok(mut iter) = skipping_iterator_t::new(ctx, crate::explicit_answers::MatchScope::Input);
    let Ok(()) = iter.reset(iter.buffer.idx);

    let mut unsafe_to = 0;

    let Ok(next) = iter.next(Some(&mut unsafe_to));

    match next {
      Movement::Stopped => {
        let Ok(()) = ctx
          .buffer
          .unsafe_to_concat(Some(ctx.buffer.idx), Some(unsafe_to));
        return Ok(None);
      }
      Movement::Moved => {}
    }

    let Ok(second_glyph_index) = iter.index();
    let Ok(second_glyph) = (*match iter.buffer.info.font_record(second_glyph_index) {
      Ok(element) => element,
      Err(_out_of_bounds) => return Ok(None),
    })
    .as_glyph();

    let Ok(data) = self.offset_data();
    let (class1, class2) = match external_cache {
      SubtableExternalCache::PairPosFormat2Cache(cache) => (
        ({
          let Ok(explicit_value) = glyph_class_cached(
            |gid| {
              let Ok(explicit_value) = glyph_class(self.class_def1(), gid);
              explicit_value
            },
            first_glyph,
            &cache.first,
          );
          explicit_value
        }),
        ({
          let Ok(explicit_value) = glyph_class_cached(
            |gid| {
              let Ok(explicit_value) = glyph_class(self.class_def2(), gid);
              explicit_value
            },
            second_glyph,
            &cache.second,
          );
          explicit_value
        }),
      ),
      SubtableExternalCache::PairPosFormat2SmallCache(cache) => (
        ({
          let Ok(explicit_value) = cache.first.class(&data, first_glyph);
          explicit_value
        }),
        ({
          let Ok(explicit_value) = cache.second.class(&data, second_glyph);
          explicit_value
        }),
      ),
      SubtableExternalCache::None
      | SubtableExternalCache::LigatureSubstFormat1Cache(_)
      | SubtableExternalCache::LigatureSubstFormat1SmallCache(_)
      | SubtableExternalCache::PairPosFormat1Cache(_)
      | SubtableExternalCache::PairPosFormat1SmallCache(_)
      | SubtableExternalCache::ContextFormat2Cache(_)
      | SubtableExternalCache::ChainContextFormat2Cache(_) => (
        ({
          let Ok(explicit_value) = glyph_class(self.class_def1(), first_glyph);
          explicit_value
        }),
        ({
          let Ok(explicit_value) = glyph_class(self.class_def2(), second_glyph);
          explicit_value
        }),
      ),
    };
    let buf_idx = iter.buf_idx;
    let Ok(format1) = self.value_format1();
    let format1_len = format1.record_byte_len();
    let Ok(format2) = self.value_format2();
    let record_size = u64::wrapping_add(format1_len, format2.record_byte_len());

    let Ok(class1_u64) = console_core_number_conversion::wrapped::<_, u64>(class1);
    let Ok(class2_u64) = console_core_number_conversion::wrapped::<_, u64>(class2);
    let record_offset = class1_u64
      .wrapping_mul(record_size)
      .wrapping_mul({
        let Ok(class2_count) = self.class2_count();
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(class2_count);
        migrated_value
      })
      .wrapping_add(class2_u64.wrapping_mul(record_size))
      .wrapping_add({
        let Ok(class1_records_byte_range) = self.class1_records_byte_range();

        class1_records_byte_range.start
      });
    apply_pair_values(
      ctx,
      PairPosition {
        second: second_glyph_index,
        index: buf_idx,
      },
      &data,
      record_offset,
      PairFormats {
        first: format1,
        second: format2,
      },
    )
  }

  fn external_cache_create(
    &self,
    mode: SubtableExternalCacheMode,
  ) -> Result<SubtableExternalCache, Never> {
    Ok(match mode {
      SubtableExternalCacheMode::Full => SubtableExternalCache::PairPosFormat2Cache(Box::new({
        let Ok(explicit_value) = PairPosFormat2Cache::new();
        explicit_value
      })),
      SubtableExternalCacheMode::Small => {
        let Ok(data) = self.offset_data();
        let Ok(coverage) = CoverageInfo::new(&data, {
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u16>({
            let Ok(coverage_offset) = self.coverage_offset();
            let Ok(value) = coverage_offset.to_u32();
            value
          });
          migrated_value
        });
        let Ok(class1) = ClassDefInfo::new(&data, {
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u16>({
            let Ok(class_def1_offset) = self.class_def1_offset();
            let Ok(value) = class_def1_offset.to_u32();
            value
          });
          migrated_value
        });
        let Ok(class2) = ClassDefInfo::new(&data, {
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u16>({
            let Ok(class_def2_offset) = self.class_def2_offset();
            let Ok(value) = class_def2_offset.to_u32();
            value
          });
          migrated_value
        });

        match coverage.zip(class1.zip(class2)) {
          Some((coverage_2, (first, second))) => {
            SubtableExternalCache::PairPosFormat2SmallCache(PairPosFormat2SmallCache {
              coverage: coverage_2,
              first,
              second,
            })
          }
          None => SubtableExternalCache::None,
        }
      }
    })
  }
}

struct PairPosition {
  second: u64,
  index: u64,
}

fn finish_pair(
  ctx: &mut hb_ot_apply_context_t,
  PairPosition { second, mut index }: PairPosition,
  adjusted: Alternatives,
  second_record: Presence,
) -> Result<(), Never> {
  let start = Some(ctx.buffer.idx);
  let end = Some(second.wrapping_add(1));

  match adjusted {
    Alternatives::Any => {
      let Ok(()) = ctx.buffer.unsafe_to_break(start, end);
    }
    Alternatives::None => {
      let Ok(()) = ctx.buffer.unsafe_to_concat(start, end);
    }
  }

  match second_record {
    Presence::Present => {
      index = index.wrapping_add(1);
      let Ok(()) = ctx
        .buffer
        .unsafe_to_break(start, Some(index.wrapping_add(1)));
    }
    Presence::Absent => {}
  }

  ctx.buffer.idx = index;
  Ok(())
}

struct PairFormats {
  first: console_core_font_reading::tables::gpos::ValueFormat,
  second: console_core_font_reading::tables::gpos::ValueFormat,
}

fn apply_pair_values(
  ctx: &mut hb_ot_apply_context_t,
  position: PairPosition,
  data: &console_core_font_reading::FontData,
  offset: u64,
  formats: PairFormats,
) -> Result<Option<()>, Never> {
  let Ok(first_empty) = formats.first.is_empty();
  let Ok(second_empty) = formats.second.is_empty();
  let has_second = second_empty != console_core_font_reading::Emptiness::Empty;
  let first = match first_empty {
    console_core_font_reading::Emptiness::Empty => None,
    console_core_font_reading::Emptiness::NonEmpty => {
      let Ok(change) = super::apply_value(
        ctx,
        ctx.buffer.idx,
        data,
        super::ValueOffset(offset),
        formats.first,
      );
      change
    }
  };
  let second = match Presence::from(has_second) {
    Presence::Absent => None,
    Presence::Present => {
      let next = offset.wrapping_add(formats.first.record_byte_len());
      let Ok(change) = super::apply_value(
        ctx,
        position.second,
        data,
        super::ValueOffset(next),
        formats.second,
      );
      change
    }
  };
  let changed =
    first == Some(super::Adjustment::Modified) || second == Some(super::Adjustment::Modified);
  let Ok(()) = finish_pair(
    ctx,
    position,
    Alternatives::from(changed),
    Presence::from(has_second),
  );
  Ok(Some(()))
}
