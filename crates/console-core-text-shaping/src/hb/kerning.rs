use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use crate::explicit_answers::{
  ActionReadiness, Alternatives, LowerBound, Minimum, PatternMatch, Requirements,
};
use console_core_computer_concepts::Equality;
use console_core_font_reading::array::FontSlice;

use super::aat::layout::DELETED_GLYPH;
use alloc::boxed::Box;
use console_core_font_reading::{
  tables::{
    aat,
    kern::{Subtable, Subtable0, Subtable2, Subtable3, SubtableKind},
  },
  types::{GlyphId, GlyphId16},
};

use super::aat::layout_common::{AatApplyContext, ClassCache, START_OF_TEXT};
use super::aat::layout_kerx_table::SimpleKerning;
use super::buffer::*;
use super::face::Scale;
use super::ot_layout::TableIndex;
use super::ot_layout_common::lookup_flags;
use super::ot_layout_gpos_table::attach_type;
use super::ot_layout_gsubgpos::{OT::hb_ot_apply_context_t, skipping_iterator_t};
use super::ot_shape_plan::ShapePlan;
use super::{Shaper, hb_mask_t};
use crate::U32Set;

#[must_use]
pub(crate) fn get_class(
  machine: &aat::StateTable,
  glyph_id: GlyphId,
  cache: Option<&ClassCache>,
) -> Result<u8, console_core_never::Never> {
  let Ok(key) = glyph_id.to_u32();

  match cache {
    Some(entries) => match entries.get(key) {
      Ok(Some(known)) => return console_core_number_conversion::wrapped::<_, u8>(known),
      Ok(None) => {}
    },
    None => {}
  }

  let klass = match machine.class({
    let Ok(value) = GlyphId16::new({
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u16>({
        let Ok(value) = glyph_id.to_u32();
        value
      });
      migrated_value
    });
    value
  }) {
    Ok(value) => value,
    Err(_unclassified_glyph) => aat::class::OUT_OF_BOUNDS,
  };

  match cache {
    Some(entries) => {
      let Ok(()) = entries.set(crate::arguments::CacheMapping {
        key,
        value: u32::from(klass),
      });
    }
    None => {}
  }

  Ok(klass)
}

pub fn hb_ot_layout_kern(
  plan: &ShapePlan,
  face: &Shaper,
  scale: Scale,
  buffer: &mut hb_buffer_t,
) -> Result<Option<()>, console_core_never::Never> {
  let Ok(mut c) = AatApplyContext::new(plan, face, scale, buffer);

  let (kern, subtable_caches) = match c.face.aat_tables.kern.as_ref() {
    Some(explicit_value) => explicit_value,
    None => return Ok(None),
  };

  let mut subtable_idx = 0;

  let mut seen_cross_stream = false;

  for subtable in kern.subtables() {
    let subtable_3 = match subtable {
      Ok(subtable_2) => subtable_2,
      Err(_invalid_subtable) => continue,
    };

    let subtable_cache = subtable_caches.get({
      let Ok(position) = console_core_number_conversion::index(subtable_idx);
      position
    });
    let subtable_cache_3 = match subtable_cache.as_ref() {
      Some(subtable_cache_2) => subtable_cache_2,
      None => break,
    };
    subtable_idx = u64::wrapping_add(subtable_idx, 1);

    match crate::explicit_answers::Flag::from(subtable_3.is_variable()) {
      crate::explicit_answers::Flag::Set => continue,
      crate::explicit_answers::Flag::Clear => {}
    }

    let Ok(is_horizontal) = c.buffer.direction.is_horizontal();

    match Equality::from(
      matches!(
        is_horizontal,
        crate::explicit_answers::Orientation::Horizontal
      ) == subtable_3.is_horizontal(),
    ) {
      Equality::Unequal => continue,
      Equality::Equal => {}
    }

    c.first_set = Some(&subtable_cache_3.first_set);
    c.second_set = Some(&subtable_cache_3.second_set);
    c.machine_class_cache = Some(&subtable_cache_3.class_cache);
    c.start_end_safe_to_break = subtable_cache_3.start_end_safe_to_break;

    let Ok(buffer_intersects_machine) = c.buffer_intersects_machine();

    match buffer_intersects_machine {
      crate::explicit_answers::Overlap::Disjoint => continue,
      crate::explicit_answers::Overlap::Overlapping => {}
    }

    let Ok(is_backward) = c.buffer.direction.is_backward();
    let reverse = matches!(is_backward, crate::explicit_answers::Flow::Backward);
    let is_cross_stream = subtable_3.is_cross_stream();

    match Requirements::from(!seen_cross_stream && is_cross_stream) {
      Requirements::Met => {
        seen_cross_stream = true;

        let Ok(()) = begin_cross_stream(c.buffer);
      }
      Requirements::Unmet => {}
    }

    let kind = match subtable_3.kind() {
      Ok(kind) => kind,
      Err(_unknown_subtable_kind) => continue,
    };

    match Equality::from(reverse == c.buffer_is_reversed) {
      Equality::Unequal => {
        let Ok(()) = c.reverse_buffer();
      }
      Equality::Equal => {}
    }

    match kind {
      SubtableKind::Format0(format0) => {
        match crate::explicit_answers::Flag::from(plan.requested_kerning) {
          crate::explicit_answers::Flag::Set => {
            let Ok(()) = apply_simple_kerning(
              &mut c,
              &format0,
              crate::explicit_answers::KerningAxis::from(is_cross_stream),
            );
          }
          crate::explicit_answers::Flag::Clear => {}
        }
      }
      SubtableKind::Format1(format1) => {
        let Ok(()) = apply_state_machine_kerning(
          &mut c,
          &format1,
          crate::explicit_answers::KerningAxis::from(is_cross_stream),
        );
      }
      SubtableKind::Format2(format2) => {
        match crate::explicit_answers::Flag::from(plan.requested_kerning) {
          crate::explicit_answers::Flag::Set => {
            let Ok(()) = apply_simple_kerning(
              &mut c,
              &format2,
              crate::explicit_answers::KerningAxis::from(is_cross_stream),
            );
          }
          crate::explicit_answers::Flag::Clear => {}
        }
      }
      SubtableKind::Format3(format3) => {
        match crate::explicit_answers::Flag::from(plan.requested_kerning) {
          crate::explicit_answers::Flag::Set => {
            let Ok(()) = apply_simple_kerning(
              &mut c,
              &format3,
              crate::explicit_answers::KerningAxis::from(is_cross_stream),
            );
          }
          crate::explicit_answers::Flag::Clear => {}
        }
      }
    }
  }

  match crate::explicit_answers::Flag::from(c.buffer_is_reversed) {
    crate::explicit_answers::Flag::Set => {
      let Ok(()) = c.reverse_buffer();
    }
    crate::explicit_answers::Flag::Clear => {}
  }

  Ok(Some(()))
}

