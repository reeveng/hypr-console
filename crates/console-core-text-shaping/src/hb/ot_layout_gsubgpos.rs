//! Matching of glyph patterns.

use crate::explicit_answers::{
  Alternatives, ComponentStatus, Flag, GlyphMatch, LigatureStatus, MarkClass, MatchScope,
  Movement, PatternMatch, Presence, Requirements, UpperBound,
};
use crate::hb::buffer::GlyphSlice;
use console_core_arithmetic::{SignedChange, SignedValue, WithinLimitsAdd, WithinLimitsSubtract};
use console_core_computer_concepts::Equality;
use console_core_font_reading::array::FontSlice;
use console_core_never::Never;

use super::Shaper;
use super::buffer::GlyphInfo;
use super::buffer::{BufferLimit, BufferState, GlyphPropsFlags, hb_buffer_t};
use super::cache::hb_cache_t;
use super::face::Scale;
use super::hb_mask_t;
use super::ot_layout::*;
use super::ot_layout_common::*;
use super::set_digest::hb_set_digest_t;
use crate::hb::ot::{ClassDefInfo, CoverageInfo};
use crate::hb::ot_layout_gsubgpos::OT::check_glyph_property;
use crate::hb::unicode::GeneralCategory;
use alloc::boxed::Box;
use alloc::vec::Vec;
use console_core_font_reading::tables::layout::SequenceLookupRecord;
use console_core_font_reading::types::GlyphId;

pub(crate) type MatchPositions = Vec<u32>;

#[doc = " Value represents glyph id."]
pub fn match_glyph(info: &mut GlyphInfo, value: u32) -> Result<GlyphMatch, Never> {
  Ok(GlyphMatch::from(info.glyph_id == value))
}

pub fn match_always(_info: &mut GlyphInfo, _value: u32) -> Result<GlyphMatch, Never> {
  Ok(GlyphMatch::from(true))
}

pub fn match_input(
  ctx: &mut hb_ot_apply_context_t,
  input_len: u16,
  match_func: impl Fn(&mut GlyphInfo, u32) -> bool,
  end_position: &mut u64,
  p_total_component_count: Option<&mut u8>,
) -> Result<GlyphMatch, Never> {
  let count = u64::from(input_len).wrapping_add(1);

  match count {
    1 => {
      return match_single_glyph(ctx, end_position, p_total_component_count);
    }
    _ => {}
  }

  match UpperBound::from(count > MAX_CONTEXT_LENGTH) {
    UpperBound::Above => {
      return Ok(GlyphMatch::from(false));
    }
    UpperBound::NotAbove => {}
  }

  ctx.match_positions_len = count;

  let Ok(mut iter) = skipping_iterator_t::with_match_fn(ctx, MatchScope::Input, Some(match_func));
  let Ok(()) = iter.reset(iter.buffer.idx);
  let Ok(()) = iter.set_glyph_data(0);

  let first = *(match iter.buffer.cur(0) {
    Ok(glyph) => glyph,
    Err(limit) => {
      let Ok(()) = iter.buffer.record_limit(limit);
      return Ok(GlyphMatch::Mismatched);
    }
  });
  let Ok(first_lig_id) = first.lig_id();
  let Ok(first_lig_comp) = first.lig_comp();
  let mut total_component_count = 0;
  let mut ligbase = Ligbase::NotChecked;

  for i in 1..count {
    let mut unsafe_to = 0;

    let Ok(next) = iter.next(Some(&mut unsafe_to));

    match next {
      Movement::Stopped => {
        *end_position = unsafe_to;
        return Ok(GlyphMatch::from(false));
      }
      Movement::Moved => {}
    }

    let Ok(()) = iter.set_match_position(crate::arguments::MatchPosition {
      idx: i,
      position: {
        let Ok(explicit_value) = iter.index();
        explicit_value
      },
    });

    let this = *match iter.buffer.info.get({
      let Ok(index_2) = iter.index();
      let Ok(position) = console_core_number_conversion::index(index_2);
      position
    }) {
      Some(item) => item,
      None => return Ok(GlyphMatch::Mismatched),
    };
    let Ok(this_lig_id) = this.lig_id();
    let Ok(this_lig_comp) = this.lig_comp();

    match Requirements::from(![&first_lig_id, &first_lig_comp].contains(&&0)) {
      Requirements::Met => {
        let differs = (&first_lig_id, &first_lig_comp) != (&this_lig_id, &this_lig_comp);

        let differs_requirements = match Requirements::from(differs) {
          Requirements::Met => Requirements::from(ligbase == Ligbase::NotChecked),
          Requirements::Unmet => Requirements::Unmet,
        };

        match differs_requirements {
          Requirements::Met => {
            let Ok(status) = ligature_base(&iter, first_lig_id);
            ligbase = status;
          }
          Requirements::Unmet => {}
        }

        let requirements = match Requirements::from(differs) {
          Requirements::Met => Requirements::from(ligbase == Ligbase::MayNotSkip),
          Requirements::Unmet => Requirements::Unmet,
        };

        match requirements {
          Requirements::Met => return Ok(GlyphMatch::Mismatched),
          Requirements::Unmet => {}
        }
      }
      Requirements::Unmet => {
        let match_input_requirements =
          match Requirements::from(![&this_lig_id, &this_lig_comp].contains(&&0)) {
            Requirements::Met => Requirements::from(this_lig_id != first_lig_id),
            Requirements::Unmet => Requirements::Unmet,
          };

        match match_input_requirements {
          Requirements::Met => {
            return Ok(GlyphMatch::from(false));
          }
          Requirements::Unmet => {}
        }
      }
    }

    let Ok(amount) = this.lig_num_comps();
    total_component_count = u8::wrapping_add(total_component_count, amount);
  }

  let Ok(index_3) = iter.index();
  *end_position = index_3.wrapping_add(1);

  match p_total_component_count {
    Some(p_total_component_count_3) => {
      let Ok(amount) = first.lig_num_comps();
      total_component_count = u8::wrapping_add(total_component_count, amount);

      *p_total_component_count_3 = total_component_count;
    }
    None => {}
  }

  let Ok(idx_u32_2) = console_core_number_conversion::wrapped::<_, u32>(iter.buffer.idx);
  *match ctx.match_positions.first_mut() {
    Some(first_position) => first_position,
    None => return Ok(GlyphMatch::Mismatched),
  } = idx_u32_2;

  Ok(GlyphMatch::from(true))
}

pub fn match_backtrack(
  ctx: &mut hb_ot_apply_context_t,
  backtrack_len: u16,
  match_func: impl Fn(&mut GlyphInfo, u32) -> bool,
  match_start: &mut u64,
) -> Result<GlyphMatch, Never> {
  match Equality::from(backtrack_len == 0) {
    Equality::Equal => {
      *match_start = {
        let Ok(explicit_value) = ctx.buffer.backtrack_len();
        explicit_value
      };
      return Ok(GlyphMatch::from(true));
    }
    Equality::Unequal => {}
  }

  let Ok(mut iter) =
    skipping_iterator_t::with_match_fn(ctx, MatchScope::Context, Some(match_func));
  let Ok(()) = iter.reset_back({
    let Ok(explicit_value) = iter.buffer.backtrack_len();
    explicit_value
  });
  let Ok(()) = iter.set_glyph_data(0);

  for _ in 0..backtrack_len {
    let mut unsafe_from = 0;

    let Ok(prev) = iter.prev(Some(&mut unsafe_from));

    match prev {
      Movement::Stopped => {
        *match_start = unsafe_from;
        return Ok(GlyphMatch::from(false));
      }
      Movement::Moved => {}
    }
  }

  *match_start = {
    let Ok(explicit_value) = iter.index();
    explicit_value
  };

  Ok(GlyphMatch::from(true))
}

