use crate::explicit_answers::{
  Alternatives, Flag, GlyphChange, HalantClass, Presence, Requirements, Substitution,
};
use console_core_computer_concepts::Equality;
use console_core_font_reading::array::FontSlice;
use console_core_never::Never;

use super::algs::*;
use super::buffer::*;
use super::font_funcs::FontFuncsDispatch;
use super::ot_layout::*;
use super::ot_map::*;
use super::ot_shape::*;
use super::ot_shape_normalize::*;
use super::ot_shape_plan::ShapePlan;
use super::ot_shaper::*;
use super::ot_shaper_arabic::arabic_shape_plan_t;
use super::ot_shaper_syllabic::*;
use super::{GlyphInfo, Script, Tag, hb_mask_t, script};
use alloc::boxed::Box;

pub const UNIVERSAL_SHAPER: hb_ot_shaper_t = hb_ot_shaper_t {
  collect_features: Some(|explicit_argument_0| {
    let Ok(explicit_value) = collect_features(explicit_argument_0);
    explicit_value
  }),
  override_features: None,
  create_data: Some(|plan| {
    Box::new({
      let Ok(explicit_value) = UniversalShapePlan::new(plan);
      explicit_value
    })
  }),
  preprocess_text: Some(
    |explicit_argument_0, explicit_argument_1, explicit_argument_2| {
      let Ok(explicit_value) = preprocess_text(
        explicit_argument_0,
        explicit_argument_1,
        explicit_argument_2,
      );
      explicit_value
    },
  ),
  postprocess_glyphs: None,
  normalization_preference: HB_OT_SHAPE_NORMALIZATION_MODE_COMPOSED_DIACRITICS_NO_SHORT_CIRCUIT,
  decompose: None,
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
  zero_width_marks: HB_OT_SHAPE_ZERO_WIDTH_MARKS_BY_GDEF_EARLY,
  fallback_position: false,
};

impl GlyphInfo {
  pub(crate) const USE_CATEGORY_VAR: super::buffer::GlyphStorage =
    Self::OT_SHAPER_VAR_U8_CATEGORY_VAR;

  #[must_use]
  fn is_halant_use(&self) -> Result<HalantClass, Never> {
    Ok(HalantClass::from(
      matches!(
        self.shaper_category,
        category::H | category::HVM | category::IS
      ) && !matches!(
        {
          let Ok(explicit_value) = self.ligated();
          explicit_value
        },
        crate::explicit_answers::Ligation::Ligated
      ),
    ))
  }
}

pub type Category = u8;

pub mod category {
  pub const O: u8 = 0;

  pub const B: u8 = 1;

  pub const N: u8 = 4;
  pub const GB: u8 = 5;
  pub const CGJ: u8 = 6;

  pub const SUB: u8 = 11;
  pub const H: u8 = 12;

  pub const HN: u8 = 13;
  pub const ZWNJ: u8 = 14;

  pub const WJ: u8 = 16;

  pub const R: u8 = 18;

  pub const CS: u8 = 43;

  pub const IS: u8 = 44;

  pub const Sk: u8 = 48;

  pub const FAbv: u8 = 24;
  pub const FBlw: u8 = 25;
  pub const FPst: u8 = 26;
  pub const MAbv: u8 = 27;
  pub const MBlw: u8 = 28;
  pub const MPst: u8 = 29;
  pub const MPre: u8 = 30;
  pub const CMAbv: u8 = 31;
  pub const CMBlw: u8 = 32;
  pub const VAbv: u8 = 33;
  pub const VBlw: u8 = 34;
  pub const VPst: u8 = 35;
  pub const VPre: u8 = 22;
  pub const VMAbv: u8 = 37;
  pub const VMBlw: u8 = 38;
  pub const VMPst: u8 = 39;
  pub const VMPre: u8 = 23;
  pub const SMAbv: u8 = 41;
  pub const FMAbv: u8 = 45;
  pub const FMBlw: u8 = 46;
  pub const FMPst: u8 = 47;
  pub const G: u8 = 49;
  pub const J: u8 = 50;
  pub const SB: u8 = 51;
  pub const SE: u8 = 52;
  pub const HVM: u8 = 53;
  pub const HM: u8 = 54;
  pub const HR: u8 = 55;
  pub const RK: u8 = 56;
}

