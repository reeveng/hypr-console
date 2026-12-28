use crate::explicit_answers::{
  CodepointKind, CombiningTClass, HangulSyllable, HangulTone, HangulVowel, LClass, LowerBound,
  Presence, Requirements, TClass,
};
use console_core_arithmetic::WithinLimitsAdd;
use console_core_font_reading::array::FontSlice;

use alloc::boxed::Box;

use super::buffer::*;
use super::font_funcs::FontFuncsDispatch;
use super::ot_map::*;
use super::ot_shape::*;
use super::ot_shape_normalize::HB_OT_SHAPE_NORMALIZATION_MODE_NONE;
use super::ot_shape_plan::ShapePlan;
use super::ot_shaper::*;
use super::*;
use crate::BufferFlags;
use crate::hb::unicode::Codepoint;

const LJMO: u8 = 1;
const VJMO: u8 = 2;
const TJMO: u8 = 3;

impl GlyphInfo {
  pub(crate) const HANGUL_SHAPING_FEATURE_VAR: super::buffer::GlyphStorage =
    Self::OT_SHAPER_VAR_U8_AUXILIARY_VAR;
}

fn collect_features_hangul(
  planner: &mut hb_ot_shape_planner_t,
) -> Result<(), console_core_never::Never> {
  let Ok(()) = planner.ot_map.add_tag(b"ljmo", F_NONE);
  let Ok(()) = planner.ot_map.add_tag(b"vjmo", F_NONE);
  let Ok(()) = planner.ot_map.add_tag(b"tjmo", F_NONE);

  Ok(())
}

fn override_features_hangul(
  planner: &mut hb_ot_shape_planner_t,
) -> Result<(), console_core_never::Never> {
  let Ok(()) = planner.ot_map.disable_feature({
    let Ok(value) = Tag::new(b"calt");
    value
  });

  Ok(())
}

struct hangul_shape_plan_t {
  mask_array: [hb_mask_t; 4],
}

#[must_use]
fn data_create_hangul(
  map: &hb_ot_map_t,
) -> Result<hangul_shape_plan_t, console_core_never::Never> {
  Ok(hangul_shape_plan_t {
    mask_array: [
      0,
      ({
        let Ok(explicit_value) = map.get_1_mask({
          let Ok(value) = Tag::new(b"ljmo");
          value
        });
        explicit_value
      }),
      ({
        let Ok(explicit_value) = map.get_1_mask({
          let Ok(value) = Tag::new(b"vjmo");
          value
        });
        explicit_value
      }),
      ({
        let Ok(explicit_value) = map.get_1_mask({
          let Ok(value) = Tag::new(b"tjmo");
          value
        });
        explicit_value
      }),
    ],
  })
}

const L_BASE: u32 = 0x1100;
const V_BASE: u32 = 0x1161;
const T_BASE: u32 = 0x11A7;
const L_COUNT: u32 = 19;
const V_COUNT: u32 = 21;
const T_COUNT: u32 = 28;
const N_COUNT: u32 = V_COUNT * T_COUNT;
const S_COUNT: u32 = L_COUNT * N_COUNT;
const S_BASE: u32 = 0xAC00;

#[must_use]
fn is_combining_l(
  u: u32,
) -> Result<crate::explicit_answers::CombiningLClass, console_core_never::Never> {
  Ok(crate::explicit_answers::CombiningLClass::from(
    (L_BASE..u32::wrapping_add(L_BASE, L_COUNT)).contains(&u),
  ))
}

#[must_use]
fn is_combining_v(
  u: u32,
) -> Result<crate::explicit_answers::CombiningVClass, console_core_never::Never> {
  Ok(crate::explicit_answers::CombiningVClass::from(
    (V_BASE..u32::wrapping_add(V_BASE, V_COUNT)).contains(&u),
  ))
}

#[must_use]
fn is_combining_t(u: u32) -> Result<CombiningTClass, console_core_never::Never> {
  Ok(CombiningTClass::from(
    (u32::wrapping_add(T_BASE, 1)..u32::wrapping_add(T_BASE, T_COUNT)).contains(&u),
  ))
}

#[must_use]
fn is_combined_s(u: u32) -> Result<HangulSyllable, ::console_core_never::Never> {
  Ok(HangulSyllable::from(
    (S_BASE..u32::wrapping_add(S_BASE, S_COUNT)).contains(&u),
  ))
}

#[must_use]
fn is_l(u: u32) -> Result<crate::explicit_answers::LClass, console_core_never::Never> {
  Ok(crate::explicit_answers::LClass::from(
    matches!(u, 0x1100..=0x115F | 0xA960..=0xA97C),
  ))
}

