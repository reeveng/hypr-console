use crate::explicit_answers::{ConsonantClass, GlyphChange, Requirements};
use console_core_arithmetic::WithinLimitsAdd;
use console_core_computer_concepts::Equality;
use console_core_font_reading::array::FontSlice;

use super::buffer::*;
use super::font_funcs::FontFuncsDispatch;
use super::ot_map::*;
use super::ot_shape::*;
use super::ot_shape_normalize::*;
use super::ot_shape_plan::ShapePlan;
use super::ot_shaper::*;
use super::ot_shaper_indic::{ot_category_t, ot_position_t};
use super::ot_shaper_syllabic::*;
use super::{GlyphInfo, Tag};
use crate::hb::ot_shaper_indic::ot_category_t::OT_VPre;

pub const MYANMAR_SHAPER: hb_ot_shaper_t = hb_ot_shaper_t {
  collect_features: Some(|explicit_argument_0| {
    let Ok(explicit_value) = collect_features(explicit_argument_0);
    explicit_value
  }),
  override_features: None,
  create_data: None,
  preprocess_text: None,
  postprocess_glyphs: None,
  normalization_preference: HB_OT_SHAPE_NORMALIZATION_MODE_COMPOSED_DIACRITICS_NO_SHORT_CIRCUIT,
  decompose: None,
  compose: None,
  setup_masks: Some(
    |explicit_argument_0, explicit_argument_1, explicit_argument_2| {
      let Ok(explicit_value) = setup_masks(
        explicit_argument_0,
        explicit_argument_1,
        explicit_argument_2,
      );
      explicit_value
    },
  ),
  gpos_tag: None,
  reorder_marks: None,
  zero_width_marks: HB_OT_SHAPE_ZERO_WIDTH_MARKS_BY_GDEF_EARLY,
  fallback_position: false,
};

impl GlyphInfo {
  pub(crate) const MYANMAR_CATEGORY_VAR: super::buffer::GlyphStorage =
    Self::OT_SHAPER_VAR_U8_CATEGORY_VAR;
  pub(crate) const MYANMAR_POSITION_VAR: super::buffer::GlyphStorage =
    Self::OT_SHAPER_VAR_U8_AUXILIARY_VAR;
}

pub const MYANMAR_ZAWGYI_SHAPER: hb_ot_shaper_t = hb_ot_shaper_t {
  collect_features: None,
  override_features: None,
  create_data: None,
  preprocess_text: None,
  postprocess_glyphs: None,
  normalization_preference: HB_OT_SHAPE_NORMALIZATION_MODE_NONE,
  decompose: None,
  compose: None,
  setup_masks: None,
  gpos_tag: None,
  reorder_marks: None,
  zero_width_marks: HB_OT_SHAPE_ZERO_WIDTH_MARKS_NONE,
  fallback_position: false,
};

static MYANMAR_FEATURES: &[Tag] = &[
  ({
    let Ok(value) = Tag::new(b"rphf");
    value
  }),
  ({
    let Ok(value) = Tag::new(b"pref");
    value
  }),
  ({
    let Ok(value) = Tag::new(b"blwf");
    value
  }),
  ({
    let Ok(value) = Tag::new(b"pstf");
    value
  }),
  ({
    let Ok(value) = Tag::new(b"pres");
    value
  }),
  ({
    let Ok(value) = Tag::new(b"abvs");
    value
  }),
  ({
    let Ok(value) = Tag::new(b"blws");
    value
  }),
  ({
    let Ok(value) = Tag::new(b"psts");
    value
  }),
];

impl GlyphInfo {
  fn set_myanmar_properties(&mut self) -> Result<(), console_core_never::Never> {
    let u = self.glyph_id;
    let Ok((cat, _)) = crate::hb::ot_shaper_indic_table::get_categories(u);

    self.shaper_category = cat;

    Ok(())
  }
}

