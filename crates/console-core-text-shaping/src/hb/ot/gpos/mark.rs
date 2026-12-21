use crate::explicit_answers::{Acceptance, PatternMatch, UpperBound};
use console_core_computer_concepts::Equality;
use console_core_font_reading::array::FontSlice;
use console_core_never::Never;

use crate::hb::buffer::{HB_BUFFER_SCRATCH_FLAG_HAS_GPOS_ATTACHMENT, hb_buffer_t};
use crate::hb::ot_layout_common::lookup_flags;
use crate::hb::ot_layout_gpos_table::attach_type;
use crate::hb::ot_layout_gsubgpos::OT::hb_ot_apply_context_t;
use crate::hb::ot_layout_gsubgpos::{Apply, MatchSource, match_t, skipping_iterator_t};
use console_core_font_reading::tables::gpos::{
  AnchorTable, MarkArray, MarkBasePosFormat1, MarkLigPosFormat1, MarkMarkPosFormat1,
};

trait MarkArrayExt {
  fn apply(
    &self,
    ctx: &mut hb_ot_apply_context_t,
    base_anchor: &AnchorTable,
    mark_anchor: &AnchorTable,
    glyph_pos: u64,
  ) -> Option<()>;
}

impl MarkArrayExt for MarkArray<'_> {
  fn apply(
    &self,
    ctx: &mut hb_ot_apply_context_t,
    base_anchor: &AnchorTable,
    mark_anchor: &AnchorTable,
    glyph_pos: u64,
  ) -> Option<()> {
    let (base_x, base_y) = {
      let Ok(explicit_value) = ctx.face.ot_tables.resolve_anchor(base_anchor);
      explicit_value
    };
    let (mark_x, mark_y) = {
      let Ok(explicit_value) = ctx.face.ot_tables.resolve_anchor(mark_anchor);
      explicit_value
    };
    let Ok(x_offset) = ctx.scale_x(crate::hb::face::FontUnits(base_x - mark_x));
    let Ok(y_offset) = ctx.scale_y(crate::hb::face::FontUnits(base_y - mark_y));

    let Ok(()) = ctx
      .buffer
      .unsafe_to_break(Some(glyph_pos), Some(ctx.buffer.idx.wrapping_add(1)));

    let idx = ctx.buffer.idx;
    let pos = match ctx.buffer.cur_pos_mut() {
      Ok(glyph) => glyph,
      Err(limit) => {
        let Ok(()) = ctx.buffer.record_limit(limit);
        return None;
      }
    };
    pos.x_offset = x_offset;
    pos.y_offset = y_offset;
    let Ok(()) = pos.set_attach_type(attach_type::MARK);
    let Ok(()) = pos.set_attach_chain({
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, i16>(
        ({
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, i64>(glyph_pos);
          migrated_value
        })
        .wrapping_sub({
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, i64>(idx);
          migrated_value
        }),
      );
      migrated_value
    });

    ctx.buffer.scratch_flags |= HB_BUFFER_SCRATCH_FLAG_HAS_GPOS_ATTACHMENT;
    ctx.buffer.idx = ctx.buffer.idx.wrapping_add(1);

    Some(())
  }
}