static BASIC_FEATURES: &[Tag] = &[
  ({
    let Ok(value) = Tag::new(b"rkrf");
    value
  }),
  ({
    let Ok(value) = Tag::new(b"abvf");
    value
  }),
  ({
    let Ok(value) = Tag::new(b"blwf");
    value
  }),
  ({
    let Ok(value) = Tag::new(b"half");
    value
  }),
  ({
    let Ok(value) = Tag::new(b"pstf");
    value
  }),
  ({
    let Ok(value) = Tag::new(b"vatu");
    value
  }),
  ({
    let Ok(value) = Tag::new(b"cjct");
    value
  }),
];

static TOPOGRAPHICAL_FEATURES: &[Tag] = &[
  ({
    let Ok(value) = Tag::new(b"isol");
    value
  }),
  ({
    let Ok(value) = Tag::new(b"init");
    value
  }),
  ({
    let Ok(value) = Tag::new(b"medi");
    value
  }),
  ({
    let Ok(value) = Tag::new(b"fina");
    value
  }),
];

#[derive(Clone, Copy, PartialEq)]
enum JoiningForm {
  Isolated,
  Initial,
  Medial,
  Terminal,
}

impl From<JoiningForm> for u8 {
  fn from(value: JoiningForm) -> Self {
    match value {
      JoiningForm::Isolated => 0,
      JoiningForm::Initial => 1,
      JoiningForm::Medial => 2,
      JoiningForm::Terminal => 3,
    }
  }
}

static OTHER_FEATURES: &[Tag] = &[
  ({
    let Ok(value) = Tag::new(b"abvs");
    value
  }),
  ({
    let Ok(value) = Tag::new(b"blws");
    value
  }),
  ({
    let Ok(value) = Tag::new(b"haln");
    value
  }),
  ({
    let Ok(value) = Tag::new(b"pres");
    value
  }),
  ({
    let Ok(value) = Tag::new(b"psts");
    value
  }),
];

struct UniversalShapePlan {
  rphf_mask: hb_mask_t,
  arabic_plan: Option<arabic_shape_plan_t>,
}

impl UniversalShapePlan {
  #[must_use]
  fn new(plan: &ShapePlan) -> Result<UniversalShapePlan, Never> {
    let mut arabic_plan = None;

    match crate::explicit_answers::PatternMatch::from(plan.script.is_some_and(
      |explicit_argument_0| {
        matches!(
          {
            let Ok(explicit_value) = has_arabic_joining(explicit_argument_0);
            explicit_value
          },
          Presence::Present
        )
      },
    )) {
      crate::explicit_answers::PatternMatch::Matched => {
        arabic_plan = Some({
          let Ok(explicit_value) = crate::hb::ot_shaper_arabic::data_create_arabic(plan);
          explicit_value
        });
      }
      crate::explicit_answers::PatternMatch::Mismatched => {}
    }

    Ok(UniversalShapePlan {
      rphf_mask: ({
        let Ok(explicit_value) = plan.ot_map.get_1_mask({
          let Ok(value) = Tag::new(b"rphf");
          value
        });
        explicit_value
      }),
      arabic_plan,
    })
  }
}