pub fn match_lookahead(
  ctx: &mut hb_ot_apply_context_t,
  lookahead_len: u16,
  match_func: impl Fn(&mut GlyphInfo, u32) -> bool,
  start_index: u64,
  end_index: &mut u64,
) -> Result<GlyphMatch, Never> {
  match Equality::from(lookahead_len == 0) {
    Equality::Equal => {
      *end_index = start_index;
      return Ok(GlyphMatch::from(true));
    }
    Equality::Unequal => {}
  }

  match start_index {
    0 => return Ok(GlyphMatch::Mismatched),
    _ => {}
  }

  let Ok(mut iter) =
    skipping_iterator_t::with_match_fn(ctx, MatchScope::Context, Some(match_func));
  let Ok(()) = iter.reset(start_index.wrapping_sub(1));
  let Ok(()) = iter.set_glyph_data(0);

  for _ in 0..lookahead_len {
    let mut unsafe_to = 0;

    let Ok(next) = iter.next(Some(&mut unsafe_to));

    match next {
      Movement::Stopped => {
        *end_index = unsafe_to;
        return Ok(GlyphMatch::from(false));
      }
      Movement::Moved => {}
    }
  }

  *end_index = ({
    let Ok(explicit_value) = iter.index();
    explicit_value
  })
  .wrapping_add(1);

  Ok(GlyphMatch::from(true))
}

#[derive(PartialEq, Eq, Copy, Clone)]
pub enum match_t {
  Matched,
  Mismatched,
  Skip,
}

#[derive(PartialEq, Eq, Copy, Clone)]
enum may_match_t {
  MATCH_NO,
  MATCH_YES,
  MATCH_MAYBE,
}

#[derive(PartialEq, Eq, Copy, Clone)]
pub enum may_skip_t {
  SKIP_NO,
  SKIP_YES,
  SKIP_MAYBE,
}

#[derive(Default)]
#[cfg_attr(
  dylint_lib = "explicit048_no_unreal_state",
  expect(
    explicit048_no_unreal_state,
    reason = "Hidden glyphs and the two joiners have distinct matching rules independent of syllable scope"
  )
)]
pub struct matcher_t {
  lookup_props: u32,
  mask: hb_mask_t,
  ignore_zwnj: bool,
  ignore_zwj: bool,
  ignore_hidden: bool,
  per_syllable: bool,
}

impl matcher_t {
  #[must_use]
  fn new(ctx: &hb_ot_apply_context_t, match_scope: MatchScope) -> Result<Self, Never> {
    let context_match = matches!(match_scope, MatchScope::Context);

    Ok(matcher_t {
      lookup_props: ctx.lookup_props,

      ignore_zwnj: matches!(
        (ctx.table_index, context_match, ctx.auto_zwnj),
        (TableIndex::Positioning, ..) | (_, true, true)
      ),

      ignore_zwj: (context_match, ctx.auto_zwj) != (false, false),

      ignore_hidden: ctx.table_index == TableIndex::Positioning,
      mask: match PatternMatch::from(context_match) {
        PatternMatch::Matched => u32::MAX,
        PatternMatch::Mismatched => {
          let Ok(explicit_value) = ctx.lookup_mask();
          explicit_value
        }
      },

      per_syllable: matches!(
        (ctx.table_index, ctx.per_syllable),
        (TableIndex::Substitution, true)
      ),
    })
  }

  fn may_match(
    &self,
    info: &mut GlyphInfo,
    glyph_data: u32,
    match_func: Option<&impl Fn(&mut GlyphInfo, u32) -> bool>,
    syllable: u8,
  ) -> Result<may_match_t, Never> {
    let alternatives = match Alternatives::from((info.mask & self.mask) == 0) {
      Alternatives::Any => Alternatives::Any,
      Alternatives::None => {
        let Ok(selected_per_syllable) = self.may_match_per_syllable(info, syllable);
        selected_per_syllable
      }
    };

    match alternatives {
      Alternatives::Any => return Ok(may_match_t::MATCH_NO),
      Alternatives::None => {}
    }

    match match_func {
      Some(match_func_2) => {
        return Ok(match PatternMatch::from(match_func_2(info, glyph_data)) {
          PatternMatch::Matched => may_match_t::MATCH_YES,
          PatternMatch::Mismatched => may_match_t::MATCH_NO,
        });
      }
      None => {}
    }

    Ok(may_match_t::MATCH_MAYBE)
  }

  fn may_match_per_syllable(
    &self,
    info: &mut GlyphInfo,
    syllable: u8,
  ) -> Result<Alternatives, Never> {
    Ok(match Alternatives::from(self.per_syllable) {
      Alternatives::Any => match Alternatives::from(syllable != 0) {
        Alternatives::Any => Alternatives::from(syllable != info.layout.syllable),
        Alternatives::None => Alternatives::None,
      },
      Alternatives::None => Alternatives::None,
    })
  }

  #[inline(always)]
  #[must_use]
  fn may_skip(
    &self,
    info: &GlyphInfo,
    face: &Shaper,
    lookup_props: u32,
  ) -> Result<may_skip_t, Never> {
    {
      let Ok(explicit_value) = check_glyph_property(face, info, lookup_props);

      match explicit_value {
        GlyphMatch::Mismatched => return Ok(may_skip_t::SKIP_YES),
        GlyphMatch::Matched => {}
      }
    }

    use crate::explicit_answers::{DefaultHandling, Visibility, ZwjClass, ZwnjClass};
    let Ok(handling) = info.is_default_ignorable();

    match handling {
      DefaultHandling::Retained => return Ok(may_skip_t::SKIP_NO),
      DefaultHandling::Ignorable => {}
    }

    let Ok(zwnj) = info.is_zwnj();
    let Ok(zwj) = info.is_zwj();
    let Ok(visibility) = info.is_hidden();
    Ok(
      match (
        (self.ignore_zwnj, zwnj),
        (self.ignore_zwj, zwj),
        (self.ignore_hidden, visibility),
      ) {
        ((false, ZwnjClass::Zwnj), _, _)
        | (_, (false, ZwjClass::Zwj), _)
        | (_, _, (false, Visibility::Hidden)) => may_skip_t::SKIP_NO,
        _ => may_skip_t::SKIP_MAYBE,
      },
    )
  }
}

pub struct skipping_iterator_t<'f, 'c, F> {
  pub(crate) buffer: &'c mut hb_buffer_t,
  face: &'c Shaper<'f>,
  matcher: &'c matcher_t,
  match_positions: &'c mut MatchPositions,
  buf_len: u64,
  glyph_data: u32,
  pub(crate) buf_idx: u64,
  match_func: Option<F>,
  lookup_props: u32,
  syllable: u8,
}

impl<'f, 'c> skipping_iterator_t<'f, 'c, fn(&mut GlyphInfo, u32) -> bool> {
  pub fn new(
    ctx: &'c mut hb_ot_apply_context_t<'f>,
    match_scope: MatchScope,
  ) -> Result<Self, Never> {
    let context_match = matches!(match_scope, MatchScope::Context);

    let Ok(explicit_value) = Self::with_match_fn(ctx, MatchScope::from(context_match), None);

    Ok(explicit_value)
  }
}

