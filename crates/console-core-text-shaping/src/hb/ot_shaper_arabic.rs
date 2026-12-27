use console_core_arithmetic::WithinLimitsSubtract;
use crate::explicit_answers::{
  Alternatives, Application, DefaultHandling, Flag, GlyphChange, Presence, Requirements,
  StchClass, UpperBound, WordCategoryClass,
};
use console_core_computer_concepts::Equality;
use console_core_font_reading::array::FontSlice;
use console_core_never::Never;

use super::algs::*;
use super::buffer::*;
use super::font_funcs::FontFuncsDispatch;
use super::ot_map::*;
use super::ot_shape::*;
use super::ot_shape_normalize::HB_OT_SHAPE_NORMALIZATION_MODE_AUTO;
use super::ot_shape_plan::ShapePlan;
use super::ot_shaper::*;
use super::unicode::*;
use super::{GlyphInfo, Script, Tag, hb_mask_t, script};
use crate::Direction;
use alloc::boxed::Box;

const HB_BUFFER_SCRATCH_FLAG_ARABIC_HAS_STCH: hb_buffer_scratch_flags_t =
  HB_BUFFER_SCRATCH_FLAG_SHAPER0;

#[must_use]
fn is_word_category(
  gc: GeneralCategory,
) -> Result<crate::explicit_answers::WordCategoryClass, Never> {
  Ok(crate::explicit_answers::WordCategoryClass::from(
    (({
      let Ok(explicit_value) = rb_flag_unsafe({
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>({
          let Ok(explicit_value) = gc.to_u8();
          explicit_value
        });
        migrated_value
      });
      explicit_value
    }) & (({
      let Ok(explicit_value) = rb_flag(hb_gc::HB_UNICODE_GENERAL_CATEGORY_UNASSIGNED);
      explicit_value
    }) | ({
      let Ok(explicit_value) = rb_flag(hb_gc::HB_UNICODE_GENERAL_CATEGORY_PRIVATE_USE);
      explicit_value
    }) | ({
      let Ok(explicit_value) = rb_flag(hb_gc::HB_UNICODE_GENERAL_CATEGORY_MODIFIER_LETTER);
      explicit_value
    }) | ({
      let Ok(explicit_value) = rb_flag(hb_gc::HB_UNICODE_GENERAL_CATEGORY_OTHER_LETTER);
      explicit_value
    }) | ({
      let Ok(explicit_value) = rb_flag(hb_gc::HB_UNICODE_GENERAL_CATEGORY_SPACING_MARK);
      explicit_value
    }) | ({
      let Ok(explicit_value) = rb_flag(hb_gc::HB_UNICODE_GENERAL_CATEGORY_ENCLOSING_MARK);
      explicit_value
    }) | ({
      let Ok(explicit_value) = rb_flag(hb_gc::HB_UNICODE_GENERAL_CATEGORY_NON_SPACING_MARK);
      explicit_value
    }) | ({
      let Ok(explicit_value) = rb_flag(hb_gc::HB_UNICODE_GENERAL_CATEGORY_DECIMAL_NUMBER);
      explicit_value
    }) | ({
      let Ok(explicit_value) = rb_flag(hb_gc::HB_UNICODE_GENERAL_CATEGORY_LETTER_NUMBER);
      explicit_value
    }) | ({
      let Ok(explicit_value) = rb_flag(hb_gc::HB_UNICODE_GENERAL_CATEGORY_OTHER_NUMBER);
      explicit_value
    }) | ({
      let Ok(explicit_value) = rb_flag(hb_gc::HB_UNICODE_GENERAL_CATEGORY_CURRENCY_SYMBOL);
      explicit_value
    }) | ({
      let Ok(explicit_value) = rb_flag(hb_gc::HB_UNICODE_GENERAL_CATEGORY_MODIFIER_SYMBOL);
      explicit_value
    }) | ({
      let Ok(explicit_value) = rb_flag(hb_gc::HB_UNICODE_GENERAL_CATEGORY_MATH_SYMBOL);
      explicit_value
    }) | ({
      let Ok(explicit_value) = rb_flag(hb_gc::HB_UNICODE_GENERAL_CATEGORY_OTHER_SYMBOL);
      explicit_value
    })))
      != 0,
  ))
}

#[derive(Clone, Copy, PartialEq, PartialOrd, Debug)]
pub enum hb_arabic_joining_type_t {
  U,
  L,
  R,
  D,

  GroupAlaph,
  GroupDalathRish,
  T,
  X,
}

impl From<hb_arabic_joining_type_t> for u8 {
  fn from(value: hb_arabic_joining_type_t) -> Self {
    match value {
      hb_arabic_joining_type_t::U => 0,
      hb_arabic_joining_type_t::L => 1,
      hb_arabic_joining_type_t::R => 2,
      hb_arabic_joining_type_t::D => 3,
      hb_arabic_joining_type_t::GroupAlaph => 4,
      hb_arabic_joining_type_t::GroupDalathRish => 5,
      hb_arabic_joining_type_t::T => 6,
      hb_arabic_joining_type_t::X => 7,
    }
  }
}