fn collect_features(planner: &mut hb_ot_shape_planner_t) -> Result<(), Never> {
  let Ok(()) = planner.ot_map.add_gsub_pause(Some(setup_syllables));

  let Ok(()) = planner.ot_map.enable_tag(b"locl", F_PER_SYLLABLE);
  let Ok(()) = planner.ot_map.enable_tag(b"ccmp", F_PER_SYLLABLE);
  let Ok(()) = planner.ot_map.enable_tag(b"nukt", F_PER_SYLLABLE);
  let Ok(()) = planner
    .ot_map
    .enable_tag(b"akhn", F_MANUAL_ZWJ | F_PER_SYLLABLE);

  let Ok(()) = planner
    .ot_map
    .add_gsub_pause(Some(_hb_clear_substitution_flags));
  let Ok(()) = planner
    .ot_map
    .add_tag(b"rphf", F_MANUAL_ZWJ | F_PER_SYLLABLE);
  let Ok(()) = planner.ot_map.add_gsub_pause(Some(record_rphf));
  let Ok(()) = planner
    .ot_map
    .add_gsub_pause(Some(_hb_clear_substitution_flags));
  let Ok(()) = planner
    .ot_map
    .enable_tag(b"pref", F_MANUAL_ZWJ | F_PER_SYLLABLE);
  let Ok(()) = planner.ot_map.add_gsub_pause(Some(record_pref));

  for feature in BASIC_FEATURES {
    let Ok(()) = planner.ot_map.enable_feature(
      *feature,
      crate::arguments::FeatureOptions {
        flags: F_MANUAL_ZWJ | F_PER_SYLLABLE,
        value: 1,
      },
    );
  }

  let Ok(()) = planner.ot_map.add_gsub_pause(Some(reorder_use));
  let Ok(()) = planner.ot_map.add_gsub_pause(Some(syllabic_clear_var));

  for feature in TOPOGRAPHICAL_FEATURES {
    let Ok(()) = planner.ot_map.add_feature(
      *feature,
      crate::arguments::FeatureOptions {
        flags: F_NONE,
        value: 1,
      },
    );
  }

  let Ok(()) = planner.ot_map.add_gsub_pause(None);

  for feature in OTHER_FEATURES {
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
  plan: &ShapePlan,
  _: &mut FontFuncsDispatch,
  buffer: &mut hb_buffer_t,
) -> Result<GlyphChange, Never> {
  let Ok(()) = buffer.allocate_var(GlyphInfo::SYLLABLE_VAR);

  let Ok(()) = super::ot_shaper_use_machine::find_syllables(buffer);

  let mut cursor = 0;

  for _syllable in 0..buffer.len {
    let (start, end) = match buffer.take_syllable(&mut cursor) {
      Ok(Some(range)) => (range.start, range.end),
      Ok(None) => break,
    };

    let Ok(()) = buffer.unsafe_to_break(Some(start), Some(end));
  }

  matches!(
    {
      let Ok(explicit_value) = setup_rphf_mask(plan, buffer);
      explicit_value
    },
    GlyphChange::Modified
  );
  let Ok(()) = setup_topographical_masks(plan, buffer);

  Ok(GlyphChange::from(false))
}

fn setup_rphf_mask(plan: &ShapePlan, buffer: &mut hb_buffer_t) -> Result<GlyphChange, Never> {
  let universal_plan = match plan.data::<UniversalShapePlan>() {
    Ok(data) => data,
    Err(limit) => {
      let Ok(()) = buffer.record_limit(limit);
      return Ok(GlyphChange::Unchanged);
    }
  };

  let mask = universal_plan.rphf_mask;

  match mask {
    0 => {
      return Ok(GlyphChange::from(false));
    }
    _ => {}
  }

  let mut cursor = 0;

  for _syllable in 0..buffer.len {
    let (start, end) = match buffer.take_syllable(&mut cursor) {
      Ok(Some(range)) => (range.start, range.end),
      Ok(None) => break,
    };

    let limit = match Equality::from(
      match buffer.info.font_record(start) {
        Ok(element) => element,
        Err(_out_of_bounds) => return Ok(GlyphChange::Unchanged),
      }
      .shaper_category
        == category::R,
    ) {
      Equality::Equal => 1,
      Equality::Unequal => core::cmp::min(3, end.wrapping_sub(start)),
    };

    for i in start..u64::wrapping_add(start, limit) {
      match buffer.info.font_record_mut(i) {
        Ok(element) => element,
        Err(_out_of_bounds) => return Ok(GlyphChange::Unchanged),
      }
      .mask |= mask;
    }
  }

  Ok(GlyphChange::from(false))
}

fn setup_topographical_masks(plan: &ShapePlan, buffer: &mut hb_buffer_t) -> Result<(), Never> {
  match setup_topographical_masks_checked(plan, buffer) {
    Ok(()) => Ok(()),
    Err(limit) => buffer.record_limit(limit),
  }
}

fn setup_topographical_masks_checked(
  plan: &ShapePlan,
  buffer: &mut hb_buffer_t,
) -> Result<(), crate::BufferLimit> {
  use super::ot_shaper_use_machine::SyllableType;

  let shaping_plan = plan.data::<UniversalShapePlan>()?;

  match Presence::from((shaping_plan).arabic_plan.is_some()) {
    Presence::Present => return Ok(()),
    Presence::Absent => {}
  }

  let mut masks = [0; 4];
  let mut all_masks = 0;

  for (i, masks_element) in <[_]>::iter_mut(&mut masks).enumerate() {
    *masks_element = {
      let glyph_i = TOPOGRAPHICAL_FEATURES.glyph_record(i)?;
      let Ok(explicit_value) = plan.ot_map.get_1_mask(*glyph_i);
      explicit_value
    };

    let Ok(ot_map_get_global_mask) = plan.ot_map.get_global_mask();

    match Equality::from(*masks_element == ot_map_get_global_mask) {
      Equality::Equal => {
        *masks_element = 0;
      }
      Equality::Unequal => {}
    }

    all_masks |= *masks_element;
  }

  match all_masks {
    0 => return Ok(()),
    _ => {}
  }

  let other_masks = !all_masks;

  let mut last_start = 0;
  let mut last_form = None;
  let mut cursor = 0;

  for _syllable in 0..buffer.len {
    let (start, end) = match buffer.take_syllable(&mut cursor) {
      Ok(Some(range)) => (range.start, range.end),
      Ok(None) => break,
    };

    let glyph_start = buffer.info.glyph_record(start)?;
    let syllable = glyph_start.layout.syllable & 0x0F;

    match Alternatives::from(
      syllable == u8::from(SyllableType::HieroglyphCluster)
        || syllable == u8::from(SyllableType::NonCluster),
    ) {
      Alternatives::Any => {
        last_form = None;
      }
      Alternatives::None => {
        let join =
          last_form == Some(JoiningForm::Terminal) || last_form == Some(JoiningForm::Isolated);

        let previous_form = match last_form {
          Some(JoiningForm::Terminal) => Some(JoiningForm::Medial),
          Some(JoiningForm::Isolated) => Some(JoiningForm::Initial),
          Some(JoiningForm::Initial | JoiningForm::Medial) | None => None,
        };

        match previous_form {
          Some(previous) => {
            apply_joining_form(buffer, last_start..start, previous, &masks, other_masks)?
          }
          None => {}
        }

        let form = match Flag::from(join) {
          Flag::Set => JoiningForm::Terminal,
          Flag::Clear => JoiningForm::Isolated,
        };
        last_form = Some(form);

        apply_joining_form(buffer, start..end, form, &masks, other_masks)?;
      }
    }

    last_start = start;
  }

  Ok(())
}

fn record_rphf(
  plan: &ShapePlan,
  _: &mut FontFuncsDispatch,
  buffer: &mut hb_buffer_t,
) -> Result<GlyphChange, Never> {
  let universal_plan = match plan.data::<UniversalShapePlan>() {
    Ok(data) => data,
    Err(limit) => {
      let Ok(()) = buffer.record_limit(limit);
      return Ok(GlyphChange::Unchanged);
    }
  };

  let mask = universal_plan.rphf_mask;

  match mask {
    0 => {
      return Ok(GlyphChange::from(false));
    }
    _ => {}
  }

  let mut cursor = 0;

  for _syllable in 0..buffer.len {
    let (start, end) = match buffer.take_syllable(&mut cursor) {
      Ok(Some(range)) => (range.start, range.end),
      Ok(None) => break,
    };

    'over_i_2: for i in start..end {
      match Equality::from(
        match buffer.info.font_record(i) {
          Ok(element) => element,
          Err(_out_of_bounds) => return Ok(GlyphChange::Unchanged),
        }
        .mask
          & mask
          == 0,
      ) {
        Equality::Equal => break 'over_i_2,
        Equality::Unequal => {}
      }

      let Ok(substituted) = match buffer.info.font_record(i) {
        Ok(element) => element,
        Err(_out_of_bounds) => return Ok(GlyphChange::Unchanged),
      }
      .substituted();

      match substituted {
        Substitution::Substituted => {
          match buffer.info.font_record_mut(i) {
            Ok(element) => element,
            Err(_out_of_bounds) => return Ok(GlyphChange::Unchanged),
          }
          .shaper_category = category::R;
          break 'over_i_2;
        }
        Substitution::Original => {}
      }
    }
  }

  Ok(GlyphChange::from(false))
}

