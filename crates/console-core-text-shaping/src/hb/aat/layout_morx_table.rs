use console_core_arithmetic::WithinLimitsAdd;
use crate::explicit_answers::{
  ActionReadiness, ActionStart, AdvancePermission, Alternatives, Flag, LowerBound, Maximum,
  PatternMatch, Requirements, UpdateMode, UpperBound,
};
use crate::hb::buffer::GlyphSlice;
use console_core_computer_concepts::Equality;
use console_core_font_reading::array::FontSlice;

use super::layout::*;
use super::map::{AatMap, AatMapBuilder, RangeFlags};
use crate::U32Set;
use crate::hb::Shaper;
use crate::hb::aat::layout_common::{
  AatApplyContext, ClassCache, START_OF_TEXT, TypedCollectGlyphs, get_class,
};
use crate::hb::buffer::BufferState;
use crate::hb::ot_layout::MAX_CONTEXT_LENGTH;
use console_core_font_reading::tables::aat;
use console_core_font_reading::tables::aat::{ExtendedStateTable, NoPayload, StateEntry};
use console_core_font_reading::tables::morx::{
  ContextualEntryData, ContextualSubtable, InsertionEntryData, LigatureSubtable, Subtable,
  SubtableKind,
};
use console_core_font_reading::types::{BigEndian, FixedSize, GlyphId16};

pub fn compile_flags(
  face: &Shaper,
  builder: &AatMapBuilder,
  map: &mut AatMap,
) -> Result<Option<()>, console_core_never::Never> {
  let has_feature =
    |kind: u16, setting: u16| match &(builder.current_features.binary_search_by(|probe| {
      match Equality::from(probe.kind == kind) {
        Equality::Unequal => probe.kind.cmp(&kind),
        Equality::Equal => probe.setting.cmp(&setting),
      }
    })) {
      Ok(_) => true,
      Err(_insertion_position) => false,
    };

  let checked_value = match face.aat_tables.morx.as_ref() {
    Some(explicit_value) => explicit_value,
    None => return Ok(None),
  };
  let Ok(chains) = checked_value.0.chains();
  let Ok(chain_records) = chains.iter();
  map.chain_flags.truncate(chain_records.count());
  let Ok(records) = chains.iter();

  for (index, chain) in records.enumerate() {
    match Equality::from(index == map.chain_flags.len()) {
      Equality::Equal => map.chain_flags.push(Vec::new()),
      Equality::Unequal => {}
    }

    let chain_flags = match map.chain_flags.get_mut(index) {
      Some(flags) => flags,
      None => return Ok(None),
    };
    let chain_3 = match chain {
      Ok(chain_2) => chain_2,
      Err(_invalid_chain) => continue,
    };
    let Ok(mut flags) = chain_3.default_flags();
    let Ok(features) = chain_3.features();

    'over_feature_2: for feature in features {
      let Ok(feature_type) = feature.feature_type();
      let Ok(feature_settings) = feature.feature_settings();

      let Ok(letter_case) =
        console_core_number_conversion::wrapped::<_, u16>(FEATURE_TYPE_LETTER_CASE);
      let Ok(lower_case) =
        console_core_number_conversion::wrapped::<_, u16>(FEATURE_TYPE_LOWER_CASE);
      let selected = has_feature(feature_type, feature_settings)
        || (feature_type == letter_case
          && feature_settings == u16::from(FEATURE_SELECTOR_SMALL_CAPS)
          && has_feature(
            lower_case,
            u16::from(FEATURE_SELECTOR_LOWER_CASE_SMALL_CAPS),
          ));

      match Requirements::from(selected) {
        Requirements::Met => {}
        Requirements::Unmet => continue 'over_feature_2,
      }

      let Ok(disable) = feature.disable_flags();
      let Ok(enable) = feature.enable_flags();
      flags &= disable;
      flags |= enable;
    }

    chain_flags.push(RangeFlags {
      flags,
      cluster_first: ({
        let Ok(migrated_value) =
          console_core_number_conversion::wrapped::<_, u32>(builder.range_first);
        migrated_value
      }),
      cluster_last: ({
        let Ok(migrated_value) =
          console_core_number_conversion::wrapped::<_, u32>(builder.range_last);
        migrated_value
      }),
    });
  }

  Ok(Some(()))
}