pub(crate) enum MatchSource {
  Info,
  OutInfo,
}

impl<'f, 'c, F> skipping_iterator_t<'f, 'c, F>
where
  F: Fn(&mut GlyphInfo, u32) -> bool,
{
  pub fn with_match_fn(
    ctx: &'c mut hb_ot_apply_context_t<'f>,
    match_scope: MatchScope,
    match_fn: Option<F>,
  ) -> Result<Self, Never> {
    let context_match = matches!(match_scope, MatchScope::Context);

    let matcher = match PatternMatch::from(context_match) {
      PatternMatch::Matched => &ctx.context_matcher,
      PatternMatch::Mismatched => &ctx.matcher,
    };
    let buf_len = ctx.buffer.len;

    Ok(skipping_iterator_t {
      buffer: ctx.buffer,
      face: ctx.face,
      glyph_data: 0,
      buf_len,
      buf_idx: 0,
      matcher,
      match_func: match_fn,
      match_positions: &mut ctx.match_positions,
      lookup_props: matcher.lookup_props,
      syllable: 0,
    })
  }

  pub fn set_match_position(
    &mut self,
    crate::arguments::MatchPosition { idx, position }: crate::arguments::MatchPosition,
  ) -> Result<(), Never> {
    match crate::explicit_answers::Minimum::from(idx >= MAX_CONTEXT_LENGTH) {
      crate::explicit_answers::Minimum::Reached => {
        return self.buffer.record_limit(crate::BufferLimit::Length);
      }
      crate::explicit_answers::Minimum::NotReached => {}
    }

    let count = idx.wrapping_add(1);
    let Ok(()) = self.set_match_positions(count);

    *match self.match_positions.font_record_mut(idx) {
      Ok(item) => item,
      Err(_out_of_bounds) => return self.buffer.record_limit(crate::BufferLimit::GlyphIndex),
    } = {
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(position);
      migrated_value
    };

    Ok(())
  }

  fn set_match_positions(&mut self, count: u64) -> Result<(), Never> {
    let Ok(fixed_index) = console_core_number_conversion::fixed_index(self.match_positions.len());

    match UpperBound::from(count > fixed_index) {
      UpperBound::Above => {
        self.match_positions.resize(
          {
            let Ok(position_2) = console_core_number_conversion::index(count);
            position_2
          }
          .min(64),
          0,
        );
      }
      UpperBound::NotAbove => {}
    }

    Ok(())
  }

  pub fn set_glyph_data(&mut self, glyph_data: u32) -> Result<(), Never> {
    self.glyph_data = glyph_data;

    Ok(())
  }

  fn advance_glyph_data(&mut self) -> Result<(), Never> {
    self.glyph_data = u32::wrapping_add(self.glyph_data, 1);

    Ok(())
  }

  pub fn set_lookup_props(&mut self, lookup_props: u32) -> Result<(), Never> {
    self.lookup_props = lookup_props;

    Ok(())
  }

  #[must_use]
  pub fn index(&self) -> Result<u64, Never> {
    Ok(self.buf_idx)
  }

  #[inline]
  pub fn next(&mut self, unsafe_to: Option<&mut u64>) -> Result<Movement, Never> {
    let stop = self.buf_len.within_limits_subtract(1);

    let buf_idx_steps = self.buf_idx..stop;

    for _buf_idx_step in buf_idx_steps {
      self.buf_idx = self.buf_idx.wrapping_add(1);

      let Ok(explicit_value) = self.match_at(self.buf_idx, MatchSource::Info);

      match explicit_value {
        match_t::Matched => {
          let Ok(()) = self.advance_glyph_data();
          return Ok(Movement::from(true));
        }
        match_t::Mismatched => {
          match unsafe_to {
            Some(unsafe_to_2) => {
              *unsafe_to_2 = self.buf_idx.wrapping_add(1);
            }
            None => {}
          }

          return Ok(Movement::from(false));
        }
        match_t::Skip => continue,
      }
    }

    match unsafe_to {
      Some(unsafe_to_3) => {
        *unsafe_to_3 = self.buf_idx.wrapping_add(1);
      }
      None => {}
    }

    Ok(Movement::from(false))
  }

  #[inline]
  pub fn prev(&mut self, unsafe_from: Option<&mut u64>) -> Result<Movement, Never> {
    let stop: u64 = 0;

    let buf_idx_steps = stop..self.buf_idx;

    for _buf_idx_step in buf_idx_steps {
      self.buf_idx = self.buf_idx.wrapping_sub(1);

      let Ok(explicit_value) = self.match_at(self.buf_idx, MatchSource::OutInfo);

      match explicit_value {
        match_t::Matched => {
          let Ok(()) = self.advance_glyph_data();
          return Ok(Movement::from(true));
        }
        match_t::Mismatched => {
          match unsafe_from {
            Some(unsafe_from_2) => {
              *unsafe_from_2 = u64::wrapping_sub(self.buf_idx.max(1), 1);
            }
            None => {}
          }

          return Ok(Movement::from(false));
        }
        match_t::Skip => continue,
      }
    }

    match unsafe_from {
      Some(unsafe_from_3) => {
        *unsafe_from_3 = 0;
      }
      None => {}
    }

    Ok(Movement::from(false))
  }

  pub fn reset(&mut self, start_index: u64) -> Result<(), Never> {
    self.buf_len = self.buffer.len;
    self.reset_back(start_index)
  }

  pub fn reset_back(&mut self, start_index: u64) -> Result<(), Never> {
    self.buf_idx = start_index;
    self.syllable = ({
      let explicit_value = match self.buffer.cur(0) {
        Ok(glyph) => glyph,
        Err(limit) => return self.buffer.record_limit(limit),
      };
      explicit_value
    })
    .layout
    .syllable;

    Ok(())
  }

  pub fn reset_fast(&mut self, start_index: u64) -> Result<(), Never> {
    self.buf_idx = start_index;

    Ok(())
  }

  #[must_use]
  pub fn may_skip(&self, info: &GlyphInfo) -> Result<may_skip_t, Never> {
    let Ok(explicit_value) = self.matcher.may_skip(info, self.face, self.lookup_props);

    Ok(explicit_value)
  }

  #[inline]
  pub fn match_at(&mut self, idx: u64, source: MatchSource) -> Result<match_t, Never> {
    let info = match source {
      MatchSource::Info => match self.buffer.info.font_record_mut(idx) {
        Ok(item) => item,
        Err(_out_of_bounds) => return Ok(match_t::Mismatched),
      },
      MatchSource::OutInfo => {
        match ({
          let Ok(explicit_value) = self.buffer.out_info_mut();
          explicit_value
        })
        .get_mut({
          let Ok(position) = console_core_number_conversion::index(idx);
          position
        }) {
          Some(item) => item,
          None => return Ok(match_t::Mismatched),
        }
      }
    };
    let Ok(skip) = self.matcher.may_skip(info, self.face, self.lookup_props);

    match Equality::from(skip == may_skip_t::SKIP_YES) {
      Equality::Equal => return Ok(match_t::Skip),
      Equality::Unequal => {}
    }

    let Ok(_match) = self.matcher.may_match(
      info,
      self.glyph_data,
      self.match_func.as_ref(),
      self.syllable,
    );

    let match_alternatives = match Alternatives::from(_match == may_match_t::MATCH_YES) {
      Alternatives::Any => Alternatives::Any,
      Alternatives::None => Alternatives::from(matches!(
        (_match, skip),
        (may_match_t::MATCH_MAYBE, may_skip_t::SKIP_NO)
      )),
    };

    match match_alternatives {
      Alternatives::Any => return Ok(match_t::Matched),
      Alternatives::None => {}
    }

    match Equality::from(skip == may_skip_t::SKIP_NO) {
      Equality::Equal => return Ok(match_t::Mismatched),
      Equality::Unequal => {}
    }

    Ok(match_t::Skip)
  }
}

