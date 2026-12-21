use crate::explicit_answers::Orientation;
use console_core_computer_concepts::Equality;
use console_core_font_reading::array::FontSlice;

use crate::hb::buffer::HB_BUFFER_SCRATCH_FLAG_HAS_GPOS_ATTACHMENT;
use crate::hb::ot_layout_common::lookup_flags;
use crate::hb::ot_layout_gpos_table::attach_type;
use crate::hb::ot_layout_gsubgpos::OT::hb_ot_apply_context_t;
use crate::hb::ot_layout_gsubgpos::{Apply, skipping_iterator_t};
use crate::{Direction, GlyphPosition};
use console_core_font_reading::tables::gpos::CursivePosFormat1;

impl Apply for CursivePosFormat1<'_> {
  fn apply_with_external_cache(
    &self,
    ctx: &mut hb_ot_apply_context_t,
    _cache: &crate::hb::ot_layout_gsubgpos::SubtableExternalCache,
  ) -> Result<Option<()>, console_core_never::Never> {
    let Ok(this) = (match ctx.buffer.cur(0) {
      Ok(glyph) => glyph,
      Err(limit) => {
        let Ok(()) = ctx.buffer.record_limit(limit);
        return Ok(None);
      }
    })
    .as_glyph();

    let coverage = match self.coverage() {
      Ok(value) => value,
      Err(_unreadable_font_data) => return Ok(None),
    };
    let index_this = match coverage.get(this) {
      Some(index) => u64::from(index),
      None => return Ok(None),
    };
    let Ok(records) = self.entry_exit_record();
    let Ok(offset_data) = self.offset_data();
    let entry_this = match match match (match records.font_record(index_this) {
      Ok(explicit_value) => explicit_value,
      Err(_out_of_bounds) => return Ok(None),
    })
    .entry_anchor(offset_data)
    {
      Ok(value) => Some(value),
      Err(_missing_anchor) => None,
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };

    let Ok(mut iter) = skipping_iterator_t::new(ctx, crate::explicit_answers::MatchScope::Input);
    let Ok(()) = iter.reset_fast(iter.buffer.idx);

    let mut unsafe_from = 0;

    let Ok(iter_prev) = iter.prev(Some(&mut unsafe_from));

    match iter_prev {
      crate::explicit_answers::Movement::Stopped => {
        let Ok(()) = ctx.buffer.unsafe_to_concat_from_outbuffer(
          Some(unsafe_from),
          Some(ctx.buffer.idx.wrapping_add(1)),
        );
        return Ok(None);
      }
      crate::explicit_answers::Movement::Moved => {}
    }

    let Ok(i) = iter.index();
    let Ok(prev) = (*match iter.buffer.info.font_record(i) {
      Ok(element) => element,
      Err(_out_of_bounds) => return Ok(None),
    })
    .as_glyph();
    let index_prev = {
      let checked_value_3 = match coverage.get(prev) {
        Some(explicit_value) => explicit_value,
        None => return Ok(None),
      };
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(checked_value_3);
      migrated_value
    };
    let Ok(index_prev_index) = console_core_number_conversion::index(index_prev);
    let exit_prev = match records.get(index_prev_index).and_then(|rec| {
      match rec.exit_anchor(offset_data) {
        Ok(value_) => Some(value_),
        Err(_unreadable_font_data) => None,
      }
      .flatten()
    }) {
      Some(exit_prev) => exit_prev,
      None => {
        let Ok(()) = iter.buffer.unsafe_to_concat_from_outbuffer(
          Some({
            let Ok(explicit_value) = iter.index();
            explicit_value
          }),
          Some(iter.buffer.idx.wrapping_add(1)),
        );
        return Ok(None);
      }
    };

    let Ok(ot_tables_resolve_anchor) = ctx.face.ot_tables.resolve_anchor(&exit_prev);
    let (exit_x, exit_y) = ot_tables_resolve_anchor;
    let Ok(ot_tables_resolve_anchor_2) = ctx.face.ot_tables.resolve_anchor(&entry_this);
    let (entry_x, entry_y) = ot_tables_resolve_anchor_2;
    let Ok(exit_x_2) = ctx.scale_x(crate::hb::face::FontUnits(exit_x));
    let Ok(exit_y_2) = ctx.scale_y(crate::hb::face::FontUnits(exit_y));
    let Ok(entry_x_2) = ctx.scale_x(crate::hb::face::FontUnits(entry_x));
    let Ok(entry_y_2) = ctx.scale_y(crate::hb::face::FontUnits(entry_y));

    let direction = ctx.buffer.direction;
    let j = ctx.buffer.idx;
    let Ok(()) = ctx.buffer.unsafe_to_break(Some(i), Some(j.wrapping_add(1)));

    let pos = &mut ctx.buffer.pos;

    match direction {
      Direction::LeftToRight => {
        match pos.font_record_mut(i) {
          Ok(element) => element,
          Err(_out_of_bounds) => return Ok(None),
        }
        .x_advance = i32::wrapping_add(
          exit_x_2,
          match pos.font_record(i) {
            Ok(element) => element,
            Err(_out_of_bounds) => return Ok(None),
          }
          .x_offset,
        );
        let d = i32::wrapping_add(
          entry_x_2,
          match pos.font_record(j) {
            Ok(element) => element,
            Err(_out_of_bounds) => return Ok(None),
          }
          .x_offset,
        );

        {
          let explicit_numeric_amount_5251 = d;
          let explicit_numeric_target_5251 = &mut (match pos.font_record_mut(j) {
            Ok(element) => element,
            Err(_out_of_bounds) => return Ok(None),
          }
          .x_advance);
          *explicit_numeric_target_5251 =
            i32::wrapping_sub(*explicit_numeric_target_5251, explicit_numeric_amount_5251);
        };

        {
          let explicit_numeric_amount_5282 = d;
          let explicit_numeric_target_5282 = &mut (match pos.font_record_mut(j) {
            Ok(element) => element,
            Err(_out_of_bounds) => return Ok(None),
          }
          .x_offset);
          *explicit_numeric_target_5282 =
            i32::wrapping_sub(*explicit_numeric_target_5282, explicit_numeric_amount_5282);
        };
      }
      Direction::RightToLeft => {
        let d = i32::wrapping_add(
          exit_x_2,
          match pos.font_record(i) {
            Ok(element) => element,
            Err(_out_of_bounds) => return Ok(None),
          }
          .x_offset,
        );

        {
          let explicit_numeric_amount_5398 = d;
          let explicit_numeric_target_5398 = &mut (match pos.font_record_mut(i) {
            Ok(element) => element,
            Err(_out_of_bounds) => return Ok(None),
          }
          .x_advance);
          *explicit_numeric_target_5398 =
            i32::wrapping_sub(*explicit_numeric_target_5398, explicit_numeric_amount_5398);
        };

        {
          let explicit_numeric_amount_5429 = d;
          let explicit_numeric_target_5429 = &mut (match pos.font_record_mut(i) {
            Ok(element) => element,
            Err(_out_of_bounds) => return Ok(None),
          }
          .x_offset);
          *explicit_numeric_target_5429 =
            i32::wrapping_sub(*explicit_numeric_target_5429, explicit_numeric_amount_5429);
        };

        match pos.font_record_mut(j) {
          Ok(element) => element,
          Err(_out_of_bounds) => return Ok(None),
        }
        .x_advance = i32::wrapping_add(
          entry_x_2,
          match pos.font_record(j) {
            Ok(element) => element,
            Err(_out_of_bounds) => return Ok(None),
          }
          .x_offset,
        );
      }
      Direction::TopToBottom => {
        match pos.font_record_mut(i) {
          Ok(element) => element,
          Err(_out_of_bounds) => return Ok(None),
        }
        .y_advance = i32::wrapping_add(
          exit_y_2,
          match pos.font_record(i) {
            Ok(element) => element,
            Err(_out_of_bounds) => return Ok(None),
          }
          .y_offset,
        );
        let d = i32::wrapping_add(
          entry_y_2,
          match pos.font_record(j) {
            Ok(element) => element,
            Err(_out_of_bounds) => return Ok(None),
          }
          .y_offset,
        );

        {
          let explicit_numeric_amount_5657 = d;
          let explicit_numeric_target_5657 = &mut (match pos.font_record_mut(j) {
            Ok(element) => element,
            Err(_out_of_bounds) => return Ok(None),
          }
          .y_advance);
          *explicit_numeric_target_5657 =
            i32::wrapping_sub(*explicit_numeric_target_5657, explicit_numeric_amount_5657);
        };

        {
          let explicit_numeric_amount_5688 = d;
          let explicit_numeric_target_5688 = &mut (match pos.font_record_mut(j) {
            Ok(element) => element,
            Err(_out_of_bounds) => return Ok(None),
          }
          .y_offset);
          *explicit_numeric_target_5688 =
            i32::wrapping_sub(*explicit_numeric_target_5688, explicit_numeric_amount_5688);
        };
      }
      Direction::BottomToTop => {
        let d = i32::wrapping_add(
          exit_y_2,
          match pos.font_record(i) {
            Ok(element) => element,
            Err(_out_of_bounds) => return Ok(None),
          }
          .y_offset,
        );

        {
          let explicit_numeric_amount_5804 = d;
          let explicit_numeric_target_5804 = &mut (match pos.font_record_mut(i) {
            Ok(element) => element,
            Err(_out_of_bounds) => return Ok(None),
          }
          .y_advance);
          *explicit_numeric_target_5804 =
            i32::wrapping_sub(*explicit_numeric_target_5804, explicit_numeric_amount_5804);
        };

        {
          let explicit_numeric_amount_5835 = d;
          let explicit_numeric_target_5835 = &mut (match pos.font_record_mut(i) {
            Ok(element) => element,
            Err(_out_of_bounds) => return Ok(None),
          }
          .y_offset);
          *explicit_numeric_target_5835 =
            i32::wrapping_sub(*explicit_numeric_target_5835, explicit_numeric_amount_5835);
        };

        match pos.font_record_mut(j) {
          Ok(element) => element,
          Err(_out_of_bounds) => return Ok(None),
        }
        .y_advance = entry_y_2;
      }
      Direction::Invalid => {}
    }

    attach_cursive(
      ctx,
      CursiveLink {
        child: i,
        parent: j,
      },
      CursiveOffsets {
        entry_x: entry_x_2,
        entry_y: entry_y_2,
        exit_x: exit_x_2,
        exit_y: exit_y_2,
      },
    )
  }
}

