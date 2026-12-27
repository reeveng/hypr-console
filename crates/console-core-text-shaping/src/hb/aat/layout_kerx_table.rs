use console_core_arithmetic::WithinLimitsAdd;
use crate::explicit_answers::{
  ActionReadiness, Alternatives, Flag, LowerBound, Minimum, Orientation, Requirements,
};
use console_core_computer_concepts::Equality;
use console_core_font_reading::array::FontSlice;

use super::layout::DELETED_GLYPH;
use crate::U32Set;
use crate::hb::aat::layout_common::{
  AatApplyContext, ClassCache, START_OF_TEXT, TypedCollectGlyphs, get_class,
};
use crate::hb::{
  buffer::*,
  ot_layout::TableIndex,
  ot_layout_common::lookup_flags,
  ot_layout_gpos_table::attach_type,
  ot_layout_gsubgpos::{OT::hb_ot_apply_context_t, skipping_iterator_t},
};
use alloc::boxed::Box;
use console_core_font_reading::{
  tables::{
    aat,
    ankr::Ankr,
    kerx::{
      Subtable, Subtable0, Subtable1, Subtable2, Subtable4, Subtable4Actions, Subtable6,
      SubtableKind,
    },
  },
  types::{BigEndian, FixedSize, GlyphId},
};
use core::convert::TryFrom;

