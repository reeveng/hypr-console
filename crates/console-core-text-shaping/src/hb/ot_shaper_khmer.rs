use crate::explicit_answers::GlyphChange;
use console_core_computer_concepts::Equality;
use console_core_font_reading::array::FontSlice;

use super::buffer::*;
use super::font_funcs::FontFuncsDispatch;
use super::ot_map::*;
use super::ot_shape::*;
use super::ot_shape_normalize::*;
use super::ot_shape_plan::ShapePlan;
use super::ot_shaper::*;
use super::ot_shaper_indic::ot_category_t;
use super::ot_shaper_syllabic::*;
use super::unicode::Codepoint;
use super::{GlyphInfo, Tag, hb_mask_t};
use alloc::boxed::Box;

pub const KHMER_SHAPER: hb_ot_shaper_t = hb_ot_shaper_t {
  collect_features: Some(|explicit_argument_0| {
    let Ok(explicit_value) = collect_features(explicit_argument_0);
    explicit_value
  }),
  override_features: Some(|explicit_argument_0| {
    let Ok(explicit_value) = override_features(explicit_argument_0);
    explicit_value
  }),
  create_data: Some(|plan| {
    Box::new({
      let Ok(explicit_value) = KhmerShapePlan::new(plan);
      explicit_value
    })
  }),
  preprocess_text: None,
  postprocess_glyphs: None,
  normalization_preference: HB_OT_SHAPE_NORMALIZATION_MODE_COMPOSED_DIACRITICS_NO_SHORT_CIRCUIT,
  decompose: Some(|explicit_argument_0, explicit_argument_1| {
    let Ok(explicit_value) = decompose(explicit_argument_0, explicit_argument_1);
    explicit_value
  }),
  compose: Some(|context, pair| {
    let Ok(composed) = compose_after_base(context, pair);
    composed
  }),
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
  zero_width_marks: HB_OT_SHAPE_ZERO_WIDTH_MARKS_NONE,
  fallback_position: false,
};

impl GlyphInfo {
  pub(crate) const KHMER_CATEGORY_VAR: super::buffer::GlyphStorage =
    Self::OT_SHAPER_VAR_U8_CATEGORY_VAR;
}

const KHMER_FEATURES: &[(Tag, hb_ot_map_feature_flags_t)] = &[
  (
    {
      let Ok(value) = Tag::new(b"pref");
      value
    },
    F_MANUAL_JOINERS | F_PER_SYLLABLE,
  ),
  (
    {
      let Ok(value) = Tag::new(b"blwf");
      value
    },
    F_MANUAL_JOINERS | F_PER_SYLLABLE,
  ),
  (
    {
      let Ok(value) = Tag::new(b"abvf");
      value
    },
    F_MANUAL_JOINERS | F_PER_SYLLABLE,
  ),
  (
    {
      let Ok(value) = Tag::new(b"pstf");
      value
    },
    F_MANUAL_JOINERS | F_PER_SYLLABLE,
  ),
  (
    {
      let Ok(value) = Tag::new(b"cfar");
      value
    },
    F_MANUAL_JOINERS | F_PER_SYLLABLE,
  ),
  (
    {
      let Ok(value) = Tag::new(b"pres");
      value
    },
    F_GLOBAL_MANUAL_JOINERS,
  ),
  (
    {
      let Ok(value) = Tag::new(b"abvs");
      value
    },
    F_GLOBAL_MANUAL_JOINERS,
  ),
  (
    {
      let Ok(value) = Tag::new(b"blws");
      value
    },
    F_GLOBAL_MANUAL_JOINERS,
  ),
  (
    {
      let Ok(value) = Tag::new(b"psts");
      value
    },
    F_GLOBAL_MANUAL_JOINERS,
  ),
];

mod khmer_feature {
  pub const PREF: u64 = 0;
  pub const BLWF: u64 = 1;
  pub const ABVF: u64 = 2;
  pub const PSTF: u64 = 3;
  pub const CFAR: u64 = 4;
}

