use crate::explicit_answers::{
  Alternatives, DecompositionPreference, Flag, LowerBound, Requirements,
};
use console_core_arithmetic::WithinLimitsSubtract;
use console_core_computer_concepts::Equality;
use console_core_font_reading::array::FontSlice;

use crate::hb::unicode::Codepoint;

use super::Shaper;
use super::buffer::*;
use super::font_funcs::FontFuncsDispatch;
use super::ot_shape_plan::ShapePlan;
use super::ot_shaper::{ComposeFn, DecomposeFn, MAX_COMBINING_MARKS};
use super::unicode::{CharExt, hb_unicode_funcs_t};
use console_core_font_reading::types::GlyphId;

pub(super) fn compose_after_base(
  _: &hb_ot_shape_normalize_context_t,
  crate::arguments::Composition { base, next }: crate::arguments::Composition,
) -> Result<Option<Codepoint>, console_core_never::Never> {
  match base.general_category() {
    super::unicode::GeneralCategory::SPACING_MARK
    | super::unicode::GeneralCategory::ENCLOSING_MARK
    | super::unicode::GeneralCategory::NON_SPACING_MARK => Ok(None),
    _ => super::unicode::compose(crate::arguments::Composition { base, next }),
  }
}

impl GlyphInfo {
  pub(crate) const NORMALIZER_GLYPH_INDEX_VAR: super::buffer::GlyphStorage =
    super::buffer::GlyphStorage(0b0000_1111);
}

pub struct hb_ot_shape_normalize_context_t<'a, 'x, 'u> {
  pub plan: &'a ShapePlan,
  pub buffer: &'x mut hb_buffer_t,
  pub font_funcs: &'x mut FontFuncsDispatch<'a, 'u>,
  pub decompose: DecomposeFn,
  pub compose: ComposeFn,
}

impl hb_ot_shape_normalize_context_t<'_, '_, '_> {
  fn nominal_glyph(
    &mut self,
    codepoint: u32,
  ) -> Result<Option<GlyphId>, console_core_never::Never> {
    let Ok(explicit_value) = self.font_funcs.nominal_glyph(codepoint);

    Ok(explicit_value)
  }

  fn variant_glyph(
    &mut self,
    crate::arguments::VariationGlyph {
      codepoint,
      selector,
    }: crate::arguments::VariationGlyph,
  ) -> Result<Option<GlyphId>, console_core_never::Never> {
    let Ok(explicit_value) = self
      .font_funcs
      .variant_glyph(crate::arguments::VariationGlyph {
        codepoint,
        selector,
      });

    Ok(explicit_value)
  }

  fn set_current_glyph(&mut self) -> Result<(), console_core_never::Never> {
    let info = match self.buffer.cur_mut(0) {
      Ok(glyph) => glyph,
      Err(limit) => return self.buffer.record_limit(limit),
    };

    {
      let Ok(explicit_value) = self.font_funcs.nominal_glyph(info.glyph_id);

      match explicit_value {
        Some(glyph_id) => {
          info.layout = bytemuck::cast::<u32, _>(u32::from(glyph_id));
        }
        None => {}
      }
    }

    Ok(())
  }
}

pub type hb_ot_shape_normalization_mode_t = i32;
pub const HB_OT_SHAPE_NORMALIZATION_MODE_NONE: i32 = 0;
pub const HB_OT_SHAPE_NORMALIZATION_MODE_DECOMPOSED: i32 = 1;
pub const HB_OT_SHAPE_NORMALIZATION_MODE_COMPOSED_DIACRITICS: i32 = 2;
pub const HB_OT_SHAPE_NORMALIZATION_MODE_COMPOSED_DIACRITICS_NO_SHORT_CIRCUIT: i32 = 3;
pub const HB_OT_SHAPE_NORMALIZATION_MODE_AUTO: i32 = 4;

#[must_use]
fn decompose_unicode(
  _: &hb_ot_shape_normalize_context_t,
  ab: Codepoint,
) -> Result<Option<(Codepoint, Codepoint)>, console_core_never::Never> {
  let Ok(explicit_value) = super::unicode::decompose(ab);

  Ok(explicit_value)
}

#[must_use]
fn compose_unicode(
  _: &hb_ot_shape_normalize_context_t,
  crate::arguments::Composition { base: a, next: b }: crate::arguments::Composition,
) -> Result<Option<Codepoint>, console_core_never::Never> {
  let Ok(explicit_value) =
    super::unicode::compose(crate::arguments::Composition { base: a, next: b });

  Ok(explicit_value)
}