#[must_use]
fn get_joining_type(
  u: Codepoint,
  gc: GeneralCategory,
) -> Result<hb_arabic_joining_type_t, Never> {
  let Ok(j_type) = super::ot_shaper_arabic_table::joining_type(u);

  match Equality::from(j_type == hb_arabic_joining_type_t::X) {
    Equality::Unequal => return Ok(j_type),
    Equality::Equal => {}
  }

  let ok = ({
    let Ok(explicit_value) = rb_flag_unsafe({
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>({
        let Ok(explicit_value) = gc.to_u8();
        explicit_value
      });
      migrated_value
    });
    explicit_value
  }) & (({
    let Ok(explicit_value) = rb_flag(hb_gc::HB_UNICODE_GENERAL_CATEGORY_NON_SPACING_MARK);
    explicit_value
  }) | ({
    let Ok(explicit_value) = rb_flag(hb_gc::HB_UNICODE_GENERAL_CATEGORY_ENCLOSING_MARK);
    explicit_value
  }) | ({
    let Ok(explicit_value) = rb_flag(hb_gc::HB_UNICODE_GENERAL_CATEGORY_FORMAT);
    explicit_value
  }));

  Ok(match ok {
    0 => hb_arabic_joining_type_t::U,
    _ => hb_arabic_joining_type_t::T,
  })
}

#[must_use]
fn feature_is_syriac(tag: Tag) -> Result<crate::explicit_answers::FeatureScript, Never> {
  let Ok([_, _, _, variant]) = tag.to_be_bytes();
  Ok(crate::explicit_answers::FeatureScript::from(matches!(
    variant,
    b'2' | b'3'
  )))
}

const ARABIC_FEATURES: &[Tag] = &[
  ({
    let Ok(value) = Tag::new(b"isol");
    value
  }),
  ({
    let Ok(value) = Tag::new(b"fina");
    value
  }),
  ({
    let Ok(value) = Tag::new(b"fin2");
    value
  }),
  ({
    let Ok(value) = Tag::new(b"fin3");
    value
  }),
  ({
    let Ok(value) = Tag::new(b"medi");
    value
  }),
  ({
    let Ok(value) = Tag::new(b"med2");
    value
  }),
  ({
    let Ok(value) = Tag::new(b"init");
    value
  }),
];

mod arabic_action_t {
  use super::{Never, StchClass};
  pub const ISOL: u8 = 0;
  pub const FINA: u8 = 1;
  pub const FIN2: u8 = 2;
  pub const FIN3: u8 = 3;
  pub const MEDI: u8 = 4;
  pub const MED2: u8 = 5;
  pub const INIT: u8 = 6;
  pub const NONE: u8 = 7;

  pub const STRETCHING_FIXED: u8 = 8;
  pub const STRETCHING_REPEATING: u8 = 9;

  #[inline]
  #[must_use]
  pub fn is_stch(n: u8) -> Result<StchClass, Never> {
    Ok(StchClass::from(matches!(
      n,
      STRETCHING_FIXED | STRETCHING_REPEATING
    )))
  }
}

static STATE_TABLE: &[[(u8, u8, u16); 6]] = &[
  [
    (arabic_action_t::NONE, arabic_action_t::NONE, 0),
    (arabic_action_t::NONE, arabic_action_t::ISOL, 2),
    (arabic_action_t::NONE, arabic_action_t::ISOL, 1),
    (arabic_action_t::NONE, arabic_action_t::ISOL, 2),
    (arabic_action_t::NONE, arabic_action_t::ISOL, 1),
    (arabic_action_t::NONE, arabic_action_t::ISOL, 6),
  ],
  [
    (arabic_action_t::NONE, arabic_action_t::NONE, 0),
    (arabic_action_t::NONE, arabic_action_t::ISOL, 2),
    (arabic_action_t::NONE, arabic_action_t::ISOL, 1),
    (arabic_action_t::NONE, arabic_action_t::ISOL, 2),
    (arabic_action_t::NONE, arabic_action_t::FIN2, 5),
    (arabic_action_t::NONE, arabic_action_t::ISOL, 6),
  ],
  [
    (arabic_action_t::NONE, arabic_action_t::NONE, 0),
    (arabic_action_t::NONE, arabic_action_t::ISOL, 2),
    (arabic_action_t::INIT, arabic_action_t::FINA, 1),
    (arabic_action_t::INIT, arabic_action_t::FINA, 3),
    (arabic_action_t::INIT, arabic_action_t::FINA, 4),
    (arabic_action_t::INIT, arabic_action_t::FINA, 6),
  ],
  [
    (arabic_action_t::NONE, arabic_action_t::NONE, 0),
    (arabic_action_t::NONE, arabic_action_t::ISOL, 2),
    (arabic_action_t::MEDI, arabic_action_t::FINA, 1),
    (arabic_action_t::MEDI, arabic_action_t::FINA, 3),
    (arabic_action_t::MEDI, arabic_action_t::FINA, 4),
    (arabic_action_t::MEDI, arabic_action_t::FINA, 6),
  ],
  [
    (arabic_action_t::NONE, arabic_action_t::NONE, 0),
    (arabic_action_t::NONE, arabic_action_t::ISOL, 2),
    (arabic_action_t::MED2, arabic_action_t::ISOL, 1),
    (arabic_action_t::MED2, arabic_action_t::ISOL, 2),
    (arabic_action_t::MED2, arabic_action_t::FIN2, 5),
    (arabic_action_t::MED2, arabic_action_t::ISOL, 6),
  ],
  [
    (arabic_action_t::NONE, arabic_action_t::NONE, 0),
    (arabic_action_t::NONE, arabic_action_t::ISOL, 2),
    (arabic_action_t::ISOL, arabic_action_t::ISOL, 1),
    (arabic_action_t::ISOL, arabic_action_t::ISOL, 2),
    (arabic_action_t::ISOL, arabic_action_t::FIN2, 5),
    (arabic_action_t::ISOL, arabic_action_t::ISOL, 6),
  ],
  [
    (arabic_action_t::NONE, arabic_action_t::NONE, 0),
    (arabic_action_t::NONE, arabic_action_t::ISOL, 2),
    (arabic_action_t::NONE, arabic_action_t::ISOL, 1),
    (arabic_action_t::NONE, arabic_action_t::ISOL, 2),
    (arabic_action_t::NONE, arabic_action_t::FIN3, 5),
    (arabic_action_t::NONE, arabic_action_t::ISOL, 6),
  ],
];