struct LookupMatch {
  count: u64,
  end: i64,
}

#[derive(Debug, PartialEq, Eq)]
enum LookupStep {
  Continue,
  Stop,
}

impl LookupMatch {
  fn start(
    ctx: &mut hb_ot_apply_context_t,
    input: crate::arguments::LookupInput,
  ) -> Result<Self, BufferLimit> {
    let count = input
      .input_len
      .checked_add(1)
      .ok_or(BufferLimit::GlyphIndex)?;
    let Ok(prefix) = console_core_number_conversion::indices_to(..count);
    let matched = ctx
      .match_positions
      .get_mut(prefix)
      .ok_or(BufferLimit::GlyphIndex)?;
    let Ok(backtrack) = ctx.buffer.backtrack_len();
    let Ok(before) = console_core_number_conversion::wrapped::<_, i64>(backtrack);
    let Ok(cursor) = console_core_number_conversion::wrapped::<_, i64>(ctx.buffer.idx);
    let shift = before.wrapping_sub(cursor);
    let Ok(match_end) = console_core_number_conversion::wrapped::<_, i64>(input.match_end);
    let Ok(offset) = console_core_number_conversion::wrapped::<_, u32>(shift);

    for position in matched {
      *position = position.wrapping_add(offset);
    }

    Ok(Self {
      count,
      end: match_end.wrapping_add(shift),
    })
  }

  fn buffer_length(buffer: &hb_buffer_t) -> Result<i64, Never> {
    let Ok(before) = buffer.backtrack_len();
    let Ok(after) = buffer.lookahead_len();
    console_core_number_conversion::wrapped(before.wrapping_add(after))
  }

  fn apply_record(
    &mut self,
    ctx: &mut hb_ot_apply_context_t,
    record: &SequenceLookupRecord,
  ) -> Result<LookupStep, BufferLimit> {
    let Ok(sequence) = record.sequence_index.get();
    let index = u64::from(sequence);

    match index.cmp(&self.count) {
      core::cmp::Ordering::Less => {}
      core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => {
        return Ok(LookupStep::Continue);
      }
    }

    let position = ctx
      .match_positions
      .font_record(index)
      .map_err(|_missing| BufferLimit::GlyphIndex)?;
    let glyph = *position;
    self.apply_glyph(ctx, record, sequence, glyph)
  }

  fn apply_glyph(
    &mut self,
    ctx: &mut hb_ot_apply_context_t,
    record: &SequenceLookupRecord,
    sequence: u16,
    glyph: u32,
  ) -> Result<LookupStep, BufferLimit> {
    let Ok(original) = Self::buffer_length(ctx.buffer);

    match i64::from(glyph).cmp(&original) {
      core::cmp::Ordering::Less => {}
      core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => {
        return Ok(LookupStep::Continue);
      }
    }

    ctx.buffer.move_to(u64::from(glyph))?;

    match crate::explicit_answers::Maximum::from(ctx.buffer.max_ops <= 0) {
      crate::explicit_answers::Maximum::Within => return Ok(LookupStep::Stop),
      crate::explicit_answers::Maximum::Outside => {}
    }

    let Ok(lookup) = record.lookup_list_index.get();
    let Ok(applied) = ctx.recurse(lookup);

    self.apply_applied(ctx, sequence, original, applied)
  }

  fn apply_applied(
    &mut self,
    ctx: &mut hb_ot_apply_context_t,
    sequence: u16,
    original: i64,
    applied: Option<()>,
  ) -> Result<LookupStep, BufferLimit> {
    match crate::explicit_answers::Application::from(applied.is_some()) {
      crate::explicit_answers::Application::Applied => {}
      crate::explicit_answers::Application::Skipped => return Ok(LookupStep::Continue),
    }

    let Ok(current) = Self::buffer_length(ctx.buffer);
    let delta = current.wrapping_sub(original);

    match delta {
      0 => return Ok(LookupStep::Continue),
      _ => {}
    }

    let step = self.adjust(&mut ctx.match_positions, sequence, delta)?;
    ctx.match_positions_len = self.count;
    Ok(step)
  }

  fn adjust(
    &mut self,
    positions: &mut MatchPositions,
    sequence: u16,
    change: i64,
  ) -> Result<LookupStep, BufferLimit> {
    let anchor = positions
      .font_record(sequence)
      .map_err(|_missing| BufferLimit::GlyphIndex)?;
    let first = u64::from(sequence).within_limits_add(1);
    let Ok(suffix) = console_core_number_conversion::indices(first..self.count);
    let tail = positions.get(suffix).ok_or(BufferLimit::GlyphIndex)?;
    let mut saved = [0u32; 64];
    let snapshot = saved.get_mut(..tail.len()).ok_or(BufferLimit::GlyphIndex)?;

    for (slot, &source) in snapshot.iter_mut().zip(tail) {
      *slot = source;
    }

    let previous_end = self.end;
    self.end = previous_end.wrapping_add(change).max(i64::from(*anchor));
    let available = i64::try_from(tail.len()).map_err(|_too_long| BufferLimit::Length)?;
    let delta = self
      .end
      .wrapping_sub(previous_end)
      .max(available.within_limits_reverse_sign());
    let count = self.count.within_limits_add_signed(delta);

    match UpperBound::from(count > MAX_CONTEXT_LENGTH) {
      UpperBound::Above => return Ok(LookupStep::Stop),
      UpperBound::NotAbove => {}
    }

    let mut glyph = *anchor;
    let Ok(length) = console_core_number_conversion::index(count);
    positions.resize(length.min(64), 0);
    let Ok(output) = console_core_number_conversion::indices_from(first..);
    let destination = positions.get_mut(output).ok_or(BufferLimit::GlyphIndex)?;
    let Ok(removed) =
      console_core_number_conversion::index(self.count.within_limits_subtract(count));
    let Ok(inserted) =
      console_core_number_conversion::index(count.within_limits_subtract(self.count));
    let (new, remaining) = destination
      .split_at_mut_checked(inserted)
      .ok_or(BufferLimit::GlyphIndex)?;

    for position in new {
      glyph = glyph.wrapping_add(1);
      *position = glyph;
    }

    let Ok(shift) = console_core_number_conversion::wrapped::<_, u32>(delta);

    for (position, &prior) in remaining.iter_mut().zip(snapshot.iter().skip(removed)) {
      *position = prior.wrapping_add(shift);
    }

    self.count = count;
    Ok(LookupStep::Continue)
  }
}

pub(crate) fn apply_lookup(
  ctx: &mut hb_ot_apply_context_t,
  input: crate::arguments::LookupInput,
  lookups: &[SequenceLookupRecord],
) -> Result<(), Never> {
  let mut matched = match LookupMatch::start(ctx, input) {
    Ok(value) => value,
    Err(limit) => return ctx.buffer.record_limit(limit),
  };

  for record in lookups {
    let Ok(state) = ctx.buffer.state();

    match state {
      BufferState::Failed(_) => break,
      BufferState::Ready => {}
    }

    match matched.apply_record(ctx, record) {
      Ok(LookupStep::Continue) => {}
      Ok(LookupStep::Stop) => break,
      Err(limit) => return ctx.buffer.record_limit(limit),
    }
  }

  apply_matched(ctx, &matched)
}

