use console_core_iteration::reject::*;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use crate::explicit_answers::{Flag, Flow, MarkClass, MarkOffsets, Orientation, Requirements};
use crate::hb::buffer::GlyphSlice;
use console_core_computer_concepts::Equality;
use console_core_font_reading::array::FontSlice;

use console_core_font_reading::types::GlyphId;

use super::buffer::{GlyphPosition, hb_buffer_t};
use super::face::GlyphExtents;
use super::font_funcs::FontFuncsDispatch;
use super::ot_shape_plan::ShapePlan;
use super::unicode::*;
use super::{Direction, Shaper};

struct FallbackShapeContext<'a, 'x, 'u> {
  plan: &'a ShapePlan,
  face: &'a Shaper<'a>,
  buffer: &'x mut hb_buffer_t,
  adjust_offsets_when_zeroing: bool,
  font_funcs: &'x mut FontFuncsDispatch<'a, 'u>,
}

#[must_use]
fn recategorize_combining_class(u: u32, mut class: u8) -> Result<u8, console_core_never::Never> {
  match crate::explicit_answers::Minimum::from(class >= 200) {
    crate::explicit_answers::Minimum::Reached => return Ok(class),
    crate::explicit_answers::Minimum::NotReached => {}
  }

  match (class, u) {
    (0, 0x0E31 | 0x0E34 | 0x0E35 | 0x0E36 | 0x0E37 | 0x0E47 | 0x0E4C | 0x0E4D | 0x0E4E) => {
      class = combining_class::AboveRight;
    }

    (0, 0x0EB1 | 0x0EB4 | 0x0EB5 | 0x0EB6 | 0x0EB7 | 0x0EBB | 0x0ECC | 0x0ECD) => {
      class = combining_class::Above;
    }

    (0, 0x0EBC) => class = combining_class::Below,

    (0, 0x0E3A) => {}
    (_, 0x0E3A) => class = combining_class::BelowRight,
    _ => {}
  }

  Ok(match class {
    modified_combining_class::CCC10 => combining_class::Below,
    modified_combining_class::CCC11 => combining_class::Below,
    modified_combining_class::CCC12 => combining_class::Below,
    modified_combining_class::CCC13 => combining_class::Below,
    modified_combining_class::CCC14 => combining_class::Below,
    modified_combining_class::CCC15 => combining_class::Below,
    modified_combining_class::CCC16 => combining_class::Below,
    modified_combining_class::CCC17 => combining_class::Below,
    modified_combining_class::CCC18 => combining_class::Below,
    modified_combining_class::CCC20 => combining_class::Below,
    modified_combining_class::CCC22 => combining_class::Below,
    modified_combining_class::CCC23 => combining_class::AttachedAbove,
    modified_combining_class::CCC24 => combining_class::AboveRight,
    modified_combining_class::CCC25 => combining_class::AboveLeft,
    modified_combining_class::CCC19 => combining_class::AboveLeft,
    modified_combining_class::CCC26 => combining_class::Above,
    modified_combining_class::CCC21 => class,

    modified_combining_class::CCC27 => combining_class::Above,
    modified_combining_class::CCC28 => combining_class::Above,
    modified_combining_class::CCC30 => combining_class::Above,
    modified_combining_class::CCC31 => combining_class::Above,
    modified_combining_class::CCC33 => combining_class::Above,
    modified_combining_class::CCC34 => combining_class::Above,
    modified_combining_class::CCC35 => combining_class::Above,
    modified_combining_class::CCC36 => combining_class::Above,
    modified_combining_class::CCC29 => combining_class::Below,
    modified_combining_class::CCC32 => combining_class::Below,

    modified_combining_class::CCC103 => combining_class::BelowRight,
    modified_combining_class::CCC107 => combining_class::AboveRight,

    modified_combining_class::CCC118 => combining_class::Below,
    modified_combining_class::CCC122 => combining_class::Above,

    modified_combining_class::CCC129 => combining_class::Below,
    modified_combining_class::CCC130 => combining_class::Above,
    modified_combining_class::CCC132 => combining_class::Below,

    _ => class,
  })
}