pub(crate) fn apply(c: &mut AatApplyContext) -> Result<Option<()>, console_core_never::Never> {
  let Ok(()) = c.buffer.unsafe_to_concat(None, None);

  let Ok(()) = c.setup_buffer_glyph_set();

  let (kerx, subtable_caches) = match c.face.aat_tables.kerx.as_ref() {
    Some(explicit_value) => explicit_value,
    None => return Ok(None),
  };

  let mut subtable_idx = 0;

  let mut seen_cross_stream = false;

  for subtable in {
    let items = {
      let Ok(array) = kerx.subtables();
      let Ok(items) = array.iter();
      items
    };
    items
  } {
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

    match Flag::from(subtable_3.is_variable()) {
      Flag::Set => continue,
      Flag::Clear => {}
    }

    let Ok(is_horizontal) = c.buffer.direction.is_horizontal();

    match Equality::from(
      matches!(is_horizontal, Orientation::Horizontal) == subtable_3.is_horizontal(),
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

    match Requirements::from(!seen_cross_stream && subtable_3.is_cross_stream()) {
      Requirements::Met => {
        seen_cross_stream = true;

        let Ok(()) = crate::hb::kerning::begin_cross_stream(c.buffer);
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

    match &kind {
      SubtableKind::Format0(format0) => {
        match Flag::from(c.plan.requested_kerning) {
          Flag::Clear => continue,
          Flag::Set => {}
        }

        let Ok(()) = apply_simple_kerning(c, &subtable_3, format0);
      }
      SubtableKind::Format1(format1) => {
        let mut driver = Driver1 {
          stack: [0; 8],
          depth: 0,
        };
        let Ok(()) =
          apply_state_machine_kerning(c, &subtable_3, format1, &format1.state_table, &mut driver);
      }
      SubtableKind::Format2(format2) => {
        match Flag::from(c.plan.requested_kerning) {
          Flag::Clear => continue,
          Flag::Set => {}
        }

        let Ok(()) = apply_simple_kerning(c, &subtable_3, format2);
      }
      SubtableKind::Format4(format4) => {
        let mut driver = Driver4 {
          mark: None,
          ankr_table: c.face.aat_tables.ankr.clone(),
        };
        let Ok(()) =
          apply_state_machine_kerning(c, &subtable_3, format4, &format4.state_table, &mut driver);
      }
      SubtableKind::Format6(format6) => {
        match Flag::from(c.plan.requested_kerning) {
          Flag::Clear => continue,
          Flag::Set => {}
        }

        let Ok(()) = apply_simple_kerning(c, &subtable_3, format6);
      }
    }
  }

  match Flag::from(c.buffer_is_reversed) {
    Flag::Set => {
      let Ok(()) = c.reverse_buffer();
    }
    Flag::Clear => {}
  }

  Ok(Some(()))
}

pub trait SimpleKerning {
  fn simple_kerning(&self, left: GlyphId, right: GlyphId) -> Option<i32>;

  fn collect_glyphs(&self, _first_set: &mut U32Set, _second_set: &mut U32Set, _num_glyphs: u32);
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

  fn collect_glyphs(&self, first_set: &mut U32Set, second_set: &mut U32Set, num_glyphs: u32) {
    let left_classes = &self.left_offset_table;
    let right_classes = &self.right_offset_table;

    let Ok(()) = left_classes.collect_glyphs(first_set, num_glyphs);
    let Ok(()) = right_classes.collect_glyphs(second_set, num_glyphs);
  }
}

impl SimpleKerning for Subtable6<'_> {
  fn simple_kerning(&self, left: GlyphId, right: GlyphId) -> Option<i32> {
    self.kerning(left, right)
  }

  fn collect_glyphs(&self, first_set: &mut U32Set, second_set: &mut U32Set, num_glyphs: u32) {
    match &self {
      Self::ShortValues(rows, columns, ..) => {
        let Ok(()) = rows.collect_glyphs(first_set, num_glyphs);
        let Ok(()) = columns.collect_glyphs(second_set, num_glyphs);
      }
      Self::LongValues(rows, columns, ..) => {
        let Ok(()) = rows.collect_glyphs(first_set, num_glyphs);
        let Ok(()) = columns.collect_glyphs(second_set, num_glyphs);
      }
    }
  }
}

fn apply_simple_kerning<T: SimpleKerning>(
  c: &mut AatApplyContext,
  subtable: &Subtable,
  kind: &T,
) -> Result<(), ::console_core_never::Never> {
  let scale = c.scale;
  let Ok(mut ctx) =
    hb_ot_apply_context_t::new(TableIndex::Positioning, c.face, c.scale, c.buffer);
  let Ok(()) = ctx.set_lookup_mask(c.plan.kern_mask);
  ctx.lookup_props = u32::from(lookup_flags::IGNORE_MARKS);
  let Ok(()) = ctx.update_matchers();

  let Ok(is_horizontal) = ctx.buffer.direction.is_horizontal();
  let horizontal = matches!(is_horizontal, Orientation::Horizontal);
  let cross_stream = subtable.is_cross_stream();
  let use_x_scale = horizontal ^ cross_stream;

  let (first_set, second_set) = match (c.first_set, c.second_set) {
    (Some(first), Some(second)) => (first, second),
    (None, _) | (Some(_), None) => return Ok(()),
  };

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
          Err(_out_of_bounds) => return c.buffer.record_limit(crate::BufferLimit::GlyphIndex),
        }
        .mask
          & c.plan.kern_mask)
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
          let Ok(()) = iter.buffer.unsafe_to_concat(Some(i), Some(unsafe_to));
          i = u64::wrapping_add(i, 1);
          continue;
        }
        crate::explicit_answers::Movement::Moved => {}
      }

      let Ok(j) = iter.index();

      let info = &iter.buffer.info;
      let Ok(a) = (*match info.font_record(i) {
        Ok(element) => element,
        Err(_out_of_bounds) => return c.buffer.record_limit(crate::BufferLimit::GlyphIndex),
      })
      .as_glyph();
      let Ok(b) = (*match info.font_record(j) {
        Ok(element) => element,
        Err(_out_of_bounds) => return c.buffer.record_limit(crate::BufferLimit::GlyphIndex),
      })
      .as_glyph();
      let kern = match Alternatives::from(
        !{
          let Ok(a_u32) = a.to_u32();
          let Ok(value) = first_set.contains(a_u32);

          matches!(value, console_core_integer_sets::Presence::Present)
        } || !{
          let Ok(b_u32) = b.to_u32();
          let Ok(value) = second_set.contains(b_u32);

          matches!(value, console_core_integer_sets::Presence::Present)
        },
      ) {
        Alternatives::Any => 0,
        Alternatives::None => match kind.simple_kerning(a, b) {
          Some(present) => present,
          None => 0,
        },
      };
      let kern_2 = match Flag::from(use_x_scale) {
        Flag::Set => {
          let Ok(explicit_value) = scale.scale_x(kern);
          explicit_value
        }
        Flag::Clear => {
          let Ok(explicit_value) = scale.scale_y(kern);
          explicit_value
        }
      };

      match crate::hb::kerning::adjust_pair(
        iter.buffer,
        i..=j,
        Orientation::from(horizontal),
        crate::explicit_answers::KerningAxis::from(cross_stream),
        kern_2,
      ) {
        Ok(()) => {}
        Err(limit) => return c.buffer.record_limit(limit),
      }

      i = j;
    }

    Ok(())
  }
}