fn apply_matched(ctx: &mut hb_ot_apply_context_t, matched: &LookupMatch) -> Result<(), Never> {
  let destination = match u64::try_from(matched.end) {
    Ok(offset) => offset,
    Err(_before_buffer) => return ctx.buffer.record_limit(BufferLimit::GlyphIndex),
  };

  match ctx.buffer.move_to(destination) {
    Ok(()) => Ok(()),
    Err(limit) => ctx.buffer.record_limit(limit),
  }
}

#[test]
fn nested_substitutions_keep_skipped_glyphs_in_the_match() -> Result<(), BufferLimit> {
  let mut matched = LookupMatch { count: 4, end: 12 };
  let mut positions = alloc::vec![2, 4, 7, 10];
  let step = matched.adjust(&mut positions, 1, 2)?;
  assert_eq!(step, LookupStep::Continue);
  assert_eq!(positions, [2, 4, 5, 6, 9, 12]);
  assert_eq!(matched.end, 14);
  let removal = matched.adjust(&mut positions, 1, -2)?;
  assert_eq!(removal, LookupStep::Continue);
  assert_eq!(positions, [2, 4, 7, 10]);
  assert_eq!(matched.end, 12);
  let clipped = matched.adjust(&mut positions, 1, -20)?;
  assert_eq!(clipped, LookupStep::Continue);
  assert_eq!(positions, [2, 4]);
  assert_eq!(matched.end, 4);
  Ok(())
}

#[test]
fn nested_substitution_stops_at_context_capacity() -> Result<(), BufferLimit> {
  let mut matched = LookupMatch { count: 1, end: 1 };
  let mut positions = alloc::vec![0];
  let filled = matched.adjust(&mut positions, 0, 63)?;
  assert_eq!(filled, LookupStep::Continue);
  assert_eq!(positions.last(), Some(&63));
  let exceeded = matched.adjust(&mut positions, 0, 1)?;
  assert_eq!(exceeded, LookupStep::Stop);
  assert_eq!(matched.count, MAX_CONTEXT_LENGTH);
  assert_eq!(matched.end, 65);
  Ok(())
}

#[doc = " Find out whether a lookup would be applied."]
pub trait WouldApply {
  #[doc = " Whether the lookup would be applied."]
  fn would_apply(&self, ctx: &WouldApplyContext) -> GlyphMatch;
}

pub(crate) type MappingCache = hb_cache_t<16, 8, 256, 16>;

pub(crate) type BinaryCache = hb_cache_t<15, 1, 256, 8>;

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub(crate) enum SubtableExternalCacheMode {
  Small,
  Full,
}

pub(crate) struct LigatureSubstFormat1Cache {
  pub seconds: hb_set_digest_t,
  pub coverage: MappingCache,
}

impl LigatureSubstFormat1Cache {
  #[must_use]
  pub fn new(seconds: hb_set_digest_t) -> Result<Self, Never> {
    Ok(LigatureSubstFormat1Cache {
      coverage: ({
        let Ok(explicit_value) = MappingCache::new();
        explicit_value
      }),
      seconds,
    })
  }
}

pub(crate) struct LigatureSubstFormat1SmallCache {
  pub coverage: CoverageInfo,
  pub seconds: hb_set_digest_t,
}

pub(crate) struct PairPosFormat1Cache {
  pub coverage: MappingCache,
}

impl PairPosFormat1Cache {
  #[must_use]
  pub fn new() -> Result<Self, Never> {
    Ok(PairPosFormat1Cache {
      coverage: ({
        let Ok(explicit_value) = MappingCache::new();
        explicit_value
      }),
    })
  }
}

pub(crate) struct PairPosFormat1SmallCache {
  pub coverage: CoverageInfo,
}

pub(crate) struct PairPosFormat2Cache {
  pub coverage: MappingCache,
  pub first: MappingCache,
  pub second: MappingCache,
}

impl PairPosFormat2Cache {
  #[must_use]
  pub fn new() -> Result<Self, Never> {
    Ok(PairPosFormat2Cache {
      coverage: ({
        let Ok(explicit_value) = MappingCache::new();
        explicit_value
      }),
      first: ({
        let Ok(explicit_value) = MappingCache::new();
        explicit_value
      }),
      second: ({
        let Ok(explicit_value) = MappingCache::new();
        explicit_value
      }),
    })
  }
}

pub(crate) struct PairPosFormat2SmallCache {
  pub coverage: CoverageInfo,
  pub first: ClassDefInfo,
  pub second: ClassDefInfo,
}

pub(crate) struct ContextFormat2Cache {
  pub coverage: CoverageInfo,
  pub input: ClassDefInfo,
  pub coverage_cache: BinaryCache,
}

pub(crate) struct ChainContextFormat2Cache {
  pub coverage: CoverageInfo,
  pub backtrack: ClassDefInfo,
  pub input: ClassDefInfo,
  pub lookahead: ClassDefInfo,
  pub coverage_cache: BinaryCache,
}

pub(crate) enum SubtableExternalCache {
  None,
  LigatureSubstFormat1Cache(Box<LigatureSubstFormat1Cache>),
  LigatureSubstFormat1SmallCache(LigatureSubstFormat1SmallCache),
  PairPosFormat1Cache(Box<PairPosFormat1Cache>),
  PairPosFormat1SmallCache(PairPosFormat1SmallCache),
  PairPosFormat2Cache(Box<PairPosFormat2Cache>),
  PairPosFormat2SmallCache(PairPosFormat2SmallCache),
  ContextFormat2Cache(ContextFormat2Cache),
  ChainContextFormat2Cache(ChainContextFormat2Cache),
}

#[doc = " Apply a lookup."]
pub trait Apply {
  fn apply(&self, ctx: &mut hb_ot_apply_context_t) -> Result<Option<()>, Never> {
    let Ok(explicit_value) = self.apply_with_external_cache(ctx, &SubtableExternalCache::None);

    Ok(explicit_value)
  }

  fn apply_with_external_cache(
    &self,
    ctx: &mut hb_ot_apply_context_t,
    _external_cache: &SubtableExternalCache,
  ) -> Result<Option<()>, Never>;

  fn apply_cached(
    &self,
    ctx: &mut hb_ot_apply_context_t,
    external_cache: &SubtableExternalCache,
  ) -> Result<Option<()>, Never> {
    let Ok(explicit_value) = self.apply_with_external_cache(ctx, external_cache);

    Ok(explicit_value)
  }

  #[must_use]
  fn cache_cost(&self) -> Result<u32, Never> {
    Ok(0)
  }

  #[must_use]
  fn external_cache_create(
    &self,
    mode: SubtableExternalCacheMode,
  ) -> Result<SubtableExternalCache, Never> {
    let _ = mode;

    Ok(SubtableExternalCache::None)
  }
}

pub struct WouldApplyContext<'a> {
  pub glyphs: &'a [GlyphId],
  pub zero_context: bool,
}

pub mod OT {
  use super::*;