impl GlyphInfo {
  pub(crate) const ARABIC_SHAPING_ACTION_VAR: super::buffer::GlyphStorage =
    Self::OT_SHAPER_VAR_U8_AUXILIARY_VAR;
}

fn deallocate_buffer_var(
  _: &ShapePlan,
  _: &mut FontFuncsDispatch,
  buffer: &mut hb_buffer_t,
) -> Result<GlyphChange, Never> {
  let Ok(()) = buffer.deallocate_var(GlyphInfo::ARABIC_SHAPING_ACTION_VAR);

  Ok(GlyphChange::from(false))
}

fn collect_features(planner: &mut hb_ot_shape_planner_t) -> Result<(), Never> {
  let Ok(()) = planner.ot_map.enable_tag(b"stch", F_NONE);
  let Ok(()) = planner.ot_map.add_gsub_pause(Some(record_stch));

  let Ok(()) = planner.ot_map.enable_tag(b"ccmp", F_MANUAL_ZWJ);
  let Ok(()) = planner.ot_map.enable_tag(b"locl", F_MANUAL_ZWJ);

  let Ok(()) = planner.ot_map.add_gsub_pause(None);

  for feature in ARABIC_FEATURES {
    let has_fallback = planner.script == Some(script::ARABIC)
      && !matches!(
        {
          let Ok(explicit_value) = feature_is_syriac(*feature);
          explicit_value
        },
        crate::explicit_answers::FeatureScript::Syriac
      );
    let flags = match Presence::from(has_fallback) {
      Presence::Present => F_HAS_FALLBACK,
      Presence::Absent => F_NONE,
    };
    let Ok(()) = planner.ot_map.add_feature(
      *feature,
      crate::arguments::FeatureOptions {
        flags: F_MANUAL_ZWJ | flags,
        value: 1,
      },
    );
    let Ok(()) = planner.ot_map.add_gsub_pause(None);
  }

  let Ok(()) = planner.ot_map.add_gsub_pause(Some(deallocate_buffer_var));

  let Ok(()) = planner
    .ot_map
    .enable_tag(b"rlig", F_MANUAL_ZWJ | F_HAS_FALLBACK);

  match Equality::from(planner.script == Some(script::ARABIC)) {
    Equality::Equal => {
      let Ok(()) = planner.ot_map.add_gsub_pause(Some(|plan, font, buffer| {
        let Ok(applied) = arabic_fallback_shape(plan, font, buffer);
        Ok(match applied {
          Application::Applied => GlyphChange::Modified,
          Application::Skipped => GlyphChange::Unchanged,
        })
      }));
    }
    Equality::Unequal => {}
  }

  let Ok(()) = planner.ot_map.enable_tag(b"calt", F_MANUAL_ZWJ);

  let Ok(has_feature) = planner.ot_map.has_feature({
    let Ok(value) = Tag::new(b"rclt");
    value
  });

  match has_feature {
    Presence::Absent => {
      let Ok(()) = planner.ot_map.add_gsub_pause(None);
    }
    Presence::Present => {}
  }

  let Ok(()) = planner.ot_map.enable_tag(b"liga", F_MANUAL_ZWJ);
  let Ok(()) = planner.ot_map.enable_tag(b"clig", F_MANUAL_ZWJ);

  let Ok(()) = planner.ot_map.enable_tag(b"mset", F_MANUAL_ZWJ);

  Ok(())
}

pub struct arabic_shape_plan_t {
  mask_array: [hb_mask_t; ARABIC_FEATURES.len() + 1],
  has_stch: bool,
}

#[must_use]
pub fn data_create_arabic(plan: &ShapePlan) -> Result<arabic_shape_plan_t, Never> {
  let has_stch = ({
    let Ok(explicit_value) = plan.ot_map.get_1_mask({
      let Ok(value) = Tag::new(b"stch");
      value
    });
    explicit_value
  }) != 0;

  let mut mask_array = [0; ARABIC_FEATURES.len().wrapping_add(1)];

  for (mask, &feature) in mask_array.iter_mut().zip(ARABIC_FEATURES) {
    let Ok(value) = plan.ot_map.get_1_mask(feature);
    *mask = value;
  }

  Ok(arabic_shape_plan_t {
    mask_array,
    has_stch,
  })
}