pub fn _hb_ot_shape_fallback_mark_position_recategorize_marks(
  _: &ShapePlan,
  _: &Shaper,
  buffer: &mut hb_buffer_t,
) -> Result<(), console_core_never::Never> {
  let len = buffer.len;

  let Ok(indices_to) = console_core_number_conversion::indices_to(..len);

  for info in match buffer.info.get_mut(indices_to) {
    Some(element) => element,
    None => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
  } {
    match Equality::from(
      ({
        let Ok(explicit_value) = info.general_category();
        explicit_value
      }) == GeneralCategory::NON_SPACING_MARK,
    ) {
      Equality::Equal => {
        let Ok(mut class) = info.modified_combining_class();
        class = {
          let Ok(explicit_value) = recategorize_combining_class(info.glyph_id, class);
          explicit_value
        };
        let Ok(()) = info.set_modified_combining_class(class);
      }
      Equality::Unequal => {}
    }
  }

  Ok(())
}

fn zero_mark_advances(
  buffer: &mut hb_buffer_t,
  ZeroMarkAdvancesArguments { start, end }: ZeroMarkAdvancesArguments,
  mark_offsets: MarkOffsets,
) -> Result<(), console_core_never::Never> {
  let adjust_offsets_when_zeroing = matches!(mark_offsets, MarkOffsets::Adjust);

  let Ok(indices) = console_core_number_conversion::indices(start..end);

  for (info, pos) in match buffer.info.get(indices) {
    Some(element) => element,
    None => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
  }
  .iter()
  .zip(
    match buffer.pos.get_mut({
      let Ok(range) = console_core_number_conversion::indices(start..end);
      range
    }) {
      Some(element) => element,
      None => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
    },
  ) {
    match Equality::from(
      ({
        let Ok(explicit_value) = info.general_category();
        explicit_value
      }) == GeneralCategory::NON_SPACING_MARK,
    ) {
      Equality::Equal => {
        match Flag::from(adjust_offsets_when_zeroing) {
          Flag::Set => {
            pos.x_offset = i32::wrapping_sub(pos.x_offset, pos.x_advance);
            pos.y_offset = i32::wrapping_sub(pos.y_offset, pos.y_advance);
          }
          Flag::Clear => {}
        }

        pos.x_advance = 0;
        pos.y_advance = 0;
      }
      Equality::Unequal => {}
    }
  }

  Ok(())
}

struct ZeroMarkAdvancesArguments {
  start: u64,
  end: u64,
}