  #[must_use]
  fn match_properties_mark(
    face: &Shaper,
    info: &GlyphInfo,
    glyph_props: u16,
    match_props: u32,
  ) -> Result<GlyphMatch, Never> {
    match Equality::from(
      ({
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u16>(match_props);
        migrated_value
      }) & lookup_flags::USE_MARK_FILTERING_SET
        == 0,
    ) {
      Equality::Unequal => {
        let Ok(set_index) = console_core_number_conversion::wrapped::<_, u16>(u32::wrapping_shr(
          match_props,
          16_u32,
        ));
        let Ok(is_mark_glyph) = face.ot_tables.is_mark_glyph(
          {
            let Ok(value) = ({
              let Ok(explicit_value) = info.as_glyph();
              explicit_value
            })
            .to_u32();
            value
          },
          set_index,
        );
        return Ok(GlyphMatch::from(matches!(is_mark_glyph, MarkClass::Mark)));
      }
      Equality::Equal => {}
    }

    match Equality::from(
      ({
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u16>(match_props);
        migrated_value
      }) & lookup_flags::MARK_ATTACHMENT_TYPE_MASK
        == 0,
    ) {
      Equality::Unequal => {
        return Ok(GlyphMatch::from(
          (({
            let Ok(migrated_value) =
              console_core_number_conversion::wrapped::<_, u16>(match_props);
            migrated_value
          }) & lookup_flags::MARK_ATTACHMENT_TYPE_MASK)
            == (glyph_props & lookup_flags::MARK_ATTACHMENT_TYPE_MASK),
        ));
      }
      Equality::Equal => {}
    }

    Ok(GlyphMatch::from(true))
  }

  #[inline(always)]
  #[must_use]
  pub fn check_glyph_property(
    face: &Shaper,
    info: &GlyphInfo,
    match_props: u32,
  ) -> Result<GlyphMatch, Never> {
    let glyph_props = info.layout.glyph_props;

    match Equality::from(
      glyph_props
        & ({
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u16>(match_props);
          migrated_value
        })
        & lookup_flags::IGNORE_FLAGS
        == 0,
    ) {
      Equality::Unequal => {
        return Ok(GlyphMatch::from(false));
      }
      Equality::Equal => {}
    }

    match Equality::from(glyph_props & GlyphPropsFlags::MARK.bits() == 0) {
      Equality::Unequal => {
        return Ok(GlyphMatch::from(matches!(
          {
            let Ok(explicit_value) = match_properties_mark(face, info, glyph_props, match_props);
            explicit_value
          },
          GlyphMatch::Matched
        )));
      }
      Equality::Equal => {}
    }

    Ok(GlyphMatch::from(true))
  }