fn arabic_joining(buffer: &mut hb_buffer_t) -> Result<(), Never> {
  match arabic_joining_checked(buffer) {
    Ok(()) => Ok(()),
    Err(limit) => buffer.record_limit(limit),
  }
}

fn arabic_joining_checked(buffer: &mut hb_buffer_t) -> Result<(), crate::BufferLimit> {
  let mut prev: Option<u64> = None;
  let mut state = initial_joining_state(buffer)?;

  for i in 0..buffer.len {
    let Ok(this_type) = get_joining_type(
      {
        let glyph_i = buffer.info.glyph_record(i)?;
        let Ok(explicit_value) = (*glyph_i).as_codepoint();
        explicit_value
      },
      {
        let glyph_i_2 = buffer.info.glyph_record(i)?;
        let Ok(explicit_value) = (*glyph_i_2).general_category();
        explicit_value
      },
    );

    match Equality::from(this_type == hb_arabic_joining_type_t::T) {
      Equality::Equal => {
        let glyph_i_3 = buffer.info.glyph_record_mut(i)?;
        glyph_i_3.shaper_auxiliary = arabic_action_t::NONE;
        continue;
      }
      Equality::Unequal => {}
    }

    let transitions_2 = STATE_TABLE.glyph_record(state)?;
    let glyph_state_2 = transitions_2
      .get(
        match ::console_core_number_conversion::index::<u8>(u8::from(this_type)) {
          Ok(converted_position) => converted_position,
        },
      )
      .ok_or(crate::BufferLimit::GlyphIndex)?;
    let entry = *glyph_state_2;

    match (prev, Equality::from(entry.0 == arabic_action_t::NONE)) {
      (Some(index), Equality::Unequal) => {
        let glyph = buffer.info.glyph_record_mut(index)?;
        glyph.shaper_auxiliary = entry.0;
        let Ok(()) = buffer.safe_to_insert_tatweel(Some(index), Some(i.wrapping_add(1)));
      }
      (Some(index), Equality::Equal) => {
        match Alternatives::from(
          this_type >= hb_arabic_joining_type_t::R || (2..=5).contains(&state),
        ) {
          Alternatives::Any => {
            let Ok(()) = buffer.unsafe_to_concat(Some(index), Some(i.wrapping_add(1)));
          }
          Alternatives::None => {}
        }
      }
      (None, _) => {
        match crate::explicit_answers::Minimum::from(this_type >= hb_arabic_joining_type_t::R) {
          crate::explicit_answers::Minimum::Reached => {
            let Ok(()) = buffer.unsafe_to_concat_from_outbuffer(Some(0), Some(i.wrapping_add(1)));
          }
          crate::explicit_answers::Minimum::NotReached => {}
        }
      }
    }

    let glyph_i_4 = buffer.info.glyph_record_mut(i)?;
    glyph_i_4.shaper_auxiliary = entry.1;

    prev = Some(i);
    let Ok(entry_u64) = console_core_number_conversion::wrapped::<_, u64>(entry.2);
    state = entry_u64;
  }

  for i in 0..match buffer.context_len {
    [_, _explicit_element, ..] => _explicit_element,
  } {
    let Ok(i_index_2) = console_core_number_conversion::index(i);
    let glyph_2 = (*match &buffer.context {
      [_, element_2, ..] => element_2,
    })
    .get(i_index_2)
    .ok_or(crate::BufferLimit::GlyphIndex)?;
    let c = *glyph_2;
    let Ok(this_type) = get_joining_type(c, c.general_category());

    match Equality::from(this_type == hb_arabic_joining_type_t::T) {
      Equality::Equal => continue,
      Equality::Unequal => {}
    }

    let transitions_3 = STATE_TABLE.glyph_record(state)?;
    let glyph_state_3 = transitions_3
      .get(
        match ::console_core_number_conversion::index::<u8>(u8::from(this_type)) {
          Ok(converted_position) => converted_position,
        },
      )
      .ok_or(crate::BufferLimit::GlyphIndex)?;
    let entry = *glyph_state_3;

    match Requirements::from(entry.0 != arabic_action_t::NONE && prev.is_some()) {
      Requirements::Met => match prev {
        Some(prev_4) => {
          let glyph_prev_4 = buffer.info.glyph_record_mut(prev_4)?;
          glyph_prev_4.shaper_auxiliary = entry.0;
          let Ok(()) = buffer.safe_to_insert_tatweel(Some(prev_4), Some(buffer.len));
        }
        None => {}
      },
      Requirements::Unmet => match Requirements::from((2..=5).contains(&state)) {
        Requirements::Met => match prev {
          Some(prev_5) => {
            let Ok(()) = buffer.unsafe_to_concat(Some(prev_5), Some(buffer.len));
          }
          None => {}
        },
        Requirements::Unmet => {}
      },
    }

    break;
  }

  Ok(())
}