impl Apply for MarkBasePosFormat1<'_> {
  fn apply_with_external_cache(
    &self,
    ctx: &mut hb_ot_apply_context_t,
    _cache: &crate::hb::ot_layout_gsubgpos::SubtableExternalCache,
  ) -> Result<Option<()>, Never> {
    let Ok(mark_glyph) = (match ctx.buffer.cur(0) {
      Ok(glyph) => glyph,
      Err(limit) => {
        let Ok(()) = ctx.buffer.record_limit(limit);
        return Ok(None);
      }
    })
    .as_glyph();
    let mark_index = match (match match self.mark_coverage() {
      Ok(value_) => Some(value_),
      Err(_unreadable_font_data) => None,
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    })
    .get(mark_glyph)
    {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };

    let base_coverage = match match self.base_coverage() {
      Ok(value_) => Some(value_),
      Err(_unreadable_font_data) => None,
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };
    let Ok(idx_u32) = console_core_number_conversion::wrapped::<_, u32>(ctx.buffer.idx);

    match UpperBound::from(ctx.last_base_until > idx_u32) {
      UpperBound::Above => {
        ctx.last_base_until = 0;
        ctx.last_base = None;
      }
      UpperBound::NotAbove => {}
    }

    let last_base_until = ctx.last_base_until;
    let mut last_base = ctx.last_base;
    let Ok(mut iter) = skipping_iterator_t::new(ctx, crate::explicit_answers::MatchScope::Input);
    let Ok(()) = iter.set_lookup_props(u32::from(lookup_flags::IGNORE_MARKS));

    let mut j = iter.buffer.idx;

    let Ok(last_base_until_u64) =
      console_core_number_conversion::wrapped::<_, u64>(last_base_until);

    for _ in (::core::ops::Range {
      start: last_base_until_u64,
      end: j,
    })
    .rev()
    {
      let Ok(mut _match) = iter.match_at(j.wrapping_sub(1), MatchSource::Info);

      match Equality::from(_match == match_t::Matched) {
        Equality::Equal => {
          let previous = j.wrapping_sub(1);
          let Ok(accepted) = accept(iter.buffer, previous);
          let info = match iter.buffer.info.font_record(previous) {
            Ok(glyph) => glyph,
            Err(_out_of_bounds) => return Ok(None),
          };
          let Ok(gid) = info.as_glyph();

          match crate::explicit_answers::Requirements::from(
            matches!(accepted, Acceptance::Rejected) && base_coverage.get(gid).is_none(),
          ) {
            crate::explicit_answers::Requirements::Met => _match = match_t::Skip,
            crate::explicit_answers::Requirements::Unmet => {}
          }
        }
        Equality::Unequal => {}
      }

      match Equality::from(_match == match_t::Matched) {
        Equality::Equal => {
          last_base = j.checked_sub(1);
          break;
        }
        Equality::Unequal => {}
      }

      j = (::core::num::Wrapping(j) - ::core::num::Wrapping(1)).0;
    }

    let Ok(idx_u32_2) = console_core_number_conversion::wrapped::<_, u32>(ctx.buffer.idx);
    ctx.last_base_until = idx_u32_2;
    ctx.last_base = last_base;

    let idx = match ctx.last_base {
      Some(base) => {
        let Ok(index) = console_core_number_conversion::wrapped::<_, u32>(base);
        index
      }
      None => {
        let Ok(()) = ctx
          .buffer
          .unsafe_to_concat_from_outbuffer(Some(0), Some(ctx.buffer.idx.wrapping_add(1)));
        return Ok(None);
      }
    };

    attach_to_base(self, ctx, idx, mark_index)
  }
}

#[must_use]
fn accept(buffer: &hb_buffer_t, idx: u64) -> Result<Acceptance, Never> {
  let current = match buffer.info.font_record(idx) {
    Ok(glyph) => glyph,
    Err(_out_of_bounds) => return Ok(Acceptance::Rejected),
  };
  let Ok(multiplied) = current.multiplied();
  let Ok(component) = current.lig_comp();

  match crate::explicit_answers::Alternatives::from(
    !matches!(
      multiplied,
      crate::explicit_answers::Multiplication::Multiplied
    ) || component == 0
      || idx == 0,
  ) {
    crate::explicit_answers::Alternatives::Any => return Ok(Acceptance::Accepted),
    crate::explicit_answers::Alternatives::None => {}
  }

  let previous = match buffer.info.font_record(idx.wrapping_sub(1)) {
    Ok(glyph) => glyph,
    Err(_out_of_bounds) => return Ok(Acceptance::Rejected),
  };
  let Ok(mark) = previous.is_mark();
  let Ok(prior_multiplied) = previous.multiplied();
  let Ok(id) = current.lig_id();
  let Ok(prior_id) = previous.lig_id();
  let Ok(prior_component) = previous.lig_comp();
  Ok(Acceptance::from(
    matches!(mark, crate::explicit_answers::MarkClass::Mark)
      || !matches!(
        prior_multiplied,
        crate::explicit_answers::Multiplication::Multiplied
      )
      || id != prior_id
      || component != prior_component.wrapping_add(1),
  ))
}

