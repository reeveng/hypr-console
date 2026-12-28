use super::Shaper;
use super::buffer::*;
use super::font_funcs::FontFuncsDispatch;
use super::ot_layout::*;
use super::ot_shape_plan::ShapePlan;
use crate::Direction;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};

pub fn position(
  plan: &ShapePlan,
  face: &Shaper,
  font_funcs: &mut FontFuncsDispatch,
  buffer: &mut hb_buffer_t,
) -> core::result::Result<(), console_core_never::Never> {
  let Ok(()) = apply_layout_table(plan, face, font_funcs, buffer, face.ot_tables.gpos.as_ref());

  Ok(())
}

pub mod attach_type {
  pub const MARK: u8 = 1;
  pub const CURSIVE: u8 = 2;
}

use crate::explicit_answers::{Flow, Orientation};
use console_core_never::Never;
use console_core_number_conversion::indices;

#[derive(Clone, Copy)]
struct Attachment {
  child: u64,
  parent: u64,
  kind: u8,
}

impl Attachment {
  fn apply(
    self,
    positions: &mut [GlyphPosition],
    direction: Direction,
  ) -> Result<(), BufferLimit> {
    let parent = self.parent;
    let child = self.child;
    let target = ::core::result::Result::<&_, _>::copied(
      positions
        .get({
          let Ok(position) = console_core_number_conversion::index(parent);
          position
        })
        .ok_or(BufferLimit::GlyphIndex),
    )?;
    let checked_value = positions
      .get({
        let Ok(position) = console_core_number_conversion::index(child);
        position
      })
      .ok_or(BufferLimit::GlyphIndex)?;
    let mut origin = *checked_value;

    match self.kind {
      attach_type::MARK => {
        origin.x_offset = origin.x_offset.within_limits_add(target.x_offset);
        origin.y_offset = origin.y_offset.within_limits_add(target.y_offset);
        let Ok(flow) = direction.is_forward();
        self.adjust_advances(&mut origin, positions, flow)?;
      }
      attach_type::CURSIVE => {
        let Ok(()) = Self::apply_cursive(direction, target, &mut origin);
      }
      _ => {}
    }

    let glyph = positions
      .get_mut({
        let Ok(position) = console_core_number_conversion::index(child);
        position
      })
      .ok_or(BufferLimit::GlyphIndex)?;
    *glyph = origin;
    Ok(())
  }

  fn apply_cursive(
    direction: Direction,
    target: GlyphPosition,
    origin: &mut GlyphPosition,
  ) -> core::result::Result<(), Never> {
    let Ok(orientation) = direction.is_horizontal();

    match orientation {
      Orientation::Horizontal => {
        origin.y_offset = origin.y_offset.within_limits_add(target.y_offset)
      }
      Orientation::Vertical => {
        origin.x_offset = origin.x_offset.within_limits_add(target.x_offset)
      }
    }

    Ok(())
  }

  fn adjust_advances(
    self,
    origin: &mut GlyphPosition,
    positions: &[GlyphPosition],
    flow: Flow,
  ) -> Result<(), BufferLimit> {
    let first = self.child.min(self.parent);
    let last = self.child.max(self.parent);
    let bounds = match flow {
      Flow::Forward => first..last,
      Flow::Backward => first.within_limits_add(1)..last.within_limits_add(1),
    };
    let Ok(range) = indices(bounds);
    let advances = positions.get(range).ok_or(BufferLimit::GlyphIndex)?;
    self.adjust_advances_order(origin, flow, advances)
  }

  fn adjust_advances_order(
    self,
    origin: &mut GlyphPosition,
    flow: Flow,
    advances: &[GlyphPosition],
  ) -> Result<(), BufferLimit> {
    let order = self.child.cmp(&self.parent);

    match (order, flow) {
      (core::cmp::Ordering::Less, Flow::Forward)
      | (core::cmp::Ordering::Greater, Flow::Backward) => {
        for advance in advances {
          origin.x_offset = origin.x_offset.within_limits_add(advance.x_advance);
          origin.y_offset = origin.y_offset.within_limits_add(advance.y_advance);
        }
      }
      (core::cmp::Ordering::Greater, Flow::Forward)
      | (core::cmp::Ordering::Less, Flow::Backward) => {
        for advance in advances {
          origin.x_offset = origin.x_offset.within_limits_subtract(advance.x_advance);
          origin.y_offset = origin.y_offset.within_limits_subtract(advance.y_advance);
        }
      }
      (core::cmp::Ordering::Equal, _) => {}
    }

    Ok(())
  }
}