fn collect_features(
  planner: &mut hb_ot_shape_planner_t,
) -> Result<(), console_core_never::Never> {
  let Ok(()) = planner.ot_map.add_gsub_pause(Some(setup_syllables));

  let Ok(()) = planner.ot_map.enable_tag(b"locl", F_PER_SYLLABLE);

  let Ok(()) = planner.ot_map.enable_tag(b"ccmp", F_PER_SYLLABLE);

  let Ok(()) = planner.ot_map.add_gsub_pause(Some(reorder_myanmar));

  for feature in MYANMAR_FEATURES.iter().take(4) {
    let Ok(()) = planner.ot_map.enable_feature(
      *feature,
      crate::arguments::FeatureOptions {
        flags: F_MANUAL_ZWJ | F_PER_SYLLABLE,
        value: 1,
      },
    );
    let Ok(()) = planner.ot_map.add_gsub_pause(None);
  }

  let Ok(()) = planner.ot_map.add_gsub_pause(Some(syllabic_clear_var));

  for feature in MYANMAR_FEATURES.iter().skip(4) {
    let Ok(()) = planner.ot_map.enable_feature(
      *feature,
      crate::arguments::FeatureOptions {
        flags: F_MANUAL_ZWJ,
        value: 1,
      },
    );
  }

  Ok(())
}

fn setup_syllables(
  _: &ShapePlan,
  _: &mut FontFuncsDispatch,
  buffer: &mut hb_buffer_t,
) -> Result<GlyphChange, console_core_never::Never> {
  let Ok(()) = buffer.allocate_var(GlyphInfo::SYLLABLE_VAR);

  let Ok(()) = super::ot_shaper_myanmar_machine::find_syllables_myanmar(buffer);

  let mut cursor = 0;

  for _syllable in 0..buffer.len {
    let (start, end) = match buffer.take_syllable(&mut cursor) {
      Ok(Some(range)) => (range.start, range.end),
      Ok(None) => break,
    };

    let Ok(()) = buffer.unsafe_to_break(Some(start), Some(end));
  }

  Ok(GlyphChange::from(false))
}

fn reorder_myanmar(
  _: &ShapePlan,
  face: &mut FontFuncsDispatch,
  buffer: &mut hb_buffer_t,
) -> Result<GlyphChange, console_core_never::Never> {
  use super::ot_shaper_myanmar_machine::SyllableType;

  let mut ret = false;

  {
    let Ok(explicit_value) = insert_dotted_circles(
      face,
      buffer,
      crate::arguments::DottedCircle {
        broken_syllable_type: u8::from(SyllableType::BrokenCluster),
        dottedcircle_category: ot_category_t::OT_DOTTEDCIRCLE,
      },
      None,
      None,
    );

    match explicit_value {
      GlyphChange::Modified => {
        ret = true;
      }
      GlyphChange::Unchanged => {}
    }
  }

  let mut cursor = 0;

  for _syllable in 0..buffer.len {
    let (start, end) = match buffer.take_syllable(&mut cursor) {
      Ok(Some(range)) => (range.start, range.end),
      Ok(None) => break,
    };

    let Ok(()) =
      reorder_syllable_myanmar(self::ReorderSyllableMyanmarArguments { start, end }, buffer);
  }

  let Ok(()) = buffer.deallocate_var(GlyphInfo::MYANMAR_CATEGORY_VAR);
  let Ok(()) = buffer.deallocate_var(GlyphInfo::MYANMAR_POSITION_VAR);

  Ok(GlyphChange::from(ret))
}

fn reorder_syllable_myanmar(
  ReorderSyllableMyanmarArguments { start, end }: ReorderSyllableMyanmarArguments,
  buffer: &mut hb_buffer_t,
) -> Result<(), ::console_core_never::Never> {
  use super::ot_shaper_myanmar_machine::SyllableType;

  let syllable_type = match match buffer.info.font_record(start) {
    Ok(element) => element,
    Err(_out_of_bounds) => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
  }
  .layout
  .syllable
    & 0x0F
  {
    0 => SyllableType::ConsonantSyllable,
    1 => SyllableType::PunctuationCluster,
    2 => SyllableType::BrokenCluster,
    3 => SyllableType::NonMyanmarCluster,
    _ => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
  };

  {
    match syllable_type {
      SyllableType::ConsonantSyllable | SyllableType::BrokenCluster => {
        let Ok(()) = initial_reordering_consonant_syllable(
          self::InitialReorderingConsonantSyllableArguments { start, end },
          buffer,
        );
      }
      SyllableType::PunctuationCluster | SyllableType::NonMyanmarCluster => {}
    };

    Ok(())
  }
}

struct ReorderSyllableMyanmarArguments {
  start: u64,
  end: u64,
}