pub fn apply<'a>(
  c: &mut AatApplyContext<'a>,
  map: &'a AatMap,
) -> Result<Option<()>, console_core_never::Never> {
  let Ok(()) = c.buffer.unsafe_to_concat(None, None);

  let Ok(()) = c.setup_buffer_glyph_set();

  let (morx, subtable_caches) = match c.face.aat_tables.morx.as_ref() {
    Some(explicit_value) => explicit_value,
    None => return Ok(None),
  };

  let Ok(chains) = morx.chains();

  let mut subtable_idx = 0;

  'outer: for (chain, chain_flags) in ({
    let Ok(value) = chains.iter();
    value
  })
  .zip(map.chain_flags.iter())
  {
    let chain_3 = match chain {
      Ok(chain_2) => chain_2,
      Err(_invalid_chain) => continue,
    };
    c.range_flags = Some(chain_flags.as_slice());

    'over_subtable_2: for subtable in {
      let items = {
        let Ok(array) = chain_3.subtables();
        let Ok(items) = array.iter();
        items
      };
      items
    } {
      let subtable_3 = match subtable {
        Ok(subtable_2) => subtable_2,
        Err(_invalid_subtable) => continue 'over_subtable_2,
      };

      let Ok(subtable_idx_index) = console_core_number_conversion::index(subtable_idx);
      let subtable_cache = subtable_caches.get(subtable_idx_index);
      let subtable_cache_3 = match subtable_cache.as_ref() {
        Some(subtable_cache_2) => subtable_cache_2,
        None => break 'outer,
      };
      subtable_idx = u64::wrapping_add(subtable_idx, 1);

      let disabled = match c.range_flags {
        Some([range]) => {
          let Ok(flags) = subtable_3.sub_feature_flags();
          flags & range.flags == 0
        }
        None | Some([]) | Some([_, _, ..]) => false,
      };

      match Flag::from(disabled) {
        Flag::Set => continue 'over_subtable_2,
        Flag::Clear => {}
      }

      match Requirements::from(
        !subtable_3.is_all_directions()
          && matches!(
            {
              let Ok(explicit_value) = c.buffer.direction.is_vertical();
              explicit_value
            },
            crate::explicit_answers::Orientation::Vertical
          ) != subtable_3.is_vertical(),
      ) {
        Requirements::Met => continue 'over_subtable_2,
        Requirements::Unmet => {}
      }

      let Ok(sub_feature_flags) = subtable_3.sub_feature_flags();
      c.subtable_flags = sub_feature_flags;
      c.first_set = Some(&subtable_cache_3.glyph_set);
      c.machine_class_cache = Some(&subtable_cache_3.class_cache);
      c.start_end_safe_to_break = subtable_cache_3.start_end_safe_to_break;

      let Ok(buffer_intersects_machine) = c.buffer_intersects_machine();

      match buffer_intersects_machine {
        crate::explicit_answers::Overlap::Disjoint => continue 'over_subtable_2,
        crate::explicit_answers::Overlap::Overlapping => {}
      }

      let reverse = match Flag::from(subtable_3.is_logical()) {
        Flag::Set => subtable_3.is_backwards(),
        Flag::Clear => {
          subtable_3.is_backwards()
            != matches!(
              {
                let Ok(explicit_value) = c.buffer.direction.is_backward();
                explicit_value
              },
              crate::explicit_answers::Flow::Backward
            )
        }
      };

      match Equality::from(reverse == c.buffer_is_reversed) {
        Equality::Unequal => {
          let Ok(()) = c.reverse_buffer();
        }
        Equality::Equal => {}
      }

      match subtable_3.kind() {
        Ok(kind) => {
          let Ok(()) = apply_subtable(kind, c);
        }
        Err(_unknown_subtable_kind) => continue 'over_subtable_2,
      }
    }

    match Flag::from(c.buffer_is_reversed) {
      Flag::Set => {
        let Ok(()) = c.reverse_buffer();
      }
      Flag::Clear => {}
    }
  }

  Ok(Some(()))
}

fn collect_initial_glyphs<T, Ctx: DriverContext<T>>(
  machine: &ExtendedStateTable<T>,
  glyphs: &mut U32Set,
  num_glyphs: u32,
) -> Result<(), ::console_core_never::Never>
where
  T: FixedSize + bytemuck::AnyBitPattern,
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
            && (Ctx::is_action_initiable(&entry) == ActionStart::Blocked)
            && (Ctx::is_actionable(&entry) == ActionReadiness::Blocked),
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

  match PatternMatch::from(!reject({
    let Ok(migrated_value) =
      console_core_number_conversion::wrapped::<_, u16>(aat::class::DELETED_GLYPH);
    migrated_value
  })) {
    PatternMatch::Matched => {
      let Ok(_) = glyphs.insert(DELETED_GLYPH);
    }
    PatternMatch::Mismatched => {}
  }

  class_table.collect_glyphs_except(glyphs, num_glyphs, reject);
  Ok(())
}