fn output_char(
  buffer: &mut hb_buffer_t,
  OutputCharArguments { unichar, glyph }: OutputCharArguments,
) -> Result<(), ::console_core_never::Never> {
  ({
    let explicit_value = match buffer.cur_mut(0) {
      Ok(glyph_2) => glyph_2,
      Err(limit) => return buffer.record_limit(limit),
    };
    explicit_value
  })
  .layout = bytemuck::cast::<u32, _>(glyph);
  let Ok(()) = buffer.output_glyph(unichar);

  let mut flags = buffer.scratch_flags;
  let Ok(()) = ({
    let explicit_value = match buffer.prev_mut() {
      Ok(glyph_3) => glyph_3,
      Err(limit) => return buffer.record_limit(limit),
    };
    explicit_value
  })
  .init_unicode_props(&mut flags);
  buffer.scratch_flags = flags;
  Ok(())
}

struct OutputCharArguments {
  unichar: u32,
  glyph: u32,
}

fn next_char(buffer: &mut hb_buffer_t, glyph: u32) -> Result<(), ::console_core_never::Never> {
  ({
    let explicit_value = match buffer.cur_mut(0) {
      Ok(glyph_2) => glyph_2,
      Err(limit) => return buffer.record_limit(limit),
    };
    explicit_value
  })
  .layout = bytemuck::cast::<u32, _>(glyph);
  let Ok(()) = buffer.next_glyph();
  Ok(())
}

fn skip_char(buffer: &mut hb_buffer_t) -> Result<(), ::console_core_never::Never> {
  let Ok(()) = buffer.skip_glyph();
  Ok(())
}

#[doc = " Returns 0 if didn't decompose, number of resulting characters otherwise."]
fn decompose(
  ctx: &mut hb_ot_shape_normalize_context_t,
  decomposition_preference: DecompositionPreference,
  ab: Codepoint,
) -> Result<u32, console_core_never::Never> {
  let mut current = ab;
  let mut suffix = alloc::vec::Vec::new();
  let mut best = None;

  for _level in 0..MAX_COMBINING_MARKS {
    let (base, mark) = match (ctx.decompose)(ctx, current) {
      Some(pair) => pair,
      None => break,
    };
    let Ok(base_glyph) = ctx.nominal_glyph(base);

    match mark {
      0 => {}
      _ => {
        let Ok(mark_glyph) = ctx.nominal_glyph(mark);

        match mark_glyph {
          Some(glyph) => suffix.push(OutputCharArguments {
            unichar: mark,
            glyph: u32::from(glyph),
          }),
          None => break,
        }
      }
    }

    match base_glyph {
      Some(glyph) => {
        let Ok(depth) = console_core_number_conversion::fixed_index(suffix.len());
        best = Some((
          OutputCharArguments {
            unichar: base,
            glyph: u32::from(glyph),
          },
          depth,
        ));

        match decomposition_preference {
          DecompositionPreference::Shortest => break,
          DecompositionPreference::Full => {}
        }
      }
      None => {}
    }

    current = base;
  }

  let (base, count) = match best {
    Some(found) => found,
    None => return Ok(0),
  };
  let Ok(()) = output_char(ctx.buffer, base);
  let Ok(depth) = console_core_number_conversion::index(count);
  let mut emitted = 1u32;

  for mark in suffix.into_iter().take(depth).rev() {
    let Ok(()) = output_char(ctx.buffer, mark);
    emitted = emitted.wrapping_add(1);
  }

  Ok(emitted)
}

fn decompose_current_character(
  ctx: &mut hb_ot_shape_normalize_context_t,
  decomposition_preference: DecompositionPreference,
) -> Result<(), console_core_never::Never> {
  match decompose_current_character_checked(ctx, decomposition_preference) {
    Ok(()) => Ok(()),
    Err(limit) => ctx.buffer.record_limit(limit),
  }
}

fn decompose_current_character_checked(
  ctx: &mut hb_ot_shape_normalize_context_t,
  decomposition_preference: DecompositionPreference,
) -> Result<(), crate::BufferLimit> {
  let shortest = matches!(decomposition_preference, DecompositionPreference::Shortest);

  let current_2 = ctx.buffer.cur(0)?;
  let Ok(u) = (current_2).as_codepoint();
  let Ok(glyph) = ctx.nominal_glyph(u);

  match glyph {
    Some(glyph_2) => match Flag::from(shortest) {
      Flag::Set => {
        let Ok(()) = next_char(ctx.buffer, u32::from(glyph_2));
        return Ok(());
      }
      Flag::Clear => {}
    },
    None => {}
  }

  match crate::explicit_answers::UpperBound::from(
    ({
      let Ok(explicit_value) = decompose(ctx, DecompositionPreference::from(shortest), u);
      explicit_value
    }) > 0,
  ) {
    crate::explicit_answers::UpperBound::Above => {
      let Ok(()) = skip_char(ctx.buffer);
      return Ok(());
    }
    crate::explicit_answers::UpperBound::NotAbove => {}
  }

  match glyph {
    Some(glyph_3) => {
      let Ok(()) = next_char(ctx.buffer, u32::from(glyph_3));
      return Ok(());
    }
    None => {}
  }

  let current_3 = ctx.buffer.cur(0)?;
  let Ok(is_unicode_space) = (current_3).is_unicode_space();

  finish_is_unicode_space(ctx, u, is_unicode_space)
}