fn position_mark(
  face: &Shaper,
  direction: Direction,
  font_funcs: &mut FontFuncsDispatch<'_, '_>,
  glyph: GlyphId,
  pos: &mut GlyphPosition,
  base_extents: &mut GlyphExtents,
  combining_class: u8,
) -> Result<(), console_core_never::Never> {
  let mark_extents = {
    let Ok(explicit_value) = font_funcs.extents(glyph);

    match explicit_value {
      Some(mark_extents) => mark_extents,
      None => return Ok(()),
    }
  };

  let Ok(y_gap) = ({
    let Ok(explicit_value) = font_funcs.scale();
    explicit_value
  })
  .scale_y(i32::wrapping_div(
    {
      let Ok(migrated_value) =
        console_core_number_conversion::wrapped::<_, i32>(face.units_per_em);
      migrated_value
    },
    16,
  ));
  pos.x_offset = 0;
  pos.y_offset = 0;

  match combining_class {
    combining_class::DoubleBelow | combining_class::DoubleAbove
      if matches!(
        {
          let Ok(explicit_value) = direction.is_horizontal();
          explicit_value
        },
        Orientation::Horizontal
      ) =>
    {
      pos.x_offset = pos
        .x_offset
        .within_limits_add(base_extents.x_bearing)
        .within_limits_add({
          let Ok(explicit_value) = direction.is_forward();

          match explicit_value {
            Flow::Forward => base_extents.width,
            Flow::Backward => 0,
          }
        })
        .within_limits_subtract(i32::wrapping_div(mark_extents.width, 2))
        .within_limits_subtract(mark_extents.x_bearing);
    }

    combining_class::AttachedBelowLeft
    | combining_class::BelowLeft
    | combining_class::AboveLeft => {
      pos.x_offset = pos
        .x_offset
        .within_limits_add(base_extents.x_bearing)
        .within_limits_subtract(mark_extents.x_bearing);
    }

    combining_class::AttachedAboveRight
    | combining_class::BelowRight
    | combining_class::AboveRight => {
      pos.x_offset = pos
        .x_offset
        .within_limits_add(base_extents.x_bearing)
        .within_limits_add(base_extents.width)
        .within_limits_subtract(mark_extents.width)
        .within_limits_subtract(mark_extents.x_bearing);
    }

    _ => {
      pos.x_offset = pos
        .x_offset
        .within_limits_add(base_extents.x_bearing)
        .within_limits_add(i32::wrapping_div(
          base_extents.width.within_limits_subtract(mark_extents.width),
          2,
        ))
        .within_limits_subtract(mark_extents.x_bearing);
    }
  }

  let is_attached = matches!(
    combining_class,
    combining_class::AttachedBelowLeft
      | combining_class::AttachedBelow
      | combining_class::AttachedAbove
      | combining_class::AttachedAboveRight
  );

  match combining_class {
    combining_class::DoubleBelow
    | combining_class::BelowLeft
    | combining_class::Below
    | combining_class::BelowRight
    | combining_class::AttachedBelowLeft
    | combining_class::AttachedBelow => {
      match Flag::from(is_attached) {
        Flag::Clear => {
          base_extents.height = base_extents.height.within_limits_subtract(y_gap);
        }
        Flag::Set => {}
      }

      pos.y_offset = base_extents
        .y_bearing
        .within_limits_add(base_extents.height)
        .within_limits_subtract(mark_extents.y_bearing);

      match Equality::from((y_gap > 0) == (pos.y_offset > 0)) {
        Equality::Equal => {
          base_extents.height = base_extents.height.within_limits_subtract(pos.y_offset);
          pos.y_offset = 0;
        }
        Equality::Unequal => {}
      }

      base_extents.height = base_extents.height.within_limits_add(mark_extents.height);
    }

    combining_class::DoubleAbove
    | combining_class::AboveLeft
    | combining_class::Above
    | combining_class::AboveRight
    | combining_class::AttachedAbove
    | combining_class::AttachedAboveRight => {
      match Flag::from(is_attached) {
        Flag::Clear => {
          base_extents.y_bearing = base_extents.y_bearing.within_limits_add(y_gap);
          base_extents.height = base_extents.height.within_limits_subtract(y_gap);
        }
        Flag::Set => {}
      }

      pos.y_offset = base_extents
        .y_bearing
        .within_limits_subtract(mark_extents.y_bearing.within_limits_add(mark_extents.height));

      match Equality::from((y_gap > 0) == (pos.y_offset > 0)) {
        Equality::Unequal => {
          let correction = i32::wrapping_div((pos.y_offset).wrapping_neg(), 2);
          base_extents.y_bearing = base_extents.y_bearing.within_limits_add(correction);
          base_extents.height = base_extents.height.within_limits_subtract(correction);
          pos.y_offset = pos.y_offset.within_limits_add(correction);
        }
        Equality::Equal => {}
      }

      base_extents.y_bearing = base_extents.y_bearing.within_limits_subtract(mark_extents.height);
      base_extents.height = base_extents.height.within_limits_add(mark_extents.height);
    }

    _ => {}
  }

  Ok(())
}

fn position_around_base(
  ctx: &mut FallbackShapeContext,
  PositionAroundBaseArguments { base, end }: PositionAroundBaseArguments,
) -> Result<(), console_core_never::Never> {
  match position_around_base_checked(ctx, PositionAroundBaseArguments { base, end }) {
    Ok(()) => Ok(()),
    Err(limit) => ctx.buffer.record_limit(limit),
  }
}