impl Apply for MarkMarkPosFormat1<'_> {
  fn apply_with_external_cache(
    &self,
    ctx: &mut hb_ot_apply_context_t,
    _cache: &crate::hb::ot_layout_gsubgpos::SubtableExternalCache,
  ) -> Result<Option<()>, Never> {
    let Ok(mark1_glyph) = (match ctx.buffer.cur(0) {
      Ok(glyph) => glyph,
      Err(limit) => {
        let Ok(()) = ctx.buffer.record_limit(limit);
        return Ok(None);
      }
    })
    .as_glyph();
    let mark1_index = match (match match self.mark1_coverage() {
      Ok(value_) => Some(value_),
      Err(_unreadable_font_data) => None,
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    })
    .get(mark1_glyph)
    {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };
    let lookup_props = ctx.lookup_props;

    let Ok(mut iter) = skipping_iterator_t::new(ctx, crate::explicit_answers::MatchScope::Input);
    let Ok(()) = iter.reset_fast(iter.buffer.idx);
    let Ok(()) = iter.set_lookup_props(lookup_props & !u32::from(lookup_flags::IGNORE_FLAGS));

    let mut unsafe_from = 0;

    let Ok(prev) = iter.prev(Some(&mut unsafe_from));

    match prev {
      crate::explicit_answers::Movement::Stopped => {
        let Ok(()) = iter.buffer.unsafe_to_concat_from_outbuffer(
          Some(unsafe_from),
          Some(iter.buffer.idx.wrapping_add(1)),
        );
        return Ok(None);
      }
      crate::explicit_answers::Movement::Moved => {}
    }

    let Ok(iter_idx) = iter.index();

    let Ok(is_mark) = (*match ctx.buffer.info.font_record(iter_idx) {
      Ok(element) => element,
      Err(_out_of_bounds) => return Ok(None),
    })
    .is_mark();

    match is_mark {
      crate::explicit_answers::MarkClass::Other => {
        let Ok(()) = ctx
          .buffer
          .unsafe_to_concat_from_outbuffer(Some(iter_idx), Some(ctx.buffer.idx.wrapping_add(1)));
        return Ok(None);
      }
      crate::explicit_answers::MarkClass::Mark => {}
    }

    let Ok(id1) = (match ctx.buffer.cur(0) {
      Ok(glyph) => glyph,
      Err(limit) => {
        let Ok(()) = ctx.buffer.record_limit(limit);
        return Ok(None);
      }
    })
    .lig_id();
    let Ok(id2) = (*match ctx.buffer.info.font_record(iter_idx) {
      Ok(element) => element,
      Err(_out_of_bounds) => return Ok(None),
    })
    .lig_id();
    let Ok(comp1) = (match ctx.buffer.cur(0) {
      Ok(glyph) => glyph,
      Err(limit) => {
        let Ok(()) = ctx.buffer.record_limit(limit);
        return Ok(None);
      }
    })
    .lig_comp();
    let Ok(comp2) = (*match ctx.buffer.info.font_record(iter_idx) {
      Ok(element) => element,
      Err(_out_of_bounds) => return Ok(None),
    })
    .lig_comp();

    let matches = match Equality::from(id1 == id2) {
      Equality::Equal => id1 == 0 || comp1 == comp2,
      Equality::Unequal => (id1 > 0 && comp1 == 0) || (id2 > 0 && comp2 == 0),
    };

    match PatternMatch::from(matches) {
      PatternMatch::Mismatched => {
        let Ok(()) = ctx
          .buffer
          .unsafe_to_concat_from_outbuffer(Some(iter_idx), Some(ctx.buffer.idx.wrapping_add(1)));
        return Ok(None);
      }
      PatternMatch::Matched => {}
    }

    attach_to_mark(self, ctx, iter_idx, mark1_index)
  }
}