fn machine_kern<F>(
  face: &Shaper,
  scale: Scale,
  buffer: &mut hb_buffer_t,
  kern_mask: hb_mask_t,
  kerning_axis: crate::explicit_answers::KerningAxis,
  get_kerning: F,
) -> Result<(), ::console_core_never::Never>
where
  F: Fn(u32, u32) -> i32,
{
  let cross_stream = matches!(kerning_axis, crate::explicit_answers::KerningAxis::Across);

  let Ok(()) = buffer.unsafe_to_concat(None, None);
  let Ok(mut ctx) = hb_ot_apply_context_t::new(TableIndex::Positioning, face, scale, buffer);
  let Ok(()) = ctx.set_lookup_mask(kern_mask);
  ctx.lookup_props = u32::from(lookup_flags::IGNORE_MARKS);
  let Ok(()) = ctx.update_matchers();

  let Ok(is_horizontal) = ctx.buffer.direction.is_horizontal();
  let horizontal = matches!(
    is_horizontal,
    crate::explicit_answers::Orientation::Horizontal
  );
  let use_x_scale = horizontal ^ cross_stream;
  let mut i = 0;
  let Ok(mut iter) =
    skipping_iterator_t::new(&mut ctx, crate::explicit_answers::MatchScope::Input);

  {
    let i_steps = i..iter.buffer.len;

    for _i_step in i_steps {
      match Requirements::from(i < iter.buffer.len) {
        Requirements::Met => {}
        Requirements::Unmet => break,
      }

      match Equality::from(
        (match iter.buffer.info.font_record(i) {
          Ok(element) => element,
          Err(_out_of_bounds) => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
        }
        .mask
          & kern_mask)
          == 0,
      ) {
        Equality::Equal => {
          i = u64::wrapping_add(i, 1);
          continue;
        }
        Equality::Unequal => {}
      }

      let Ok(()) = iter.reset_fast(i);

      let mut unsafe_to = 0;

      let Ok(next) = iter.next(Some(&mut unsafe_to));

      match next {
        crate::explicit_answers::Movement::Stopped => {
          i = u64::wrapping_add(i, 1);
          continue;
        }
        crate::explicit_answers::Movement::Moved => {}
      }

      let Ok(j) = iter.index();

      let info = &iter.buffer.info;
      let kern = get_kerning(
        match info.font_record(i) {
          Ok(element) => element,
          Err(_out_of_bounds) => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
        }
        .glyph_id,
        match info.font_record(j) {
          Ok(element) => element,
          Err(_out_of_bounds) => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
        }
        .glyph_id,
      );
      let kern_2 = match crate::explicit_answers::Flag::from(use_x_scale) {
        crate::explicit_answers::Flag::Set => {
          let Ok(explicit_value) = scale.scale_x(kern);
          explicit_value
        }
        crate::explicit_answers::Flag::Clear => {
          let Ok(explicit_value) = scale.scale_y(kern);
          explicit_value
        }
      };

      match adjust_pair(
        iter.buffer,
        i..=j,
        crate::explicit_answers::Orientation::from(horizontal),
        crate::explicit_answers::KerningAxis::from(cross_stream),
        kern_2,
      ) {
        Ok(()) => {}
        Err(limit) => return buffer.record_limit(limit),
      }

      i = j;
    }

    Ok(())
  }
}