fn finish_is_unicode_space(
  ctx: &mut hb_ot_shape_normalize_context_t,
  u: u32,
  is_unicode_space: crate::explicit_answers::UnicodeSpaceClass,
) -> Result<(), crate::BufferLimit> {
  match is_unicode_space {
    crate::explicit_answers::UnicodeSpaceClass::UnicodeSpace => {
      let space_type = u.space_fallback();

      let mapped = map_space(ctx, space_type)?;

      match mapped {
        crate::explicit_answers::Application::Applied => return Ok(()),
        crate::explicit_answers::Application::Skipped => {}
      }
    }
    crate::explicit_answers::UnicodeSpaceClass::Other => {}
  }

  finish_next_char(ctx, u)
}

fn finish_next_char(
  ctx: &mut hb_ot_shape_normalize_context_t,
  u: u32,
) -> Result<(), crate::BufferLimit> {
  match u {
    0x2011 => {
      let Ok(explicit_value) = ctx.nominal_glyph(0x2010);

      match explicit_value {
        Some(other_glyph) => {
          let Ok(()) = next_char(ctx.buffer, u32::from(other_glyph));
          return Ok(());
        }
        None => {}
      }
    }
    _ => {}
  }

  let Ok(()) = next_char(ctx.buffer, 0);

  Ok(())
}

fn handle_variation_selector_cluster(
  ctx: &mut hb_ot_shape_normalize_context_t,
  end: u64,
  _: DecompositionPreference,
) -> Result<(), ::console_core_never::Never> {
  match handle_variation_selector_cluster_checked(ctx, end) {
    Ok(()) => Ok(()),
    Err(limit) => ctx.buffer.record_limit(limit),
  }
}

fn handle_variation_selector_cluster_checked(
  ctx: &mut hb_ot_shape_normalize_context_t,
  end: u64,
) -> Result<(), crate::BufferLimit> {
  let glyph_steps = ctx.buffer.idx..end.within_limits_subtract(1);

  for _glyph_step in glyph_steps {
    let idx_requirements = match Requirements::from(ctx.buffer.idx < end.wrapping_sub(1)) {
      Requirements::Met => Requirements::from(
        ({
          let Ok(explicit_value) = ctx.buffer.state();
          explicit_value
        }) == BufferState::Ready,
      ),
      Requirements::Unmet => Requirements::Unmet,
    };

    match idx_requirements {
      Requirements::Met => {}
      Requirements::Unmet => break,
    }

    handle_glyph_step(ctx, end)?;
  }

  handle_ctx(ctx, end)
}

fn handle_glyph_step(
  ctx: &mut hb_ot_shape_normalize_context_t,
  end: u64,
) -> Result<(), crate::BufferLimit> {
  match Flag::from(
    ({
      let current = ctx.buffer.cur(1)?;
      let Ok(explicit_value) = (current).as_codepoint();
      explicit_value
    })
    .is_variation_selector()
      == crate::explicit_answers::VariationRole::Selector,
  ) {
    Flag::Set => {
      map_variation_cluster(ctx, end)?;
    }
    Flag::Clear => {
      let Ok(()) = ctx.set_current_glyph();
      let Ok(()) = ctx.buffer.next_glyph();
    }
  }

  Ok(())
}

fn handle_ctx(
  ctx: &mut hb_ot_shape_normalize_context_t,
  end: u64,
) -> Result<(), crate::BufferLimit> {
  match LowerBound::from(ctx.buffer.idx < end) {
    LowerBound::Below => {
      let Ok(()) = ctx.set_current_glyph();
      let Ok(()) = ctx.buffer.next_glyph();
    }
    LowerBound::NotBelow => {}
  };

  Ok(())
}