fn mongolian_variation_selectors(buffer: &mut hb_buffer_t) -> Result<(), Never> {
  let len = buffer.len;
  let info = &mut buffer.info;

  for i in 1..len {
    match Alternatives::from(
      (0x180B..=0x180D).contains(
        &match info.font_record(i) {
          Ok(element) => element,
          Err(_out_of_bounds) => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
        }
        .glyph_id,
      ) || match info.font_record(i) {
        Ok(element) => element,
        Err(_out_of_bounds) => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
      }
      .glyph_id
        == 0x180F,
    ) {
      Alternatives::Any => {
        let a = match info.font_record(i.wrapping_sub(1)) {
          Ok(element) => element,
          Err(_out_of_bounds) => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
        }
        .shaper_auxiliary;
        match info.font_record_mut(i) {
          Ok(element) => element,
          Err(_out_of_bounds) => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
        }
        .shaper_auxiliary = a;
      }
      Alternatives::None => {}
    }
  }

  Ok(())
}

fn setup_masks_arabic_plan(
  plan: &ShapePlan,
  _: &mut FontFuncsDispatch,
  buffer: &mut hb_buffer_t,
) -> Result<(), Never> {
  let Ok(()) = buffer.allocate_var(GlyphInfo::ARABIC_SHAPING_ACTION_VAR);

  let arabic_plan = match plan.data::<arabic_shape_plan_t>() {
    Ok(data) => data,
    Err(limit) => return buffer.record_limit(limit),
  };
  let Ok(()) = setup_masks_inner(arabic_plan, plan.script, buffer);

  Ok(())
}

pub fn setup_masks_inner(
  arabic_plan: &arabic_shape_plan_t,
  script: Option<Script>,
  buffer: &mut hb_buffer_t,
) -> Result<(), Never> {
  let Ok(()) = arabic_joining(buffer);

  match Equality::from(script == Some(script::MONGOLIAN)) {
    Equality::Equal => {
      let Ok(()) = mongolian_variation_selectors(buffer);
    }
    Equality::Unequal => {}
  }

  for info in {
    let explicit_value = match buffer.info_slice_mut() {
      Ok(glyph) => glyph,
      Err(limit) => return buffer.record_limit(limit),
    };
    explicit_value
  } {
    info.mask |= *match arabic_plan
      .mask_array
      .font_record(u64::from(info.shaper_auxiliary))
    {
      Ok(element) => element,
      Err(_out_of_bounds) => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
    };
  }

  Ok(())
}

fn arabic_fallback_shape(
  _: &ShapePlan,
  _: &mut FontFuncsDispatch,
  _: &mut hb_buffer_t,
) -> Result<Application, Never> {
  Ok(Application::from(false))
}

fn record_stch(
  plan: &ShapePlan,
  _: &mut FontFuncsDispatch,
  buffer: &mut hb_buffer_t,
) -> Result<GlyphChange, Never> {
  let arabic_plan = match plan.data::<arabic_shape_plan_t>() {
    Ok(data) => data,
    Err(limit) => {
      let Ok(()) = buffer.record_limit(limit);
      return Ok(GlyphChange::Unchanged);
    }
  };

  match Flag::from(arabic_plan.has_stch) {
    Flag::Clear => {
      return Ok(GlyphChange::from(false));
    }
    Flag::Set => {}
  }

  let len = buffer.len;
  let info = &mut buffer.info;
  let mut has_stch = false;

  let Ok(indices_to) = console_core_number_conversion::indices_to(..len);

  for glyph_info in match info.get_mut(indices_to) {
    Some(element) => element,
    None => return Ok(GlyphChange::Unchanged),
  } {
    let Ok(multiplied) = glyph_info.multiplied();

    match multiplied {
      crate::explicit_answers::Multiplication::Multiplied => {
        let comp = match Equality::from(
          u8::wrapping_rem(
            {
              let Ok(explicit_value) = glyph_info.lig_comp();
              explicit_value
            },
            2,
          ) == 0,
        ) {
          Equality::Unequal => arabic_action_t::STRETCHING_REPEATING,
          Equality::Equal => arabic_action_t::STRETCHING_FIXED,
        };

        glyph_info.shaper_auxiliary = comp;
        has_stch = true;
      }
      crate::explicit_answers::Multiplication::Unchanged => {}
    }
  }

  match Presence::from(has_stch) {
    Presence::Present => {
      buffer.scratch_flags |= HB_BUFFER_SCRATCH_FLAG_ARABIC_HAS_STCH;
    }
    Presence::Absent => {}
  }

  Ok(GlyphChange::from(false))
}

fn apply_stch(face: &mut FontFuncsDispatch, buffer: &mut hb_buffer_t) -> Result<(), Never> {
  match apply_stch_checked(face, buffer) {
    Ok(()) => Ok(()),
    Err(limit) => buffer.record_limit(limit),
  }
}