fn apply_simple_kerning<T: SimpleKerning>(
  c: &mut AatApplyContext,
  subtable: &T,
  kerning_axis: crate::explicit_answers::KerningAxis,
) -> Result<(), ::console_core_never::Never> {
  let is_cross_stream = matches!(kerning_axis, crate::explicit_answers::KerningAxis::Across);

  let (first_set, second_set) = match (c.first_set, c.second_set) {
    (Some(first), Some(second)) => (first, second),
    (None, _) | (Some(_), None) => return Ok(()),
  };

  let Ok(()) = machine_kern(
    c.face,
    c.scale,
    c.buffer,
    c.plan.kern_mask,
    crate::explicit_answers::KerningAxis::from(is_cross_stream),
    |left, right| match Alternatives::from(
      !({
        let Ok(value) = first_set.contains(left);

        matches!(value, console_core_integer_sets::Presence::Present)
      }) || !({
        let Ok(value) = second_set.contains(right);

        matches!(value, console_core_integer_sets::Presence::Present)
      }),
    ) {
      Alternatives::Any => 0,
      Alternatives::None => match subtable.simple_kerning(
        <::console_core_font_reading::types::GlyphId as ::core::convert::From<u32>>::from(left),
        <::console_core_font_reading::types::GlyphId as ::core::convert::From<u32>>::from(right),
      ) {
        Some(present) => present,
        None => 0,
      },
    },
  );
  Ok(())
}

struct StateMachineDriver {
  stack: [u64; 8],
  depth: u64,
}

pub trait CollectGlyphs {
  #[doc = " For each valid index, read the value of type `T`."]
  #[doc = " Insert the index into `set` unless `reject(value)` is true."]
  fn collect_glyphs_except<F>(&self, _set: &mut U32Set, _num_glyphs: u32, _reject: F)
  where
    F: Fn(u8) -> bool;
}

impl CollectGlyphs for aat::ClassSubtable<'_> {
  fn collect_glyphs_except<F>(&self, set: &mut U32Set, _num_glyphs: u32, reject: F)
  where
    F: Fn(u8) -> bool,
  {
    let first_glyph = {
      let Ok(own_first_glyph) = self.first_glyph();
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(own_first_glyph);
      migrated_value
    };
    let Ok(class_array) = self.class_array();

    for (i, class) in class_array.iter().enumerate() {
      let gid = u32::wrapping_add(first_glyph, {
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(i);
        migrated_value
      });

      match PatternMatch::from(!reject(*class)) {
        PatternMatch::Matched => {
          let Ok(_) = set.insert(gid);
        }
        PatternMatch::Mismatched => {}
      }
    }
  }
}

fn collect_initial_glyphs(
  machine: &aat::StateTable,
  glyphs: &mut U32Set,
  num_glyphs: u32,
) -> Result<(), console_core_never::Never> {
  let mut classes = U32Set::default();

  let class_table = match machine.header.class_table() {
    Ok(value) => Some(value),
    Err(_invalid_class_definition) => None,
  };
  let class_table_3 = match class_table {
    Some(class_table_2) => class_table_2,
    None => return Ok(()),
  };

  let Ok(n_classes) = machine.header.state_size();

  for i in 0..n_classes {
    match machine.entry(START_OF_TEXT, {
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u8>(i);
      migrated_value
    }) {
      Ok(entry) => {
        match Requirements::from(
          entry.new_state == START_OF_TEXT
            && !matches!(
              {
                let Ok(explicit_value) = entry.is_action_initiable();
                explicit_value
              },
              crate::explicit_answers::ActionStart::Possible
            )
            && !matches!(
              {
                let Ok(explicit_value) = entry.is_actionable();
                explicit_value
              },
              ActionReadiness::Ready
            ),
        ) {
          Requirements::Met => continue,
          Requirements::Unmet => {}
        }

        let Ok(_) = classes.insert({
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(i);
          migrated_value
        });
      }
      Err(_invalid_state_entry) => continue,
    }
  }

  let reject = |class: u8| {
    let Ok(value) = classes.contains({
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(class);
      migrated_value
    });

    matches!(value, console_core_integer_sets::Presence::Absent)
  };

  match PatternMatch::from(!reject(aat::class::DELETED_GLYPH)) {
    PatternMatch::Matched => {
      let Ok(_) = glyphs.insert(DELETED_GLYPH);
    }
    PatternMatch::Mismatched => {}
  }

  class_table_3.collect_glyphs_except(glyphs, num_glyphs, reject);

  Ok(())
}