#[must_use]
fn is_v(u: u32) -> Result<HangulVowel, ::console_core_never::Never> {
  Ok(HangulVowel::from(
    matches!(u, 0x1160..=0x11A7 | 0xD7B0..=0xD7C6),
  ))
}

#[must_use]
fn is_t(u: u32) -> Result<TClass, console_core_never::Never> {
  Ok(TClass::from(matches!(u, 0x11A8..=0x11FF | 0xD7CB..=0xD7FB)))
}

#[must_use]
fn is_hangul_tone(u: u32) -> Result<HangulTone, ::console_core_never::Never> {
  Ok(HangulTone::from((0x302E..=0x302F).contains(&u)))
}

fn is_zero_width_char(
  face: &mut FontFuncsDispatch,
  c: Codepoint,
) -> Result<CodepointKind, console_core_never::Never> {
  Ok(CodepointKind::from({
    let Ok(explicit_value) = face.nominal_glyph(c);

    match explicit_value {
      Some(glyph) => {
        ({
          let Ok(explicit_value_2) = face.advance_width(glyph);
          explicit_value_2
        }) == 0
      }
      None => false,
    }
  }))
}

fn preprocess_text_hangul(
  _: &ShapePlan,
  face: &mut FontFuncsDispatch,
  buffer: &mut hb_buffer_t,
) -> Result<(), console_core_never::Never> {
  match preprocess_text_hangul_checked(face, buffer) {
    Ok(()) => Ok(()),
    Err(limit) => buffer.record_limit(limit),
  }
}

fn preprocess_text_hangul_checked(
  face: &mut FontFuncsDispatch,
  buffer: &mut hb_buffer_t,
) -> Result<(), crate::BufferLimit> {
  let Ok(()) = buffer.allocate_var(GlyphInfo::HANGUL_SHAPING_FEATURE_VAR);

  let Ok(()) = buffer.clear_output();

  let mut start = 0;
  let mut end = 0;
  buffer.idx = 0;

  for _idx_step in buffer.idx..buffer.len {
    match Requirements::from(buffer.idx < buffer.len) {
      Requirements::Met => {}
      Requirements::Unmet => break,
    }

    let current = buffer.cur(0)?;
    let u = (current).glyph_id;

    match is_hangul_tone(u) {
      Ok(HangulTone::Tone) => {
        position_tone(face, buffer, start..end, u)?;

        start = buffer.out_len;
        end = buffer.out_len;
        continue;
      }
      Ok(HangulTone::Other) => {}
    }

    start = buffer.out_len;

    let handled = prepare_idx_step(face, buffer, start, u)?;

    match handled {
      Some(limit) => {
        end = limit;
        continue;
      }
      None => {}
    }

    let Ok(()) = buffer.next_glyph();
  }

  let Ok(()) = buffer.sync();

  Ok(())
}

fn prepare_idx_step(
  face: &mut FontFuncsDispatch,
  buffer: &mut hb_buffer_t,
  start: u64,
  u: u32,
) -> Result<Option<u64>, crate::BufferLimit> {
  let Ok(leading) = is_l(u);
  let Ok(syllable) = is_combined_s(u);
  Ok(match (leading, syllable) {
    (LClass::L, _) => shape_jamo(face, buffer, u, start)?,
    (_, HangulSyllable::Combined) => shape_hangul_syllable(face, buffer, u, start)?,
    (_, HangulSyllable::Other) => None,
  })
}

fn setup_masks_hangul(
  plan: &ShapePlan,
  _: &mut FontFuncsDispatch,
  buffer: &mut hb_buffer_t,
) -> Result<(), console_core_never::Never> {
  let hangul_plan = match plan.data::<hangul_shape_plan_t>() {
    Ok(data) => data,
    Err(limit) => return buffer.record_limit(limit),
  };

  setup_masks_hangul_with_hangul_plan(buffer, hangul_plan)
}

fn setup_masks_hangul_with_hangul_plan(
  buffer: &mut hb_buffer_t,
  hangul_plan: &hangul_shape_plan_t,
) -> Result<(), console_core_never::Never> {
  for info in {
    let explicit_value = match buffer.info_slice_mut() {
      Ok(glyph) => glyph,
      Err(limit) => return buffer.record_limit(limit),
    };
    explicit_value
  } {
    info.mask |= *match hangul_plan
      .mask_array
      .font_record(u64::from(info.shaper_auxiliary))
    {
      Ok(element) => element,
      Err(_out_of_bounds) => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
    };
  }

  buffer.deallocate_var(GlyphInfo::HANGUL_SHAPING_FEATURE_VAR)
}