fn initial_reordering_consonant_syllable(
  InitialReorderingConsonantSyllableArguments { start, end }: InitialReorderingConsonantSyllableArguments,
  buffer: &mut hb_buffer_t,
) -> Result<(), ::console_core_never::Never> {
  match initial_reordering_consonant_syllable_checked(
    InitialReorderingConsonantSyllableArguments { start, end },
    buffer,
  ) {
    Ok(()) => Ok(()),
    Err(limit) => buffer.record_limit(limit),
  }
}

fn initial_reordering_consonant_syllable_checked(
  InitialReorderingConsonantSyllableArguments { start, end }: InitialReorderingConsonantSyllableArguments,
  buffer: &mut hb_buffer_t,
) -> Result<(), crate::BufferLimit> {
  let mut base = start;
  let mut limit = start;

  match Requirements::from(start.within_limits_add(3) <= end) {
    Requirements::Met => {
      let first = buffer.info.glyph_record(start)?;
      let second = buffer.info.glyph_record(start.wrapping_add(1))?;
      let third = buffer.info.glyph_record(start.wrapping_add(2))?;

      match (
        first.shaper_category,
        second.shaper_category,
        third.shaper_category,
      ) {
        (ot_category_t::OT_Ra, ot_category_t::OT_As, ot_category_t::OT_H) => {
          limit = start.wrapping_add(3)
        }
        _ => {}
      }
    }
    Requirements::Unmet => {}
  }

  for i in limit..end {
    let info = buffer.info.glyph_record(i)?;
    let Ok(kind) = info.is_consonant();

    match kind {
      ConsonantClass::Consonant => {
        base = i;
        break;
      }
      ConsonantClass::Other => {}
    }
  }

  let reph_end = limit;

  for index in start..reph_end {
    let Ok(position) = console_core_number_conversion::index(index);
    let glyph = buffer
      .info
      .get_mut(position)
      .ok_or(crate::BufferLimit::GlyphIndex)?;
    glyph.shaper_auxiliary = ot_position_t::POS_AFTER_MAIN;
  }

  let mut i = reph_end;

  for _ in (::core::ops::Range {
    start: i,
    end: base,
  }) {
    let glyph_i_2 = buffer.info.glyph_record_mut(i)?;
    glyph_i_2.shaper_auxiliary = ot_position_t::POS_PRE_C;
    i = (::core::num::Wrapping(i) + ::core::num::Wrapping(1)).0;
  }

  match crate::explicit_answers::LowerBound::from(i < end) {
    crate::explicit_answers::LowerBound::Below => {
      let glyph_i_3 = buffer.info.glyph_record_mut(i)?;
      glyph_i_3.shaper_auxiliary = ot_position_t::POS_BASE_C;
      i = i.wrapping_add(1);
    }
    crate::explicit_answers::LowerBound::NotBelow => {}
  }

  position_myanmar_marks(buffer, i..end)?;

  let Ok(()) = buffer.sort(start..end, |a, b| {
    a.shaper_auxiliary.cmp(&b.shaper_auxiliary) == core::cmp::Ordering::Greater
  });

  let mut first_left_matra = end;
  let mut last_left_matra = end;

  for i_2 in start..end {
    let glyph_i_4 = buffer.info.glyph_record(i_2)?;

    match Equality::from(glyph_i_4.shaper_auxiliary == ot_position_t::POS_PRE_M) {
      Equality::Equal => {
        match Equality::from(first_left_matra == end) {
          Equality::Equal => {
            first_left_matra = i_2;
          }
          Equality::Unequal => {}
        }

        last_left_matra = i_2;
      }
      Equality::Unequal => {}
    }
  }

  match ::core::cmp::Ord::cmp(
    &::core::convert::identity(first_left_matra),
    &::core::convert::identity(last_left_matra),
  ) {
    ::core::cmp::Ordering::Less => {
      let Ok(()) = buffer.reverse_range(first_left_matra..last_left_matra.wrapping_add(1));

      let mut i_3 = first_left_matra;

      for j in first_left_matra..=last_left_matra {
        let glyph_j = buffer.info.glyph_record(j)?;

        match Equality::from(glyph_j.shaper_category == OT_VPre) {
          Equality::Equal => {
            let Ok(()) = buffer.reverse_range(i_3..j.wrapping_add(1));
            i_3 = j.wrapping_add(1);
          }
          Equality::Unequal => {}
        }
      }
    }
    ::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater => {}
  };

  Ok(())
}