struct CursiveLink {
  child: u64,
  parent: u64,
}

fn reverse_cursive_minor_offset(
  positions: &mut [GlyphPosition],
  link: CursiveLink,
  direction: Direction,
) -> Result<(), console_core_never::Never> {
  let mut links = alloc::vec::Vec::new();
  let mut child = link.child;

  let Ok(attachment_steps) = console_core_number_conversion::fixed_index(positions.len());

  for _step in 0..attachment_steps {
    let Ok(index) = console_core_number_conversion::index(child);
    let source = match positions.get_mut(index) {
      Some(glyph) => glyph,
      None => break,
    };
    let Ok(chain) = source.attach_chain();
    let Ok(kind) = source.attach_type();

    match (chain, kind & attach_type::CURSIVE) {
      (0, _) | (_, 0) => break,
      _ => {}
    }

    let Ok(()) = source.set_attach_chain(0);
    let parent = match child.checked_add_signed(i64::from(chain)) {
      Some(target) => target,
      None => break,
    };

    match parent.cmp(&link.parent) {
      core::cmp::Ordering::Equal => break,
      core::cmp::Ordering::Less | core::cmp::Ordering::Greater => {}
    }

    links.push((child, parent, chain, kind));
    child = parent;
  }

  let Ok(orientation) = direction.is_horizontal();

  for (from, to, chain, kind) in links.into_iter().rev() {
    let Ok(source_index) = console_core_number_conversion::index(from);
    let Ok(target_index) = console_core_number_conversion::index(to);
    let offset = match positions.get(source_index) {
      Some(source) => match orientation {
        Orientation::Horizontal => source.y_offset,
        Orientation::Vertical => source.x_offset,
      },
      None => continue,
    };
    let target = match positions.get_mut(target_index) {
      Some(glyph) => glyph,
      None => continue,
    };

    match orientation {
      Orientation::Horizontal => target.y_offset = offset.wrapping_neg(),
      Orientation::Vertical => target.x_offset = offset.wrapping_neg(),
    }

    let Ok(()) = target.set_attach_chain(chain.wrapping_neg());
    let Ok(()) = target.set_attach_type(kind);
  }

  Ok(())
}