fn position_around_base_checked(
  ctx: &mut FallbackShapeContext,
  PositionAroundBaseArguments { base, end }: PositionAroundBaseArguments,
) -> Result<(), crate::BufferLimit> {
  let Ok(horizontal_dir) = mark_direction(ctx.plan);
  let face = ctx.face;
  let Ok(()) = ctx.buffer.unsafe_to_break(Some(base), Some(end));

  let glyph_base = ctx.buffer.info.glyph_record(base)?;
  let base_info = *glyph_base;
  let glyph_base_2 = ctx.buffer.pos.glyph_record(base)?;
  let base_pos = *glyph_base_2;
  let Ok(base_glyph) = base_info.as_glyph();

  let mut base_extents = {
    let Ok(explicit_value) = ctx.font_funcs.extents(base_glyph);

    match explicit_value {
      Some(base_extents) => base_extents,
      None => {
        let Ok(()) = zero_mark_advances(
          ctx.buffer,
          self::ZeroMarkAdvancesArguments {
            start: base.wrapping_add(1),
            end,
          },
          MarkOffsets::from(ctx.adjust_offsets_when_zeroing),
        );
        return Ok(());
      }
    }
  };

  base_extents.y_bearing = i32::wrapping_add(base_extents.y_bearing, base_pos.y_offset);
  base_extents.x_bearing = 0;

  base_extents.width = {
    let Ok(explicit_value) = ctx.font_funcs.advance_width(base_glyph);
    explicit_value
  };

  let Ok(lig_id) = console_core_number_conversion::wrapped::<_, u32>({
    let Ok(explicit_value) = base_info.lig_id();
    explicit_value
  });
  let Ok(num_lig_components) = console_core_number_conversion::wrapped::<_, i32>({
    let Ok(explicit_value) = base_info.lig_num_comps();
    explicit_value
  });

  let mut x_offset = 0;
  let mut y_offset = 0;

  let Ok(is_forward) = ctx.buffer.direction.is_forward();

  match is_forward {
    Flow::Forward => {
      x_offset = i32::wrapping_sub(x_offset, base_pos.x_advance);
      y_offset = i32::wrapping_sub(y_offset, base_pos.y_advance);
    }
    Flow::Backward => {}
  }

  let mut last_lig_component: i32 = -1;
  let mut last_combining_class: u8 = 255;
  let mut component_extents = base_extents;
  let mut cluster_extents = base_extents;
  let direction = ctx.buffer.direction;
  let font_funcs = &mut *ctx.font_funcs;

  let Ok(indices) = console_core_number_conversion::indices(base.wrapping_add(1)..end);

  let glyphs = ctx
    .buffer
    .info
    .get(indices)
    .ok_or(crate::BufferLimit::GlyphIndex)?;
  let positions = ctx
    .buffer
    .pos
    .get_mut({
      let Ok(range) = console_core_number_conversion::indices(base.wrapping_add(1)..end);
      range
    })
    .ok_or(crate::BufferLimit::GlyphIndex)?;

  for (info, pos) in glyphs.iter().zip(positions) {
    let Ok(info_modified_combining_class) = info.modified_combining_class();

    match Equality::from(info_modified_combining_class == 0) {
      Equality::Unequal => {
        let Ok(located) = ligature_component(info, lig_id, num_lig_components);

        match located.reject(|number| *number == last_lig_component) {
          Some(number) => {
            last_lig_component = number;
            last_combining_class = 255;
            let checked_value = ligature_extents(
              base_extents,
              horizontal_dir,
              LigaturePart {
                number,
                count: num_lig_components,
              },
            )?;
            component_extents = checked_value;
          }
          None => {}
        }

        let Ok(this_combining_class) = info.modified_combining_class();

        match Equality::from(last_combining_class == this_combining_class) {
          Equality::Unequal => {
            last_combining_class = this_combining_class;
            cluster_extents = component_extents;
          }
          Equality::Equal => {}
        }

        let Ok(()) = position_mark(
          face,
          direction,
          font_funcs,
          {
            let Ok(explicit_value) = info.as_glyph();
            explicit_value
          },
          pos,
          &mut cluster_extents,
          this_combining_class,
        );

        pos.x_advance = 0;
        pos.y_advance = 0;
        pos.x_offset = i32::wrapping_add(pos.x_offset, x_offset);
        pos.y_offset = i32::wrapping_add(pos.y_offset, y_offset);
      }
      Equality::Equal => {
        let Ok(direction_is_forward) = direction.is_forward();

        match direction_is_forward {
          Flow::Forward => {
            x_offset = i32::wrapping_sub(x_offset, pos.x_advance);
            y_offset = i32::wrapping_sub(y_offset, pos.y_advance);
          }
          Flow::Backward => {
            x_offset = i32::wrapping_add(x_offset, pos.x_advance);
            y_offset = i32::wrapping_add(y_offset, pos.y_advance);
          }
        }
      }
    }
  }

  Ok(())
}