struct InitialReorderingConsonantSyllableArguments {
  start: u64,
  end: u64,
}

fn setup_masks(
  _: &ShapePlan,
  _: &mut FontFuncsDispatch,
  buffer: &mut hb_buffer_t,
) -> Result<(), console_core_never::Never> {
  let Ok(()) = buffer.allocate_var(GlyphInfo::MYANMAR_CATEGORY_VAR);
  let Ok(()) = buffer.allocate_var(GlyphInfo::MYANMAR_POSITION_VAR);

  for info in {
    let explicit_value = match buffer.info_slice_mut() {
      Ok(glyph) => glyph,
      Err(limit) => return buffer.record_limit(limit),
    };
    explicit_value
  } {
    let Ok(()) = info.set_myanmar_properties();
  }

  Ok(())
}

fn position_myanmar_marks(
  buffer: &mut hb_buffer_t,
  span: core::ops::Range<u64>,
) -> Result<(), crate::BufferLimit> {
  let mut pos = ot_position_t::POS_AFTER_MAIN;

  for i_2 in span {
    let mark = buffer.info.glyph_record(i_2)?;
    let category = mark.shaper_category;

    match Equality::from(category == ot_category_t::OT_MR) {
      Equality::Equal => {
        let glyph_i_2_3 = buffer.info.glyph_record_mut(i_2)?;
        glyph_i_2_3.shaper_auxiliary = ot_position_t::POS_PRE_C;
        continue;
      }
      Equality::Unequal => {}
    }

    match Equality::from(category == OT_VPre) {
      Equality::Equal => {
        let glyph_i_2_5 = buffer.info.glyph_record_mut(i_2)?;
        glyph_i_2_5.shaper_auxiliary = ot_position_t::POS_PRE_M;
        continue;
      }
      Equality::Unequal => {}
    }

    match Equality::from(category == ot_category_t::OT_VS) {
      Equality::Equal => {
        let glyph_2 = buffer.info.glyph_record(i_2.wrapping_sub(1))?;
        let t = glyph_2.shaper_auxiliary;
        let glyph_i_2_7 = buffer.info.glyph_record_mut(i_2)?;
        glyph_i_2_7.shaper_auxiliary = t;
        continue;
      }
      Equality::Unequal => {}
    }

    match Requirements::from(matches!(
      (pos, category),
      (ot_position_t::POS_AFTER_MAIN, ot_category_t::OT_VBlw)
    )) {
      Requirements::Met => {
        pos = ot_position_t::POS_BELOW_C;
        let glyph_i_2_8 = buffer.info.glyph_record_mut(i_2)?;
        glyph_i_2_8.shaper_auxiliary = pos;
        continue;
      }
      Requirements::Unmet => {}
    }

    match Requirements::from(matches!(
      (pos, category),
      (ot_position_t::POS_BELOW_C, ot_category_t::OT_A)
    )) {
      Requirements::Met => {
        let glyph_i_2_9 = buffer.info.glyph_record_mut(i_2)?;
        glyph_i_2_9.shaper_auxiliary = ot_position_t::POS_BEFORE_SUB;
        continue;
      }
      Requirements::Unmet => {}
    }

    match Requirements::from(matches!(
      (pos, category),
      (ot_position_t::POS_BELOW_C, ot_category_t::OT_VBlw)
    )) {
      Requirements::Met => {
        let glyph_i_2_10 = buffer.info.glyph_record_mut(i_2)?;
        glyph_i_2_10.shaper_auxiliary = pos;
        continue;
      }
      Requirements::Unmet => {}
    }

    match (
      Requirements::from(pos == ot_position_t::POS_BELOW_C),
      Requirements::from(category != ot_category_t::OT_A),
    ) {
      (Requirements::Met, Requirements::Met) => {
        pos = ot_position_t::POS_AFTER_SUB;
        let glyph_i_2_11 = buffer.info.glyph_record_mut(i_2)?;
        glyph_i_2_11.shaper_auxiliary = pos;
        continue;
      }
      (Requirements::Unmet, _) | (_, Requirements::Unmet) => {}
    }

    let glyph_i_2_12 = buffer.info.glyph_record_mut(i_2)?;
    glyph_i_2_12.shaper_auxiliary = pos;
  }

  Ok(())
}