fn reorder_use(
  _: &ShapePlan,
  font: &mut FontFuncsDispatch,
  buffer: &mut hb_buffer_t,
) -> Result<GlyphChange, Never> {
  use super::ot_shaper_use_machine::SyllableType;

  let mut ret = false;

  {
    let Ok(explicit_value) = insert_dotted_circles(
      font,
      buffer,
      crate::arguments::DottedCircle {
        broken_syllable_type: u8::from(SyllableType::BrokenCluster),
        dottedcircle_category: category::B,
      },
      Some(category::R),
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

    let Ok(()) = reorder_syllable_use(start..end, buffer);
  }

  let Ok(()) = buffer.deallocate_var(GlyphInfo::USE_CATEGORY_VAR);

  Ok(GlyphChange::from(ret))
}

#[must_use]
const fn category_flag(c: Category) -> Result<u32, Never> {
  let Ok(explicit_value) =
    rb_flag(::console_core_number_conversion::const_wrapped_integer!(unsigned u8 => u32, c));

  Ok(explicit_value)
}

#[must_use]
const fn category_flag64(c: Category) -> Result<u64, Never> {
  let Ok(explicit_value) =
    rb_flag64(::console_core_number_conversion::const_wrapped_integer!(unsigned u8 => u32, c));

  Ok(explicit_value)
}

const POST_BASE_FLAGS: u64 = ({
  let Ok(explicit_value) = category_flag64(category::FAbv);
  explicit_value
}) | ({
  let Ok(explicit_value) = category_flag64(category::FBlw);
  explicit_value
}) | ({
  let Ok(explicit_value) = category_flag64(category::FPst);
  explicit_value
}) | ({
  let Ok(explicit_value) = category_flag64(category::FMAbv);
  explicit_value
}) | ({
  let Ok(explicit_value) = category_flag64(category::FMBlw);
  explicit_value
}) | ({
  let Ok(explicit_value) = category_flag64(category::FMPst);
  explicit_value
}) | ({
  let Ok(explicit_value) = category_flag64(category::MAbv);
  explicit_value
}) | ({
  let Ok(explicit_value) = category_flag64(category::MBlw);
  explicit_value
}) | ({
  let Ok(explicit_value) = category_flag64(category::MPst);
  explicit_value
}) | ({
  let Ok(explicit_value) = category_flag64(category::MPre);
  explicit_value
}) | ({
  let Ok(explicit_value) = category_flag64(category::VAbv);
  explicit_value
}) | ({
  let Ok(explicit_value) = category_flag64(category::VBlw);
  explicit_value
}) | ({
  let Ok(explicit_value) = category_flag64(category::VPst);
  explicit_value
}) | ({
  let Ok(explicit_value) = category_flag64(category::VPre);
  explicit_value
}) | ({
  let Ok(explicit_value) = category_flag64(category::VMAbv);
  explicit_value
}) | ({
  let Ok(explicit_value) = category_flag64(category::VMBlw);
  explicit_value
}) | ({
  let Ok(explicit_value) = category_flag64(category::VMPst);
  explicit_value
}) | ({
  let Ok(explicit_value) = category_flag64(category::VMPre);
  explicit_value
});

fn reorder_syllable_use(
  core::ops::Range { start, end }: core::ops::Range<u64>,
  buffer: &mut hb_buffer_t,
) -> Result<(), Never> {
  match reorder_syllable_use_checked(core::ops::Range { start, end }, buffer) {
    Ok(()) => Ok(()),
    Err(limit) => buffer.record_limit(limit),
  }
}

fn reorder_syllable_use_checked(
  core::ops::Range { start, end }: core::ops::Range<u64>,
  buffer: &mut hb_buffer_t,
) -> Result<(), crate::BufferLimit> {
  use super::ot_shaper_use_machine::SyllableType;

  let glyph_start = buffer.info.glyph_record(start)?;
  let Ok(syllable_type) =
    console_core_number_conversion::wrapped::<_, u32>(glyph_start.layout.syllable & 0x0F);

  match Equality::from(
    (({
      let Ok(explicit_value) = rb_flag_unsafe(syllable_type);
      explicit_value
    }) & (({
      let Ok(explicit_value) =
        rb_flag(u32::from(u8::from(SyllableType::ViramaTerminatedCluster)));
      explicit_value
    }) | ({
      let Ok(explicit_value) = rb_flag(u32::from(u8::from(SyllableType::SakotTerminatedCluster)));
      explicit_value
    }) | ({
      let Ok(explicit_value) = rb_flag(u32::from(u8::from(SyllableType::StandardCluster)));
      explicit_value
    }) | ({
      let Ok(explicit_value) = rb_flag(u32::from(u8::from(SyllableType::BrokenCluster)));
      explicit_value
    })))
      == 0,
  ) {
    Equality::Equal => return Ok(()),
    Equality::Unequal => {}
  }

  let glyph_start_2 = buffer.info.glyph_record(start)?;

  match Requirements::from(
    glyph_start_2.shaper_category == category::R && end.wrapping_sub(start) > 1,
  ) {
    Requirements::Met => {
      for i in start.wrapping_add(1)..end {
        let glyph_i = buffer.info.glyph_record(i)?;
        let Ok(category_flag) = rb_flag64_unsafe(u32::from(glyph_i.shaper_category));
        let Ok(halant) = glyph_i.is_halant_use();
        let is_post_base_glyph =
          (category_flag & POST_BASE_FLAGS) != 0 || matches!(halant, HalantClass::Halant);

        match Alternatives::from(is_post_base_glyph || i == end.wrapping_sub(1)) {
          Alternatives::None => continue,
          Alternatives::Any => {}
        }

        let mut i_2 = i;

        match Flag::from(is_post_base_glyph) {
          Flag::Set => {
            i_2 = i_2.wrapping_sub(1);
          }
          Flag::Clear => {}
        }

        let Ok(()) = buffer.merge_clusters(start..i_2.wrapping_add(1));
        let glyph_start_3 = buffer.info.glyph_record(start)?;
        let t = *glyph_start_3;

        for k in 0..i_2.wrapping_sub(start) {
          let glyph_source = buffer
            .info
            .glyph_record(k.wrapping_add(start).wrapping_add(1))?;
          let copied_glyph_source = *glyph_source;
          let glyph = buffer.info.glyph_record_mut(k.wrapping_add(start))?;
          *glyph = copied_glyph_source;
        }

        let glyph_i_2 = buffer.info.glyph_record_mut(i_2)?;
        *glyph_i_2 = t;

        break;
      }
    }
    Requirements::Unmet => {}
  }

  let mut j = start;

  for i in start..end {
    let Ok(flag) = rb_flag_unsafe({
      let glyph_i_3 = buffer.info.glyph_record(i)?;
      let Ok(migrated_value) =
        console_core_number_conversion::wrapped::<_, u32>(glyph_i_3.shaper_category);
      migrated_value
    });

    let glyph_i_4 = buffer.info.glyph_record(i)?;
    let Ok(is_halant_use) = (*glyph_i_4).is_halant_use();

    match is_halant_use {
      HalantClass::Halant => {
        j = i.wrapping_add(1);
      }
      HalantClass::Other => {
        let Ok(category_flag_2) = category_flag(category::VPre);

        match Requirements::from(
          (flag
            & (category_flag_2
              | ({
                let Ok(explicit_value) = category_flag(category::VMPre);
                explicit_value
              })))
            != 0
            && ({
              let glyph_i_5 = buffer.info.glyph_record(i)?;
              let Ok(explicit_value) = (*glyph_i_5).lig_comp();
              explicit_value
            }) == 0
            && j < i,
        ) {
          Requirements::Met => {
            let span = j..i.wrapping_add(1);
            let Ok(()) = buffer.merge_clusters(span.clone());
            crate::hb::buffer::move_last_to_front(&mut buffer.info, span)?;
          }
          Requirements::Unmet => {}
        }
      }
    }
  }

  Ok(())
}

fn record_pref(
  _: &ShapePlan,
  _: &mut FontFuncsDispatch,
  buffer: &mut hb_buffer_t,
) -> Result<GlyphChange, Never> {
  let mut cursor = 0;

  for _syllable in 0..buffer.len {
    let (start, end) = match buffer.take_syllable(&mut cursor) {
      Ok(Some(range)) => (range.start, range.end),
      Ok(None) => break,
    };

    'over_i_2: for i in start..end {
      let Ok(substituted) = match buffer.info.font_record(i) {
        Ok(element) => element,
        Err(_out_of_bounds) => return Ok(GlyphChange::Unchanged),
      }
      .substituted();

      match substituted {
        Substitution::Substituted => {
          match buffer.info.font_record_mut(i) {
            Ok(element) => element,
            Err(_out_of_bounds) => return Ok(GlyphChange::Unchanged),
          }
          .shaper_category = category::VPre;
          break 'over_i_2;
        }
        Substitution::Original => {}
      }
    }
  }

  Ok(GlyphChange::from(false))
}