#[must_use]
fn collect_start_end_safe_to_break<T, Ctx: DriverContext<T>>(
  machine: &ExtendedStateTable<T>,
) -> Result<u64, console_core_never::Never>
where
  T: FixedSize + bytemuck::AnyBitPattern,
{
  let mut result = 0u64;

  for state in 0..64 {
    let bit = match machine.entry(state, {
      let Ok(migrated_value) =
        console_core_number_conversion::wrapped::<_, u16>(aat::class::END_OF_TEXT);
      migrated_value
    }) {
      Ok(entry) => Ctx::is_actionable(&entry) == ActionReadiness::Blocked,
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

pub(crate) trait DriverContext<T> {
  fn in_place() -> UpdateMode;

  fn can_advance(entry: &StateEntry<T>) -> AdvancePermission;

  fn is_action_initiable(entry: &StateEntry<T>) -> ActionStart;

  fn is_actionable(entry: &StateEntry<T>) -> ActionReadiness;

  fn transition(&mut self, entry: &StateEntry<T>, ac: &mut AatApplyContext) -> Option<()>;
}

fn drive<T: bytemuck::AnyBitPattern + FixedSize + core::fmt::Debug, Ctx: DriverContext<T>>(
  machine: &ExtendedStateTable<'_, T>,
  c: &mut Ctx,
  ac: &mut AatApplyContext,
) -> Result<(), ::console_core_never::Never> {
  match drive_checked(machine, c, ac) {
    Ok(()) => Ok(()),
    Err(limit) => ac.buffer.record_limit(limit),
  }
}

fn drive_checked<
  T: bytemuck::AnyBitPattern + FixedSize + core::fmt::Debug,
  Ctx: DriverContext<T>,
>(
  machine: &ExtendedStateTable<'_, T>,
  c: &mut Ctx,
  ac: &mut AatApplyContext,
) -> Result<(), crate::BufferLimit> {
  match PatternMatch::from(Ctx::in_place() == UpdateMode::InPlace) {
    PatternMatch::Mismatched => {
      let Ok(()) = ac.buffer.clear_output();
    }
    PatternMatch::Matched => {}
  }

  let mut state = START_OF_TEXT;
  let mut last_range = ac.range_flags.as_ref().and_then(|rf| {
    let Ok(fixed_index) = console_core_number_conversion::fixed_index(rf.len());

    match UpperBound::from(fixed_index > 1) {
      UpperBound::Above => rf.first().map(|_| 0u64),
      UpperBound::NotAbove => None,
    }
  });
  ac.buffer.idx = 0;

  let extra = ac.buffer.max_ops.max(0).unsigned_abs();
  let step_limit = ac
    .buffer
    .len
    .within_limits_add(u64::from(extra))
    .within_limits_add(1);

  for step in 0..=step_limit {
    match Equality::from(step == step_limit) {
      Equality::Equal => {
        return Err(crate::BufferLimit::Operations);
      }
      Equality::Unequal => {}
    }

    let enabled = range_applies(ac, &mut last_range)?;

    match enabled {
      PatternMatch::Matched => {}
      PatternMatch::Mismatched => {
        let Ok(status) = ac.buffer.state();

        match Alternatives::from(ac.buffer.idx == ac.buffer.len || status != BufferState::Ready) {
          Alternatives::Any => break,
          Alternatives::None => {}
        }

        state = START_OF_TEXT;
        let Ok(()) = ac.buffer.next_glyph();
        continue;
      }
    }

    let class = match LowerBound::from(ac.buffer.idx < ac.buffer.len) {
      LowerBound::Below => {
        let Ok(explicit_value) = get_class(
          machine,
          {
            let current_2 = ac.buffer.cur(0)?;
            let Ok(explicit_value) = (current_2).as_glyph();
            explicit_value
          },
          ac.machine_class_cache,
        );
        explicit_value
      }
      LowerBound::NotBelow => u16::from(aat::class::END_OF_TEXT),
    };

    let entry = match machine.entry(state, class) {
      Ok(entry) => entry,
      Err(_invalid_state_entry) => break,
    };

    let next_state = entry.new_state;

    let is_safe_to_break = (Ctx::is_actionable(&entry) == ActionReadiness::Blocked)
      && (state == START_OF_TEXT
        || ((Ctx::can_advance(&entry) == AdvancePermission::Denied)
          && next_state == START_OF_TEXT)
        || {
          match machine.entry(START_OF_TEXT, class) {
            Ok(wouldbe_entry) => {
              (Ctx::is_actionable(&wouldbe_entry) == ActionReadiness::Blocked)
                && (next_state == wouldbe_entry.new_state
                  && Ctx::can_advance(&entry) == Ctx::can_advance(&wouldbe_entry))
            }
            Err(_invalid_state_entry) => false,
          }
        })
      && (match LowerBound::from(state < 64) {
        LowerBound::Below => {
          let Ok(state_u32) = console_core_number_conversion::wrapped::<_, u32>(state);
          (ac.start_end_safe_to_break & u64::wrapping_shl(1, state_u32)) != 0
        }
        LowerBound::NotBelow => match machine.entry(state, u16::from(aat::class::END_OF_TEXT)) {
          Ok(end_entry) => Ctx::is_actionable(&end_entry) == ActionReadiness::Blocked,
          Err(_invalid_state_entry) => false,
        },
      });

    match Requirements::from(
      !is_safe_to_break
        && ({
          let Ok(explicit_value) = ac.buffer.backtrack_len();
          explicit_value
        }) > 0
        && ac.buffer.idx < ac.buffer.len,
    ) {
      Requirements::Met => {
        let Ok(()) = ac.buffer.unsafe_to_break_from_outbuffer(
          Some(
            ({
              let Ok(explicit_value) = ac.buffer.backtrack_len();
              explicit_value
            })
            .wrapping_sub(1),
          ),
          Some(ac.buffer.idx.wrapping_add(1)),
        );
      }
      Requirements::Unmet => {}
    }

    c.transition(&entry, ac);

    state = next_state;

    match Alternatives::from(
      ac.buffer.idx >= ac.buffer.len
        || ({
          let Ok(explicit_value) = ac.buffer.state();
          explicit_value
        }) != BufferState::Ready,
    ) {
      Alternatives::Any => break,
      Alternatives::None => {}
    }

    match PatternMatch::from(Ctx::can_advance(&entry) == AdvancePermission::Allowed) {
      PatternMatch::Matched => {
        let Ok(()) = ac.buffer.next_glyph();
      }
      PatternMatch::Mismatched => {
        match Maximum::from(ac.buffer.max_ops <= 0) {
          Maximum::Within => {
            let Ok(()) = ac.buffer.next_glyph();
          }
          Maximum::Outside => {}
        }

        ac.buffer.max_ops = i32::wrapping_sub(ac.buffer.max_ops, 1);
      }
    }
  }

  {
    match PatternMatch::from(Ctx::in_place() == UpdateMode::InPlace) {
      PatternMatch::Mismatched => {
        let Ok(()) = ac.buffer.sync();
      }
      PatternMatch::Matched => {}
    };

    Ok(())
  }
}

fn apply_subtable<'a>(
  kind: SubtableKind<'a>,
  ac: &mut AatApplyContext<'a>,
) -> Result<(), ::console_core_never::Never> {
  match apply_subtable_checked(kind, ac) {
    Ok(()) => Ok(()),
    Err(limit) => ac.buffer.record_limit(limit),
  }
}

fn apply_subtable_checked<'a>(
  kind: SubtableKind<'a>,
  ac: &mut AatApplyContext<'a>,
) -> Result<(), crate::BufferLimit> {
  match kind {
    SubtableKind::Rearrangement(table) => {
      let mut c = RearrangementCtx { start: 0, end: 0 };
      let Ok(()) = drive(&table, &mut c, ac);
    }
    SubtableKind::Contextual(table) => {
      let mut c = ContextualCtx {
        mark_set: false,
        mark: 0,
        table: table.clone(),
      };
      let Ok(()) = drive(&table.state_table, &mut c, ac);
    }
    SubtableKind::Ligature(table) => {
      let mut c = LigatureCtx {
        table: table.clone(),
        match_length: 0,
        match_positions: [0; {
          match console_core_number_conversion::const_u8_index(LIGATURE_MAX_MATCHES) {
            Ok(length) => length,
          }
        }],
      };
      let Ok(()) = drive(&table.state_table, &mut c, ac);
    }
    SubtableKind::NonContextual(ref lookup) => {
      let mut last_range = ac.range_flags.as_ref().and_then(|rf| {
        let Ok(fixed_index) = console_core_number_conversion::fixed_index(rf.len());

        match UpperBound::from(fixed_index > 1) {
          UpperBound::Above => rf.first().map(|_| 0u64),
          UpperBound::NotAbove => None,
        }
      });

      for i in 0..ac.buffer.len {
        let enabled = range_applies(ac, &mut last_range)?;

        match enabled {
          PatternMatch::Matched => {}
          PatternMatch::Mismatched => continue,
        }

        let info = ac.buffer.info.glyph_record(i)?;
        let Ok(id) = info.as_gid16();
        let glyph = match id {
          Some(value) => value,
          None => continue,
        };
        let Ok(code) = glyph.to_u16();
        let replacement = match lookup.value(code) {
          Ok(value) => value,
          Err(_invalid_lookup_value) => continue,
        };
        let Ok(()) = ac.replace_glyph_inplace(i, u32::from(replacement));
      }
    }
    SubtableKind::Insertion(table) => {
      let mut c = InsertionCtx {
        mark: 0,
        glyphs: table.glyphs,
      };
      let Ok(()) = drive(&table.state_table, &mut c, ac);
    }
  };

  Ok(())
}

struct RearrangementCtx {
  start: u64,
  end: u64,
}

impl RearrangementCtx {
  const MARK_FIRST: u16 = 0x8000;
  const DONT_ADVANCE: u16 = 0x4000;
  const MARK_LAST: u16 = 0x2000;
  const VERB: u16 = 0x000F;
}

impl DriverContext<NoPayload> for RearrangementCtx {
  fn in_place() -> UpdateMode {
    UpdateMode::from(true)
  }

  fn can_advance(entry: &StateEntry) -> AdvancePermission {
    AdvancePermission::from(entry.flags & Self::DONT_ADVANCE == 0)
  }

  fn is_action_initiable(entry: &StateEntry) -> ActionStart {
    ActionStart::from(entry.flags & Self::MARK_FIRST != 0)
  }

  fn is_actionable(entry: &StateEntry) -> ActionReadiness {
    ActionReadiness::from(entry.flags & Self::VERB != 0)
  }

  #[inline(always)]
  fn transition(&mut self, entry: &StateEntry, ac: &mut AatApplyContext) -> Option<()> {
    let buffer = &mut *ac.buffer;
    let flags = entry.flags;

    match Equality::from(flags & Self::MARK_FIRST == 0) {
      Equality::Unequal => {
        self.start = buffer.idx;
      }
      Equality::Equal => {}
    }

    match Equality::from(flags & Self::MARK_LAST == 0) {
      Equality::Unequal => {
        self.end = buffer.idx.wrapping_add(1).min(buffer.len);
      }
      Equality::Equal => {}
    }

    match Requirements::from(flags & Self::VERB != 0 && self.start < self.end) {
      Requirements::Unmet => return Some(()),
      Requirements::Met => {}
    }

    let Ok(action) = rearrangement(flags & Self::VERB);
    let motion = action?;
    let Rearrangement {
      left: l,
      right: r,
      reverse_left: reverse_l,
      reverse_right: reverse_r,
    } = motion;

    match Requirements::from(
      (self.end.wrapping_sub(self.start) >= l.wrapping_add(r))
        && (self.end.wrapping_sub(self.start) <= MAX_CONTEXT_LENGTH),
    ) {
      Requirements::Unmet => return Some(()),
      Requirements::Met => {}
    }

    let Ok(()) = buffer.merge_clusters(self.start..buffer.idx.wrapping_add(1).min(buffer.len));
    let Ok(()) = buffer.merge_clusters(self.start..self.end);

    let Ok(active) = console_core_number_conversion::indices(self.start..self.end);
    let glyphs = buffer.info.get_mut(active)?;
    let Ok(left) = console_core_number_conversion::index(l);
    let Ok(count) = console_core_number_conversion::fixed_index(glyphs.len());
    let boundary = count.checked_sub(r)?;
    let Ok(middle_end) = console_core_number_conversion::index(boundary);
    let leading = glyphs.get_mut(..left)?;
    leading.reverse();
    let middle = glyphs.get_mut(left..middle_end)?;
    middle.reverse();
    let trailing = glyphs.get_mut(middle_end..)?;
    trailing.reverse();
    glyphs.reverse();

    match reverse_l {
      Flag::Set => {
        let start_pair = self.end.checked_sub(2)?;
        let Ok(pair) = console_core_number_conversion::indices(start_pair..self.end);
        let first_pair = buffer.info.get_mut(pair)?;
        first_pair.reverse();
      }
      Flag::Clear => {}
    }

    match reverse_r {
      Flag::Set => {
        let end_pair = self.start.checked_add(2)?;
        let Ok(pair) = console_core_number_conversion::indices(self.start..end_pair);
        let last_pair = buffer.info.get_mut(pair)?;
        last_pair.reverse();
      }
      Flag::Clear => {}
    }

    Some(())
  }
}

struct ContextualCtx<'a> {
  mark_set: bool,
  mark: u64,
  table: ContextualSubtable<'a>,
}