fn decompose_multi_char_cluster(
  ctx: &mut hb_ot_shape_normalize_context_t,
  end: u64,
  decomposition_preference: DecompositionPreference,
) -> Result<(), console_core_never::Never> {
  let short_circuit = matches!(decomposition_preference, DecompositionPreference::Shortest);

  let mut i = ctx.buffer.idx;

  let i_steps = i..end;

  for _i_step in i_steps {
    match Requirements::from(
      ({
        let Ok(explicit_value) = ctx.buffer.state();
        explicit_value
      }) == BufferState::Ready,
    ) {
      Requirements::Met => {}
      Requirements::Unmet => break,
    }

    match Flag::from(
      ({
        let Ok(explicit_value) = match ctx.buffer.info.font_record(i) {
          Ok(part) => part,
          Err(_out_of_bounds) => return ctx.buffer.record_limit(crate::BufferLimit::GlyphIndex),
        }
        .as_codepoint();
        explicit_value
      })
      .is_variation_selector()
        == crate::explicit_answers::VariationRole::Selector,
    ) {
      Flag::Set => {
        let Ok(()) = handle_variation_selector_cluster(
          ctx,
          end,
          DecompositionPreference::from(short_circuit),
        );
        return Ok(());
      }
      Flag::Clear => {}
    }

    i = i.wrapping_add(1);
  }

  let idx_steps = ctx.buffer.idx..end;

  for _idx_step in idx_steps {
    let requirements = match Requirements::from(ctx.buffer.idx < end) {
      Requirements::Met => Requirements::from(
        ({
          let Ok(explicit_value) = ctx.buffer.state();
          explicit_value
        }) == BufferState::Ready,
      ),
      Requirements::Unmet => Requirements::Unmet,
    };

    match requirements {
      Requirements::Met => {}
      Requirements::Unmet => break,
    }

    let Ok(()) = decompose_current_character(ctx, DecompositionPreference::from(short_circuit));
  }

  Ok(())
}

#[must_use]
fn compare_combining_class(
  pa: &GlyphInfo,
  pb: &GlyphInfo,
) -> Result<crate::explicit_answers::CombiningOrder, console_core_never::Never> {
  let Ok(a) = pa.modified_combining_class();
  let Ok(b) = pb.modified_combining_class();

  Ok(crate::explicit_answers::CombiningOrder::from(a > b))
}

pub fn _hb_ot_shape_normalize<'a, 'x>(
  plan: &'a ShapePlan,
  buffer: &'x mut hb_buffer_t,
  _face: &'a Shaper<'a>,
  font_funcs: &'x mut FontFuncsDispatch<'a, '_>,
) -> Result<(), console_core_never::Never> {
  match hb_ot_shape_normalize_checked(plan, buffer, font_funcs) {
    Ok(()) => Ok(()),
    Err(limit) => buffer.record_limit(limit),
  }
}

fn hb_ot_shape_normalize_checked<'a, 'x>(
  plan: &'a ShapePlan,
  buffer: &'x mut hb_buffer_t,
  font_funcs: &'x mut FontFuncsDispatch<'a, '_>,
) -> Result<(), crate::BufferLimit> {
  let Ok(is_empty) = buffer.is_empty();

  match is_empty {
    crate::explicit_answers::Emptiness::Empty => return Ok(()),
    crate::explicit_answers::Emptiness::NonEmpty => {}
  }

  let Ok(()) = buffer.assert_unicode_vars();

  let mut mode = plan.shaper.normalization_preference;

  match Equality::from(mode == HB_OT_SHAPE_NORMALIZATION_MODE_AUTO) {
    Equality::Equal => match Flag::from(plan.has_gpos_mark) {
      Flag::Set => {
        mode = HB_OT_SHAPE_NORMALIZATION_MODE_COMPOSED_DIACRITICS;
      }
      Flag::Clear => {
        mode = HB_OT_SHAPE_NORMALIZATION_MODE_COMPOSED_DIACRITICS;
      }
    },
    Equality::Unequal => {}
  }

  finish_prepare_marks(plan, buffer, font_funcs, mode)
}

fn finish_prepare_marks<'a, 'x>(
  plan: &'a ShapePlan,
  buffer: &'x mut hb_buffer_t,
  font_funcs: &'x mut FontFuncsDispatch<'a, '_>,
  mode: i32,
) -> Result<(), crate::BufferLimit> {
  let mut ctx = hb_ot_shape_normalize_context_t {
    plan,
    buffer,
    font_funcs,
    decompose: match plan.shaper.decompose {
      Some(found_value) => found_value,
      None => |explicit_argument_0, explicit_argument_1| {
        let Ok(explicit_value) = decompose_unicode(explicit_argument_0, explicit_argument_1);
        explicit_value
      },
    },
    compose: match plan.shaper.compose {
      Some(found_value) => found_value,
      None => |context, pair| {
        let Ok(composed) = compose_unicode(context, pair);
        composed
      },
    },
  };

  let marks = prepare_marks(mode, &mut ctx)?;

  finish_marks(mode, &mut ctx, marks)
}

fn prepare_marks(
  mode: i32,
  ctx: &mut hb_ot_shape_normalize_context_t<'_, '_, '_>,
) -> Result<Flag, crate::BufferLimit> {
  let marks = decompose_clusters(ctx, mode)?;

  match marks {
    Flag::Set => order_marks(ctx)?,
    Flag::Clear => {}
  }

  Ok(marks)
}