pub(crate) trait KerxStateEntryExt {
  fn flags(&self) -> u16;

  fn action_index(&self) -> u16;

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
    Ok(ActionReadiness::from(self.action_index() != 0xFFFF))
  }

  #[must_use]
  fn has_advance(&self) -> Result<crate::explicit_answers::Presence, console_core_never::Never> {
    Ok(crate::explicit_answers::Presence::from(
      self.flags() & 0x4000 == 0,
    ))
  }

  #[must_use]
  fn has_reset(&self) -> Result<crate::explicit_answers::Presence, console_core_never::Never> {
    Ok(crate::explicit_answers::Presence::from(
      self.flags() & 0x2000 != 0,
    ))
  }

  #[must_use]
  fn has_push(&self) -> Result<crate::explicit_answers::Presence, console_core_never::Never> {
    Ok(crate::explicit_answers::Presence::from(
      self.flags() & 0x8000 != 0,
    ))
  }

  #[must_use]
  fn has_mark(&self) -> Result<crate::explicit_answers::Presence, console_core_never::Never> {
    Ok(crate::explicit_answers::Presence::from(
      self.flags() & 0x8000 != 0,
    ))
  }
}

impl KerxStateEntryExt for aat::StateEntry<BigEndian<u16>> {
  fn flags(&self) -> u16 {
    self.flags
  }

  fn action_index(&self) -> u16 {
    let Ok(value) = self.payload.get();
    value
  }
}