#[doc = "Detach links before following them to break cycles, then resolve parents before children."]
fn propagate_attachment_offsets(
  positions: &mut [GlyphPosition],
  start: u64,
  direction: Direction,
) -> Result<(), BufferLimit> {
  let first = start;
  let glyph = positions
    .get({
      let Ok(position) = console_core_number_conversion::index(first);
      position
    })
    .ok_or(BufferLimit::GlyphIndex)?;
  let Ok(chain) = glyph.attach_chain();

  match chain {
    0 => return Ok(()),
    _ => {}
  }

  let mut path = [None; {
    match console_core_number_conversion::const_u8_index(MAX_NESTING_LEVEL) {
      Ok(length) => length,
    }
  }];
  let mut child = start;
  let mut slots = path.iter_mut();

  for _level in 0..=MAX_NESTING_LEVEL {
    let position = child;
    let source = positions
      .get_mut({
        let Ok(position_2) = console_core_number_conversion::index(position);
        position_2
      })
      .ok_or(BufferLimit::GlyphIndex)?;
    let Ok(link) = source.attach_chain();

    match link {
      0 => break,
      _ => {}
    }

    let Ok(()) = source.set_attach_chain(0);
    let Ok(kind) = source.attach_type();
    let parent = match child.checked_add_signed(i64::from(link)) {
      Some(target) => target,
      None => break,
    };
    let target_index = parent;

    let Ok(fixed_index) = console_core_number_conversion::fixed_index(positions.len());

    match crate::explicit_answers::Minimum::from(target_index >= fixed_index) {
      crate::explicit_answers::Minimum::Reached => break,
      crate::explicit_answers::Minimum::NotReached => {}
    }

    match slots.next() {
      Some(slot) => {
        *slot = Some(Attachment {
          child,
          parent,
          kind,
        })
      }
      None => break,
    }

    child = parent;
  }

  finish_path(positions, direction, path)
}

fn finish_path(
  positions: &mut [GlyphPosition],
  direction: Direction,
  path: [Option<Attachment>; 64],
) -> Result<(), BufferLimit> {
  for attachment in path.into_iter().rev().flatten() {
    attachment.apply(positions, direction)?;
  }

  Ok(())
}

pub mod GPOS {
  use super::*;

  pub fn position_start(_: &Shaper, buffer: &mut hb_buffer_t) -> Result<(), Never> {
    let positions = match buffer.pos.get_mut({
      let Ok(range) = console_core_number_conversion::indices_to(..buffer.len);
      range
    }) {
      Some(active) => active,
      None => return buffer.record_limit(BufferLimit::GlyphIndex),
    };

    for position in positions {
      let Ok(()) = position.set_attach_chain(0);
      let Ok(()) = position.set_attach_type(0);
    }

    Ok(())
  }

  pub fn position_finish_advances(_: &Shaper, _: &mut hb_buffer_t) -> Result<(), Never> {
    Ok(())
  }

  pub fn position_finish_offsets(_: &Shaper, buffer: &mut hb_buffer_t) -> Result<(), Never> {
    let Ok(()) = buffer.assert_gsubgpos_vars();

    match buffer.scratch_flags & HB_BUFFER_SCRATCH_FLAG_HAS_GPOS_ATTACHMENT {
      0 => return Ok(()),
      _ => {}
    }

    let positions = match buffer.pos.get_mut({
      let Ok(range) = console_core_number_conversion::indices_to(..buffer.len);
      range
    }) {
      Some(active) => active,
      None => return buffer.record_limit(BufferLimit::GlyphIndex),
    };

    let Ok(fixed_index) = console_core_number_conversion::fixed_index(positions.len());
    let length = fixed_index;
    let direction = buffer.direction;
    let Ok(flow) = direction.is_forward();

    for offset in 0..length {
      let start = match flow {
        Flow::Forward => offset,
        Flow::Backward => length.wrapping_sub(offset).wrapping_sub(1),
      };

      match propagate_attachment_offsets(positions, start, direction) {
        Ok(()) => {}
        Err(limit) => return buffer.record_limit(limit),
      }
    }

    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::WithinLimitsAdd;

  #[test]
  fn offsets_in_deep_mark_chains_stay_within_the_coordinate_limits() -> Result<(), BufferLimit> {
    let depth = u64::from(MAX_NESTING_LEVEL);
    let mut positions = [GlyphPosition::default(); {
      let Ok(size) = console_core_arithmetic::WithinLimits(MAX_NESTING_LEVEL).add(2);

      match console_core_number_conversion::const_u8_index(size) {
        Ok(length) => length,
      }
    }];

    for glyph in positions.iter_mut().skip(1) {
      glyph.x_offset = 40_000_000;
      glyph.y_offset = 40_000_000;
      let Ok(()) = glyph.set_attach_type(attach_type::MARK);
      let Ok(()) = glyph.set_attach_chain(-1);
    }

    propagate_attachment_offsets(
      &mut positions,
      depth.within_limits_add(1),
      Direction::LeftToRight,
    )?;
    let last = positions.last().ok_or(BufferLimit::GlyphIndex)?;
    assert_eq!(last.x_offset, i32::MAX);
    assert_eq!(last.y_offset, i32::MAX);
    Ok(())
  }

  #[test]
  fn cyclic_attachments_are_detached_before_offsets_are_applied() -> Result<(), BufferLimit> {
    let mut pair = [GlyphPosition::default(); 2];
    let [first, second] = &mut pair;
    first.x_offset = 3;
    second.x_offset = 5;
    let Ok(()) = first.set_attach_type(attach_type::MARK);
    let Ok(()) = second.set_attach_type(attach_type::MARK);
    let Ok(()) = first.set_attach_chain(1);
    let Ok(()) = second.set_attach_chain(-1);
    propagate_attachment_offsets(&mut pair, 0, Direction::LeftToRight)?;
    let [left, right] = pair;
    assert_eq!((left.x_offset, right.x_offset), (11, 8));
    assert_eq!(left.attach_chain(), Ok(0));
    assert_eq!(right.attach_chain(), Ok(0));
    Ok(())
  }
}