pub const HANGUL_SHAPER: hb_ot_shaper_t = hb_ot_shaper_t {
  collect_features: Some(|explicit_argument_0| {
    let Ok(explicit_value) = collect_features_hangul(explicit_argument_0);
    explicit_value
  }),
  override_features: Some(|explicit_argument_0| {
    let Ok(explicit_value) = override_features_hangul(explicit_argument_0);
    explicit_value
  }),
  create_data: Some(|plan| {
    Box::new({
      let Ok(explicit_value) = data_create_hangul(&plan.ot_map);
      explicit_value
    })
  }),
  preprocess_text: Some(
    |explicit_argument_0, explicit_argument_1, explicit_argument_2| {
      let Ok(explicit_value) = preprocess_text_hangul(
        explicit_argument_0,
        explicit_argument_1,
        explicit_argument_2,
      );
      explicit_value
    },
  ),
  postprocess_glyphs: None,
  normalization_preference: HB_OT_SHAPE_NORMALIZATION_MODE_NONE,
  decompose: None,
  compose: None,
  setup_masks: Some(
    |explicit_argument_0, explicit_argument_1, explicit_argument_2| {
      let Ok(explicit_value) = setup_masks_hangul(
        explicit_argument_0,
        explicit_argument_1,
        explicit_argument_2,
      );
      explicit_value
    },
  ),
  gpos_tag: None,
  reorder_marks: None,
  zero_width_marks: HB_OT_SHAPE_ZERO_WIDTH_MARKS_NONE,
  fallback_position: true,
};

fn shape_hangul_syllable(
  face: &mut FontFuncsDispatch,
  buffer: &mut hb_buffer_t,
  syllable: u32,
  start: u64,
) -> Result<Option<u64>, crate::BufferLimit> {
  let Ok(coverage) = face.has_glyph(syllable);
  let offset = syllable.wrapping_sub(S_BASE);
  let trailing = offset.wrapping_rem(T_COUNT);
  let mut follows = false;

  match (trailing, buffer.idx.within_limits_add(1) < buffer.len) {
    (0, true) => {
      let next = buffer.cur(1)?;
      let codepoint = next.glyph_id;
      let Ok(kind) = is_t(codepoint);
      follows = matches!(kind, TClass::T);
      let Ok(combining) = is_combining_t(codepoint);
      let Ok(candidate) = syllable_with_trailing(face, (syllable, codepoint), combining);

      match candidate {
        TrailingSyllable::Available(combined) => {
          let Ok(()) = buffer.replace_glyphs(
            crate::arguments::GlyphCounts {
              num_in: 2,
              num_out: 1,
            },
            &[combined],
          );
          return Ok(Some(start.wrapping_add(1)));
        }
        TrailingSyllable::Unavailable => {
          let Ok(()) = buffer.unsafe_to_break(Some(buffer.idx), Some(buffer.idx.wrapping_add(2)));
        }
        TrailingSyllable::Separate => {}
      }
    }
    _ => {}
  }

  match (coverage, follows) {
    (Presence::Absent, _) | (_, true) => {
      let pieces = decompose_hangul(face, buffer, offset, coverage)?;

      match pieces {
        Some(length) => return Ok(Some(start.wrapping_add(length))),
        None => {}
      }

      match crate::explicit_answers::Flag::from(follows) {
        crate::explicit_answers::Flag::Set => {
          let Ok(()) = buffer.unsafe_to_break(Some(buffer.idx), Some(buffer.idx.wrapping_add(2)));
        }
        crate::explicit_answers::Flag::Clear => {}
      }
    }
    (Presence::Present, false) => {}
  }

  shape_hangul_syllable_with_coverage(buffer, start, coverage)
}

fn shape_hangul_syllable_with_coverage(
  buffer: &mut hb_buffer_t,
  start: u64,
  coverage: Presence,
) -> Result<Option<u64>, crate::BufferLimit> {
  match coverage {
    Presence::Present => {
      let Ok(()) = buffer.next_glyph();
      Ok(Some(start.wrapping_add(1)))
    }
    Presence::Absent => Ok(None),
  }
}