fn collect_initial_glyphs<T>(
  machine: &aat::ExtendedStateTable<T>,
  glyphs: &mut U32Set,
  num_glyphs: u32,
) -> Result<(), ::console_core_never::Never>
where
  T: FixedSize + bytemuck::AnyBitPattern,
  aat::StateEntry<T>: KerxStateEntryExt,
{
  let mut classes = U32Set::default();

  let class_table = &machine.class_table;

  for i in 0..machine.n_classes {
    match machine.entry(START_OF_TEXT, {
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u16>(i);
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

  let reject = |class: u16| {
    let Ok(value) = classes.contains({
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(class);
      migrated_value
    });

    matches!(value, console_core_integer_sets::Presence::Absent)
  };

  match crate::explicit_answers::PatternMatch::from(!reject({
    let Ok(migrated_value) =
      console_core_number_conversion::wrapped::<_, u16>(aat::class::DELETED_GLYPH);
    migrated_value
  })) {
    crate::explicit_answers::PatternMatch::Matched => {
      let Ok(_) = glyphs.insert(DELETED_GLYPH);
    }
    crate::explicit_answers::PatternMatch::Mismatched => {}
  }

  class_table.collect_glyphs_except(glyphs, num_glyphs, reject);
  Ok(())
}

#[must_use]
fn collect_start_end_safe_to_break<T>(
  machine: &aat::ExtendedStateTable<T>,
) -> Result<u64, console_core_never::Never>
where
  T: FixedSize + bytemuck::AnyBitPattern,
  aat::StateEntry<T>: KerxStateEntryExt,
{
  let mut result = 0u64;

  for state in 0..64 {
    let bit = match machine.entry(state, {
      let Ok(migrated_value) =
        console_core_number_conversion::wrapped::<_, u16>(aat::class::END_OF_TEXT);
      migrated_value
    }) {
      Ok(entry) => {
        let Ok(is_actionable) = entry.is_actionable();

        !matches!(is_actionable, ActionReadiness::Ready)
      }
      Err(_invalid_state_entry) => true,
    };

    match Flag::from(bit) {
      Flag::Set => {
        result |= u64::wrapping_shl(1, u32::from(state));
      }
      Flag::Clear => {}
    }
  }

  Ok(result)
}

fn apply_state_machine_kerning<T, E, Driver: StateTableDriver<T, E>>(
  c: &mut AatApplyContext,
  subtable: &Subtable,
  kind: &T,
  state_table: &aat::ExtendedStateTable<E>,
  driver: &mut Driver,
) -> Result<(), ::console_core_never::Never>
where
  E: FixedSize + bytemuck::AnyBitPattern,
  aat::StateEntry<E>: KerxStateEntryExt,
{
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
          let Ok(class) = get_class(state_table, gid, c.machine_class_cache);
          class
        }
        LowerBound::NotBelow => u16::from(aat::class::END_OF_TEXT),
      };

      let entry = match state_table.entry(state, class) {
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
            match state_table.entry(START_OF_TEXT, class) {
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
          LowerBound::NotBelow => state_table
            .entry(state, u16::from(aat::class::END_OF_TEXT))
            .is_ok_and(|end_entry| {
              let Ok(action) = end_entry.is_actionable();
              !matches!(action, crate::explicit_answers::ActionReadiness::Ready)
            }),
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

      let _ = driver.transition(
        kind,
        &entry,
        subtable.is_cross_stream(),
        {
          let Ok(explicit_value) = subtable.tuple_count();
          explicit_value
        },
        c,
      );

      state = next_state;

      match Minimum::from(c.buffer.idx >= c.buffer.len) {
        Minimum::Reached => break,
        Minimum::NotReached => {}
      }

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

      c.buffer.max_ops = i32::wrapping_sub(c.buffer.max_ops, 1);
    }

    Ok(())
  }
}

trait StateTableDriver<T, E> {
  fn transition(
    &mut self,
    aat: &T,
    entry: &aat::StateEntry<E>,
    has_cross_stream: bool,
    tuple_count: u32,
    c: &mut AatApplyContext,
  ) -> Option<()>;
}

struct Driver1 {
  stack: [u64; 8],
  depth: u64,
}

impl StateTableDriver<Subtable1<'_>, BigEndian<u16>> for Driver1 {
  #[inline(always)]
  fn transition(
    &mut self,
    aat: &Subtable1,
    entry: &aat::StateEntry<BigEndian<u16>>,
    has_cross_stream: bool,
    tuple_count: u32,
    c: &mut AatApplyContext,
  ) -> Option<()> {
    let Ok(has_reset) = entry.has_reset();

    match has_reset {
      crate::explicit_answers::Presence::Present => {
        self.depth = 0;
      }
      crate::explicit_answers::Presence::Absent => {}
    }

    let Ok(has_push) = entry.has_push();

    match has_push {
      crate::explicit_answers::Presence::Present => {
        let Ok(len_count) = console_core_number_conversion::fixed_index(self.stack.len());

        match LowerBound::from(self.depth < len_count) {
          LowerBound::Below => {
            let Ok(depth_index) = console_core_number_conversion::index(self.depth);
            let stack_slot = self.stack.get_mut(depth_index)?;
            *stack_slot = c.buffer.idx;
            self.depth = self.depth.wrapping_add(1);
          }
          LowerBound::NotBelow => {
            self.depth = 0;
          }
        }
      }
      crate::explicit_answers::Presence::Absent => {}
    }

    let Ok(is_actionable) = entry.is_actionable();

    match Requirements::from(matches!(is_actionable, ActionReadiness::Ready) && self.depth != 0) {
      Requirements::Unmet => return Some(()),
      Requirements::Met => {}
    }

    let tuple_count_2 = match u16::try_from(tuple_count.max(1)) {
      Ok(value_) => Some(value_),
      Err(_outside_integer_range) => None,
    }?;

    let mut action_index = entry.action_index();

    let mut last = false;
    let Ok(is_horizontal) = c.buffer.direction.is_horizontal();
    let use_x_scale = matches!(is_horizontal, Orientation::Horizontal) ^ has_cross_stream;

    let component_steps = 0..self.depth;

    for _component_step in component_steps {
      match Requirements::from(!last && self.depth != 0) {
        Requirements::Met => {}
        Requirements::Unmet => break,
      }

      self.depth = self.depth.wrapping_sub(1);
      let Ok(depth_index_2) = console_core_number_conversion::index(self.depth);
      let checked_value_3 = self.stack.get(depth_index_2)?;
      let idx = *checked_value_3;
      let Ok(mut v) = console_core_number_conversion::wrapped::<_, i32>({
        let checked_value = aat.values.get({
          let Ok(action_index_u64) =
            console_core_number_conversion::wrapped::<_, u64>(action_index);
          let Ok(position) = console_core_number_conversion::index(action_index_u64);
          position
        })?;
        let Ok(value) = checked_value.get();
        value
      });
      let checked_value_2 = action_index.checked_add(tuple_count_2)?;
      action_index = checked_value_2;

      match Minimum::from((idx) >= c.buffer.len) {
        Minimum::Reached => continue,
        Minimum::NotReached => {}
      }

      last = v & 1 != 0;
      v &= !1;

      let scaled_v = match Flag::from(use_x_scale) {
        Flag::Set => {
          let Ok(explicit_value) = c.scale_x(v);
          explicit_value
        }
        Flag::Clear => {
          let Ok(explicit_value) = c.scale_y(v);
          explicit_value
        }
      };

      let Ok(idx_index) = console_core_number_conversion::index(idx);
      let checked_value_4 = c.buffer.info.get(idx_index)?;
      let glyph_mask = checked_value_4.mask;
      let Ok(idx_index_2) = console_core_number_conversion::index(idx);
      let pos = c.buffer.pos.get_mut(idx_index_2)?;

      let Ok(orientation) = c.buffer.direction.is_horizontal();
      let Ok(attachment) = crate::hb::kerning::adjust_state_position(
        pos,
        orientation,
        crate::explicit_answers::KerningAxis::from(has_cross_stream),
        Flag::from(glyph_mask & c.plan.kern_mask != 0),
        crate::hb::kerning::KernAdjustment {
          raw: v,
          scaled: scaled_v,
        },
      );

      match attachment {
        crate::explicit_answers::Presence::Present => {
          c.buffer.scratch_flags |= HB_BUFFER_SCRATCH_FLAG_HAS_GPOS_ATTACHMENT;
        }
        crate::explicit_answers::Presence::Absent => {}
      }
    }

    Some(())
  }
}