impl ContextualCtx<'_> {
  const SET_MARK: u16 = 0x8000;
  const DONT_ADVANCE: u16 = 0x4000;
}

impl DriverContext<ContextualEntryData> for ContextualCtx<'_> {
  fn in_place() -> UpdateMode {
    UpdateMode::from(true)
  }

  fn can_advance(entry: &StateEntry<ContextualEntryData>) -> AdvancePermission {
    AdvancePermission::from(entry.flags & Self::DONT_ADVANCE == 0)
  }

  fn is_action_initiable(entry: &StateEntry<ContextualEntryData>) -> ActionStart {
    ActionStart::from(entry.flags & Self::SET_MARK != 0)
  }

  fn is_actionable(entry: &StateEntry<ContextualEntryData>) -> ActionReadiness {
    ActionReadiness::from(
      ({
        let Ok(value) = entry.payload.mark_index.get();
        value
      }) != 0xFFFF
        || ({
          let Ok(value) = entry.payload.current_index.get();
          value
        }) != 0xFFFF,
    )
  }

  #[inline(always)]
  fn transition(
    &mut self,
    entry: &StateEntry<ContextualEntryData>,
    ac: &mut AatApplyContext,
  ) -> Option<()> {
    match Requirements::from(ac.buffer.idx == ac.buffer.len && !self.mark_set) {
      Requirements::Met => {
        return Some(());
      }
      Requirements::Unmet => {}
    }

    let mut replacement = None;

    match Equality::from(
      ({
        let Ok(value) = entry.payload.mark_index.get();
        value
      }) == 0xFFFF,
    ) {
      Equality::Unequal => {
        let lookup = match self.table.lookups.get({
          let Ok(value) = console_core_number_conversion::fitted::<_, u64>({
            let Ok(mark_index_value) = entry.payload.mark_index.get();
            let Ok(converted_position) =
              ::console_core_number_conversion::index::<u16>(mark_index_value);
            converted_position
          });
          value
        }) {
          Ok(value_) => Some(value_),
          Err(_unreadable_font_data) => None,
        }?;

        let Ok(mark) = console_core_number_conversion::index(self.mark);
        let checked_value = ac.buffer.info.get(mark)?;
        let Ok(explicit_value) = (*checked_value).as_gid16();

        match explicit_value {
          Some(gid) => {
            let Ok(gid_u16) = gid.to_u16();
            replacement = match lookup.value(gid_u16) {
              Ok(value_) => Some(value_),
              Err(_unreadable_font_data) => None,
            };
          }
          None => {}
        }
      }
      Equality::Equal => {}
    }

    match replacement {
      Some(replacement_2) => {
        let Ok(()) = ac.buffer.unsafe_to_break(
          Some(self.mark),
          Some(ac.buffer.idx.wrapping_add(1).min(ac.buffer.len)),
        );
        let Ok(()) = ac.replace_glyph_inplace(
          self.mark,
          <u32 as ::core::convert::From<u16>>::from(replacement_2),
        );
      }
      None => {}
    }

    replacement = None;
    let idx = ac.buffer.idx.min(ac.buffer.len.wrapping_sub(1));

    match Equality::from(
      ({
        let Ok(value) = entry.payload.current_index.get();
        value
      }) == 0xFFFF,
    ) {
      Equality::Unequal => {
        let lookup = match self.table.lookups.get({
          let Ok(value) = console_core_number_conversion::fitted::<_, u64>({
            let Ok(current_index_value) = entry.payload.current_index.get();
            let Ok(converted_position) =
              ::console_core_number_conversion::index::<u16>(current_index_value);
            converted_position
          });
          value
        }) {
          Ok(value_) => Some(value_),
          Err(_unreadable_font_data) => None,
        }?;

        let Ok(idx_index) = console_core_number_conversion::index(idx);
        let checked_value_2 = ac.buffer.info.get(idx_index)?;
        let Ok(explicit_value) = (*checked_value_2).as_gid16();

        match explicit_value {
          Some(gid) => {
            let Ok(gid_u16_2) = gid.to_u16();
            replacement = match lookup.value(gid_u16_2) {
              Ok(value_) => Some(value_),
              Err(_unreadable_font_data) => None,
            };
          }
          None => {}
        }
      }
      Equality::Equal => {}
    }

    match replacement {
      Some(replacement_3) => {
        let Ok(()) = ac.replace_glyph_inplace(
          idx,
          <u32 as ::core::convert::From<u16>>::from(replacement_3),
        );
      }
      None => {}
    }

    match Equality::from(entry.flags & Self::SET_MARK == 0) {
      Equality::Unequal => {
        self.mark_set = true;
        self.mark = ac.buffer.idx;
      }
      Equality::Equal => {}
    }

    Some(())
  }
}