#[must_use]
fn has_arabic_joining(script: Script) -> Result<Presence, Never> {
  Ok(Presence::from(matches!(
    script,
    script::ADLAM
      | script::ARABIC
      | script::CHORASMIAN
      | script::HANIFI_ROHINGYA
      | script::MANDAIC
      | script::MANICHAEAN
      | script::MONGOLIAN
      | script::NKO
      | script::OLD_UYGHUR
      | script::PHAGS_PA
      | script::PSALTER_PAHLAVI
      | script::SOGDIAN
      | script::SYRIAC
  )))
}

fn preprocess_text(
  _: &ShapePlan,
  _: &mut FontFuncsDispatch,
  buffer: &mut hb_buffer_t,
) -> Result<(), Never> {
  super::ot_shaper_vowel_constraints::preprocess_text_vowel_constraints(buffer)
}

#[must_use]
fn setup_masks(
  plan: &ShapePlan,
  _: &mut FontFuncsDispatch,
  buffer: &mut hb_buffer_t,
) -> Result<(), Never> {
  let universal_plan = match plan.data::<UniversalShapePlan>() {
    Ok(data) => data,
    Err(limit) => return buffer.record_limit(limit),
  };

  match universal_plan.arabic_plan {
    Some(ref arabic_plan) => {
      let Ok(()) =
        crate::hb::ot_shaper_arabic::setup_masks_inner(arabic_plan, plan.script, buffer);
    }
    None => {}
  }

  let Ok(()) = buffer.allocate_var(GlyphInfo::USE_CATEGORY_VAR);

  for info in {
    let explicit_value = match buffer.info_slice_mut() {
      Ok(glyph) => glyph,
      Err(limit) => return buffer.record_limit(limit),
    };
    explicit_value
  } {
    let category = match super::ot_shaper_use_table::hb_use_get_category(info.glyph_id) {
      Ok(value) => value,
      Err(super::unicode_table::MissingProperty) => category::O,
    };
    info.shaper_category = category;
  }

  Ok(())
}

fn apply_joining_form(
  buffer: &mut hb_buffer_t,
  span: core::ops::Range<u64>,
  previous: JoiningForm,
  masks: &[hb_mask_t; 4],
  other_masks: hb_mask_t,
) -> Result<(), crate::BufferLimit> {
  let mask = masks.glyph_record(u8::from(previous))?;
  let Ok(range) = console_core_number_conversion::indices(span);
  let glyphs = buffer
    .info
    .get_mut(range)
    .ok_or(crate::BufferLimit::GlyphIndex)?;

  for item in glyphs {
    item.mask = (item.mask & other_masks) | *mask;
  }

  Ok(())
}