impl Apply for MarkLigPosFormat1<'_> {
  fn apply_with_external_cache(
    &self,
    ctx: &mut hb_ot_apply_context_t,
    _cache: &crate::hb::ot_layout_gsubgpos::SubtableExternalCache,
  ) -> Result<Option<()>, Never> {
    let Ok(mark_glyph) = (match ctx.buffer.cur(0) {
      Ok(glyph) => glyph,
      Err(limit) => {
        let Ok(()) = ctx.buffer.record_limit(limit);
        return Ok(None);
      }
    })
    .as_glyph();
    let mark_index = {
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(
        match (match match self.mark_coverage() {
          Ok(value_) => Some(value_),
          Err(_unreadable_font_data) => None,
        } {
          Some(explicit_value) => explicit_value,
          None => return Ok(None),
        })
        .get(mark_glyph)
        {
          Some(explicit_value) => explicit_value,
          None => return Ok(None),
        },
      );
      migrated_value
    };

    let Ok(idx_u32) = console_core_number_conversion::wrapped::<_, u32>(ctx.buffer.idx);

    match UpperBound::from(ctx.last_base_until > idx_u32) {
      UpperBound::Above => {
        ctx.last_base_until = 0;
        ctx.last_base = None;
      }
      UpperBound::NotAbove => {}
    }

    let last_base_until = ctx.last_base_until;
    let mut last_base = ctx.last_base;

    let Ok(mut iter) = skipping_iterator_t::new(ctx, crate::explicit_answers::MatchScope::Input);
    let Ok(()) = iter.set_lookup_props(u32::from(lookup_flags::IGNORE_MARKS));

    let mut j = iter.buffer.idx;

    let Ok(last_base_until_u64) =
      console_core_number_conversion::wrapped::<_, u64>(last_base_until);

    for _ in (::core::ops::Range {
      start: last_base_until_u64,
      end: j,
    })
    .rev()
    {
      let Ok(mut _match) = iter.match_at(j.wrapping_sub(1), MatchSource::Info);

      match Equality::from(_match == match_t::Matched) {
        Equality::Equal => {
          last_base = j.checked_sub(1);
          break;
        }
        Equality::Unequal => {}
      }

      j = (::core::num::Wrapping(j) - ::core::num::Wrapping(1)).0;
    }

    let Ok(idx_u32_2) = console_core_number_conversion::wrapped::<_, u32>(ctx.buffer.idx);
    ctx.last_base_until = idx_u32_2;
    ctx.last_base = last_base;

    let idx = match ctx.last_base {
      Some(base) => base,
      None => {
        let Ok(()) = ctx
          .buffer
          .unsafe_to_concat_from_outbuffer(Some(0), Some(ctx.buffer.idx.wrapping_add(1)));
        return Ok(None);
      }
    };

    attach_to_ligature(
      self,
      ctx,
      self::AttachToLigatureArguments { idx, mark_index },
    )
  }
}

fn attach_to_base(
  table: &MarkBasePosFormat1,
  ctx: &mut hb_ot_apply_context_t,
  idx: u32,
  mark_index: u16,
) -> Result<Option<()>, Never> {
  let info = &ctx.buffer.info;

  let Ok(base_glyph) = match info.font_record(u64::from(idx)) {
    Ok(element) => element,
    Err(_out_of_bounds) => return Ok(None),
  }
  .as_glyph();
  let base_index = match (match match table.base_coverage() {
    Ok(value_) => Some(value_),
    Err(_unreadable_font_data) => None,
  } {
    Some(explicit_value) => explicit_value,
    None => return Ok(None),
  })
  .get(base_glyph)
  {
    Some(base_index) => base_index,
    None => {
      let Ok(idx_u64) = console_core_number_conversion::wrapped::<_, u64>(idx);
      let Ok(()) = ctx
        .buffer
        .unsafe_to_concat_from_outbuffer(Some(idx_u64), Some(ctx.buffer.idx.wrapping_add(1)));
      return Ok(None);
    }
  };

  let mark_array = match match table.mark_array() {
    Ok(value_) => Some(value_),
    Err(_unreadable_font_data) => None,
  } {
    Some(explicit_value) => explicit_value,
    None => return Ok(None),
  };
  let Ok(mark_records) = mark_array.mark_records();
  let mark_record = match mark_records.font_record(u64::from(mark_index)) {
    Ok(explicit_value) => explicit_value,
    Err(_out_of_bounds) => return Ok(None),
  };
  let Ok(mark_array_offset_data) = mark_array.offset_data();
  let mark_anchor = match match mark_record.mark_anchor(mark_array_offset_data) {
    Ok(value_) => Some(value_),
    Err(_unreadable_font_data) => None,
  } {
    Some(explicit_value) => explicit_value,
    None => return Ok(None),
  };

  let base_array = match match table.base_array() {
    Ok(value_) => Some(value_),
    Err(_unreadable_font_data) => None,
  } {
    Some(explicit_value) => explicit_value,
    None => return Ok(None),
  };
  let Ok(base_records) = base_array.base_records();
  let Ok(base_index_u64) = console_core_number_conversion::wrapped::<_, u64>(base_index);
  let base_record = match match base_records.get(base_index_u64) {
    Ok(value_) => Some(value_),
    Err(_unreadable_font_data) => None,
  } {
    Some(explicit_value) => explicit_value,
    None => return Ok(None),
  };
  let Ok(base_array_offset_data) = base_array.offset_data();
  let Ok(base_anchors) = base_record.base_anchors(base_array_offset_data);
  let base_anchor = match match match base_anchors.get({
    let Ok(mark_class) = mark_record.mark_class();
    let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(mark_class);
    migrated_value
  }) {
    Ok(value_) => Some(value_),
    Err(_unreadable_font_data) => None,
  } {
    Some(explicit_value) => explicit_value,
    None => return Ok(None),
  } {
    Some(explicit_value) => explicit_value,
    None => return Ok(None),
  };

  let Ok(idx_u64_2) = console_core_number_conversion::wrapped::<_, u64>(idx);
  Ok(mark_array.apply(ctx, &base_anchor, &mark_anchor, idx_u64_2))
}