fn finish_marks(
  mode: i32,
  ctx: &mut hb_ot_shape_normalize_context_t<'_, '_, '_>,
  marks: Flag,
) -> Result<(), crate::BufferLimit> {
  update_joiners(ctx.buffer)?;

  let finish_marks_requirements = match Requirements::from(matches!(marks, Flag::Set)) {
    Requirements::Met => match Requirements::from(
      ({
        let Ok(explicit_value) = ctx.buffer.state();
        explicit_value
      }) == BufferState::Ready,
    ) {
      Requirements::Met => Requirements::from(matches!(
        mode,
        HB_OT_SHAPE_NORMALIZATION_MODE_COMPOSED_DIACRITICS
          | HB_OT_SHAPE_NORMALIZATION_MODE_COMPOSED_DIACRITICS_NO_SHORT_CIRCUIT
      )),
      Requirements::Unmet => Requirements::Unmet,
    },
    Requirements::Unmet => Requirements::Unmet,
  };

  finish_recompose_clusters(ctx, finish_marks_requirements)
}

fn finish_recompose_clusters(
  ctx: &mut hb_ot_shape_normalize_context_t<'_, '_, '_>,
  finish_marks_requirements: Requirements,
) -> Result<(), crate::BufferLimit> {
  match finish_marks_requirements {
    Requirements::Unmet => return Ok(()),
    Requirements::Met => {}
  }

  recompose_clusters(ctx)
}

fn map_space(
  ctx: &mut hb_ot_shape_normalize_context_t,
  space_type: u8,
) -> Result<crate::explicit_answers::Application, crate::BufferLimit> {
  use crate::explicit_answers::Application;

  match space_type {
    hb_unicode_funcs_t::NOT_SPACE => return Ok(Application::Skipped),
    _ => {}
  }

  let Ok(space) = ctx.nominal_glyph(0x0020);
  let glyph = match space.or(ctx.buffer.invisible) {
    Some(id) => id,
    None => return Ok(Application::Skipped),
  };
  let current = ctx.buffer.cur_mut(0)?;
  let Ok(()) = current.set_unicode_space_fallback_type(space_type);
  let Ok(()) = next_char(ctx.buffer, u32::from(glyph));
  ctx.buffer.scratch_flags |= HB_BUFFER_SCRATCH_FLAG_HAS_SPACE_FALLBACK;
  Ok(Application::Applied)
}

fn output_variation(
  ctx: &mut hb_ot_shape_normalize_context_t,
  variant: Option<GlyphId>,
) -> Result<(), crate::BufferLimit> {
  match variant {
    Some(glyph_id) => {
      let current_4 = ctx.buffer.cur_mut(0)?;
      (current_4).layout = bytemuck::cast::<u32, _>(u32::from(glyph_id));
      let current_5 = ctx.buffer.cur(0)?;
      let unicode = (current_5).glyph_id;
      let Ok(()) = ctx.buffer.replace_glyphs(
        crate::arguments::GlyphCounts {
          num_in: 2,
          num_out: 1,
        },
        &[unicode],
      );
    }
    None => {
      let Ok(()) = ctx.set_current_glyph();
      let Ok(()) = ctx.buffer.next_glyph();

      ctx.buffer.scratch_flags |= HB_BUFFER_SCRATCH_FLAG_HAS_VARIATION_SELECTOR_FALLBACK;

      output_variation_cur_mut(ctx)?;

      let Ok(()) = ctx.set_current_glyph();
      let Ok(()) = ctx.buffer.next_glyph();
    }
  }

  Ok(())
}

fn output_variation_cur_mut(
  ctx: &mut hb_ot_shape_normalize_context_t,
) -> Result<(), crate::BufferLimit> {
  let current_6 = ctx.buffer.cur_mut(0)?;
  let Ok(()) =
    (current_6).set_variation_selector(crate::explicit_answers::VariationMapping::Custom);

  match crate::explicit_answers::Presence::from(ctx.buffer.not_found_variation_selector.is_some())
  {
    crate::explicit_answers::Presence::Present => {
      let current_7 = ctx.buffer.cur_mut(0)?;
      let Ok(()) = (current_7).clear_default_ignorable();
    }
    crate::explicit_answers::Presence::Absent => {}
  }

  Ok(())
}

fn scan_marks(
  buffer: &hb_buffer_t,
  kind: crate::explicit_answers::MarkClass,
) -> Result<u64, crate::BufferLimit> {
  let mut end = buffer.idx.wrapping_add(1);

  for index in end..buffer.len {
    let info = buffer.info.glyph_record(index)?;
    let Ok(class) = info.is_unicode_mark();

    match Equality::from(class == kind) {
      Equality::Equal => end = end.wrapping_add(1),
      Equality::Unequal => break,
    }
  }

  Ok(end)
}

fn copy_simple_glyphs(
  ctx: &mut hb_ot_shape_normalize_context_t,
  end: u64,
) -> Result<(), crate::BufferLimit> {
  let mut done = 0;

  for _step in ctx.buffer.idx..end {
    let current = ctx.buffer.cur(done)?;
    let Ok(mapped) = ctx.nominal_glyph(current.glyph_id);
    let id = match mapped {
      Some(glyph) => u32::from(glyph),
      None => break,
    };
    let output = ctx.buffer.cur_mut(done)?;
    output.layout = bytemuck::cast::<u32, _>(id);
    done = done.wrapping_add(1);
  }

  let Ok(()) = ctx.buffer.next_glyphs(done);
  Ok(())
}