struct PositionAroundBaseArguments {
  base: u64,
  end: u64,
}

fn position_cluster_impl(
  ctx: &mut FallbackShapeContext,
  PositionClusterImplArguments { start, end }: PositionClusterImplArguments,
) -> Result<(), ::console_core_never::Never> {
  let mut i = start;

  let i_steps = i..end;

  for _i_step in i_steps {
    match Requirements::from(i < end) {
      Requirements::Met => {}
      Requirements::Unmet => break,
    }

    let Ok(is_unicode_mark) = (*match ctx.buffer.info.font_record(i) {
      Ok(element) => element,
      Err(_out_of_bounds) => return ctx.buffer.record_limit(crate::BufferLimit::GlyphIndex),
    })
    .is_unicode_mark();

    match is_unicode_mark {
      MarkClass::Other => {
        let mut j = i.wrapping_add(1);

        let j_steps = j..end;

        'over__step_2: for _step in j_steps {
          let info = match ctx.buffer.info.font_record(j) {
            Ok(glyph) => glyph,
            Err(_index) => return ctx.buffer.record_limit(crate::BufferLimit::GlyphIndex),
          };
          let Ok(kind) = continues_cluster(info);

          match kind {
            Requirements::Unmet => break 'over__step_2,
            Requirements::Met => j = j.wrapping_add(1),
          }
        }

        let Ok(()) =
          position_around_base(ctx, self::PositionAroundBaseArguments { base: i, end: j });
        i = j.wrapping_sub(1);
      }
      MarkClass::Mark => {}
    }

    i = i.wrapping_add(1);
  }

  Ok(())
}

struct PositionClusterImplArguments {
  start: u64,
  end: u64,
}

#[inline(always)]
fn position_cluster(
  ctx: &mut FallbackShapeContext,
  PositionClusterArguments { start, end }: PositionClusterArguments,
) -> Result<(), console_core_never::Never> {
  match crate::explicit_answers::LowerBound::from(end.wrapping_sub(start) < 2) {
    crate::explicit_answers::LowerBound::Below => return Ok(()),
    crate::explicit_answers::LowerBound::NotBelow => {}
  }

  let Ok(()) = position_cluster_impl(ctx, self::PositionClusterImplArguments { start, end });

  Ok(())
}

struct PositionClusterArguments {
  start: u64,
  end: u64,
}