fn apply_stch_checked(
  face: &mut FontFuncsDispatch,
  buffer: &mut hb_buffer_t,
) -> Result<(), crate::BufferLimit> {
  match Equality::from(buffer.scratch_flags & HB_BUFFER_SCRATCH_FLAG_ARABIC_HAS_STCH == 0) {
    Equality::Equal => return Ok(()),
    Equality::Unequal => {}
  }

  let rtl = buffer.direction == Direction::RightToLeft;

  match Flag::from(rtl) {
    Flag::Clear => {
      let Ok(()) = buffer.reverse();
    }
    Flag::Set => {}
  }

  let mut extra = 0_u64;

  for pass in [StretchPass::Measure, StretchPass::Cut] {
    let new_len = buffer
      .len
      .checked_add(extra)
      .ok_or(crate::BufferLimit::Length)?;
    let mut i = buffer.len;
    let mut j = new_len;
    let steps = 0..i;

    'over__step_2: for _step in steps {
      match i {
        0 => break 'over__step_2,
        _ => {}
      }

      let glyph = buffer.info.glyph_record(i.wrapping_sub(1))?;
      let Ok(class) = arabic_action_t::is_stch(glyph.shaper_auxiliary);

      match (class, &pass) {
        (StchClass::Other, StretchPass::Measure) => {
          i = i.wrapping_sub(1);
          continue 'over__step_2;
        }
        (StchClass::Other, StretchPass::Cut) => {
          i = i.wrapping_sub(1);
          copy_stretch_glyph(buffer, i, &mut j)?;
          continue 'over__step_2;
        }
        (StchClass::Stch, _) => {}
      }

      let stretch = measure_stretch(face, buffer, i)?;
      i = stretch.range.start;

      match pass {
        StretchPass::Measure => {
          let checked_value = extra
            .checked_add(stretch.extra)
            .ok_or(crate::BufferLimit::Length)?;
          extra = checked_value;
        }
        StretchPass::Cut => stretch.write(face, buffer, &mut j)?,
      }
    }

    match pass {
      StretchPass::Measure => {
        let required = buffer
          .len
          .checked_add(extra)
          .ok_or(crate::BufferLimit::Length)?;

        match buffer.ensure(required) {
          Err(_limit_recorded_in_buffer) => break,
          Ok(()) => {}
        }
      }
      StretchPass::Cut => {
        match j {
          0 => {}
          _ => return Err(crate::BufferLimit::GlyphIndex),
        }

        buffer.len = new_len;
      }
    }
  }

  match Flag::from(rtl) {
    Flag::Clear => {
      let Ok(()) = buffer.reverse();
    }
    Flag::Set => {}
  }

  Ok(())
}

fn postprocess_glyphs_arabic(
  _: &ShapePlan,
  face: &mut FontFuncsDispatch,
  buffer: &mut hb_buffer_t,
) -> Result<(), Never> {
  let Ok(()) = apply_stch(face, buffer);

  Ok(())
}

static MODIFIER_COMBINING_MARKS: &[u32] = &[
  0x0654, 0x0655, 0x0658, 0x06DC, 0x06E3, 0x06E7, 0x06E8, 0x08CA, 0x08CB, 0x08CD, 0x08CE, 0x08CF,
  0x08D3, 0x08F3,
];

fn reorder_marks_arabic(
  _: &ShapePlan,
  buffer: &mut hb_buffer_t,
  ReorderMarksArabicArguments { mut start, end }: ReorderMarksArabicArguments,
) -> Result<(), Never> {
  let mut i = start;

  for cc in [220u8, 230] {
    let i_steps = i..end;

    'over__i_step_2: for _i_step in i_steps {
      match Requirements::from(
        ({
          let Ok(explicit_value) = (*match buffer.info.font_record(i) {
            Ok(element) => element,
            Err(_out_of_bounds) => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
          })
          .modified_combining_class();
          explicit_value
        }) < cc,
      ) {
        Requirements::Met => {}
        Requirements::Unmet => break 'over__i_step_2,
      }

      i = i.wrapping_add(1);
    }

    match Equality::from(i == end) {
      Equality::Equal => break,
      Equality::Unequal => {}
    }

    match UpperBound::from(
      ({
        let Ok(explicit_value) = (*match buffer.info.font_record(i) {
          Ok(element) => element,
          Err(_out_of_bounds) => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
        })
        .modified_combining_class();
        explicit_value
      }) > cc,
    ) {
      UpperBound::Above => continue,
      UpperBound::NotAbove => {}
    }

    let mut j = i;

    let j_steps = j..end;

    'over__j_step_2: for _j_step in j_steps {
      match Requirements::from(
        ({
          let Ok(explicit_value) = (*match buffer.info.font_record(j) {
            Ok(element) => element,
            Err(_out_of_bounds) => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
          })
          .modified_combining_class();
          explicit_value
        }) == cc
          && MODIFIER_COMBINING_MARKS.contains(
            &match buffer.info.font_record(j) {
              Ok(element) => element,
              Err(_out_of_bounds) => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
            }
            .glyph_id,
          ),
      ) {
        Requirements::Met => {}
        Requirements::Unmet => break 'over__j_step_2,
      }

      j = j.wrapping_add(1);
    }

    match ::core::cmp::Ord::cmp(&::core::convert::identity(i), &::core::convert::identity(j)) {
      ::core::cmp::Ordering::Equal => continue,
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {}
    }

    let Ok(()) = buffer.merge_clusters(start..j);
    let Ok(indices) = console_core_number_conversion::indices(start..j);
    let cluster = match buffer.info.get_mut(indices) {
      Some(glyphs) => glyphs,
      None => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
    };
    let Ok(i_index) = console_core_number_conversion::index(j.within_limits_subtract(i));
    cluster.rotate_right(i_index);

    let new_start = start.wrapping_add(j).wrapping_sub(i);
    let new_cc = match cc {
      220 => modified_combining_class::CCC22,
      _ => modified_combining_class::CCC26,
    };

    for _ in (::core::ops::Range {
      start,
      end: new_start,
    }) {
      let Ok(()) = (*match buffer.info.font_record_mut(start) {
        Ok(element) => element,
        Err(_out_of_bounds) => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
      })
      .set_modified_combining_class(new_cc);
      start = (::core::num::Wrapping(start) + ::core::num::Wrapping(1)).0;
    }

    i = j;
  }

  Ok(())
}