struct InsertionCtx<'a> {
  mark: u32,
  glyphs: &'a [BigEndian<GlyphId16>],
}

impl InsertionCtx<'_> {
  const SET_MARK: u16 = 0x8000;
  const DONT_ADVANCE: u16 = 0x4000;
  const CURRENT_INSERT_BEFORE: u16 = 0x0800;
  const MARKED_INSERT_BEFORE: u16 = 0x0400;
  const CURRENT_INSERT_COUNT: u16 = 0x03E0;
  const MARKED_INSERT_COUNT: u16 = 0x001F;
}

impl DriverContext<InsertionEntryData> for InsertionCtx<'_> {
  fn in_place() -> UpdateMode {
    UpdateMode::from(false)
  }

  fn can_advance(entry: &StateEntry<InsertionEntryData>) -> AdvancePermission {
    AdvancePermission::from(entry.flags & Self::DONT_ADVANCE == 0)
  }

  fn is_action_initiable(entry: &StateEntry<InsertionEntryData>) -> ActionStart {
    ActionStart::from(entry.flags & Self::SET_MARK != 0)
  }

  fn is_actionable(entry: &StateEntry<InsertionEntryData>) -> ActionReadiness {
    ActionReadiness::from(
      (entry.flags & (Self::CURRENT_INSERT_COUNT | Self::MARKED_INSERT_COUNT) != 0)
        && (({
          let Ok(value) = entry.payload.current_insert_index.get();
          value
        }) != 0xFFFF
          || ({
            let Ok(value) = entry.payload.marked_insert_index.get();
            value
          }) != 0xFFFF),
    )
  }

  #[inline(always)]
  fn transition(
    &mut self,
    entry: &StateEntry<InsertionEntryData>,
    ac: &mut AatApplyContext,
  ) -> Option<()> {
    let flags = entry.flags;
    let mark_loc = ac.buffer.out_len;

    match Equality::from(
      ({
        let Ok(value) = entry.payload.marked_insert_index.get();
        value
      }) == 0xFFFF,
    ) {
      Equality::Unequal => {
        let count = flags & Self::MARKED_INSERT_COUNT;

        {
          let amount = i32::from(count);
          ac.buffer.max_ops = i32::wrapping_sub(ac.buffer.max_ops, amount);
        };

        match Maximum::from(ac.buffer.max_ops <= 0) {
          Maximum::Within => {
            return Some(());
          }
          Maximum::Outside => {}
        }

        let Ok(start) = entry.payload.marked_insert_index.get();
        let before = flags & Self::MARKED_INSERT_BEFORE != 0;

        let end = ac.buffer.out_len;

        let Ok(mark_u64) = console_core_number_conversion::wrapped::<_, u64>(self.mark);

        match ac.buffer.move_to(mark_u64) {
          Err(_limit_recorded_in_buffer) => {
            return Some(());
          }
          Ok(()) => {}
        }

        match Requirements::from(ac.buffer.idx < ac.buffer.len && !before) {
          Requirements::Met => {
            let Ok(()) = ac.buffer.copy_glyph();
          }
          Requirements::Unmet => {}
        }

        for i in 0..count {
          let Ok(i_2) =
            ::console_core_number_conversion::index::<u16>(u16::wrapping_add(start, i));
          let Ok(()) = ac.output_glyph(u32::from({
            let Ok(value) = {
              let Ok(i_2_index) = console_core_number_conversion::index(i_2);
              let checked_value = self.glyphs.get(i_2_index)?;
              let Ok(value) = checked_value.get();
              value
            }
            .to_u16();
            value
          }));
        }

        match Requirements::from(ac.buffer.idx < ac.buffer.len && !before) {
          Requirements::Met => {
            let Ok(()) = ac.buffer.skip_glyph();
          }
          Requirements::Unmet => {}
        }

        let Ok(fitted_2) = console_core_number_conversion::fitted::<_, u64>(count);

        match ac.buffer.move_to(u64::wrapping_add(end, fitted_2)) {
          Err(_limit_recorded_in_buffer) => {
            return Some(());
          }
          Ok(()) => {}
        }

        let Ok(()) = ac.buffer.unsafe_to_break_from_outbuffer(
          Some({
            let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(self.mark);
            migrated_value
          }),
          Some(ac.buffer.idx.wrapping_add(1).min(ac.buffer.len)),
        );
      }
      Equality::Equal => {}
    }

    match Equality::from(flags & Self::SET_MARK == 0) {
      Equality::Unequal => {
        self.mark = {
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(mark_loc);
          migrated_value
        };
      }
      Equality::Equal => {}
    }

    match Equality::from(
      ({
        let Ok(value) = entry.payload.current_insert_index.get();
        value
      }) == 0xFFFF,
    ) {
      Equality::Unequal => {
        let count = u16::wrapping_shr(flags & Self::CURRENT_INSERT_COUNT, 5_u32);

        {
          let amount = i32::from(count);
          ac.buffer.max_ops = i32::wrapping_sub(ac.buffer.max_ops, amount);
        };

        match LowerBound::from(ac.buffer.max_ops < 0) {
          LowerBound::Below => {
            return Some(());
          }
          LowerBound::NotBelow => {}
        }

        let Ok(start) = entry.payload.current_insert_index.get();
        let before = flags & Self::CURRENT_INSERT_BEFORE != 0;
        let end = ac.buffer.out_len;

        match Requirements::from(ac.buffer.idx < ac.buffer.len && !before) {
          Requirements::Met => {
            let Ok(()) = ac.buffer.copy_glyph();
          }
          Requirements::Unmet => {}
        }

        for i in 0..count {
          let Ok(i_3) =
            ::console_core_number_conversion::index::<u16>(u16::wrapping_add(start, i));
          let Ok(()) = ac.output_glyph(u32::from({
            let Ok(value) = {
              let Ok(i_3_index) = console_core_number_conversion::index(i_3);
              let checked_value_2 = self.glyphs.get(i_3_index)?;
              let Ok(value) = checked_value_2.get();
              value
            }
            .to_u16();
            value
          }));
        }

        match Requirements::from(ac.buffer.idx < ac.buffer.len && !before) {
          Requirements::Met => {
            let Ok(()) = ac.buffer.skip_glyph();
          }
          Requirements::Unmet => {}
        }

        match ac
          .buffer
          .move_to(match Equality::from(flags & Self::DONT_ADVANCE == 0) {
            Equality::Unequal => end,
            Equality::Equal => end.wrapping_add({
              let Ok(converted_position) =
                console_core_number_conversion::fitted::<_, u64>(count);
              converted_position
            }),
          }) {
          Err(_limit_recorded_in_buffer) => {
            return Some(());
          }
          Ok(()) => {}
        }
      }
      Equality::Equal => {}
    }

    Some(())
  }
}