pub fn position_marks<'a, 'x>(
  plan: &'a ShapePlan,
  face: &'a Shaper<'a>,
  buffer: &'x mut hb_buffer_t,
  mark_offsets: MarkOffsets,
  font_funcs: &'x mut FontFuncsDispatch<'a, '_>,
) -> Result<(), console_core_never::Never> {
  let adjust_offsets_when_zeroing = matches!(mark_offsets, MarkOffsets::Adjust);

  let mut ctx = FallbackShapeContext {
    plan,
    face,
    buffer,
    adjust_offsets_when_zeroing,
    font_funcs,
  };

  let Ok(()) = ctx.buffer.assert_gsubgpos_vars();

  let mut start = 0;
  let len = ctx.buffer.len;

  for i in 1..len {
    let Ok(is_unicode_mark) = (*match ctx.buffer.info.font_record(i) {
      Ok(element) => element,
      Err(_out_of_bounds) => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
    })
    .is_unicode_mark();

    match Requirements::from(
      !matches!(is_unicode_mark, MarkClass::Mark)
        && !matches!(
          {
            let Ok(explicit_value) =
              match ctx
                .buffer
                .info
                .get(match console_core_number_conversion::index(i) {
                  Ok(position) => position,
                }) {
                Some(part) => part,
                None => return ctx.buffer.record_limit(crate::BufferLimit::GlyphIndex),
              }
              .is_hidden();
            explicit_value
          },
          crate::explicit_answers::Visibility::Hidden
        )
        && !matches!(
          {
            let Ok(explicit_value) =
              match ctx
                .buffer
                .info
                .get(match console_core_number_conversion::index(i) {
                  Ok(position) => position,
                }) {
                Some(part) => part,
                None => return ctx.buffer.record_limit(crate::BufferLimit::GlyphIndex),
              }
              .is_default_ignorable();
            explicit_value
          },
          crate::explicit_answers::DefaultHandling::Ignorable
        ),
    ) {
      Requirements::Met => {
        let Ok(()) = position_cluster(&mut ctx, self::PositionClusterArguments { start, end: i });
        start = i;
      }
      Requirements::Unmet => {}
    }
  }

  let Ok(()) = position_cluster(&mut ctx, self::PositionClusterArguments { start, end: len });

  Ok(())
}

pub fn _hb_ot_shape_fallback_kern(
  _: &ShapePlan,
  _: &Shaper,
  _: &mut hb_buffer_t,
) -> Result<(), console_core_never::Never> {
  {};

  Ok(())
}

pub fn _hb_ot_shape_fallback_spaces<'a, 'x>(
  plan: &'a ShapePlan,
  face: &'a Shaper<'a>,
  buffer: &'x mut hb_buffer_t,
  font_funcs: &'x mut FontFuncsDispatch<'a, '_>,
) -> Result<(), console_core_never::Never> {
  match hb_ot_shape_fallback_spaces_checked(plan, face, buffer, font_funcs) {
    Ok(()) => Ok(()),
    Err(limit) => buffer.record_limit(limit),
  }
}