  #[cfg_attr(
    dylint_lib = "explicit048_no_unreal_state",
    expect(
      explicit048_no_unreal_state,
      reason = "Lookup options for syllables, alternates and joiners are independent of cached base glyphs and optional shaping data"
    )
  )]
  pub struct hb_ot_apply_context_t<'a> {
    pub table_index: TableIndex,
    pub face: &'a Shaper<'a>,
    pub scale: Scale,
    pub buffer: &'a mut hb_buffer_t,
    lookup_mask: hb_mask_t,
    pub per_syllable: bool,
    pub lookup_index: u16,
    pub lookup_props: u32,
    pub nesting_level_left: u64,
    pub auto_zwnj: bool,
    pub auto_zwj: bool,
    pub random: bool,
    pub random_state: u32,
    pub new_syllables: Option<u8>,
    pub last_base: Option<u64>,
    pub last_base_until: u32,
    pub(crate) matcher: matcher_t,
    pub(crate) context_matcher: matcher_t,
    pub(crate) match_positions_len: u64,
    pub(crate) match_positions: MatchPositions,
  }

  impl<'a> hb_ot_apply_context_t<'a> {
    pub fn new(
      table_index: TableIndex,
      face: &'a Shaper<'a>,
      scale: Scale,
      buffer: &'a mut hb_buffer_t,
    ) -> Result<Self, Never> {
      Ok(Self {
        table_index,
        face,
        scale,
        buffer,
        lookup_mask: 1,
        per_syllable: false,
        lookup_index: u16::MAX,
        lookup_props: u32::MAX,
        nesting_level_left: u64::from(MAX_NESTING_LEVEL),
        auto_zwnj: true,
        auto_zwj: true,
        random: false,
        random_state: 1,
        new_syllables: None,
        last_base: None,
        last_base_until: 0,
        matcher: matcher_t::default(),
        context_matcher: matcher_t::default(),
        match_positions_len: 0,
        match_positions: alloc::vec![0; 1],
      })
    }

    #[inline(always)]
    #[must_use]
    pub fn scale_x(&self, value: crate::hb::face::FontUnits) -> Result<i32, Never> {
      let Ok(explicit_value) = self.scale.scale_x_f(value);

      Ok(explicit_value)
    }

    #[inline(always)]
    #[must_use]
    pub fn scale_y(&self, value: crate::hb::face::FontUnits) -> Result<i32, Never> {
      let Ok(explicit_value) = self.scale.scale_y_f(value);

      Ok(explicit_value)
    }

    pub fn random_number(&mut self) -> Result<u32, Never> {
      const MODULUS: u32 = 2_147_483_647;
      self.random_state = self.random_state.wrapping_mul(48271).wrapping_rem(MODULUS);

      Ok(self.random_state)
    }

    pub fn set_lookup_mask(&mut self, mask: hb_mask_t) -> Result<(), Never> {
      self.lookup_mask = mask;
      self.last_base = None;
      self.last_base_until = 0;

      Ok(())
    }

    #[must_use]
    pub fn lookup_mask(&self) -> Result<hb_mask_t, Never> {
      Ok(self.lookup_mask)
    }

    pub fn update_matchers(&mut self) -> Result<(), Never> {
      self.matcher = {
        let Ok(explicit_value) = matcher_t::new(self, MatchScope::Input);
        explicit_value
      };
      self.context_matcher = {
        let Ok(explicit_value) = matcher_t::new(self, MatchScope::Context);
        explicit_value
      };

      Ok(())
    }

    pub fn recurse(&mut self, sub_lookup_index: u16) -> Result<Option<()>, Never> {
      match Equality::from(self.nesting_level_left == 0) {
        Equality::Equal => {
          let Ok(()) = self.buffer.record_limit(BufferLimit::LookupNesting);
          return Ok(None);
        }
        Equality::Unequal => {}
      }

      self.buffer.max_ops = i32::wrapping_sub(self.buffer.max_ops, 1);

      match crate::explicit_answers::LowerBound::from(self.buffer.max_ops < 0) {
        crate::explicit_answers::LowerBound::Below => {
          let Ok(()) = self.buffer.record_limit(BufferLimit::Operations);
          return Ok(None);
        }
        crate::explicit_answers::LowerBound::NotBelow => {}
      }

      self.nesting_level_left = self.nesting_level_left.wrapping_sub(1);
      let saved_props = self.lookup_props;
      let saved_index = self.lookup_index;

      self.match_positions.resize(
        {
          let Ok(position) = console_core_number_conversion::index(self.match_positions_len);
          position
        }
        .min(64),
        0,
      );
      let saved_match_positions = self.match_positions.clone();
      let saved_match_positions_len = self.match_positions_len;

      self.lookup_index = sub_lookup_index;
      let Ok(target) = self
        .face
        .ot_tables
        .table_data_and_lookup(self.table_index, sub_lookup_index);
      let Ok(applied) = self.recurse_applied(target);
      self.lookup_props = saved_props;
      self.lookup_index = saved_index;
      let Ok(()) = self.update_matchers();
      self.match_positions = saved_match_positions;
      self.match_positions_len = saved_match_positions_len;
      self.nesting_level_left = self.nesting_level_left.wrapping_add(1);

      Ok(applied)
    }

    fn recurse_applied(
      &mut self,
      target: Option<(&[u8], &crate::hb::ot::lookup::LookupInfo)>,
    ) -> Result<Option<()>, Never> {
      Ok(match target {
        Some((table_data, lookup)) => {
          let Ok(props) = lookup.props();
          self.lookup_props = props;
          let Ok(()) = self.update_matchers();
          let Ok(result) = lookup.apply(
            self,
            table_data,
            crate::explicit_answers::CachePolicy::Bypass,
          );
          result
        }
        None => None,
      })
    }

    fn set_glyph_class(
      &mut self,
      glyph_id: GlyphId,
      class_guess: GlyphPropsFlags,
      ligature_status: LigatureStatus,
      component_status: ComponentStatus,
    ) -> Result<(), Never> {
      let component = matches!(component_status, ComponentStatus::Component);

      let ligature = matches!(ligature_status, LigatureStatus::Ligature);

      let Ok(()) = self.buffer.digest.add(<u32 as ::core::convert::From<
        ::console_core_font_reading::types::GlyphId,
      >>::from(glyph_id));

      match self.new_syllables {
        Some(syllable) => {
          ({
            let explicit_value = match self.buffer.cur_mut(0) {
              Ok(glyph) => glyph,
              Err(limit) => return self.buffer.record_limit(limit),
            };
            explicit_value
          })
          .layout
          .syllable = syllable;
        }
        None => {}
      }

      let cur = match self.buffer.cur_mut(0) {
        Ok(glyph) => glyph,
        Err(limit) => return self.buffer.record_limit(limit),
      };
      let mut props = cur.layout.glyph_props;

      props |= GlyphPropsFlags::SUBSTITUTED.bits();

      match Flag::from(ligature) {
        Flag::Set => {
          props |= GlyphPropsFlags::LIGATED.bits();

          props &= !GlyphPropsFlags::MULTIPLIED.bits();
        }
        Flag::Clear => {}
      }

      match Flag::from(component) {
        Flag::Set => {
          props |= GlyphPropsFlags::MULTIPLIED.bits();
        }
        Flag::Clear => {}
      }

      let Ok(own_has_glyph_classes) = self.face.ot_tables.has_glyph_classes();
      let has_glyph_classes = matches!(own_has_glyph_classes, Presence::Present);

      match Presence::from(has_glyph_classes) {
        Presence::Present => {
          props &= GlyphPropsFlags::PRESERVE.bits();
          cur.layout.glyph_props = props
            | ({
              let Ok(explicit_value) = self.face.ot_tables.glyph_props(glyph_id);
              explicit_value
            });
        }
        Presence::Absent => {
          let Ok(()) = Self::set_class_guess(class_guess, cur, &mut props);
        }
      }

      Ok(())
    }

    fn set_class_guess(
      class_guess: GlyphPropsFlags,
      cur: &mut GlyphInfo,
      props: &mut u16,
    ) -> Result<(), Never> {
      match crate::explicit_answers::Emptiness::from(class_guess.is_empty()) {
        crate::explicit_answers::Emptiness::NonEmpty => {
          *props &= GlyphPropsFlags::PRESERVE.bits();
          cur.layout.glyph_props = *props | class_guess.bits();
        }
        crate::explicit_answers::Emptiness::Empty => {
          cur.layout.glyph_props = *props;
        }
      }

      Ok(())
    }

    pub fn replace_glyph(&mut self, glyph_id: GlyphId) -> Result<(), Never> {
      let Ok(()) = self.set_glyph_class(
        glyph_id,
        GlyphPropsFlags::empty(),
        LigatureStatus::Ordinary,
        ComponentStatus::Independent,
      );
      let Ok(()) = self.buffer.replace_glyph(u32::from(glyph_id));

      Ok(())
    }

    pub fn replace_glyph_inplace(&mut self, glyph_id: GlyphId) -> Result<(), Never> {
      let Ok(()) = self.set_glyph_class(
        glyph_id,
        GlyphPropsFlags::empty(),
        LigatureStatus::Ordinary,
        ComponentStatus::Independent,
      );
      ({
        let explicit_value = match self.buffer.cur_mut(0) {
          Ok(glyph) => glyph,
          Err(limit) => return self.buffer.record_limit(limit),
        };
        explicit_value
      })
      .glyph_id = u32::from(glyph_id);

      Ok(())
    }

    pub fn replace_glyph_with_ligature(
      &mut self,
      glyph_id: GlyphId,
      class_guess: GlyphPropsFlags,
    ) -> Result<(), Never> {
      let Ok(()) = self.set_glyph_class(
        glyph_id,
        class_guess,
        LigatureStatus::Ligature,
        ComponentStatus::Independent,
      );
      let Ok(()) = self.buffer.replace_glyph(u32::from(glyph_id));

      Ok(())
    }

    pub fn output_glyph_for_component(
      &mut self,
      glyph_id: GlyphId,
      class_guess: GlyphPropsFlags,
    ) -> Result<(), Never> {
      let Ok(()) = self.set_glyph_class(
        glyph_id,
        class_guess,
        LigatureStatus::Ordinary,
        ComponentStatus::Component,
      );
      let Ok(()) = self.buffer.output_glyph(u32::from(glyph_id));

      Ok(())
    }
  }
}

use OT::hb_ot_apply_context_t;

pub fn ligate_input(
  ctx: &mut hb_ot_apply_context_t,

  crate::arguments::LigatureInput { count, match_end }: crate::arguments::LigatureInput,
  total_component_count: u8,
  lig_glyph: GlyphId,
) -> Result<(), Never> {
  match ligate_input_checked(
    ctx,
    crate::arguments::LigatureInput { count, match_end },
    total_component_count,
    lig_glyph,
  ) {
    Ok(()) => Ok(()),
    Err(limit) => ctx.buffer.record_limit(limit),
  }
}