const LIGATURE_MAX_MATCHES: u8 = 64;
const LIGATURE_RING_MASK: u64 = 63;
const _: () = assert!(LIGATURE_MAX_MATCHES == 64);

struct LigatureCtx<'a> {
  table: LigatureSubtable<'a>,
  match_length: u64,
  match_positions: [u64; {
    match console_core_number_conversion::const_u8_index(LIGATURE_MAX_MATCHES) {
      Ok(length) => length,
    }
  }],
}

impl LigatureCtx<'_> {
  fn remove_repeated_component(&mut self, position: u64) -> Result<(), crate::BufferLimit> {
    match self.match_length {
      0 => {}
      length => {
        let prior = length.wrapping_sub(1);
        let Ok(index) = console_core_number_conversion::index(prior & LIGATURE_RING_MASK);
        let previous = self
          .match_positions
          .get(index)
          .ok_or(crate::BufferLimit::GlyphIndex)?;

        match Equality::from(*previous == position) {
          Equality::Equal => self.match_length = prior,
          Equality::Unequal => {}
        }
      }
    }

    Ok(())
  }
}

impl LigatureCtx<'_> {
  const SET_COMPONENT: u16 = 0x8000;
  const DONT_ADVANCE: u16 = 0x4000;
  const PERFORM_ACTION: u16 = 0x2000;

  const LIG_ACTION_LAST: u32 = 0x8000_0000;
  const LIG_ACTION_STORE: u32 = 0x4000_0000;
  const LIG_ACTION_OFFSET: u32 = 0x3FFF_FFFF;
}