fn hb_ot_shape_fallback_spaces_checked<'a, 'x>(
  plan: &'a ShapePlan,
  face: &'a Shaper<'a>,
  buffer: &'x mut hb_buffer_t,
  font_funcs: &'x mut FontFuncsDispatch<'a, '_>,
) -> Result<(), crate::BufferLimit> {
  let _ = plan;
  let len = buffer.len;
  let Ok(is_horizontal) = buffer.direction.is_horizontal();
  let horizontal = matches!(is_horizontal, Orientation::Horizontal);
  let scale = *({
    let Ok(explicit_value) = font_funcs.scale();
    explicit_value
  });

  let Ok(indices_to) = console_core_number_conversion::indices_to(..len);

  let glyphs = buffer
    .info
    .get(indices_to)
    .ok_or(crate::BufferLimit::GlyphIndex)?;
  let positions_2 = buffer
    .pos
    .get_mut({
      let Ok(range) = console_core_number_conversion::indices_to(..len);
      range
    })
    .ok_or(crate::BufferLimit::GlyphIndex)?;

  for (info, pos) in glyphs.iter().zip(positions_2) {
    let Ok(is_unicode_space) = info.is_unicode_space();

    match Requirements::from(
      matches!(
        is_unicode_space,
        crate::explicit_answers::UnicodeSpaceClass::UnicodeSpace
      ) && !matches!(
        {
          let Ok(explicit_value) = info.ligated();
          explicit_value
        },
        crate::explicit_answers::Ligation::Ligated
      ),
    ) {
      Requirements::Unmet => continue,
      Requirements::Met => {}
    }

    let Ok(space_type) = info.unicode_space_fallback_type();

    match space_type {
      hb_unicode_funcs_t::SPACE_EM
      | hb_unicode_funcs_t::SPACE_EM_2
      | hb_unicode_funcs_t::SPACE_EM_3
      | hb_unicode_funcs_t::SPACE_EM_4
      | hb_unicode_funcs_t::SPACE_EM_5
      | hb_unicode_funcs_t::SPACE_EM_6
      | hb_unicode_funcs_t::SPACE_EM_16 => {
        let Ok(units) = console_core_number_conversion::wrapped::<_, i32>(face.units_per_em);
        let Ok(divisor) = console_core_number_conversion::wrapped::<_, i32>(space_type);
        let length = match units
          .wrapping_add(divisor.wrapping_div(2))
          .checked_div(divisor)
        {
          Some(width) => width,
          None => continue,
        };

        match Orientation::from(horizontal) {
          Orientation::Horizontal => {
            let Ok(scale_scale_x) = scale.scale_x(length);
            pos.x_advance = scale_scale_x;
          }
          Orientation::Vertical => {
            let Ok(scale_scale_y) = scale.scale_y(length);
            pos.y_advance = scale_scale_y.wrapping_neg();
          }
        }
      }

      hb_unicode_funcs_t::SPACE_4_EM_18 => {
        let Ok(units_per_em_i64) =
          console_core_number_conversion::wrapped::<_, i64>(face.units_per_em);
        let Ok(length) = console_core_number_conversion::wrapped::<_, i32>(i64::wrapping_div(
          i64::wrapping_mul(units_per_em_i64, 4),
          18,
        ));

        match Orientation::from(horizontal) {
          Orientation::Horizontal => {
            let Ok(scale_scale_x_2) = scale.scale_x(length);
            pos.x_advance = scale_scale_x_2;
          }
          Orientation::Vertical => {
            let Ok(scale_scale_y_2) = scale.scale_y(length);
            pos.y_advance = scale_scale_y_2.wrapping_neg();
          }
        }
      }

      hb_unicode_funcs_t::SPACE_FIGURE => {
        let Ok(()) = use_digit_advance(font_funcs, pos, Orientation::from(horizontal));
      }

      hb_unicode_funcs_t::SPACE_PUNCTUATION => {
        let Ok(()) = use_punctuation_advance(font_funcs, pos, Orientation::from(horizontal));
      }

      hb_unicode_funcs_t::SPACE_NARROW => match Orientation::from(horizontal) {
        Orientation::Horizontal => {
          pos.x_advance = pos.x_advance.wrapping_div(2);
        }
        Orientation::Vertical => {
          pos.y_advance = pos.y_advance.wrapping_div(2);
        }
      },

      _ => {}
    }
  }

  Ok(())
}

fn mark_direction(plan: &ShapePlan) -> Result<Direction, console_core_never::Never> {
  let Ok(orientation) = plan.direction.is_horizontal();

  match orientation {
    Orientation::Horizontal => Ok(plan.direction),
    Orientation::Vertical => {
      let script = match plan.script {
        Some(value) => value,
        None => return Ok(Direction::LeftToRight),
      };
      let Ok(direction) = Direction::from_script(script);
      Ok(match direction {
        Some(value) => value,
        None => Direction::LeftToRight,
      })
    }
  }
}

struct LigaturePart {
  number: i32,
  count: i32,
}

fn ligature_extents(
  mut extents: GlyphExtents,
  direction: Direction,
  part: LigaturePart,
) -> Result<GlyphExtents, crate::BufferLimit> {
  let column = match Equality::from(direction == Direction::LeftToRight) {
    Equality::Equal => part.number,
    Equality::Unequal => part.count.wrapping_sub(1).wrapping_sub(part.number),
  };
  let offset = column
    .wrapping_mul(extents.width)
    .checked_div(part.count)
    .ok_or(crate::BufferLimit::GlyphIndex)?;
  extents.x_bearing = extents.x_bearing.wrapping_add(offset);
  let checked_value = extents
    .width
    .checked_div(part.count)
    .ok_or(crate::BufferLimit::GlyphIndex)?;
  extents.width = checked_value;
  Ok(extents)
}