fn decompose_clusters(
  ctx: &mut hb_ot_shape_normalize_context_t,
  mode: hb_ot_shape_normalization_mode_t,
) -> Result<Flag, crate::BufferLimit> {
  let always_short_circuit = mode == HB_OT_SHAPE_NORMALIZATION_MODE_NONE;
  let might_short_circuit = !matches!(
    mode,
    HB_OT_SHAPE_NORMALIZATION_MODE_DECOMPOSED
      | HB_OT_SHAPE_NORMALIZATION_MODE_COMPOSED_DIACRITICS_NO_SHORT_CIRCUIT
  );
  let single = DecompositionPreference::from(might_short_circuit);
  let cluster = DecompositionPreference::from(always_short_circuit);
  let mut marks = Flag::Clear;

  let Ok(()) = ctx.buffer.clear_output();
  let count = ctx.buffer.len;
  ctx.buffer.idx = 0;

  for _step in 0..=count {
    let mut end = scan_marks(ctx.buffer, crate::explicit_answers::MarkClass::Other)?;

    let idx_steps = decompose_clusters_idx_steps(ctx, single, count, &mut end)?;

    'over__idx_step_2: for _idx_step in idx_steps {
      let decompose_clusters_requirements = match Requirements::from(ctx.buffer.idx < end) {
        Requirements::Met => Requirements::from(
          ({
            let Ok(explicit_value) = ctx.buffer.state();
            explicit_value
          }) == BufferState::Ready,
        ),
        Requirements::Unmet => Requirements::Unmet,
      };

      match decompose_clusters_requirements {
        Requirements::Met => {}
        Requirements::Unmet => break 'over__idx_step_2,
      }

      let Ok(()) = decompose_current_character(ctx, single);
    }

    let idx_alternatives = match Alternatives::from(ctx.buffer.idx == count) {
      Alternatives::Any => Alternatives::Any,
      Alternatives::None => Alternatives::from(
        ({
          let Ok(explicit_value) = ctx.buffer.state();
          explicit_value
        }) != BufferState::Ready,
      ),
    };

    match idx_alternatives {
      Alternatives::Any => break,
      Alternatives::None => {}
    }

    marks = Flag::Set;

    let checked_value = scan_marks(ctx.buffer, crate::explicit_answers::MarkClass::Mark)?;
    end = checked_value;
    let Ok(()) = decompose_multi_char_cluster(ctx, end, cluster);

    let alternatives = match Alternatives::from(ctx.buffer.idx >= count) {
      Alternatives::Any => Alternatives::Any,
      Alternatives::None => Alternatives::from(
        ({
          let Ok(explicit_value) = ctx.buffer.state();
          explicit_value
        }) != BufferState::Ready,
      ),
    };

    match alternatives {
      Alternatives::Any => break,
      Alternatives::None => {}
    }
  }

  let Ok(()) = ctx.buffer.sync();

  Ok(marks)
}

fn decompose_clusters_idx_steps(
  ctx: &mut hb_ot_shape_normalize_context_t,
  single: DecompositionPreference,
  count: u64,
  end: &mut u64,
) -> Result<core::ops::Range<u64>, crate::BufferLimit> {
  match LowerBound::from(*end < count) {
    LowerBound::Below => {
      *end = end.wrapping_sub(1);
    }
    LowerBound::NotBelow => {}
  }

  match single {
    DecompositionPreference::Shortest => copy_simple_glyphs(ctx, *end)?,
    DecompositionPreference::Full => {}
  }

  let idx_steps = ctx.buffer.idx..*end;
  Ok(idx_steps)
}