#[must_use]
fn collect_start_end_safe_to_break(
  machine: &aat::StateTable,
) -> Result<u64, console_core_never::Never> {
  let mut result = 0u64;

  for state in 0..64 {
    let bit = match machine.entry(state, aat::class::END_OF_TEXT) {
      Ok(entry) => {
        let Ok(is_actionable) = entry.is_actionable();

        !matches!(is_actionable, ActionReadiness::Ready)
      }
      Err(_invalid_state_entry) => true,
    };

    match crate::explicit_answers::Flag::from(bit) {
      crate::explicit_answers::Flag::Set => {
        result |= u64::wrapping_shl(1, u32::from(state));
      }
      crate::explicit_answers::Flag::Clear => {}
    }
  }

  Ok(result)
}

fn apply_state_machine_kerning(
  c: &mut AatApplyContext,
  subtable: &aat::StateTable,
  kerning_axis: crate::explicit_answers::KerningAxis,
) -> Result<(), ::console_core_never::Never> {
  let is_cross_stream = matches!(kerning_axis, crate::explicit_answers::KerningAxis::Across);

  let mut driver = StateMachineDriver {
    stack: [0; 8],
    depth: 0,
  };

  let mut state = START_OF_TEXT;
  c.buffer.idx = 0;

  {
    let extra = c.buffer.max_ops.max(0).unsigned_abs();
    let step_limit = c
      .buffer
      .len
      .within_limits_add(u64::from(extra))
      .within_limits_add(1);

    for step in 0..=step_limit {
      match Equality::from(step == step_limit) {
        Equality::Equal => {
          return c.buffer.record_limit(crate::BufferLimit::Operations);
        }
        Equality::Unequal => {}
      }

      let class = match LowerBound::from(c.buffer.idx < c.buffer.len) {
        LowerBound::Below => {
          let current = match c.buffer.cur(0) {
            Ok(glyph) => glyph,
            Err(limit) => return c.buffer.record_limit(limit),
          };
          let Ok(gid) = current.as_glyph();
          let Ok(class) = get_class(subtable, gid, c.machine_class_cache);
          class
        }
        LowerBound::NotBelow => aat::class::END_OF_TEXT,
      };

      let entry = match subtable.entry(state, class) {
        Ok(entry) => entry,
        Err(_invalid_state_entry) => break,
      };

      let next_state = entry.new_state;

      let Ok(is_actionable) = entry.is_actionable();
      let Ok(advance) = entry.has_advance();
      let is_safe_to_break = !matches!(is_actionable, ActionReadiness::Ready)
        && (state == START_OF_TEXT
          || (matches!(advance, crate::explicit_answers::Presence::Absent)
            && next_state == START_OF_TEXT)
          || {
            match subtable.entry(START_OF_TEXT, class) {
              Ok(wouldbe_entry) => {
                let Ok(wouldbe_entry_is_actionable) = wouldbe_entry.is_actionable();

                let Ok(would_advance) = wouldbe_entry.has_advance();
                !matches!(wouldbe_entry_is_actionable, ActionReadiness::Ready)
                  && next_state == wouldbe_entry.new_state
                  && advance == would_advance
              }
              Err(_invalid_state_entry) => false,
            }
          })
        && (match LowerBound::from(state < 64) {
          LowerBound::Below => {
            let Ok(state_u32) = console_core_number_conversion::wrapped::<_, u32>(state);
            (c.start_end_safe_to_break & u64::wrapping_shl(1, state_u32)) != 0
          }
          LowerBound::NotBelow => match subtable.entry(state, aat::class::END_OF_TEXT) {
            Ok(end_entry) => {
              let Ok(end_entry_is_actionable) = end_entry.is_actionable();

              !matches!(end_entry_is_actionable, ActionReadiness::Ready)
            }
            Err(_invalid_state_entry) => false,
          },
        });

      match Requirements::from(
        !is_safe_to_break
          && ({
            let Ok(explicit_value) = c.buffer.backtrack_len();
            explicit_value
          }) > 0
          && c.buffer.idx < c.buffer.len,
      ) {
        Requirements::Met => {
          let Ok(()) = c.buffer.unsafe_to_break_from_outbuffer(
            Some(
              ({
                let Ok(explicit_value) = c.buffer.backtrack_len();
                explicit_value
              })
              .wrapping_sub(1),
            ),
            Some(c.buffer.idx.wrapping_add(1)),
          );
        }
        Requirements::Unmet => {}
      }

      let Ok(()) = state_machine_transition(
        c,
        subtable,
        &entry,
        crate::explicit_answers::KerningAxis::from(is_cross_stream),
        &mut driver,
      );

      state = next_state;

      match Minimum::from(c.buffer.idx >= c.buffer.len) {
        Minimum::Reached => break,
        Minimum::NotReached => {}
      }

      c.buffer.max_ops = i32::wrapping_sub(c.buffer.max_ops, 1);

      let Ok(has_advance) = entry.has_advance();

      match Alternatives::from(
        matches!(has_advance, crate::explicit_answers::Presence::Present)
          || c.buffer.max_ops <= 0,
      ) {
        Alternatives::Any => {
          let Ok(()) = c.buffer.next_glyph();
        }
        Alternatives::None => {}
      }
    }

    Ok(())
  }
}