struct ReorderMarksArabicArguments {
  start: u64,
  end: u64,
}

pub const ARABIC_SHAPER: hb_ot_shaper_t = hb_ot_shaper_t {
  collect_features: Some(|explicit_argument_0| {
    let Ok(explicit_value) = collect_features(explicit_argument_0);
    explicit_value
  }),
  override_features: None,
  create_data: Some(|plan| {
    Box::new({
      let Ok(explicit_value) = data_create_arabic(plan);
      explicit_value
    })
  }),
  preprocess_text: None,
  postprocess_glyphs: Some(
    |explicit_argument_0, explicit_argument_1, explicit_argument_2| {
      let Ok(explicit_value) = postprocess_glyphs_arabic(
        explicit_argument_0,
        explicit_argument_1,
        explicit_argument_2,
      );
      explicit_value
    },
  ),
  normalization_preference: HB_OT_SHAPE_NORMALIZATION_MODE_AUTO,
  decompose: None,
  compose: None,
  setup_masks: Some(
    |explicit_argument_0, explicit_argument_1, explicit_argument_2| {
      let Ok(explicit_value) = setup_masks_arabic_plan(
        explicit_argument_0,
        explicit_argument_1,
        explicit_argument_2,
      );
      explicit_value
    },
  ),
  gpos_tag: None,
  reorder_marks: Some(
    |explicit_argument_0, explicit_argument_1, explicit_argument_2, explicit_argument_3| {
      let Ok(explicit_value) = reorder_marks_arabic(
        explicit_argument_0,
        explicit_argument_1,
        self::ReorderMarksArabicArguments {
          start: explicit_argument_2,
          end: explicit_argument_3,
        },
      );
      explicit_value
    },
  ),
  zero_width_marks: HB_OT_SHAPE_ZERO_WIDTH_MARKS_BY_GDEF_LATE,
  fallback_position: true,
};

fn initial_joining_state(buffer: &hb_buffer_t) -> Result<u64, crate::BufferLimit> {
  let mut state = 0;

  for i in 0..match buffer.context_len {
    [_explicit_element, ..] => _explicit_element,
  } {
    let Ok(i_index) = console_core_number_conversion::index(i);
    let glyph = (*match &buffer.context {
      [element_2, ..] => element_2,
    })
    .get(i_index)
    .ok_or(crate::BufferLimit::GlyphIndex)?;
    let c = *glyph;
    let Ok(this_type) = get_joining_type(c, c.general_category());

    match Equality::from(this_type == hb_arabic_joining_type_t::T) {
      Equality::Equal => continue,
      Equality::Unequal => {}
    }

    state = {
      let transitions = STATE_TABLE.glyph_record(state)?;
      let glyph_state = transitions
        .get(
          match ::console_core_number_conversion::index::<u8>(u8::from(this_type)) {
            Ok(converted_position) => converted_position,
          },
        )
        .ok_or(crate::BufferLimit::GlyphIndex)?;
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(glyph_state.2);
      migrated_value
    };
    break;
  }

  Ok(state)
}

enum StretchPass {
  Measure,
  Cut,
}

struct Stretch {
  range: core::ops::Range<u64>,
  context: u64,
  extra: u64,
  copies: i32,
  overlap: i32,
  remaining: i32,
}

fn copy_stretch_glyph(
  buffer: &mut hb_buffer_t,
  source: u64,
  destination: &mut u64,
) -> Result<(), crate::BufferLimit> {
  let checked_value = destination
    .checked_sub(1)
    .ok_or(crate::BufferLimit::GlyphIndex)?;
  *destination = checked_value;
  let glyph = buffer.info.glyph_record(source)?;
  let info = *glyph;
  let pos = buffer.pos.glyph_record(source)?;
  let position = *pos;
  let output = buffer.info.glyph_record_mut(*destination)?;
  *output = info;
  let target = buffer.pos.glyph_record_mut(*destination)?;
  *target = position;
  Ok(())
}