fn attach_cursive(
  ctx: &mut hb_ot_apply_context_t,
  CursiveLink {
    child: i,
    parent: j,
  }: CursiveLink,
  CursiveOffsets {
    entry_x: entry_x_2,
    entry_y: entry_y_2,
    exit_x: exit_x_2,
    exit_y: exit_y_2,
  }: CursiveOffsets,
) -> Result<Option<()>, console_core_never::Never> {
  let direction = ctx.buffer.direction;
  let pos = &mut ctx.buffer.pos;
  let mut child = i;
  let mut parent = j;
  let mut x_offset = i32::wrapping_sub(entry_x_2, exit_x_2);
  let mut y_offset = i32::wrapping_sub(entry_y_2, exit_y_2);

  let Ok(lookup_props_u16) = console_core_number_conversion::wrapped::<_, u16>(ctx.lookup_props);

  match Equality::from(lookup_props_u16 & lookup_flags::RIGHT_TO_LEFT == 0) {
    Equality::Equal => {
      core::mem::swap(&mut child, &mut parent);
      x_offset = (x_offset).wrapping_neg();
      y_offset = (y_offset).wrapping_neg();
    }
    Equality::Unequal => {}
  }

  let Ok(()) = reverse_cursive_minor_offset(pos, CursiveLink { child, parent }, direction);

  let Ok(()) = (*match pos.font_record_mut(child) {
    Ok(element) => element,
    Err(_out_of_bounds) => return Ok(None),
  })
  .set_attach_type(attach_type::CURSIVE);
  let Ok(()) = (*match pos.font_record_mut(child) {
    Ok(element) => element,
    Err(_out_of_bounds) => return Ok(None),
  })
  .set_attach_chain({
    let Ok(parent_i64) = console_core_number_conversion::wrapped::<_, i64>(parent);
    let Ok(child_i64) = console_core_number_conversion::wrapped::<_, i64>(child);
    let Ok(migrated_value) =
      console_core_number_conversion::wrapped::<_, i16>(parent_i64.wrapping_sub(child_i64));
    migrated_value
  });

  ctx.buffer.scratch_flags |= HB_BUFFER_SCRATCH_FLAG_HAS_GPOS_ATTACHMENT;

  let Ok(is_horizontal) = direction.is_horizontal();

  match is_horizontal {
    Orientation::Horizontal => {
      match pos.font_record_mut(child) {
        Ok(element) => element,
        Err(_out_of_bounds) => return Ok(None),
      }
      .y_offset = y_offset;
    }
    Orientation::Vertical => {
      match pos.font_record_mut(child) {
        Ok(element) => element,
        Err(_out_of_bounds) => return Ok(None),
      }
      .x_offset = x_offset;
    }
  }

  match Equality::from(
    ({
      let Ok(explicit_value) = (*match pos.font_record(parent) {
        Ok(element) => element,
        Err(_out_of_bounds) => return Ok(None),
      })
      .attach_chain();
      explicit_value
    }) == ({
      let Ok(explicit_value) = (*match pos.font_record(child) {
        Ok(element) => element,
        Err(_out_of_bounds) => return Ok(None),
      })
      .attach_chain();
      explicit_value
    })
    .wrapping_neg(),
  ) {
    Equality::Equal => {
      let Ok(()) = (*match pos.font_record_mut(parent) {
        Ok(element) => element,
        Err(_out_of_bounds) => return Ok(None),
      })
      .set_attach_chain(0);

      let Ok(direction_is_horizontal) = direction.is_horizontal();

      match direction_is_horizontal {
        Orientation::Horizontal => {
          match pos.font_record_mut(parent) {
            Ok(element) => element,
            Err(_out_of_bounds) => return Ok(None),
          }
          .y_offset = 0;
        }
        Orientation::Vertical => {
          match pos.font_record_mut(parent) {
            Ok(element) => element,
            Err(_out_of_bounds) => return Ok(None),
          }
          .x_offset = 0;
        }
      }
    }
    Equality::Unequal => {}
  }

  ctx.buffer.idx = ctx.buffer.idx.wrapping_add(1);

  Ok(Some(()))
}

struct CursiveOffsets {
  entry_x: i32,
  entry_y: i32,
  exit_x: i32,
  exit_y: i32,
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn reversal_uses_each_original_minor_offset_once() {
    let mut positions = [GlyphPosition::default(); 3];

    for (glyph, offset) in positions.iter_mut().zip([2, 5, 7]) {
      let Ok(()) = glyph.set_attach_chain(1);
      let Ok(()) = glyph.set_attach_type(attach_type::CURSIVE);
      glyph.y_offset = offset;
    }

    let Ok(()) = reverse_cursive_minor_offset(
      &mut positions,
      CursiveLink {
        child: 0,
        parent: 4,
      },
      Direction::LeftToRight,
    );
    let [first, second, last] = positions;
    assert_eq!(first.attach_chain(), Ok(0));
    assert_eq!(second.attach_chain(), Ok(-1));
    assert_eq!(last.attach_chain(), Ok(-1));
    assert_eq!((second.y_offset, last.y_offset), (-2, -5));
  }
}