fn order_marks(ctx: &mut hb_ot_shape_normalize_context_t) -> Result<(), crate::BufferLimit> {
  let count = ctx.buffer.len;
  let mut i = 0;

  let i_steps = i..count;

  for _i_step in i_steps {
    match Requirements::from(i < count) {
      Requirements::Met => {}
      Requirements::Unmet => break,
    }

    let current = ctx.buffer.info.glyph_record(i)?;
    let Ok(class) = current.modified_combining_class();

    match Equality::from(class == 0) {
      Equality::Equal => {
        i = u64::wrapping_add(i, 1);
        continue;
      }
      Equality::Unequal => {}
    }

    let mut end = u64::wrapping_add(i, 1);

    'inner_for_2: for _ in (::core::ops::Range {
      start: end,
      end: count,
    }) {
      let glyph_end = ctx.buffer.info.glyph_record(end)?;
      let Ok(explicit_value) = (*glyph_end).modified_combining_class();

      match explicit_value {
        0 => break 'inner_for_2,
        _ => {}
      }

      end = (::core::num::Wrapping(end) + ::core::num::Wrapping(1)).0;
    }

    match crate::explicit_answers::Maximum::from(end.wrapping_sub(i) <= MAX_COMBINING_MARKS) {
      crate::explicit_answers::Maximum::Within => {
        let Ok(()) = ctx
          .buffer
          .sort(i..end, |explicit_argument_0, explicit_argument_1| {
            matches!(
              {
                let Ok(explicit_value) =
                  compare_combining_class(explicit_argument_0, explicit_argument_1);
                explicit_value
              },
              crate::explicit_answers::CombiningOrder::Precedes
            )
          });

        match ctx.plan.shaper.reorder_marks {
          Some(reorder_marks) => {
            reorder_marks(ctx.plan, ctx.buffer, i, end);
          }
          None => {}
        }
      }
      crate::explicit_answers::Maximum::Outside => {}
    }

    i = end.wrapping_add(1);
  }

  Ok(())
}

fn recompose_clusters(
  ctx: &mut hb_ot_shape_normalize_context_t,
) -> Result<(), crate::BufferLimit> {
  let count = ctx.buffer.len;
  let mut starter = 0;
  let Ok(()) = ctx.buffer.clear_output();
  let Ok(()) = ctx.buffer.next_glyph();

  let idx_steps = ctx.buffer.idx..count;

  for _idx_step in idx_steps {
    let recompose_clusters_requirements = match Requirements::from(ctx.buffer.idx < count) {
      Requirements::Met => Requirements::from(
        ({
          let Ok(explicit_value) = ctx.buffer.state();
          explicit_value
        }) == BufferState::Ready,
      ),
      Requirements::Unmet => Requirements::Unmet,
    };

    match recompose_clusters_requirements {
      Requirements::Met => {}
      Requirements::Unmet => break,
    }

    let cur = ctx.buffer.cur(0)?;

    let Ok(is_unicode_mark) = cur.is_unicode_mark();

    let combined_requirements = match Requirements::from(matches!(
      is_unicode_mark,
      crate::explicit_answers::MarkClass::Mark
    )) {
      Requirements::Met => {
        match Requirements::from(starter == ctx.buffer.out_len.wrapping_sub(1)) {
          Requirements::Met => Requirements::Met,
          Requirements::Unmet => Requirements::from(
            ({
              let previous = ctx.buffer.prev()?;
              let Ok(explicit_value) = (previous).modified_combining_class();
              explicit_value
            }) < ({
              let Ok(explicit_value) = cur.modified_combining_class();
              explicit_value
            }),
          ),
        }
      }
      Requirements::Unmet => Requirements::Unmet,
    };

    match combined_requirements {
      Requirements::Met => {
        let Ok(buffer_out_info) = ctx.buffer.out_info();
        let Ok(starter_index) = console_core_number_conversion::index(starter);
        let glyph_3 = buffer_out_info
          .get(starter_index)
          .ok_or(crate::BufferLimit::GlyphIndex)?;
        let Ok(a) = glyph_3.as_codepoint();
        let Ok(b) = cur.as_codepoint();

        let applied = compose_mark(
          ctx,
          starter,
          crate::arguments::Composition { base: a, next: b },
        )?;

        match applied {
          crate::explicit_answers::Application::Applied => continue,
          crate::explicit_answers::Application::Skipped => {}
        }
      }
      Requirements::Unmet => {}
    }

    let Ok(()) = ctx.buffer.next_glyph();

    recompose_clusters_for_idx_step(ctx, &mut starter)?;
  }

  let Ok(()) = ctx.buffer.sync();

  Ok(())
}

fn recompose_clusters_for_idx_step(
  ctx: &mut hb_ot_shape_normalize_context_t,
  starter: &mut u64,
) -> Result<(), crate::BufferLimit> {
  match Equality::from(
    ({
      let previous_2 = ctx.buffer.prev()?;
      let Ok(explicit_value) = (previous_2).modified_combining_class();
      explicit_value
    }) == 0,
  ) {
    Equality::Equal => {
      *starter = ctx.buffer.out_len.wrapping_sub(1);
    }
    Equality::Unequal => {}
  }

  Ok(())
}