#[inline(always)]
fn state_machine_transition(
  c: &mut AatApplyContext,
  subtable: &aat::StateTable,
  entry: &aat::StateEntry,
  kerning_axis: crate::explicit_answers::KerningAxis,
  driver: &mut StateMachineDriver,
) -> Result<(), console_core_never::Never> {
  let is_cross_stream = matches!(kerning_axis, crate::explicit_answers::KerningAxis::Across);

  let scale = c.scale;
  let Ok(is_horizontal) = c.buffer.direction.is_horizontal();
  let use_x_scale = matches!(
    is_horizontal,
    crate::explicit_answers::Orientation::Horizontal
  ) ^ is_cross_stream;
  let buffer = &mut *c.buffer;
  let kern_mask = c.plan.kern_mask;

  let Ok(has_push) = entry.has_push();

  match has_push {
    crate::explicit_answers::Presence::Present => {
      let Ok(len_count) = console_core_number_conversion::fixed_index(driver.stack.len());

      match LowerBound::from(driver.depth < len_count) {
        LowerBound::Below => {
          *match driver.stack.font_record_mut(driver.depth) {
            Ok(element) => element,
            Err(_out_of_bounds) => return c.buffer.record_limit(crate::BufferLimit::GlyphIndex),
          } = buffer.idx;
          driver.depth = driver.depth.wrapping_add(1);
        }
        LowerBound::NotBelow => {
          driver.depth = 0;
        }
      }
    }
    crate::explicit_answers::Presence::Absent => {}
  }

  let Ok(has_offset) = entry.has_offset();

  match Requirements::from(
    matches!(has_offset, crate::explicit_answers::Presence::Present) && driver.depth != 0,
  ) {
    Requirements::Unmet => return Ok(()),
    Requirements::Met => {}
  }

  let Ok(mut value_offset) = entry.value_offset();
  let mut value = match subtable.read_value::<i16>({
    let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(value_offset);
    migrated_value
  }) {
    Ok(value) => value,
    Err(_invalid_kerning_value) => {
      driver.depth = 0;
      return Ok(());
    }
  };

  let mut last = false;

  let component_steps = 0..driver.depth;

  for _component_step in component_steps {
    match Requirements::from(!last && driver.depth != 0) {
      Requirements::Met => {}
      Requirements::Unmet => break,
    }

    driver.depth = driver.depth.wrapping_sub(1);
    let idx = *match driver.stack.font_record(driver.depth) {
      Ok(element) => element,
      Err(_out_of_bounds) => return c.buffer.record_limit(crate::BufferLimit::GlyphIndex),
    };
    let Ok(mut v) = console_core_number_conversion::wrapped::<_, i32>(value);
    value_offset = value_offset.wrapping_add(2);
    let Ok(value_offset_u64) = console_core_number_conversion::wrapped::<_, u64>(value_offset);
    value = match subtable.read_value::<i16>(value_offset_u64) {
      Ok(value_2) => value_2,
      Err(_invalid_kerning_value) => 0,
    };

    match Minimum::from((idx) >= buffer.len) {
      Minimum::Reached => continue,
      Minimum::NotReached => {}
    }

    last = v & 1 != 0;
    v &= !1;

    let scaled_v = match crate::explicit_answers::Flag::from(use_x_scale) {
      crate::explicit_answers::Flag::Set => {
        let Ok(explicit_value) = scale.scale_x(v);
        explicit_value
      }
      crate::explicit_answers::Flag::Clear => {
        let Ok(explicit_value) = scale.scale_y(v);
        explicit_value
      }
    };

    let glyph_mask = match buffer.info.font_record(idx) {
      Ok(element) => element,
      Err(_out_of_bounds) => return c.buffer.record_limit(crate::BufferLimit::GlyphIndex),
    }
    .mask;
    let pos = match buffer.pos.font_record_mut(idx) {
      Ok(element) => element,
      Err(_out_of_bounds) => return c.buffer.record_limit(crate::BufferLimit::GlyphIndex),
    };

    let Ok(orientation) = buffer.direction.is_horizontal();
    let Ok(attachment) = adjust_state_position(
      pos,
      orientation,
      kerning_axis,
      crate::explicit_answers::Flag::from(glyph_mask & kern_mask != 0),
      KernAdjustment {
        raw: v,
        scaled: scaled_v,
      },
    );

    match attachment {
      crate::explicit_answers::Presence::Present => {
        buffer.scratch_flags |= HB_BUFFER_SCRATCH_FLAG_HAS_GPOS_ATTACHMENT;
      }
      crate::explicit_answers::Presence::Absent => {}
    }
  }

  Ok(())
}