fn decompose_hangul(
  face: &mut FontFuncsDispatch,
  buffer: &mut hb_buffer_t,
  offset: u32,
  coverage: Presence,
) -> Result<Option<u64>, crate::BufferLimit> {
  let start = buffer.out_len;
  let trailing = offset.wrapping_rem(T_COUNT);
  let leading = L_BASE.wrapping_add(offset.wrapping_div(N_COUNT));
  let vowel = V_BASE.wrapping_add(offset.wrapping_rem(N_COUNT).wrapping_div(T_COUNT));
  let final_jamo = T_BASE.wrapping_add(trailing);
  let mut length = match trailing {
    0 => 2,
    _ => 3,
  };
  let decomposed = [leading, vowel, final_jamo];
  let Ok(count) = console_core_number_conversion::index(length);

  for glyph in decomposed.iter().take(count) {
    let Ok(present) = face.has_glyph(*glyph);

    match present {
      Presence::Present => {}
      Presence::Absent => return Ok(None),
    }
  }

  let Ok(()) = buffer.replace_glyphs(
    crate::arguments::GlyphCounts {
      num_in: 1,
      num_out: length,
    },
    &decomposed,
  );

  decompose_hangul_with_trailing(buffer, coverage, start, trailing, &mut length)
}

fn decompose_hangul_with_trailing(
  buffer: &mut hb_buffer_t,
  coverage: Presence,
  start: u64,
  trailing: u32,
  length: &mut u64,
) -> Result<Option<u64>, crate::BufferLimit> {
  match Requirements::from(matches!((coverage, trailing), (Presence::Present, 0))) {
    Requirements::Met => {
      let Ok(()) = buffer.next_glyph();
      *length = length.wrapping_add(1);
    }
    Requirements::Unmet => {}
  }

  let span = start..start.wrapping_add(*length);
  let Ok(indices) = console_core_number_conversion::indices(span.clone());
  let Ok(output) = buffer.out_info_mut();
  let glyphs = output
    .get_mut(indices)
    .ok_or(crate::BufferLimit::GlyphIndex)?;

  for (glyph, feature) in glyphs.iter_mut().zip([LJMO, VJMO, TJMO]) {
    glyph.shaper_auxiliary = feature;
  }

  let Ok(()) = buffer.merge_out_grapheme_clusters(span);
  Ok(Some(*length))
}

fn position_tone(
  face: &mut FontFuncsDispatch,
  buffer: &mut hb_buffer_t,
  core::ops::Range { start, end }: core::ops::Range<u64>,
  u: Codepoint,
) -> Result<(), crate::BufferLimit> {
  match (start < end, end == buffer.out_len) {
    (true, true) => {
      let Ok(()) = buffer.unsafe_to_break_from_outbuffer(Some(start), Some(buffer.idx));
      let Ok(()) = buffer.next_glyph();

      let Ok(explicit_value) = is_zero_width_char(face, u);

      match explicit_value {
        CodepointKind::Other => {
          let Ok(()) = buffer.merge_out_grapheme_clusters(start..u64::wrapping_add(end, 1));
          let Ok(out_info) = buffer.out_info_mut();
          let glyph_end = out_info.glyph_record(end)?;
          let tone = *glyph_end;

          for i in (0..u64::wrapping_sub(end, start)).rev() {
            let glyph_2_source = out_info.glyph_record(u64::wrapping_add(i, start))?;
            let copied_glyph_2_source = *glyph_2_source;
            let glyph_2 =
              out_info.glyph_record_mut(u64::wrapping_add(i, start).wrapping_add(1))?;
            *glyph_2 = copied_glyph_2_source;
          }

          let glyph_start = out_info.glyph_record_mut(start)?;
          *glyph_start = tone;
        }
        CodepointKind::ZeroWidth => {}
      }
    }
    _ => {
      let Ok(circle) = match crate::explicit_answers::Flag::from(
        buffer
          .flags
          .contains(BufferFlags::DO_NOT_INSERT_DOTTED_CIRCLE),
      ) {
        crate::explicit_answers::Flag::Set => Ok(Presence::Absent),
        crate::explicit_answers::Flag::Clear => face.has_glyph(0x25CC),
      };

      match circle {
        Presence::Present => {
          let Ok(kind) = is_zero_width_char(face, u);
          let chars = match kind {
            CodepointKind::Other => [u, 0x25CC],
            CodepointKind::ZeroWidth => [0x25CC, u],
          };
          let Ok(()) = buffer.replace_glyphs(
            crate::arguments::GlyphCounts {
              num_in: 1,
              num_out: 2,
            },
            &chars,
          );
        }
        Presence::Absent => {
          let Ok(()) = buffer.next_glyph();
        }
      }
    }
  }

  Ok(())
}