fn continues_cluster(info: &crate::GlyphInfo) -> Result<Requirements, console_core_never::Never> {
  let Ok(hidden) = info.is_hidden();
  let Ok(ignorable) = info.is_default_ignorable();
  let Ok(mark) = info.is_unicode_mark();
  Ok(Requirements::from(
    matches!(hidden, crate::explicit_answers::Visibility::Hidden)
      || matches!(
        ignorable,
        crate::explicit_answers::DefaultHandling::Ignorable
      )
      || matches!(mark, MarkClass::Mark),
  ))
}

fn use_digit_advance(
  font_funcs: &mut FontFuncsDispatch,
  pos: &mut GlyphPosition,
  orientation: Orientation,
) -> Result<(), console_core_never::Never> {
  'over_u_2: for u in '0'..='9' {
    let Ok(explicit_value) =
      font_funcs.nominal_glyph(<u32 as ::core::convert::From<char>>::from(u));

    match explicit_value {
      Some(glyph) => {
        match orientation {
          Orientation::Horizontal => {
            let Ok(font_funcs_advance_width) = font_funcs.advance_width(glyph);
            pos.x_advance = font_funcs_advance_width;
          }
          Orientation::Vertical => {
            let Ok(font_funcs_advance_height) = font_funcs.advance_height(glyph);
            pos.y_advance = font_funcs_advance_height;
          }
        }

        break 'over_u_2;
      }
      None => {}
    }
  }

  Ok(())
}

fn ligature_component(
  info: &crate::GlyphInfo,
  lig_id: u32,
  num_lig_components: i32,
) -> Result<Option<i32>, console_core_never::Never> {
  match crate::explicit_answers::UpperBound::from(num_lig_components > 1) {
    crate::explicit_answers::UpperBound::NotAbove => return Ok(None),
    crate::explicit_answers::UpperBound::Above => {}
  }

  let Ok(info_lig_id) = info.lig_id();
  let Ok(this_lig_id) = console_core_number_conversion::wrapped::<_, u32>(info_lig_id);
  let mut this_lig_component = i32::wrapping_sub(
    {
      let Ok(info_lig_comp) = info.lig_comp();
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, i32>(info_lig_comp);
      migrated_value
    },
    1,
  );

  match crate::explicit_answers::Alternatives::from(
    lig_id == 0 || lig_id != this_lig_id || this_lig_component >= num_lig_components,
  ) {
    crate::explicit_answers::Alternatives::Any => {
      this_lig_component = i32::wrapping_sub(num_lig_components, 1);
    }
    crate::explicit_answers::Alternatives::None => {}
  }

  Ok(Some(this_lig_component))
}

fn use_punctuation_advance(
  font_funcs: &mut FontFuncsDispatch,
  pos: &mut GlyphPosition,
  orientation: Orientation,
) -> Result<(), console_core_never::Never> {
  let Ok(period) = font_funcs.nominal_glyph(u32::from('.'));
  let punct = match period {
    Some(glyph) => Some(glyph),
    None => {
      let Ok(comma) = font_funcs.nominal_glyph(u32::from(','));
      comma
    }
  };

  match punct {
    Some(glyph) => match orientation {
      Orientation::Horizontal => {
        let Ok(font_funcs_advance_width_2) = font_funcs.advance_width(glyph);
        pos.x_advance = font_funcs_advance_width_2;
      }
      Orientation::Vertical => {
        let Ok(font_funcs_advance_height_2) = font_funcs.advance_height(glyph);
        pos.y_advance = font_funcs_advance_height_2;
      }
    },
    None => {}
  }

  Ok(())
}