trait KernStateEntryExt {
  fn flags(&self) -> u16;

  #[must_use]
  fn is_action_initiable(
    &self,
  ) -> Result<crate::explicit_answers::ActionStart, console_core_never::Never> {
    Ok(crate::explicit_answers::ActionStart::from(
      self.flags() & 0x8000 != 0,
    ))
  }

  #[must_use]
  fn is_actionable(&self) -> Result<ActionReadiness, console_core_never::Never> {
    Ok(ActionReadiness::from(self.flags() & 0x3FFF != 0))
  }

  #[must_use]
  fn has_offset(&self) -> Result<crate::explicit_answers::Presence, console_core_never::Never> {
    Ok(crate::explicit_answers::Presence::from(
      self.flags() & 0x3FFF != 0,
    ))
  }

  #[must_use]
  fn value_offset(&self) -> Result<u16, console_core_never::Never> {
    Ok(self.flags() & 0x3FFF)
  }

  #[must_use]
  fn has_advance(&self) -> Result<crate::explicit_answers::Presence, console_core_never::Never> {
    Ok(crate::explicit_answers::Presence::from(
      self.flags() & 0x4000 == 0,
    ))
  }

  #[must_use]
  fn has_push(&self) -> Result<crate::explicit_answers::Presence, console_core_never::Never> {
    Ok(crate::explicit_answers::Presence::from(
      self.flags() & 0x8000 != 0,
    ))
  }
}

impl<T> KernStateEntryExt for aat::StateEntry<T> {
  fn flags(&self) -> u16 {
    self.flags
  }
}

impl SimpleKerning for Subtable0<'_> {
  fn simple_kerning(&self, left: GlyphId, right: GlyphId) -> Option<i32> {
    self.kerning(left, right)
  }

  fn collect_glyphs(&self, first_set: &mut U32Set, second_set: &mut U32Set, _num_glyphs: u32) {
    let Ok(pairs) = self.pairs();

    for &pair in pairs {
      let Ok(_) = first_set.insert({
        let Ok(value) = ({
          let Ok(value) = pair.left.get();
          value
        })
        .to_u32();
        value
      });
      let Ok(_) = second_set.insert({
        let Ok(value) = ({
          let Ok(value) = pair.right.get();
          value
        })
        .to_u32();
        value
      });
    }
  }
}

impl SimpleKerning for Subtable2<'_> {
  fn simple_kerning(&self, left: GlyphId, right: GlyphId) -> Option<i32> {
    self.kerning(left, right)
  }

  fn collect_glyphs(&self, first_set: &mut U32Set, second_set: &mut U32Set, _num_glyphs: u32) {
    let left_classes = &self.left_offset_table;
    let right_classes = &self.right_offset_table;

    let first_glyph = {
      let Ok(left_classes_first_glyph) = left_classes.first_glyph();
      let Ok(value) = left_classes_first_glyph.to_u32();
      value
    };
    let last_glyphs = u32::wrapping_add(first_glyph, {
      let Ok(n_glyphs) = left_classes.n_glyphs();
      let Ok(migrated_value) =
        console_core_number_conversion::wrapped::<_, u32>(n_glyphs.within_limits_subtract(1));
      migrated_value
    });
    let Ok(()) = first_set.insert_range((first_glyph)..=last_glyphs);

    let first_glyph_2 = {
      let Ok(right_classes_first_glyph) = right_classes.first_glyph();
      let Ok(value) = right_classes_first_glyph.to_u32();
      value
    };
    let last_glyphs_2 = u32::wrapping_add(first_glyph_2, {
      let Ok(n_glyphs) = right_classes.n_glyphs();
      let Ok(migrated_value) =
        console_core_number_conversion::wrapped::<_, u32>(n_glyphs.within_limits_subtract(1));
      migrated_value
    });
    let Ok(()) = second_set.insert_range((first_glyph_2)..=last_glyphs_2);
  }
}