fn ligate_input_checked(
  ctx: &mut hb_ot_apply_context_t,
  crate::arguments::LigatureInput { count, match_end }: crate::arguments::LigatureInput,
  total_component_count: u8,
  lig_glyph: GlyphId,
) -> Result<(), crate::BufferLimit> {
  let Ok(()) = ctx.buffer.merge_clusters(ctx.buffer.idx..match_end);

  let first_position = ctx
    .match_positions
    .first()
    .ok_or(crate::BufferLimit::GlyphIndex)?;
  let glyph_2 = ctx.buffer.info.glyph_record(u64::from(*first_position))?;
  let Ok(is_base_glyph) = glyph_2.is_base_glyph();
  let mut is_base_ligature = matches!(is_base_glyph, crate::explicit_answers::GlyphRole::Base);
  let Ok(is_mark) = glyph_2.is_mark();
  let mut is_mark_ligature = matches!(is_mark, MarkClass::Mark);

  for i in 1..count {
    let position = ctx.match_positions.glyph_record(i)?;
    let glyph_i = ctx.buffer.info.glyph_record(u64::from(*position))?;
    let Ok(ctx_is_mark) = glyph_i.is_mark();

    match ctx_is_mark {
      MarkClass::Other => {
        is_base_ligature = false;
        is_mark_ligature = false;
      }
      MarkClass::Mark => {}
    }
  }

  let is_ligature = (is_base_ligature, is_mark_ligature) == (false, false);
  let class = match Flag::from(is_ligature) {
    Flag::Set => GlyphPropsFlags::LIGATURE,
    Flag::Clear => GlyphPropsFlags::empty(),
  };
  let lig_id = match Flag::from(is_ligature) {
    Flag::Set => {
      let Ok(explicit_value) = ctx.buffer.allocate_lig_id();
      explicit_value
    }
    Flag::Clear => 0,
  };
  let first = ctx.buffer.cur_mut(0)?;
  let Ok(mut last_lig_id) = first.lig_id();
  let Ok(mut last_num_comps) = first.lig_num_comps();
  let mut comps_so_far = last_num_comps;

  match Flag::from(is_ligature) {
    Flag::Set => {
      let Ok(()) = first.set_lig_props_for_ligature(crate::arguments::LigatureProperties {
        lig_id,
        lig_num_comps: total_component_count,
      });

      let Ok(()) = ligate_input_checked_general_category(first);
    }
    Flag::Clear => {}
  }

  let Ok(()) = ctx.replace_glyph_with_ligature(lig_glyph, class);

  for i in 1..count {
    let Ok(position) = console_core_number_conversion::index(i);
    let next = match ctx.match_positions.get(position) {
      Some(index) => u64::from(*index),
      None => return Err(crate::BufferLimit::GlyphIndex),
    };
    let skipped = ctx.buffer.idx..next;

    'skipped_glyphs: for _glyph in skipped {
      let Ok(state) = ctx.buffer.state();

      match state {
        BufferState::Ready => {}
        BufferState::Failed(_) => break 'skipped_glyphs,
      }

      match Flag::from(is_ligature) {
        Flag::Set => {
          let cur = ctx.buffer.cur_mut(0)?;
          let Ok(this_comp) = ligate_input_checked_for_glyph(last_num_comps, cur);
          LigatureComponents {
            lig_id,
            comps_so_far,
            last_num_comps,
          }
          .attach(cur, this_comp)?;
        }
        Flag::Clear => {}
      }

      let Ok(()) = ctx.buffer.next_glyph();
    }

    let cur = ctx.buffer.cur(0)?;
    let Ok(cur_lig_id) = cur.lig_id();
    last_lig_id = cur_lig_id;
    let Ok(cur_lig_num_comps) = cur.lig_num_comps();
    last_num_comps = cur_lig_num_comps;
    comps_so_far = u8::wrapping_add(comps_so_far, last_num_comps);

    ctx.buffer.idx = ctx.buffer.idx.wrapping_add(1);
  }

  match (
    Requirements::from(!is_mark_ligature),
    Requirements::from(last_lig_id != 0),
  ) {
    (Requirements::Met, Requirements::Met) => {
      for i in ctx.buffer.idx..ctx.buffer.len {
        let info = ctx.buffer.info.glyph_record_mut(i)?;

        let Ok(info_lig_id) = info.lig_id();

        match Equality::from(last_lig_id == info_lig_id) {
          Equality::Unequal => break,
          Equality::Equal => {}
        }

        let Ok(this_comp) = info.lig_comp();

        match this_comp {
          0 => break,
          _ => {}
        }

        LigatureComponents {
          lig_id,
          comps_so_far,
          last_num_comps,
        }
        .attach(info, this_comp)?;
      }
    }
    (Requirements::Unmet, _) | (_, Requirements::Unmet) => {}
  }

  Ok(())
}

fn ligate_input_checked_general_category(
  first: &mut GlyphInfo,
) -> core::result::Result<(), Never> {
  let Ok(first_general_category) = first.general_category();

  match Equality::from(first_general_category == GeneralCategory::NON_SPACING_MARK) {
    Equality::Equal => {
      let Ok(()) = first.set_general_category(GeneralCategory::OTHER_LETTER);
    }
    Equality::Unequal => {}
  }

  Ok(())
}

fn ligate_input_checked_for_glyph(
  last_num_comps: u8,
  cur: &mut GlyphInfo,
) -> core::result::Result<u8, Never> {
  let Ok(component) = cur.lig_comp();
  Ok(match component {
    0 => last_num_comps,
    _ => component,
  })
}

#[derive(PartialEq)]
enum Ligbase {
  NotChecked,
  MayNotSkip,
  MaySkip,
}

fn ligature_base(
  iter: &skipping_iterator_t<'_, '_, impl Fn(&mut GlyphInfo, u32) -> bool>,
  first_lig_id: u8,
) -> Result<Ligbase, Never> {
  let Ok(out) = iter.buffer.out_info();

  for j in (0..iter.buffer.out_len).rev() {
    let info = match out.font_record(j) {
      Ok(item) => item,
      Err(_out_of_bounds) => return Ok(Ligbase::MayNotSkip),
    };
    let Ok(id) = info.lig_id();

    match Equality::from(id == first_lig_id) {
      Equality::Unequal => break,
      Equality::Equal => {}
    }

    let Ok(component) = info.lig_comp();

    match component {
      0 => {}
      _ => continue,
    }

    let Ok(skip) = iter.may_skip(info);

    match Equality::from(skip == may_skip_t::SKIP_YES) {
      Equality::Equal => return Ok(Ligbase::MaySkip),
      Equality::Unequal => break,
    }
  }

  Ok(Ligbase::MayNotSkip)
}

struct LigatureComponents {
  lig_id: u8,
  comps_so_far: u8,
  last_num_comps: u8,
}

impl LigatureComponents {
  fn attach(self, info: &mut GlyphInfo, this_comp: u8) -> Result<(), crate::BufferLimit> {
    let Self {
      lig_id,
      comps_so_far,
      last_num_comps,
    } = self;

    match Requirements::from(comps_so_far >= last_num_comps) {
      Requirements::Met => {}
      Requirements::Unmet => {
        return Err(crate::BufferLimit::GlyphIndex);
      }
    }

    let new_lig_comp = u8::wrapping_add(
      u8::wrapping_sub(comps_so_far, last_num_comps),
      this_comp.min(last_num_comps),
    );
    let Ok(()) = info.set_lig_props_for_mark(crate::arguments::MarkAttachment {
      lig_id,
      lig_comp: new_lig_comp,
    });
    Ok(())
  }
}

fn match_single_glyph(
  ctx: &mut hb_ot_apply_context_t,
  end_position: &mut u64,
  p_total_component_count: Option<&mut u8>,
) -> Result<GlyphMatch, Never> {
  *end_position = ctx.buffer.idx.wrapping_add(1);
  ctx.match_positions_len = 1;
  let Ok(idx_u32) = console_core_number_conversion::wrapped::<_, u32>(ctx.buffer.idx);
  *match ctx.match_positions.first_mut() {
    Some(first_position) => first_position,
    None => return Ok(GlyphMatch::Mismatched),
  } = idx_u32;

  match_single_glyph_p_total_component_count(ctx, p_total_component_count)
}

fn match_single_glyph_p_total_component_count(
  ctx: &mut hb_ot_apply_context_t,
  p_total_component_count: Option<&mut u8>,
) -> Result<GlyphMatch, Never> {
  match p_total_component_count {
    Some(p_total_component_count_2) => {
      let glyph = match ctx.buffer.cur(0) {
        Ok(info) => info,
        Err(limit) => {
          let Ok(()) = ctx.buffer.record_limit(limit);
          return Ok(GlyphMatch::Mismatched);
        }
      };
      let Ok(components) = glyph.lig_num_comps();
      *p_total_component_count_2 = components;
    }
    None => {}
  }

  Ok(GlyphMatch::Matched)
}