fn compose_mark(
  ctx: &mut hb_ot_shape_normalize_context_t,
  starter: u64,
  pair: crate::arguments::Composition,
) -> Result<crate::explicit_answers::Application, crate::BufferLimit> {
  use crate::explicit_answers::Application;
  let composed = match (ctx.compose)(ctx, pair) {
    Some(value) => value,
    None => return Ok(Application::Skipped),
  };
  let Ok(mapped) = ctx.nominal_glyph(composed);
  let glyph_id = match mapped {
    Some(value) => value,
    None => return Ok(Application::Skipped),
  };

  let Ok(()) = ctx.buffer.next_glyph();

  let Ok(explicit_value_3) = ctx.buffer.state();

  match explicit_value_3 {
    BufferState::Failed(limit) => return Err(limit),
    BufferState::Ready => {}
  }

  let Ok(()) = ctx.buffer.merge_out_clusters(starter..ctx.buffer.out_len);
  ctx.buffer.out_len = ctx.buffer.out_len.wrapping_sub(1);

  let mut flags = ctx.buffer.scratch_flags;
  let Ok(buffer_out_info_mut) = ctx.buffer.out_info_mut();
  let Ok(starter_index_2) = console_core_number_conversion::index(starter);
  let info = buffer_out_info_mut
    .get_mut(starter_index_2)
    .ok_or(crate::BufferLimit::GlyphIndex)?;
  info.glyph_id = composed;
  info.layout = bytemuck::cast::<u32, _>(u32::from(glyph_id));
  let Ok(()) = info.init_unicode_props(&mut flags);
  ctx.buffer.scratch_flags = flags;

  Ok(Application::Applied)
}

fn map_variation_cluster(
  ctx: &mut hb_ot_shape_normalize_context_t,
  end: u64,
) -> Result<(), crate::BufferLimit> {
  let idx_steps = map_variation_cluster_idx_steps(ctx, end)?;

  'over__idx_step_2: for _idx_step in idx_steps {
    let map_variation_cluster_requirements = map_variation_cluster_for_idx_step(ctx, end)?;

    match map_variation_cluster_requirements {
      Requirements::Met => {}
      Requirements::Unmet => break 'over__idx_step_2,
    }

    let Ok(()) = ctx.set_current_glyph();
    let Ok(()) = ctx.buffer.next_glyph();
  }

  Ok(())
}

fn map_variation_cluster_for_idx_step(
  ctx: &mut hb_ot_shape_normalize_context_t,
  end: u64,
) -> Result<Requirements, crate::BufferLimit> {
  Ok(match Requirements::from(ctx.buffer.idx < end) {
    Requirements::Met => Requirements::from(
      ({
        let current_8 = ctx.buffer.cur(0)?;
        let Ok(explicit_value) = (current_8).as_codepoint();
        explicit_value
      })
      .is_variation_selector()
        == crate::explicit_answers::VariationRole::Selector,
    ),
    Requirements::Unmet => Requirements::Unmet,
  })
}

fn map_variation_cluster_idx_steps(
  ctx: &mut hb_ot_shape_normalize_context_t,
  end: u64,
) -> Result<core::ops::Range<u64>, crate::BufferLimit> {
  let current_2 = ctx.buffer.cur(0)?;
  let Ok(base) = (current_2).as_codepoint();
  let current_3 = ctx.buffer.cur(1)?;
  let Ok(selector) = (current_3).as_codepoint();

  {
    let Ok(explicit_value) = ctx.variant_glyph(crate::arguments::VariationGlyph {
      codepoint: base,
      selector,
    });

    output_variation(ctx, explicit_value)?;
  }

  let idx_steps = ctx.buffer.idx..end;
  Ok(idx_steps)
}

fn update_joiners(buffer: &mut hb_buffer_t) -> Result<(), crate::BufferLimit> {
  match buffer.scratch_flags & HB_BUFFER_SCRATCH_FLAG_HAS_CGJ {
    0 => return Ok(()),
    _ => {}
  }

  for i in 1..buffer.len.within_limits_subtract(1) {
    update_joiners_for_glyph_record(buffer, i)?;
  }

  Ok(())
}

fn update_joiners_for_glyph_record(
  buffer: &mut hb_buffer_t,
  i: u64,
) -> Result<(), crate::BufferLimit> {
  let glyph_i_2 = buffer.info.glyph_record(i)?;

  match Equality::from(glyph_i_2.glyph_id == 0x034F) {
    Equality::Equal => {
      let glyph = buffer.info.glyph_record(i.wrapping_sub(1))?;
      let Ok(last) = (*glyph).modified_combining_class();
      update_glyph_record(buffer, i, last)?;
    }
    Equality::Unequal => {}
  }

  Ok(())
}

fn update_glyph_record(
  buffer: &mut hb_buffer_t,
  i: u64,
  last: u8,
) -> Result<(), crate::BufferLimit> {
  let glyph_2 = buffer.info.glyph_record(i.wrapping_add(1))?;
  let Ok(next) = (*glyph_2).modified_combining_class();

  match (
    Alternatives::from(next == 0),
    Alternatives::from(last <= next),
  ) {
    (Alternatives::Any, _) | (_, Alternatives::Any) => {
      let glyph_i_3 = buffer.info.glyph_record_mut(i)?;
      let Ok(()) = (*glyph_i_3).unhide();
    }
    (Alternatives::None, Alternatives::None) => {}
  }

  Ok(())
}