impl SimpleKerning for Subtable3<'_> {
  fn simple_kerning(&self, left: GlyphId, right: GlyphId) -> Option<i32> {
    self.kerning(left, right)
  }

  fn collect_glyphs(&self, first_set: &mut U32Set, second_set: &mut U32Set, _num_glyphs: u32) {
    let Ok(()) = first_set.insert_range(
      0..=({
        let Ok(glyph_count) = self.glyph_count();
        let Ok(migrated_value) =
          console_core_number_conversion::wrapped::<_, u32>(glyph_count.within_limits_subtract(1));
        migrated_value
      }),
    );
    let Ok(()) = second_set.insert_range(
      0..=({
        let Ok(glyph_count) = self.glyph_count();
        let Ok(migrated_value) =
          console_core_number_conversion::wrapped::<_, u32>(glyph_count.within_limits_subtract(1));
        migrated_value
      }),
    );
  }
}

pub(crate) struct KernSubtableCache {
  start_end_safe_to_break: u64,
  first_set: U32Set,
  second_set: U32Set,
  class_cache: Box<ClassCache>,
}

impl KernSubtableCache {
  #[must_use]
  pub(crate) fn new(
    subtable: &Subtable,
    num_glyphs: u32,
  ) -> Result<Self, console_core_never::Never> {
    let mut start_end_safe_to_break = 0u64;
    let mut first_set = U32Set::default();
    let mut second_set = U32Set::default();

    match subtable.kind() {
      Ok(kind) => match &kind {
        SubtableKind::Format0(format0) => {
          format0.collect_glyphs(&mut first_set, &mut second_set, num_glyphs);
        }
        SubtableKind::Format1(format1) => {
          start_end_safe_to_break = {
            let Ok(explicit_value) = collect_start_end_safe_to_break(format1);
            explicit_value
          };
          let Ok(()) = collect_initial_glyphs(format1, &mut first_set, num_glyphs);
        }
        SubtableKind::Format2(format2) => {
          format2.collect_glyphs(&mut first_set, &mut second_set, num_glyphs);
        }
        SubtableKind::Format3(format3) => {
          format3.collect_glyphs(&mut first_set, &mut second_set, num_glyphs);
        }
      },
      Err(_unknown_subtable_kind) => start_end_safe_to_break = 0,
    }

    Ok(KernSubtableCache {
      start_end_safe_to_break,
      first_set,
      second_set,
      class_cache: Box::new({
        let Ok(explicit_value) = ClassCache::new();
        explicit_value
      }),
    })
  }
}

pub(crate) fn begin_cross_stream(
  buffer: &mut hb_buffer_t,
) -> Result<(), console_core_never::Never> {
  let Ok(flow) = buffer.direction.is_forward();
  let chain = match flow {
    crate::explicit_answers::Flow::Forward => -1,
    crate::explicit_answers::Flow::Backward => 1,
  };

  for pos in &mut buffer.pos {
    let Ok(()) = pos.set_attach_type(attach_type::CURSIVE);
    let Ok(()) = pos.set_attach_chain(chain);
  }

  Ok(())
}

pub(crate) fn adjust_pair(
  buffer: &mut hb_buffer_t,
  pair: core::ops::RangeInclusive<u64>,
  orientation: crate::explicit_answers::Orientation,
  axis: crate::explicit_answers::KerningAxis,
  amount: i32,
) -> Result<(), crate::BufferLimit> {
  use crate::explicit_answers::{KerningAxis, Orientation};

  match amount {
    0 => return Ok(()),
    _ => {}
  }

  let (first, last) = pair.into_inner();
  let positions = &mut buffer.pos;

  match axis {
    KerningAxis::Across => {
      let pos = positions.glyph_record_mut(last)?;

      match orientation {
        Orientation::Horizontal => pos.y_offset = amount,
        Orientation::Vertical => pos.x_offset = amount,
      }

      buffer.scratch_flags |= HB_BUFFER_SCRATCH_FLAG_HAS_GPOS_ATTACHMENT;
    }
    KerningAxis::Along => {
      let leading = amount.wrapping_shr(1);
      let trailing = amount.wrapping_sub(leading);
      let left = positions.glyph_record_mut(first)?;

      match orientation {
        Orientation::Horizontal => left.x_advance = left.x_advance.within_limits_add(leading),
        Orientation::Vertical => left.y_advance = left.y_advance.within_limits_add(leading),
      }

      let right = positions.glyph_record_mut(last)?;

      match orientation {
        Orientation::Horizontal => {
          right.x_advance = right.x_advance.within_limits_add(trailing);
          right.x_offset = right.x_offset.within_limits_add(trailing);
        }
        Orientation::Vertical => {
          right.y_advance = right.y_advance.within_limits_add(trailing);
          right.y_offset = right.y_offset.within_limits_add(trailing);
        }
      }
    }
  }

  let Ok(()) = buffer.unsafe_to_break(Some(first), Some(last.wrapping_add(1)));
  Ok(())
}