impl GlyphInfo {
  fn set_khmer_properties(&mut self) -> Result<(), console_core_never::Never> {
    let u = self.glyph_id;
    let Ok((cat, _)) = crate::hb::ot_shaper_indic_table::get_categories(u);

    self.shaper_category = cat;

    Ok(())
  }
}

struct KhmerShapePlan {
  mask_array: [hb_mask_t; KHMER_FEATURES.len()],
}

impl KhmerShapePlan {
  #[must_use]
  fn new(plan: &ShapePlan) -> Result<Self, console_core_never::Never> {
    let mut mask_array = [0; KHMER_FEATURES.len()];

    for (mask, feature) in mask_array.iter_mut().zip(KHMER_FEATURES) {
      *mask = match Equality::from(feature.1 & F_GLOBAL == 0) {
        Equality::Unequal => 0,
        Equality::Equal => {
          let Ok(explicit_value) = plan.ot_map.get_1_mask(feature.0);
          explicit_value
        }
      }
    }

    Ok(KhmerShapePlan { mask_array })
  }
}

fn collect_features(
  planner: &mut hb_ot_shape_planner_t,
) -> Result<(), console_core_never::Never> {
  let Ok(()) = planner.ot_map.add_gsub_pause(Some(setup_syllables));
  let Ok(()) = planner.ot_map.add_gsub_pause(Some(reorder_khmer));

  let Ok(()) = planner.ot_map.enable_tag(b"locl", F_PER_SYLLABLE);
  let Ok(()) = planner.ot_map.enable_tag(b"ccmp", F_PER_SYLLABLE);

  for feature in KHMER_FEATURES.iter().take(5) {
    let Ok(()) = planner.ot_map.add_feature(
      feature.0,
      crate::arguments::FeatureOptions {
        flags: feature.1,
        value: 1,
      },
    );
  }

  let Ok(()) = planner.ot_map.add_gsub_pause(Some(syllabic_clear_var));

  for feature in KHMER_FEATURES.iter().skip(5) {
    let Ok(()) = planner.ot_map.add_feature(
      feature.0,
      crate::arguments::FeatureOptions {
        flags: feature.1,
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

  let Ok(()) = super::ot_shaper_khmer_machine::find_syllables_khmer(buffer);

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

fn reorder_khmer(
  plan: &ShapePlan,
  face: &mut FontFuncsDispatch,
  buffer: &mut hb_buffer_t,
) -> Result<GlyphChange, console_core_never::Never> {
  use super::ot_shaper_khmer_machine::SyllableType;

  let mut ret = false;

  {
    let Ok(explicit_value) = insert_dotted_circles(
      face,
      buffer,
      crate::arguments::DottedCircle {
        broken_syllable_type: u8::from(SyllableType::BrokenCluster),
        dottedcircle_category: ot_category_t::OT_DOTTEDCIRCLE,
      },
      Some(ot_category_t::OT_Repha),
      None,
    );

    match explicit_value {
      GlyphChange::Modified => {
        ret = true;
      }
      GlyphChange::Unchanged => {}
    }
  }

  let khmer_plan = match plan.data::<KhmerShapePlan>() {
    Ok(data) => data,
    Err(limit) => {
      let Ok(()) = buffer.record_limit(limit);
      return Ok(GlyphChange::Unchanged);
    }
  };

  let mut cursor = 0;

  for _syllable in 0..buffer.len {
    let (start, end) = match buffer.take_syllable(&mut cursor) {
      Ok(Some(range)) => (range.start, range.end),
      Ok(None) => break,
    };

    let Ok(()) = reorder_syllable_khmer(
      khmer_plan,
      self::ReorderSyllableKhmerArguments { start, end },
      buffer,
    );
  }

  let Ok(()) = buffer.deallocate_var(GlyphInfo::KHMER_CATEGORY_VAR);

  Ok(GlyphChange::from(ret))
}

fn reorder_syllable_khmer(
  khmer_plan: &KhmerShapePlan,
  ReorderSyllableKhmerArguments { start, end }: ReorderSyllableKhmerArguments,
  buffer: &mut hb_buffer_t,
) -> Result<(), ::console_core_never::Never> {
  use super::ot_shaper_khmer_machine::SyllableType;

  let syllable_type = match match buffer.info.font_record(start) {
    Ok(element) => element,
    Err(_out_of_bounds) => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
  }
  .layout
  .syllable
    & 0x0F
  {
    0 => SyllableType::ConsonantSyllable,
    1 => SyllableType::BrokenCluster,
    2 => SyllableType::NonKhmerCluster,
    _ => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
  };

  {
    match syllable_type {
      SyllableType::ConsonantSyllable | SyllableType::BrokenCluster => {
        let Ok(()) = reorder_consonant_syllable(
          khmer_plan,
          self::ReorderConsonantSyllableArguments { start, end },
          buffer,
        );
      }
      SyllableType::NonKhmerCluster => {}
    };

    Ok(())
  }
}

struct ReorderSyllableKhmerArguments {
  start: u64,
  end: u64,
}

fn reorder_consonant_syllable(
  plan: &KhmerShapePlan,
  ReorderConsonantSyllableArguments { start, end }: ReorderConsonantSyllableArguments,
  buffer: &mut hb_buffer_t,
) -> Result<(), console_core_never::Never> {
  match reorder_consonant_syllable_checked(
    plan,
    ReorderConsonantSyllableArguments { start, end },
    buffer,
  ) {
    Ok(()) => Ok(()),
    Err(limit) => buffer.record_limit(limit),
  }
}

fn reorder_consonant_syllable_checked(
  plan: &KhmerShapePlan,
  ReorderConsonantSyllableArguments { start, end }: ReorderConsonantSyllableArguments,
  buffer: &mut hb_buffer_t,
) -> Result<(), crate::BufferLimit> {
  {
    let Ok(blwf) = console_core_number_conversion::index(khmer_feature::BLWF);
    let glyph = plan
      .mask_array
      .get(blwf)
      .ok_or(crate::BufferLimit::GlyphIndex)?;
    let abvf_mask = plan.mask_array.glyph_record(khmer_feature::ABVF)?;
    let pstf_mask = plan.mask_array.glyph_record(khmer_feature::PSTF)?;
    let mask = *glyph | *abvf_mask | *pstf_mask;

    let Ok(indices) = console_core_number_conversion::indices(start.wrapping_add(1)..end);

    let glyphs = buffer
      .info
      .get_mut(indices)
      .ok_or(crate::BufferLimit::GlyphIndex)?;

    for info in glyphs {
      info.mask |= mask;
    }
  }

  let mut num_coengs = 0;

  for i in start.wrapping_add(1)..end {
    let glyph_i = buffer.info.glyph_record(i)?;

    let requirements = match crate::explicit_answers::Requirements::from(
      glyph_i.shaper_category == ot_category_t::OT_H,
    ) {
      crate::explicit_answers::Requirements::Met => {
        match crate::explicit_answers::Requirements::from(num_coengs <= 2) {
          crate::explicit_answers::Requirements::Met => {
            crate::explicit_answers::Requirements::from(i.wrapping_add(1) < end)
          }
          crate::explicit_answers::Requirements::Unmet => {
            crate::explicit_answers::Requirements::Unmet
          }
        }
      }
      crate::explicit_answers::Requirements::Unmet => {
        crate::explicit_answers::Requirements::Unmet
      }
    };

    match requirements {
      crate::explicit_answers::Requirements::Met => {
        num_coengs = i32::wrapping_add(num_coengs, 1);

        let glyph_2 = buffer.info.glyph_record(i.wrapping_add(1))?;

        match Equality::from(glyph_2.shaper_category == ot_category_t::OT_Ra) {
          Equality::Unequal => continue,
          Equality::Equal => {}
        }

        prepare_met(plan, buffer, i)?;

        let Ok(()) = buffer.merge_clusters(start..i.wrapping_add(2));
        let glyph_i_2 = buffer.info.glyph_record(i)?;
        let t0 = *glyph_i_2;
        let glyph_4 = buffer.info.glyph_record(i.wrapping_add(1))?;
        let t1 = *glyph_4;

        for k in (0..i.wrapping_sub(start)).rev() {
          let glyph_5_source = buffer
            .info
            .glyph_record((::core::num::Wrapping(k) + ::core::num::Wrapping(start)).0)?;
          let copied_glyph_5_source = *glyph_5_source;
          let glyph_5 = buffer.info.glyph_record_mut(
            (::core::num::Wrapping(k) + ::core::num::Wrapping(start))
              .0
              .wrapping_add(2),
          )?;
          *glyph_5 = copied_glyph_5_source;
        }

        let glyph_start = buffer.info.glyph_record_mut(start)?;
        *glyph_start = t0;
        let glyph_6 = buffer.info.glyph_record_mut(start.wrapping_add(1))?;
        *glyph_6 = t1;

        let cfar_mask = plan.mask_array.glyph_record(khmer_feature::CFAR)?;

        for j in i.wrapping_add(2)..end {
          let item = buffer.info.glyph_record_mut(j)?;
          item.mask |= *cfar_mask;
        }

        num_coengs = 2;
      }
      crate::explicit_answers::Requirements::Unmet => {
        let glyph_i_3 = buffer.info.glyph_record(i)?;

        match Equality::from(glyph_i_3.shaper_category == ot_category_t::OT_VPre) {
          Equality::Equal => {
            let span = start..i.wrapping_add(1);
            let Ok(()) = buffer.merge_clusters(span.clone());
            crate::hb::buffer::move_last_to_front(&mut buffer.info, span)?;
          }
          Equality::Unequal => {}
        }
      }
    }
  }

  Ok(())
}

fn prepare_met(
  plan: &KhmerShapePlan,
  buffer: &mut hb_buffer_t,
  i: u64,
) -> Result<(), crate::BufferLimit> {
  for j in 0..2 {
    let glyph_3 = buffer.info.glyph_record_mut(i.wrapping_add(j))?;
    let pref_mask = plan.mask_array.glyph_record(khmer_feature::PREF)?;
    glyph_3.mask |= *pref_mask;
  }

  Ok(())
}

struct ReorderConsonantSyllableArguments {
  start: u64,
  end: u64,
}

fn override_features(
  planner: &mut hb_ot_shape_planner_t,
) -> Result<(), console_core_never::Never> {
  let Ok(()) = planner.ot_map.enable_tag(b"clig", F_NONE);

  let Ok(()) = planner.ot_map.disable_feature({
    let Ok(value) = Tag::new(b"liga");
    value
  });

  Ok(())
}

#[must_use]
fn decompose(
  _: &hb_ot_shape_normalize_context_t,
  ab: Codepoint,
) -> Result<Option<(Codepoint, Codepoint)>, console_core_never::Never> {
  Ok(match ab {
    0x17BE | 0x17BF | 0x17C0 | 0x17C4 | 0x17C5 => Some((0x17C1, ab)),
    _ => {
      let Ok(explicit_value) = crate::hb::unicode::decompose(ab);
      explicit_value
    }
  })
}

#[must_use]
fn setup_masks(
  _: &ShapePlan,
  _: &mut FontFuncsDispatch,
  buffer: &mut hb_buffer_t,
) -> Result<(), console_core_never::Never> {
  let Ok(()) = buffer.allocate_var(GlyphInfo::KHMER_CATEGORY_VAR);

  for info in {
    let explicit_value = match buffer.info_slice_mut() {
      Ok(glyph) => glyph,
      Err(limit) => return buffer.record_limit(limit),
    };
    explicit_value
  } {
    let Ok(()) = info.set_khmer_properties();
  }

  Ok(())
}