impl DriverContext<BigEndian<u16>> for LigatureCtx<'_> {
  fn in_place() -> UpdateMode {
    UpdateMode::from(false)
  }

  fn can_advance(entry: &StateEntry<BigEndian<u16>>) -> AdvancePermission {
    AdvancePermission::from(entry.flags & Self::DONT_ADVANCE == 0)
  }

  fn is_action_initiable(entry: &StateEntry<BigEndian<u16>>) -> ActionStart {
    ActionStart::from(entry.flags & Self::SET_COMPONENT != 0)
  }

  fn is_actionable(entry: &StateEntry<BigEndian<u16>>) -> ActionReadiness {
    ActionReadiness::from(entry.flags & Self::PERFORM_ACTION != 0)
  }

  #[inline(always)]
  fn transition(
    &mut self,
    entry: &StateEntry<BigEndian<u16>>,
    ac: &mut AatApplyContext,
  ) -> Option<()> {
    match Equality::from(entry.flags & Self::SET_COMPONENT == 0) {
      Equality::Unequal => {
        match self.remove_repeated_component(ac.buffer.out_len) {
          Ok(()) => {}
          Err(limit) => {
            let Ok(()) = ac.buffer.record_limit(limit);
            return None;
          }
        }

        let Ok(match_length_index) =
          console_core_number_conversion::index(self.match_length & LIGATURE_RING_MASK);
        let component = self.match_positions.get_mut(match_length_index)?;
        *component = ac.buffer.out_len;
        self.match_length = self.match_length.wrapping_add(1);
      }
      Equality::Equal => {}
    }

    match Equality::from(entry.flags & Self::PERFORM_ACTION == 0) {
      Equality::Equal => return Some(()),
      Equality::Unequal => {}
    }

    let end = ac.buffer.out_len;

    match Equality::from(self.match_length == 0) {
      Equality::Equal => return Some(()),
      Equality::Unequal => {}
    }

    match crate::explicit_answers::Minimum::from(ac.buffer.idx >= ac.buffer.len) {
      crate::explicit_answers::Minimum::Reached => return Some(()),
      crate::explicit_answers::Minimum::NotReached => {}
    }

    let mut cursor = self.match_length;

    let Ok(mut ligature_actions_index) = entry.payload.get();
    let mut ligature_idx = 0;

    for _step in 0..=self.match_length {
      match cursor {
        0 => {
          self.match_length = 0;
          break;
        }
        _ => {}
      }

      cursor = cursor.wrapping_sub(1);

      let Ok(cursor_index) = console_core_number_conversion::index(cursor & LIGATURE_RING_MASK);
      let match_position = self.match_positions.get(cursor_index)?;

      match ac.buffer.move_to(*match_position) {
        Err(_limit_recorded_in_buffer) => return Some(()),
        Ok(()) => {}
      }

      let action = match self.table.ligature_actions.get({
        let Ok(position) = console_core_number_conversion::index({
          let Ok(converted_position) =
            ::console_core_number_conversion::index::<u16>(ligature_actions_index);
          converted_position
        });
        position
      }) {
        Some(v) => {
          let Ok(value) = v.get();
          value
        }
        None => break,
      };

      let mut uoffset = (action) & Self::LIG_ACTION_OFFSET;

      match Equality::from(uoffset & 0x2000_0000 == 0) {
        Equality::Unequal => {
          uoffset |= 0xC000_0000;
        }
        Equality::Equal => {}
      }

      let Ok(offset) = console_core_number_conversion::wrapped::<_, i32>(uoffset);
      let component_idx = {
        let Ok(migrated_value) =
          console_core_number_conversion::wrapped::<_, u64>(i32::wrapping_add(
            {
              let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, i32>(
                (match ac.buffer.cur(0) {
                  Ok(glyph) => glyph,
                  Err(limit) => {
                    let Ok(()) = ac.buffer.record_limit(limit);
                    return None;
                  }
                })
                .glyph_id,
              );
              migrated_value
            },
            offset,
          ));
        migrated_value
      };

      {
        let amount = match self.table.components.font_record(component_idx) {
          Ok(v) => {
            let Ok(value) = v.get();
            value
          }
          Err(_out_of_bounds) => break,
        };
        ligature_idx = u16::wrapping_add(ligature_idx, amount);
      };

      match Equality::from(((action) & (Self::LIG_ACTION_STORE | Self::LIG_ACTION_LAST)) == 0) {
        Equality::Unequal => {
          let lig = match self.table.ligatures.get({
            let Ok(ligature_idx_index) =
              ::console_core_number_conversion::index::<u16>(ligature_idx);
            let Ok(position) = console_core_number_conversion::index(ligature_idx_index);
            position
          }) {
            Some(v) => {
              let Ok(value) = v.get();
              value
            }
            None => break,
          };

          let Ok(()) = ac.replace_glyph(u32::from({
            let Ok(value) = (lig).to_u16();
            value
          }));

          let Ok(wrapping_sub_index) = console_core_number_conversion::index(
            self.match_length.wrapping_sub(1) & LIGATURE_RING_MASK,
          );
          let checked_value = self.match_positions.get(wrapping_sub_index)?;
          let lig_end = u64::wrapping_add(*checked_value, 1);

          let trailing = cursor.within_limits_add(1)..self.match_length;

          let moved = match self.delete_components(ac, trailing) {
            Ok(state) => state,
            Err(limit) => {
              let Ok(()) = ac.buffer.record_limit(limit);
              return None;
            }
          };

          match moved {
            crate::explicit_answers::Movement::Moved => {}
            crate::explicit_answers::Movement::Stopped => return Some(()),
          }

          match ac.buffer.move_to(lig_end) {
            Err(_limit_recorded_in_buffer) => return Some(()),
            Ok(()) => {}
          }

          ({
            let Ok(cursor_index_2) =
              console_core_number_conversion::index(cursor & LIGATURE_RING_MASK);
            let own_match_position = self.match_positions.get(cursor_index_2)?;
            let Ok(explicit_value) = ac
              .buffer
              .merge_out_clusters(*own_match_position..ac.buffer.out_len);
            explicit_value
          });
        }
        Equality::Equal => {}
      }

      ligature_actions_index = u16::wrapping_add(ligature_actions_index, 1);

      match Equality::from((action) & Self::LIG_ACTION_LAST == 0) {
        Equality::Unequal => break,
        Equality::Equal => {}
      }
    }

    match ac.buffer.move_to(end) {
      Err(_limit_recorded_in_buffer) => return Some(()),
      Ok(()) => {}
    }

    Some(())
  }
}