pub(crate) struct KernAdjustment {
  pub raw: i32,
  pub scaled: i32,
}

pub(crate) fn adjust_state_position(
  pos: &mut GlyphPosition,
  orientation: crate::explicit_answers::Orientation,
  axis: crate::explicit_answers::KerningAxis,
  enabled: crate::explicit_answers::Flag,
  adjustment: KernAdjustment,
) -> Result<crate::explicit_answers::Presence, console_core_never::Never> {
  use crate::explicit_answers::{Flag, KerningAxis, Orientation, Presence};
  const RESET_CROSS_STREAM: i32 = -0x8000;
  let amount = adjustment.scaled;

  match (axis, enabled) {
    (KerningAxis::Across, _) => {
      match adjustment.raw {
        RESET_CROSS_STREAM => {
          let Ok(()) = pos.set_attach_type(0);
          let Ok(()) = pos.set_attach_chain(0);

          match orientation {
            Orientation::Horizontal => pos.y_offset = 0,
            Orientation::Vertical => pos.x_offset = 0,
          }

          return Ok(Presence::Absent);
        }
        _ => {}
      }

      let Ok(attachment) = pos.attach_type();

      match attachment {
        0 => return Ok(Presence::Absent),
        _ => {}
      }

      match orientation {
        Orientation::Horizontal => pos.y_offset = pos.y_offset.within_limits_add(amount),
        Orientation::Vertical => pos.x_offset = pos.x_offset.within_limits_add(amount),
      }

      Ok(Presence::Present)
    }
    (KerningAxis::Along, Flag::Clear) => Ok(Presence::Absent),
    (KerningAxis::Along, Flag::Set) => {
      match orientation {
        Orientation::Horizontal => {
          pos.x_advance = pos.x_advance.within_limits_add(amount);
          pos.x_offset = pos.x_offset.within_limits_add(amount);
        }
        Orientation::Vertical => match pos.y_offset {
          0 => {
            pos.y_advance = pos.y_advance.within_limits_add(amount);
            pos.y_offset = pos.y_offset.within_limits_add(amount);
          }
          _ => {}
        },
      }

      Ok(Presence::Absent)
    }
  }
}

#[test]
fn negative_kerning_splits_odd_adjustments_between_glyphs() -> Result<(), BufferLimit> {
  use crate::explicit_answers::{KerningAxis, Orientation};
  let Ok(mut buffer) = hb_buffer_t::new();
  buffer.ensure(2)?;
  buffer.len = 2;
  adjust_pair(
    &mut buffer,
    0..=1,
    Orientation::Horizontal,
    KerningAxis::Along,
    -5,
  )?;
  let (first, last) = match buffer.pos.as_slice() {
    [first, last, ..] => (first, last),
    [] | [_] => return Err(BufferLimit::GlyphIndex),
  };
  assert_eq!(
    (first.x_advance, last.x_advance, last.x_offset),
    (-3, -2, -2)
  );
  Ok(())
}

#[test]
fn cross_stream_reset_detaches_the_glyph() -> Result<(), console_core_never::Never> {
  use crate::explicit_answers::{Flag, KerningAxis, Orientation, Presence};
  let mut pos = GlyphPosition::default();
  let Ok(()) = pos.set_attach_type(attach_type::CURSIVE);
  let Ok(()) = pos.set_attach_chain(-1);
  let Ok(added) = adjust_state_position(
    &mut pos,
    Orientation::Vertical,
    KerningAxis::Across,
    Flag::Clear,
    KernAdjustment { raw: 12, scaled: 6 },
  );
  assert_eq!(added, Presence::Present);
  assert_eq!(pos.x_offset, 6);
  let Ok(reset) = adjust_state_position(
    &mut pos,
    Orientation::Vertical,
    KerningAxis::Across,
    Flag::Clear,
    KernAdjustment {
      raw: -0x8000,
      scaled: -0x4000,
    },
  );
  let Ok(chain) = pos.attach_chain();
  let Ok(kind) = pos.attach_type();
  assert_eq!(reset, Presence::Absent);
  assert_eq!((pos.x_offset, chain, kind), (0, 0, 0));
  Ok(())
}