fn attach_to_mark(
  table: &MarkMarkPosFormat1,
  ctx: &mut hb_ot_apply_context_t,
  iter_idx: u64,
  mark1_index: u16,
) -> Result<Option<()>, Never> {
  let Ok(mark2_glyph) = (*match ctx.buffer.info.font_record(iter_idx) {
    Ok(element) => element,
    Err(_out_of_bounds) => return Ok(None),
  })
  .as_glyph();
  let mark2_index = match (match match table.mark2_coverage() {
    Ok(value_) => Some(value_),
    Err(_unreadable_font_data) => None,
  } {
    Some(explicit_value) => explicit_value,
    None => return Ok(None),
  })
  .get(mark2_glyph)
  {
    Some(explicit_value) => explicit_value,
    None => return Ok(None),
  };

  let mark1_array = match match table.mark1_array() {
    Ok(value_) => Some(value_),
    Err(_unreadable_font_data) => None,
  } {
    Some(explicit_value) => explicit_value,
    None => return Ok(None),
  };
  let Ok(mark_records) = mark1_array.mark_records();
  let mark1_record = match mark_records.font_record(u64::from(mark1_index)) {
    Ok(explicit_value) => explicit_value,
    Err(_out_of_bounds) => return Ok(None),
  };
  let Ok(mark1_array_offset_data) = mark1_array.offset_data();
  let mark1_anchor = match match mark1_record.mark_anchor(mark1_array_offset_data) {
    Ok(value_) => Some(value_),
    Err(_unreadable_font_data) => None,
  } {
    Some(explicit_value) => explicit_value,
    None => return Ok(None),
  };

  let base_array = match match table.mark2_array() {
    Ok(value_) => Some(value_),
    Err(_unreadable_font_data) => None,
  } {
    Some(explicit_value) => explicit_value,
    None => return Ok(None),
  };
  let Ok(mark2_records) = base_array.mark2_records();
  let Ok(mark2_index_u64) = console_core_number_conversion::wrapped::<_, u64>(mark2_index);
  let base_record = match match mark2_records.get(mark2_index_u64) {
    Ok(value_) => Some(value_),
    Err(_unreadable_font_data) => None,
  } {
    Some(explicit_value) => explicit_value,
    None => return Ok(None),
  };
  let Ok(base_array_offset_data) = base_array.offset_data();
  let Ok(mark2_anchors) = base_record.mark2_anchors(base_array_offset_data);
  let base_anchor = match match match mark2_anchors.get({
    let Ok(mark_class) = mark1_record.mark_class();
    let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(mark_class);
    migrated_value
  }) {
    Ok(value_) => Some(value_),
    Err(_unreadable_font_data) => None,
  } {
    Some(explicit_value) => explicit_value,
    None => return Ok(None),
  } {
    Some(explicit_value) => explicit_value,
    None => return Ok(None),
  };

  Ok(mark1_array.apply(ctx, &base_anchor, &mark1_anchor, iter_idx))
}