struct Driver4<'a> {
  mark: Option<u64>,
  ankr_table: Option<Ankr<'a>>,
}

impl StateTableDriver<Subtable4<'_>, BigEndian<u16>> for Driver4<'_> {
  #[inline(always)]
  fn transition(
    &mut self,
    aat: &Subtable4,
    entry: &aat::StateEntry<BigEndian<u16>>,
    _has_cross_stream: bool,
    _tuple_count: u32,
    c: &mut AatApplyContext,
  ) -> Option<()> {
    let Ok(action) = entry.is_actionable();

    match (self.mark, action, c.buffer.idx < c.buffer.len) {
      (Some(mark_index), ActionReadiness::Ready, true) => {
        match self.apply_anchor(aat, entry, mark_index, c) {
          Ok(()) => {}
          Err(_missing_anchor) => return None,
        }

        let Ok(()) = (match c.buffer.cur_pos_mut() {
          Ok(glyph) => glyph,
          Err(limit) => {
            let Ok(()) = c.buffer.record_limit(limit);
            return None;
          }
        })
        .set_attach_type(attach_type::MARK);
        let idx = c.buffer.idx;
        let mut attach_chain = i16::wrapping_sub(
          {
            let Ok(migrated_value) =
              console_core_number_conversion::wrapped::<_, i16>(mark_index);
            migrated_value
          },
          {
            let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, i16>(idx);
            migrated_value
          },
        );

        match Flag::from(c.buffer_is_reversed) {
          Flag::Set => {
            attach_chain = (attach_chain).wrapping_neg();
          }
          Flag::Clear => {}
        }

        let Ok(()) = (match c.buffer.cur_pos_mut() {
          Ok(glyph) => glyph,
          Err(limit) => {
            let Ok(()) = c.buffer.record_limit(limit);
            return None;
          }
        })
        .set_attach_chain(attach_chain);
        c.buffer.scratch_flags |= HB_BUFFER_SCRATCH_FLAG_HAS_GPOS_ATTACHMENT;
      }
      (None, _, _) | (Some(_), _, false) | (Some(_), ActionReadiness::Blocked, true) => {}
    }

    let Ok(has_mark) = entry.has_mark();

    match has_mark {
      crate::explicit_answers::Presence::Present => {
        self.mark = Some(c.buffer.idx);
      }
      crate::explicit_answers::Presence::Absent => {}
    }

    Some(())
  }
}