pub(crate) struct MorxSubtableCache {
  start_end_safe_to_break: u64,
  glyph_set: U32Set,
  class_cache: ClassCache,
}

impl MorxSubtableCache {
  #[must_use]
  pub(crate) fn new(
    subtable: &Subtable,
    num_glyphs: u32,
  ) -> Result<Self, console_core_never::Never> {
    let mut start_end_safe_to_break = 0u64;
    let mut glyph_set = U32Set::default();

    match subtable.kind() {
      Ok(kind) => match &kind {
        SubtableKind::Rearrangement(table) => {
          start_end_safe_to_break = {
            let Ok(explicit_value) =
              collect_start_end_safe_to_break::<_, RearrangementCtx>(table);
            explicit_value
          };
          let Ok(()) =
            collect_initial_glyphs::<_, RearrangementCtx>(table, &mut glyph_set, num_glyphs);
        }
        SubtableKind::Contextual(table) => {
          start_end_safe_to_break = {
            let Ok(explicit_value) =
              collect_start_end_safe_to_break::<_, ContextualCtx>(&table.state_table);
            explicit_value
          };
          let Ok(()) = collect_initial_glyphs::<_, ContextualCtx>(
            &table.state_table,
            &mut glyph_set,
            num_glyphs,
          );
        }
        SubtableKind::Ligature(table) => {
          start_end_safe_to_break = {
            let Ok(explicit_value) =
              collect_start_end_safe_to_break::<_, LigatureCtx>(&table.state_table);
            explicit_value
          };
          let Ok(()) = collect_initial_glyphs::<_, LigatureCtx>(
            &table.state_table,
            &mut glyph_set,
            num_glyphs,
          );
        }
        SubtableKind::NonContextual(ref lookup) => {
          let Ok(()) = lookup.collect_glyphs(&mut glyph_set, num_glyphs);
        }
        SubtableKind::Insertion(table) => {
          start_end_safe_to_break = {
            let Ok(explicit_value) =
              collect_start_end_safe_to_break::<_, InsertionCtx>(&table.state_table);
            explicit_value
          };
          let Ok(()) = collect_initial_glyphs::<_, InsertionCtx>(
            &table.state_table,
            &mut glyph_set,
            num_glyphs,
          );
        }
      },
      Err(_unknown_subtable_kind) => start_end_safe_to_break = 0,
    }

    Ok(MorxSubtableCache {
      start_end_safe_to_break,
      glyph_set,
      class_cache: ({
        let Ok(explicit_value) = ClassCache::new();
        explicit_value
      }),
    })
  }
}

fn range_applies(
  ac: &AatApplyContext,
  last: &mut Option<u64>,
) -> Result<PatternMatch, crate::BufferLimit> {
  let (ranges, position) = match (ac.range_flags.as_ref(), last.as_mut()) {
    (Some(ranges), Some(index)) => (*ranges, index),
    (None, _) | (_, None) => return Ok(PatternMatch::Matched),
  };

  match LowerBound::from(ac.buffer.idx < ac.buffer.len) {
    LowerBound::Below => {
      let current = ac.buffer.cur(0)?;
      let cluster = current.cluster;
      let Ok(limit) = console_core_number_conversion::fixed_index(ranges.len());
      let mut index = *position;

      'backward: for _step in 0..=limit {
        let range = ranges.glyph_record(index)?;

        match LowerBound::from(cluster < range.cluster_first) {
          LowerBound::Below => index = index.wrapping_sub(1),
          LowerBound::NotBelow => break 'backward,
        }
      }

      'forward: for _step in 0..=limit {
        let range = ranges.glyph_record(index)?;

        match UpperBound::from(cluster > range.cluster_last) {
          UpperBound::Above => index = index.wrapping_add(1),
          UpperBound::NotAbove => break 'forward,
        }
      }

      *position = index;
    }
    LowerBound::NotBelow => {}
  }

  let selected = ranges.glyph_record(*position)?;
  Ok(PatternMatch::from(selected.flags & ac.subtable_flags != 0))
}

struct Rearrangement {
  left: u64,
  right: u64,
  reverse_left: Flag,
  reverse_right: Flag,
}

fn rearrangement(verb: u16) -> Result<Option<Rearrangement>, console_core_never::Never> {
  static MAP: [u8; 16] = [
    0x00, 0x10, 0x01, 0x11, 0x20, 0x30, 0x02, 0x03, 0x12, 0x13, 0x21, 0x31, 0x22, 0x32, 0x23,
    0x33,
  ];

  let Ok(index) = console_core_number_conversion::index(verb);
  let mapping = match MAP.get(index) {
    Some(mapping) => mapping,
    None => return Ok(None),
  };
  let left = mapping.wrapping_shr(4);
  let right = mapping & 0x0F;
  let l = u64::from(left.min(2));
  let r = u64::from(right.min(2));
  let reverse_l = Flag::from(left == 3);
  let reverse_r = Flag::from(right == 3);
  Ok(Some(Rearrangement {
    left: l,
    right: r,
    reverse_left: reverse_l,
    reverse_right: reverse_r,
  }))
}

impl LigatureCtx<'_> {
  fn delete_components(
    &mut self,
    ac: &mut AatApplyContext,
    trailing: core::ops::Range<u64>,
  ) -> Result<crate::explicit_answers::Movement, crate::BufferLimit> {
    for _component in trailing {
      self.match_length = self.match_length.wrapping_sub(1);

      let Ok(match_length_index_2) =
        console_core_number_conversion::index(self.match_length & LIGATURE_RING_MASK);
      let own_match_position = self
        .match_positions
        .get(match_length_index_2)
        .ok_or(crate::BufferLimit::GlyphIndex)?;

      match ac.buffer.move_to(*own_match_position) {
        Err(_limit_recorded_in_buffer) => {
          return Ok(crate::explicit_answers::Movement::Stopped);
        }
        Ok(()) => {}
      }

      let Ok(()) = ac.delete_glyph();
    }

    Ok(crate::explicit_answers::Movement::Moved)
  }
}