fn attach_to_ligature(
  table: &MarkLigPosFormat1,
  ctx: &mut hb_ot_apply_context_t,
  AttachToLigatureArguments { idx, mark_index }: AttachToLigatureArguments,
) -> Result<Option<()>, Never> {
  let Ok(lig_glyph) = (*match ctx.buffer.info.font_record(idx) {
    Ok(element) => element,
    Err(_out_of_bounds) => return Ok(None),
  })
  .as_glyph();
  let lig_index = match (match match table.ligature_coverage() {
    Ok(value_) => Some(value_),
    Err(_unreadable_font_data) => None,
  } {
    Some(explicit_value) => explicit_value,
    None => return Ok(None),
  })
  .get(lig_glyph)
  {
    Some(lig_index) => lig_index,
    None => {
      let Ok(()) = ctx
        .buffer
        .unsafe_to_concat_from_outbuffer(Some(idx), Some(ctx.buffer.idx.wrapping_add(1)));
      return Ok(None);
    }
  };
  let Ok(ligature_attaches) = (match match table.ligature_array() {
    Ok(value_) => Some(value_),
    Err(_unreadable_font_data) => None,
  } {
    Some(explicit_value) => explicit_value,
    None => return Ok(None),
  })
  .ligature_attaches();
  let Ok(lig_index_u64) = console_core_number_conversion::wrapped::<_, u64>(lig_index);
  let lig_attach = match match ligature_attaches.get(lig_index_u64) {
    Ok(value_) => Some(value_),
    Err(_unreadable_font_data) => None,
  } {
    Some(explicit_value) => explicit_value,
    None => return Ok(None),
  };

  let Ok(comp_count) = lig_attach.component_count();

  match comp_count {
    0 => {
      let Ok(()) = ctx
        .buffer
        .unsafe_to_concat_from_outbuffer(Some(idx), Some(ctx.buffer.idx.wrapping_add(1)));
      return Ok(None);
    }
    _ => {}
  }

  let Ok(lig_id) = (*match ctx.buffer.info.font_record(idx) {
    Ok(element) => element,
    Err(_out_of_bounds) => return Ok(None),
  })
  .lig_id();
  let Ok(mark_id) = (match ctx.buffer.cur(0) {
    Ok(glyph) => glyph,
    Err(limit) => {
      let Ok(()) = ctx.buffer.record_limit(limit);
      return Ok(None);
    }
  })
  .lig_id();
  let mark_comp = u16::from({
    let Ok(explicit_value) = (match ctx.buffer.cur(0) {
      Ok(glyph) => glyph,
      Err(limit) => {
        let Ok(()) = ctx.buffer.record_limit(limit);
        return Ok(None);
      }
    })
    .lig_comp();
    explicit_value
  });
  let matches = lig_id != 0 && lig_id == mark_id && mark_comp > 0;
  let comp_index = u16::wrapping_sub(
    match PatternMatch::from(matches) {
      PatternMatch::Matched => mark_comp.min(comp_count),
      PatternMatch::Mismatched => comp_count,
    },
    1,
  );

  let mark_array = match match table.mark_array() {
    Ok(value_) => Some(value_),
    Err(_unreadable_font_data) => None,
  } {
    Some(explicit_value) => explicit_value,
    None => return Ok(None),
  };
  let Ok(mark_records) = mark_array.mark_records();
  let mark_record = match mark_records.font_record(mark_index) {
    Ok(explicit_value) => explicit_value,
    Err(_out_of_bounds) => return Ok(None),
  };
  let Ok(mark_array_offset_data) = mark_array.offset_data();
  let mark_anchor = match match mark_record.mark_anchor(mark_array_offset_data) {
    Ok(value_) => Some(value_),
    Err(_unreadable_font_data) => None,
  } {
    Some(explicit_value) => explicit_value,
    None => return Ok(None),
  };

  let Ok(component_records) = lig_attach.component_records();
  let Ok(comp_index_u64) = console_core_number_conversion::wrapped::<_, u64>(comp_index);
  let base_record = match match component_records.get(comp_index_u64) {
    Ok(value_) => Some(value_),
    Err(_unreadable_font_data) => None,
  } {
    Some(explicit_value) => explicit_value,
    None => return Ok(None),
  };
  let Ok(lig_attach_offset_data) = lig_attach.offset_data();
  let Ok(ligature_anchors) = base_record.ligature_anchors(lig_attach_offset_data);
  let base_anchor = match match match ligature_anchors.get({
    let Ok(mark_class) = mark_record.mark_class();
    let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(mark_class);
    migrated_value
  }) {
    Ok(value_) => Some(value_),
    Err(_unreadable_font_data) => None,
  } {
    Some(explicit_value) => explicit_value,
    None => return Ok(None),
  } {
    Some(explicit_value) => explicit_value,
    None => return Ok(None),
  };

  Ok(mark_array.apply(ctx, &base_anchor, &mark_anchor, idx))
}

struct AttachToLigatureArguments {
  idx: u64,
  mark_index: u64,
}