fn shape_jamo(
  face: &mut FontFuncsDispatch,
  buffer: &mut hb_buffer_t,
  leading: u32,
  start: u64,
) -> Result<Option<u64>, crate::BufferLimit> {
  match LowerBound::from(buffer.idx.within_limits_add(1) < buffer.len) {
    LowerBound::NotBelow => return Ok(None),
    LowerBound::Below => {}
  }

  let next = buffer.cur(1)?;
  let vowel = next.glyph_id;

  match is_v(vowel) {
    Ok(HangulVowel::Other) => return Ok(None),
    Ok(HangulVowel::Vowel) => {}
  }

  let trailing = shape_jamo_trailing(buffer)?;
  let length = match Presence::from(trailing.is_some()) {
    Presence::Present => 3,
    Presence::Absent => 2,
  };
  let Ok(()) = buffer.unsafe_to_break(Some(buffer.idx), Some(buffer.idx.wrapping_add(length)));
  let Ok(combined) = compose_jamo(
    face,
    Jamo {
      leading,
      vowel,
      trailing,
    },
  );

  match combined {
    Some(syllable) => {
      let Ok(()) = buffer.replace_glyphs(
        crate::arguments::GlyphCounts {
          num_in: length,
          num_out: 1,
        },
        &[syllable],
      );
      return Ok(Some(start.wrapping_add(1)));
    }
    None => {}
  }

  let Ok(count) = console_core_number_conversion::index(length);

  for feature in [LJMO, VJMO, TJMO].into_iter().take(count) {
    let glyph = buffer.cur_mut(0)?;
    glyph.shaper_auxiliary = feature;
    let Ok(()) = buffer.next_glyph();
  }

  let end = start.wrapping_add(length);
  let Ok(()) = buffer.merge_out_grapheme_clusters(start..end);
  Ok(Some(end))
}

fn shape_jamo_trailing(buffer: &mut hb_buffer_t) -> Result<Option<u32>, crate::BufferLimit> {
  Ok(
    match LowerBound::from(buffer.idx.within_limits_add(2) < buffer.len) {
      LowerBound::Below => {
        let third = buffer.cur(2)?;

        match is_t(third.glyph_id) {
          Ok(TClass::T) => Some(third.glyph_id),
          Ok(TClass::Other) => None,
        }
      }
      LowerBound::NotBelow => None,
    },
  )
}

struct Jamo {
  leading: u32,
  vowel: u32,
  trailing: Option<u32>,
}

fn compose_jamo(
  face: &mut FontFuncsDispatch,
  jamo: Jamo,
) -> Result<Option<u32>, console_core_never::Never> {
  let Ok(l) = is_combining_l(jamo.leading);
  let Ok(v) = is_combining_v(jamo.vowel);

  match Requirements::from(matches!(
    (l, v),
    (
      crate::explicit_answers::CombiningLClass::CombiningL,
      crate::explicit_answers::CombiningVClass::CombiningV
    )
  )) {
    Requirements::Unmet => return Ok(None),
    Requirements::Met => {}
  }

  let t = match jamo.trailing {
    Some(value) => match is_combining_t(value) {
      Ok(CombiningTClass::CombiningT) => value.wrapping_sub(T_BASE),
      Ok(CombiningTClass::Other) => return Ok(None),
    },
    None => 0,
  };
  let syllable = S_BASE
    .wrapping_add(jamo.leading.wrapping_sub(L_BASE).wrapping_mul(N_COUNT))
    .wrapping_add(jamo.vowel.wrapping_sub(V_BASE).wrapping_mul(T_COUNT))
    .wrapping_add(t);
  let Ok(availability) = face.has_glyph(syllable);
  compose_jamo_with_availability(syllable, availability)
}

fn compose_jamo_with_availability(
  syllable: u32,
  availability: Presence,
) -> Result<Option<u32>, console_core_never::Never> {
  Ok(match availability {
    Presence::Present => Some(syllable),
    Presence::Absent => None,
  })
}

enum TrailingSyllable {
  Available(u32),
  Unavailable,
  Separate,
}

fn syllable_with_trailing(
  face: &mut FontFuncsDispatch,
  (syllable, codepoint): (u32, u32),
  combining: CombiningTClass,
) -> Result<TrailingSyllable, console_core_never::Never> {
  match combining {
    CombiningTClass::Other => return Ok(TrailingSyllable::Separate),
    CombiningTClass::CombiningT => {}
  }

  let combined = syllable.wrapping_add(codepoint.wrapping_sub(T_BASE));
  let Ok(present) = face.has_glyph(combined);
  Ok(match present {
    Presence::Present => TrailingSyllable::Available(combined),
    Presence::Absent => TrailingSyllable::Unavailable,
  })
}