fn stretch_context(buffer: &hb_buffer_t, start: u64) -> Result<(u64, i32), crate::BufferLimit> {
  let mut context = start;
  let mut total = 0_i32;

  for index in (0..start).rev() {
    let info = buffer.info.glyph_record(index)?;
    let Ok(class) = arabic_action_t::is_stch(info.shaper_auxiliary);

    match class {
      StchClass::Stch => break,
      StchClass::Other => {}
    }

    let Ok(handling) = info.is_default_ignorable();
    let Ok(category) = info.general_category();
    let Ok(word) = is_word_category(category);

    match (handling, word) {
      (DefaultHandling::Ignorable, _) | (_, WordCategoryClass::WordCategory) => {}
      _ => break,
    }

    context = index;
    let pos = buffer.pos.glyph_record(index)?;
    total = total.wrapping_add(pos.x_advance);
  }

  Ok((context, total))
}

fn measure_stretch(
  face: &mut FontFuncsDispatch,
  buffer: &hb_buffer_t,
  end: u64,
) -> Result<Stretch, crate::BufferLimit> {
  let mut start = end;
  let mut w_fixed = 0_i32;
  let mut w_repeating = 0_i32;
  let mut n_repeating = 0_i32;

  for index in (0..end).rev() {
    let info = buffer.info.glyph_record(index)?;
    let Ok(class) = arabic_action_t::is_stch(info.shaper_auxiliary);

    match class {
      StchClass::Other => break,
      StchClass::Stch => {}
    }

    start = index;
    let Ok(glyph) = info.as_glyph();
    let Ok(width) = face.advance_width(glyph);

    match Equality::from(info.shaper_auxiliary == arabic_action_t::STRETCHING_FIXED) {
      Equality::Equal => w_fixed = w_fixed.wrapping_add(width),
      Equality::Unequal => {
        w_repeating = w_repeating.wrapping_add(width);
        n_repeating = n_repeating.wrapping_add(1);
      }
    }
  }

  let (context, w_total) = stretch_context(buffer, start)?;
  let mut n_copies: i32 = 0;

  let mut w_remaining = i32::wrapping_sub(w_total, w_fixed);

  match Requirements::from(w_remaining > w_repeating && w_repeating > 0) {
    Requirements::Met => {
      n_copies = match w_remaining.checked_div(w_repeating) {
        Some(copies) => copies.wrapping_sub(1),
        None => return Err(crate::BufferLimit::Length),
      };
    }
    Requirements::Unmet => {}
  }

  let mut extra_repeat_overlap = 0;
  let shortfall = i32::wrapping_sub(
    w_remaining,
    i32::wrapping_mul(w_repeating, i32::wrapping_add(n_copies, 1)),
  );

  match Requirements::from(shortfall > 0 && n_repeating > 0) {
    Requirements::Met => {
      n_copies = i32::wrapping_add(n_copies, 1);
      let excess = i32::wrapping_sub(
        i32::wrapping_mul(i32::wrapping_add(n_copies, 1), w_repeating),
        w_remaining,
      );

      match UpperBound::from(excess > 0) {
        UpperBound::Above => {
          let repeat_count_2 = n_copies
            .checked_mul(n_repeating)
            .and_then(|repeat_count| excess.checked_div(repeat_count))
            .ok_or(crate::BufferLimit::Length)?;
          extra_repeat_overlap = repeat_count_2;
          w_remaining = 0;
        }
        UpperBound::NotAbove => {}
      }
    }
    Requirements::Unmet => {}
  }

  let amount = n_copies
    .checked_mul(n_repeating)
    .ok_or(crate::BufferLimit::Length)?;
  let extra = u64::try_from(amount).map_err(|_negative| crate::BufferLimit::Length)?;
  Ok(Stretch {
    range: start..end,
    context,
    extra,
    copies: n_copies,
    overlap: extra_repeat_overlap,
    remaining: w_remaining,
  })
}

impl Stretch {
  fn write(
    &self,
    face: &mut FontFuncsDispatch,
    buffer: &mut hb_buffer_t,
    j: &mut u64,
  ) -> Result<(), crate::BufferLimit> {
    let Ok(()) = buffer.unsafe_to_break(Some(self.context), Some(self.range.end));
    let mut x_offset = self.remaining.wrapping_div(2);
    let rtl = Flag::from(buffer.direction == Direction::RightToLeft);

    for k in self.range.clone().rev() {
      let info = buffer.info.glyph_record(k)?;
      let Ok(glyph) = info.as_glyph();
      let Ok(width) = face.advance_width(glyph);
      let repeat =
        match Equality::from(info.shaper_auxiliary == arabic_action_t::STRETCHING_REPEATING) {
          Equality::Equal => self.copies.wrapping_add(1),
          Equality::Unequal => 1,
        };
      let position = buffer.pos.glyph_record_mut(k)?;
      position.x_advance = 0;

      for n in 0..repeat {
        let overlap = match n {
          0 => 0,
          _ => self.overlap,
        };

        match rtl {
          Flag::Set => x_offset = x_offset.wrapping_sub(width).wrapping_add(overlap),
          Flag::Clear => {}
        }

        let pos = buffer.pos.glyph_record_mut(k)?;
        pos.x_offset = x_offset;
        copy_stretch_glyph(buffer, k, j)?;

        match rtl {
          Flag::Clear => x_offset = x_offset.wrapping_add(width).wrapping_sub(overlap),
          Flag::Set => {}
        }
      }
    }

    Ok(())
  }
}