pub(crate) struct KerxSubtableCache {
  start_end_safe_to_break: u64,
  first_set: U32Set,
  second_set: U32Set,
  class_cache: Box<ClassCache>,
}

impl KerxSubtableCache {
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
            let Ok(explicit_value) = collect_start_end_safe_to_break(&format1.state_table);
            explicit_value
          };
          let Ok(()) = collect_initial_glyphs(&format1.state_table, &mut first_set, num_glyphs);
        }
        SubtableKind::Format2(format2) => {
          format2.collect_glyphs(&mut first_set, &mut second_set, num_glyphs);
        }
        SubtableKind::Format4(format4) => {
          start_end_safe_to_break = {
            let Ok(explicit_value) = collect_start_end_safe_to_break(&format4.state_table);
            explicit_value
          };
          let Ok(()) = collect_initial_glyphs(&format4.state_table, &mut first_set, num_glyphs);
        }
        SubtableKind::Format6(format6) => {
          format6.collect_glyphs(&mut first_set, &mut second_set, num_glyphs);
        }
      },
      Err(_unknown_subtable_kind) => start_end_safe_to_break = 0,
    }

    Ok(KerxSubtableCache {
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

fn anchor_coordinates(
  table: &Ankr<'_>,
  glyph: GlyphId,
  action: u64,
) -> Result<(i16, i16), console_core_never::Never> {
  let points = match table.anchor_points(glyph) {
    Ok(anchors) => anchors,
    Err(_unreadable_font_data) => return Ok((0, 0)),
  };
  let Ok(index) = console_core_number_conversion::index(action);
  let point = match points.get(index) {
    Some(anchor) => anchor,
    None => return Ok((0, 0)),
  };
  let Ok(x) = point.x();
  let Ok(y) = point.y();
  Ok((x, y))
}

impl Driver4<'_> {
  fn apply_anchor(
    &self,
    aat: &Subtable4,
    entry: &aat::StateEntry<BigEndian<u16>>,
    mark_index: u64,
    c: &mut AatApplyContext,
  ) -> Result<(), console_core_font_reading::ReadError> {
    use console_core_font_reading::ReadError;

    match (self.ankr_table.as_ref(), &aat.actions) {
      (Some(ankr_table), Subtable4Actions::AnchorPoints(ankr_data)) => {
        let Ok(action_index_u64) =
          console_core_number_conversion::wrapped::<_, u64>(entry.action_index());
        let action_idx = action_index_u64.wrapping_mul(2);
        let Ok(mark_action_idx) = console_core_number_conversion::wrapped::<_, u64>({
          let Ok(action_idx_index) = console_core_number_conversion::index(action_idx);
          let checked_value = ankr_data
            .get(action_idx_index)
            .ok_or(ReadError::OutOfBounds)?;
          let Ok(value) = checked_value.get();
          value
        });
        let Ok(curr_action_idx) = console_core_number_conversion::wrapped::<_, u64>({
          let Ok(action_idx_index_2) =
            console_core_number_conversion::index(u64::wrapping_add(action_idx, 1));
          let checked_value_2 = ankr_data
            .get(action_idx_index_2)
            .ok_or(ReadError::OutOfBounds)?;
          let Ok(value) = checked_value_2.get();
          value
        });
        let mark_idx = {
          let Ok(mark) = console_core_number_conversion::index(mark_index);
          let checked_value_7 = c.buffer.info.get(mark).ok_or(ReadError::OutOfBounds)?;
          let Ok(explicit_value) = (*checked_value_7).as_glyph();
          explicit_value
        };
        let Ok(mark_anchor) = anchor_coordinates(ankr_table, mark_idx, mark_action_idx);

        let Ok(curr_idx) = (match c.buffer.cur(0) {
          Ok(glyph) => glyph,
          Err(limit) => {
            let Ok(()) = c.buffer.record_limit(limit);
            return Err(ReadError::OutOfBounds);
          }
        })
        .as_glyph();
        let Ok(curr_anchor) = anchor_coordinates(ankr_table, curr_idx, curr_action_idx);

        let Ok(c_scale_x) = c.scale_x(i32::from(mark_anchor.0));
        let x_offset = i32::wrapping_sub(c_scale_x, {
          let Ok(explicit_value) = c.scale_x(i32::from(curr_anchor.0));
          explicit_value
        });
        let Ok(c_scale_y) = c.scale_y(i32::from(mark_anchor.1));
        let y_offset = i32::wrapping_sub(c_scale_y, {
          let Ok(explicit_value) = c.scale_y(i32::from(curr_anchor.1));
          explicit_value
        });
        let pos = match c.buffer.cur_pos_mut() {
          Ok(glyph) => glyph,
          Err(limit) => {
            let Ok(()) = c.buffer.record_limit(limit);
            return Err(ReadError::OutOfBounds);
          }
        };
        pos.x_offset = x_offset;
        pos.y_offset = y_offset;
      }
      (_, Subtable4Actions::ControlPointCoords(coords)) => {
        let Ok(action_index_u64_2) =
          console_core_number_conversion::wrapped::<_, u64>(entry.action_index());
        let action_idx = action_index_u64_2.wrapping_mul(4);
        let Ok(mark_x) = console_core_number_conversion::wrapped::<_, i32>({
          let Ok(action_idx_index_3) = console_core_number_conversion::index(action_idx);
          let checked_value_3 = coords
            .get(action_idx_index_3)
            .ok_or(ReadError::OutOfBounds)?;
          let Ok(value) = checked_value_3.get();
          value
        });
        let Ok(mark_y) = console_core_number_conversion::wrapped::<_, i32>({
          let Ok(action_idx_index_4) =
            console_core_number_conversion::index(u64::wrapping_add(action_idx, 1));
          let checked_value_4 = coords
            .get(action_idx_index_4)
            .ok_or(ReadError::OutOfBounds)?;
          let Ok(value) = checked_value_4.get();
          value
        });
        let Ok(curr_x) = console_core_number_conversion::wrapped::<_, i32>({
          let Ok(action_idx_index_5) =
            console_core_number_conversion::index(u64::wrapping_add(action_idx, 2));
          let checked_value_5 = coords
            .get(action_idx_index_5)
            .ok_or(ReadError::OutOfBounds)?;
          let Ok(value) = checked_value_5.get();
          value
        });
        let Ok(curr_y) = console_core_number_conversion::wrapped::<_, i32>({
          let Ok(action_idx_index_6) =
            console_core_number_conversion::index(u64::wrapping_add(action_idx, 3));
          let checked_value_6 = coords
            .get(action_idx_index_6)
            .ok_or(ReadError::OutOfBounds)?;
          let Ok(value) = checked_value_6.get();
          value
        });
        let Ok(c_scale_x_2) = c.scale_x(mark_x);
        let x_offset = i32::wrapping_sub(c_scale_x_2, {
          let Ok(explicit_value) = c.scale_x(curr_x);
          explicit_value
        });
        let Ok(c_scale_y_2) = c.scale_y(mark_y);
        let y_offset = i32::wrapping_sub(c_scale_y_2, {
          let Ok(explicit_value) = c.scale_y(curr_y);
          explicit_value
        });
        let pos = match c.buffer.cur_pos_mut() {
          Ok(glyph) => glyph,
          Err(limit) => {
            let Ok(()) = c.buffer.record_limit(limit);
            return Err(ReadError::OutOfBounds);
          }
        };
        pos.x_offset = x_offset;
        pos.y_offset = y_offset;
      }
      _ => {}
    }

    Ok(())
  }
}
