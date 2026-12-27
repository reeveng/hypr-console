use console_core_arithmetic::WithinLimitsSubtract;
use crate::explicit_answers::{
  Alternatives, ConsonantClass, Flag, GlyphChange, GlyphMatch, HalantClass, IndicSpecification,
  JoinerClass, LigatureKind, LowerBound, Membership, PatternMatch, Requirements,
  SubstitutionContext,
};
use console_core_computer_concepts::Equality;
use console_core_font_reading::array::FontSlice;

use alloc::boxed::Box;
use core::cmp;
use core::ops::Range;

use console_core_font_reading::types::GlyphId;

use super::algs::*;
use super::buffer::*;
use super::font_funcs::FontFuncsDispatch;
use super::ot_layout::*;
use super::ot_layout_gsubgpos::WouldApplyContext;
use super::ot_map::*;
use super::ot_shape::*;
use super::ot_shape_normalize::*;
use super::ot_shape_plan::ShapePlan;
use super::ot_shaper::*;
use super::ot_shaper_syllabic::*;
use super::unicode::Codepoint;
use super::unicode::{CharExt, hb_gc};
use super::{GlyphInfo, Script, Shaper, Tag, hb_mask_t, script};

pub const INDIC_SHAPER: hb_ot_shaper_t = hb_ot_shaper_t {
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
      let Ok(explicit_value) = IndicShapePlan::new(plan);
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
  decompose: Some(|explicit_argument_0, explicit_argument_1| {
    let Ok(explicit_value) = decompose(explicit_argument_0, explicit_argument_1);
    explicit_value
  }),
  compose: Some(|context, pair| {
    let Ok(composed) = compose(context, pair);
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
  pub(crate) const INDIC_CATEGORY_VAR: super::buffer::GlyphStorage =
    Self::OT_SHAPER_VAR_U8_CATEGORY_VAR;
  pub(crate) const INDIC_POSITION_VAR: super::buffer::GlyphStorage =
    Self::OT_SHAPER_VAR_U8_AUXILIARY_VAR;

  #[must_use]
  fn is_one_of(&self, flags: u32) -> Result<Membership, console_core_never::Never> {
    let Ok(ligated) = self.ligated();

    match ligated {
      crate::explicit_answers::Ligation::Ligated => {
        return Ok(Membership::Excluded);
      }
      crate::explicit_answers::Ligation::Separate => {}
    }

    let Ok(category) = console_core_number_conversion::wrapped::<_, u32>(self.shaper_category);
    let Ok(mask) = rb_flag_unsafe(category);
    Ok(match mask & flags {
      0 => Membership::Excluded,
      _ => Membership::Included,
    })
  }

  #[must_use]
  fn is_joiner(&self) -> Result<JoinerClass, console_core_never::Never> {
    let Ok(is_one_of) = self.is_one_of(JOINER_FLAGS);

    Ok(JoinerClass::from(matches!(is_one_of, Membership::Included)))
  }

  #[must_use]
  pub(crate) fn is_consonant(&self) -> Result<ConsonantClass, console_core_never::Never> {
    let Ok(is_one_of) = self.is_one_of(CONSONANT_FLAGS_INDIC);

    Ok(ConsonantClass::from(matches!(
      is_one_of,
      Membership::Included
    )))
  }

  #[must_use]
  fn is_halant(&self) -> Result<HalantClass, console_core_never::Never> {
    let Ok(is_one_of) = self.is_one_of({
      let Ok(explicit_value) = rb_flag({
        let Ok(migrated_value) =
          console_core_number_conversion::wrapped::<_, u32>(ot_category_t::OT_H);
        migrated_value
      });
      explicit_value
    });

    Ok(HalantClass::from(matches!(is_one_of, Membership::Included)))
  }

  fn set_indic_properties(&mut self) -> Result<(), console_core_never::Never> {
    let u = self.glyph_id;
    let Ok((cat, pos)) = crate::hb::ot_shaper_indic_table::get_categories(u);

    self.shaper_category = cat;
    self.shaper_auxiliary = pos;

    Ok(())
  }
}

pub type Category = u8;

pub mod ot_category_t {
  pub const OT_X: u8 = 0;
  pub const OT_C: u8 = 1;
  pub const OT_V: u8 = 2;
  pub const OT_N: u8 = 3;
  pub const OT_H: u8 = 4;
  pub const OT_ZWNJ: u8 = 5;
  pub const OT_ZWJ: u8 = 6;
  pub const OT_M: u8 = 7;
  pub const OT_SM: u8 = 8;
  pub const OT_A: u8 = 9;
  pub const OT_PLACEHOLDER: u8 = 10;
  pub const OT_DOTTEDCIRCLE: u8 = 11;
  pub const OT_RS: u8 = 12;
  pub const OT_MPst: u8 = 13;
  pub const OT_Repha: u8 = 14;
  pub const OT_Ra: u8 = 15;
  pub const OT_CM: u8 = 16;
  pub const OT_Symbol: u8 = 17;
  pub const OT_CS: u8 = 18;

  pub const OT_VAbv: u8 = 20;
  pub const OT_VBlw: u8 = 21;
  pub const OT_VPre: u8 = 22;
  pub const OT_VPst: u8 = 23;

  pub const OT_Robatic: u8 = 25;
  pub const OT_Xgroup: u8 = 26;
  pub const OT_Ygroup: u8 = 27;

  pub const OT_As: u8 = 32;
  pub const OT_MH: u8 = 35;
  pub const OT_MR: u8 = 36;
  pub const OT_MW: u8 = 37;
  pub const OT_MY: u8 = 38;
  pub const OT_PT: u8 = 39;
  pub const OT_VS: u8 = 40;
  pub const OT_ML: u8 = 41;

  pub const OT_SMPst: u8 = 57;
}

pub mod ot_position_t {
  pub const POS_START: u8 = 0;

  pub const POS_RA_TO_BECOME_REPH: u8 = 1;
  pub const POS_PRE_M: u8 = 2;
  pub const POS_PRE_C: u8 = 3;

  pub const POS_BASE_C: u8 = 4;
  pub const POS_AFTER_MAIN: u8 = 5;

  pub const POS_ABOVE_C: u8 = 6;

  pub const POS_BEFORE_SUB: u8 = 7;
  pub const POS_BELOW_C: u8 = 8;
  pub const POS_AFTER_SUB: u8 = 9;

  pub const POS_POST_C: u8 = 11;
  pub const POS_AFTER_POST: u8 = 12;

  pub const POS_SMVD: u8 = 13;

  pub const POS_END: u8 = 14;
}

const INDIC_FEATURES: &[(Tag, hb_ot_map_feature_flags_t)] = &[
  (
    ({
      let Ok(value) = Tag::new(b"nukt");
      value
    }),
    F_GLOBAL_MANUAL_JOINERS | F_PER_SYLLABLE,
  ),
  (
    ({
      let Ok(value) = Tag::new(b"akhn");
      value
    }),
    F_GLOBAL_MANUAL_JOINERS | F_PER_SYLLABLE,
  ),
  (
    {
      let Ok(value) = Tag::new(b"rphf");
      value
    },
    F_MANUAL_JOINERS | F_PER_SYLLABLE,
  ),
  (
    ({
      let Ok(value) = Tag::new(b"rkrf");
      value
    }),
    F_GLOBAL_MANUAL_JOINERS | F_PER_SYLLABLE,
  ),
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
      let Ok(value) = Tag::new(b"half");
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
    ({
      let Ok(value) = Tag::new(b"vatu");
      value
    }),
    F_GLOBAL_MANUAL_JOINERS | F_PER_SYLLABLE,
  ),
  (
    ({
      let Ok(value) = Tag::new(b"cjct");
      value
    }),
    F_GLOBAL_MANUAL_JOINERS | F_PER_SYLLABLE,
  ),
  (
    {
      let Ok(value) = Tag::new(b"init");
      value
    },
    F_MANUAL_JOINERS | F_PER_SYLLABLE,
  ),
  (
    ({
      let Ok(value) = Tag::new(b"pres");
      value
    }),
    F_GLOBAL_MANUAL_JOINERS | F_PER_SYLLABLE,
  ),
  (
    ({
      let Ok(value) = Tag::new(b"abvs");
      value
    }),
    F_GLOBAL_MANUAL_JOINERS | F_PER_SYLLABLE,
  ),
  (
    ({
      let Ok(value) = Tag::new(b"blws");
      value
    }),
    F_GLOBAL_MANUAL_JOINERS | F_PER_SYLLABLE,
  ),
  (
    ({
      let Ok(value) = Tag::new(b"psts");
      value
    }),
    F_GLOBAL_MANUAL_JOINERS | F_PER_SYLLABLE,
  ),
  (
    ({
      let Ok(value) = Tag::new(b"haln");
      value
    }),
    F_GLOBAL_MANUAL_JOINERS | F_PER_SYLLABLE,
  ),
];

mod indic_feature {
  pub const RPHF: u64 = 2;
  pub const PREF: u64 = 4;
  pub const BLWF: u64 = 5;
  pub const ABVF: u64 = 6;
  pub const HALF: u64 = 7;
  pub const PSTF: u64 = 8;
  pub const INIT: u64 = 11;
}

#[must_use]
pub(crate) const fn category_flag(c: Category) -> Result<u32, console_core_never::Never> {
  let Ok(explicit_value) =
    rb_flag(::console_core_number_conversion::const_wrapped_integer!(unsigned u8 => u32, c));

  Ok(explicit_value)
}

const CONSONANT_FLAGS_INDIC: u32 = ({
  let Ok(explicit_value) = category_flag(ot_category_t::OT_C);
  explicit_value
}) | ({
  let Ok(explicit_value) = category_flag(ot_category_t::OT_CS);
  explicit_value
}) | ({
  let Ok(explicit_value) = category_flag(ot_category_t::OT_Ra);
  explicit_value
}) | ({
  let Ok(explicit_value) = category_flag(ot_category_t::OT_CM);
  explicit_value
}) | ({
  let Ok(explicit_value) = category_flag(ot_category_t::OT_V);
  explicit_value
}) | ({
  let Ok(explicit_value) = category_flag(ot_category_t::OT_PLACEHOLDER);
  explicit_value
}) | ({
  let Ok(explicit_value) = category_flag(ot_category_t::OT_DOTTEDCIRCLE);
  explicit_value
});

const JOINER_FLAGS: u32 = ({
  let Ok(explicit_value) = category_flag(ot_category_t::OT_ZWJ);
  explicit_value
}) | ({
  let Ok(explicit_value) = category_flag(ot_category_t::OT_ZWNJ);
  explicit_value
});

#[derive(Clone, Copy, PartialEq)]
enum RephPosition {
  AfterMain,
  BeforeSub,
  AfterSub,
  BeforePost,
  AfterPost,
}

#[derive(Clone, Copy, PartialEq)]
enum RephMode {
  #[doc = " Reph formed out of initial Ra,H sequence."]
  Implicit,
  #[doc = " Reph formed out of initial Ra,H,ZWJ sequence."]
  Explicit,
  #[doc = " Encoded Repha character, needs reordering."]
  LogRepha,
}

#[derive(Clone, Copy, PartialEq)]
enum BlwfMode {
  #[doc = " Below-forms feature applied to pre-base and post-base."]
  PreAndPost,
  #[doc = " Below-forms feature applied to post-base only."]
  PostOnly,
}

#[derive(Clone, Copy)]
#[cfg_attr(
  dylint_lib = "explicit048_no_unreal_state",
  expect(
    explicit048_no_unreal_state,
    reason = "The script tag selects a configuration and the old specification flag identifies scripts with two shaping standards"
  )
)]
struct IndicConfig {
  script: Option<Script>,
  has_old_spec: bool,
  virama: u32,
  reph_pos: RephPosition,
  reph_mode: RephMode,
  blwf_mode: BlwfMode,
}

impl IndicConfig {
  #[must_use]
  const fn new(
    script: Option<Script>,
    indic_specification: IndicSpecification,
    virama: u32,
    reph_pos: RephPosition,
    reph_mode: RephMode,
    blwf_mode: BlwfMode,
  ) -> Result<Self, console_core_never::Never> {
    let has_old_spec = matches!(indic_specification, IndicSpecification::Legacy);

    Ok(IndicConfig {
      script,
      has_old_spec,
      virama,
      reph_pos,
      reph_mode,
      blwf_mode,
    })
  }
}

const DEFAULT_INDIC_CONFIG: IndicConfig = {
  let Ok(explicit_value) = IndicConfig::new(
    None,
    IndicSpecification::Modern,
    0,
    RephPosition::BeforePost,
    RephMode::Implicit,
    BlwfMode::PreAndPost,
  );
  explicit_value
};

static INDIC_CONFIGS: &[IndicConfig] = &[
  ({
    let Ok(explicit_value) = IndicConfig::new(
      Some(script::DEVANAGARI),
      IndicSpecification::Legacy,
      0x094D,
      RephPosition::BeforePost,
      RephMode::Implicit,
      BlwfMode::PreAndPost,
    );
    explicit_value
  }),
  ({
    let Ok(explicit_value) = IndicConfig::new(
      Some(script::BENGALI),
      IndicSpecification::Legacy,
      0x09CD,
      RephPosition::AfterSub,
      RephMode::Implicit,
      BlwfMode::PreAndPost,
    );
    explicit_value
  }),
  ({
    let Ok(explicit_value) = IndicConfig::new(
      Some(script::GURMUKHI),
      IndicSpecification::Legacy,
      0x0A4D,
      RephPosition::BeforeSub,
      RephMode::Implicit,
      BlwfMode::PreAndPost,
    );
    explicit_value
  }),
  ({
    let Ok(explicit_value) = IndicConfig::new(
      Some(script::GUJARATI),
      IndicSpecification::Legacy,
      0x0ACD,
      RephPosition::BeforePost,
      RephMode::Implicit,
      BlwfMode::PreAndPost,
    );
    explicit_value
  }),
  ({
    let Ok(explicit_value) = IndicConfig::new(
      Some(script::ORIYA),
      IndicSpecification::Legacy,
      0x0B4D,
      RephPosition::AfterMain,
      RephMode::Implicit,
      BlwfMode::PreAndPost,
    );
    explicit_value
  }),
  ({
    let Ok(explicit_value) = IndicConfig::new(
      Some(script::TAMIL),
      IndicSpecification::Legacy,
      0x0BCD,
      RephPosition::AfterPost,
      RephMode::Implicit,
      BlwfMode::PreAndPost,
    );
    explicit_value
  }),
  ({
    let Ok(explicit_value) = IndicConfig::new(
      Some(script::TELUGU),
      IndicSpecification::Legacy,
      0x0C4D,
      RephPosition::AfterPost,
      RephMode::Explicit,
      BlwfMode::PostOnly,
    );
    explicit_value
  }),
  ({
    let Ok(explicit_value) = IndicConfig::new(
      Some(script::KANNADA),
      IndicSpecification::Legacy,
      0x0CCD,
      RephPosition::AfterPost,
      RephMode::Implicit,
      BlwfMode::PostOnly,
    );
    explicit_value
  }),
  ({
    let Ok(explicit_value) = IndicConfig::new(
      Some(script::MALAYALAM),
      IndicSpecification::Legacy,
      0x0D4D,
      RephPosition::AfterMain,
      RephMode::LogRepha,
      BlwfMode::PreAndPost,
    );
    explicit_value
  }),
  ({
    let Ok(explicit_value) = IndicConfig::new(
      Some(script::SINHALA),
      IndicSpecification::Modern,
      0x0DCA,
      RephPosition::AfterPost,
      RephMode::Explicit,
      BlwfMode::PreAndPost,
    );
    explicit_value
  }),
];

struct IndicWouldSubstituteFeature {
  lookups: Range<u64>,
  zero_context: bool,
}

impl IndicWouldSubstituteFeature {
  #[must_use]
  pub fn new(
    map: &hb_ot_map_t,
    feature_tag: Tag,
    substitution_context: SubstitutionContext,
  ) -> Result<Self, console_core_never::Never> {
    let zero_context = matches!(substitution_context, SubstitutionContext::Empty);

    Ok(IndicWouldSubstituteFeature {
      lookups: {
        let Ok(explicit_value) = map.get_feature_stage(TableIndex::Substitution, feature_tag);

        match explicit_value {
          Some(stage) => {
            let Ok(explicit_value_2) = map.stage_lookup_range(TableIndex::Substitution, stage);
            explicit_value_2
          }
          None => 0..0,
        }
      },
      zero_context,
    })
  }

  #[must_use]
  pub fn would_substitute(
    &self,
    map: &hb_ot_map_t,
    face: &Shaper,
    glyphs: &[GlyphId],
  ) -> Result<GlyphMatch, console_core_never::Never> {
    for index in self.lookups.clone() {
      let Ok(entry) = map.lookup(TableIndex::Substitution, index);
      let lookup = match entry {
        Some(lookup) => lookup,
        None => continue,
      };
      let ctx = WouldApplyContext {
        glyphs,
        zero_context: self.zero_context,
      };

      match PatternMatch::from(
        face
          .ot_tables
          .gsub
          .as_ref()
          .and_then(|table| table.get_lookup(lookup.index))
          .is_some_and(|lookup_2| {
            ({
              let Ok(explicit_value) = lookup_2.would_apply(face, &ctx);
              explicit_value
            }) == Some(GlyphMatch::Matched)
          }),
      ) {
        PatternMatch::Matched => {
          return Ok(GlyphMatch::from(true));
        }
        PatternMatch::Mismatched => {}
      }
    }

    Ok(GlyphMatch::from(false))
  }
}

struct IndicShapePlan {
  config: IndicConfig,
  is_old_spec: bool,

  rphf: IndicWouldSubstituteFeature,
  pref: IndicWouldSubstituteFeature,
  blwf: IndicWouldSubstituteFeature,
  pstf: IndicWouldSubstituteFeature,
  vatu: IndicWouldSubstituteFeature,
  mask_array: [hb_mask_t; INDIC_FEATURES.len()],
}

impl IndicShapePlan {
  #[must_use]
  fn new(plan: &ShapePlan) -> Result<Self, console_core_never::Never> {
    let script = plan.script;
    let config = match INDIC_CONFIGS.iter().find(|c| c.script == script) {
      Some(c) => *c,
      None => DEFAULT_INDIC_CONFIG,
    };

    let is_old_spec = config.has_old_spec
      && ({
        let Ok(explicit_value) = plan.ot_map.chosen_script(TableIndex::Substitution);
        explicit_value
      })
      .is_none_or(|tag| {
        let Ok([_, _, _, version]) = tag.to_be_bytes();
        version != b'2'
      });

    let zero_context = is_old_spec && script != Some(script::MALAYALAM);

    let mut mask_array = [0; INDIC_FEATURES.len()];

    for (mask, feature) in mask_array.iter_mut().zip(INDIC_FEATURES) {
      *mask = match Equality::from(feature.1 & F_GLOBAL == 0) {
        Equality::Unequal => 0,
        Equality::Equal => {
          let Ok(explicit_value) = plan.ot_map.get_1_mask(feature.0);
          explicit_value
        }
      }
    }

    Ok(IndicShapePlan {
      config,
      is_old_spec,

      rphf: ({
        let Ok(tag_value) = Tag::new(b"rphf");
        let Ok(explicit_value) = IndicWouldSubstituteFeature::new(
          &plan.ot_map,
          tag_value,
          SubstitutionContext::from(zero_context),
        );
        explicit_value
      }),
      pref: ({
        let Ok(tag_value_2) = Tag::new(b"pref");
        let Ok(explicit_value) = IndicWouldSubstituteFeature::new(
          &plan.ot_map,
          tag_value_2,
          SubstitutionContext::from(zero_context),
        );
        explicit_value
      }),
      blwf: ({
        let Ok(tag_value_3) = Tag::new(b"blwf");
        let Ok(explicit_value) = IndicWouldSubstituteFeature::new(
          &plan.ot_map,
          tag_value_3,
          SubstitutionContext::from(zero_context),
        );
        explicit_value
      }),
      pstf: ({
        let Ok(tag_value_4) = Tag::new(b"pstf");
        let Ok(explicit_value) = IndicWouldSubstituteFeature::new(
          &plan.ot_map,
          tag_value_4,
          SubstitutionContext::from(zero_context),
        );
        explicit_value
      }),
      vatu: ({
        let Ok(tag_value_5) = Tag::new(b"vatu");
        let Ok(explicit_value) = IndicWouldSubstituteFeature::new(
          &plan.ot_map,
          tag_value_5,
          SubstitutionContext::from(zero_context),
        );
        explicit_value
      }),
      mask_array,
    })
  }
}

fn collect_features(
  planner: &mut hb_ot_shape_planner_t,
) -> Result<(), console_core_never::Never> {
  let Ok(()) = planner.ot_map.add_gsub_pause(Some(setup_syllables));

  let Ok(()) = planner.ot_map.enable_tag(b"locl", F_PER_SYLLABLE);

  let Ok(()) = planner.ot_map.enable_tag(b"ccmp", F_PER_SYLLABLE);

  let Ok(()) = planner.ot_map.add_gsub_pause(Some(initial_reordering));

  for feature in INDIC_FEATURES.iter().take(11) {
    let Ok(()) = planner.ot_map.add_feature(
      feature.0,
      crate::arguments::FeatureOptions {
        flags: feature.1,
        value: 1,
      },
    );
    let Ok(()) = planner.ot_map.add_gsub_pause(None);
  }

  let Ok(()) = planner.ot_map.add_gsub_pause(Some(final_reordering));

  for feature in INDIC_FEATURES.iter().skip(11) {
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

fn override_features(
  planner: &mut hb_ot_shape_planner_t,
) -> Result<(), console_core_never::Never> {
  let Ok(()) = planner.ot_map.disable_feature({
    let Ok(value) = Tag::new(b"liga");
    value
  });
  let Ok(()) = planner.ot_map.add_gsub_pause(Some(syllabic_clear_var));

  Ok(())
}

fn preprocess_text(
  _: &ShapePlan,
  _: &mut FontFuncsDispatch,
  buffer: &mut hb_buffer_t,
) -> Result<(), console_core_never::Never> {
  super::ot_shaper_vowel_constraints::preprocess_text_vowel_constraints(buffer)
}

#[must_use]
fn decompose(
  _: &hb_ot_shape_normalize_context_t,
  ab: Codepoint,
) -> Result<Option<(Codepoint, Codepoint)>, console_core_never::Never> {
  match ab {
    0x0931 | 0x09DC | 0x09DD | 0x0B94 => return Ok(None),
    _ => {}
  }

  crate::hb::unicode::decompose(ab)
}

#[must_use]
fn compose(
  _: &hb_ot_shape_normalize_context_t,
  crate::arguments::Composition { base: a, next: b }: crate::arguments::Composition,
) -> Result<Option<Codepoint>, console_core_never::Never> {
  let Ok(is_mark) = a.general_category().is_mark();

  match is_mark {
    crate::explicit_answers::MarkClass::Mark => return Ok(None),
    crate::explicit_answers::MarkClass::Other => {}
  }

  match Requirements::from(a == 0x09AF && b == 0x09BC) {
    Requirements::Met => {
      return Ok(Some(0x09DF));
    }
    Requirements::Unmet => {}
  }

  crate::hb::unicode::compose(crate::arguments::Composition { base: a, next: b })
}

fn setup_masks(
  _: &ShapePlan,
  _: &mut FontFuncsDispatch,
  buffer: &mut hb_buffer_t,
) -> Result<(), console_core_never::Never> {
  let Ok(()) = buffer.allocate_var(GlyphInfo::INDIC_CATEGORY_VAR);
  let Ok(()) = buffer.allocate_var(GlyphInfo::INDIC_POSITION_VAR);

  for info in {
    let explicit_value = match buffer.info_slice_mut() {
      Ok(glyph) => glyph,
      Err(limit) => return buffer.record_limit(limit),
    };
    explicit_value
  } {
    let Ok(()) = info.set_indic_properties();
  }

  Ok(())
}

fn setup_syllables(
  _: &ShapePlan,
  _: &mut FontFuncsDispatch,
  buffer: &mut hb_buffer_t,
) -> Result<GlyphChange, console_core_never::Never> {
  let Ok(()) = buffer.allocate_var(GlyphInfo::SYLLABLE_VAR);

  let Ok(()) = super::ot_shaper_indic_machine::find_syllables_indic(buffer);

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

fn initial_reordering(
  plan: &ShapePlan,
  font_funcs: &mut FontFuncsDispatch,
  buffer: &mut hb_buffer_t,
) -> Result<GlyphChange, console_core_never::Never> {
  use super::ot_shaper_indic_machine::SyllableType;

  let mut ret = false;

  let indic_plan = match plan.data::<IndicShapePlan>() {
    Ok(data) => data,
    Err(limit) => {
      let Ok(()) = buffer.record_limit(limit);
      return Ok(GlyphChange::Unchanged);
    }
  };

  let Ok(()) = update_consonant_positions(plan, indic_plan, font_funcs, buffer);

  {
    let Ok(explicit_value) = insert_dotted_circles(
      font_funcs,
      buffer,
      crate::arguments::DottedCircle {
        broken_syllable_type: u8::from(SyllableType::BrokenCluster),
        dottedcircle_category: ot_category_t::OT_DOTTEDCIRCLE,
      },
      Some(ot_category_t::OT_Repha),
      Some(ot_position_t::POS_END),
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

    let Ok(()) = initial_reordering_syllable(plan, indic_plan, font_funcs, start..end, buffer);
  }

  Ok(GlyphChange::from(ret))
}

fn update_consonant_positions(
  plan: &ShapePlan,
  indic_plan: &IndicShapePlan,
  font_funcs: &mut FontFuncsDispatch,
  buffer: &mut hb_buffer_t,
) -> Result<(), ::console_core_never::Never> {
  let mut virama_glyph = None;

  match Equality::from(indic_plan.config.virama == 0) {
    Equality::Unequal => {
      virama_glyph = {
        let Ok(explicit_value) = font_funcs.nominal_glyph(indic_plan.config.virama);
        explicit_value
      };
    }
    Equality::Equal => {}
  }

  let virama = match virama_glyph {
    Some(value) => value,
    None => return Ok(()),
  };
  let Ok(face) = font_funcs.font();

  for info in match buffer.info_slice_mut() {
    Ok(glyph) => glyph,
    Err(limit) => return buffer.record_limit(limit),
  } {
    match Equality::from(info.shaper_auxiliary == ot_position_t::POS_BASE_C) {
      Equality::Unequal => continue,
      Equality::Equal => {}
    }

    let Ok(consonant) = info.as_glyph();
    let Ok(consonant_position_from_face_2) =
      consonant_position_from_face(plan, indic_plan, face, consonant, virama);
    info.shaper_auxiliary = consonant_position_from_face_2;
  }

  Ok(())
}

#[must_use]
fn consonant_position_from_face(
  plan: &ShapePlan,
  indic_plan: &IndicShapePlan,
  face: &Shaper,
  consonant: GlyphId,
  virama: GlyphId,
) -> Result<u8, console_core_never::Never> {
  for (feature, position) in [
    (&indic_plan.blwf, ot_position_t::POS_BELOW_C),
    (&indic_plan.vatu, ot_position_t::POS_BELOW_C),
    (&indic_plan.pstf, ot_position_t::POS_POST_C),
    (&indic_plan.pref, ot_position_t::POS_POST_C),
  ] {
    for pair in [[virama, consonant], [consonant, virama]] {
      let Ok(answer) = feature.would_substitute(&plan.ot_map, face, &pair);

      match answer {
        GlyphMatch::Matched => return Ok(position),
        GlyphMatch::Mismatched => {}
      }
    }
  }

  Ok(ot_position_t::POS_BASE_C)
}

fn initial_reordering_syllable(
  plan: &ShapePlan,
  indic_plan: &IndicShapePlan,
  font_funcs: &mut FontFuncsDispatch,
  core::ops::Range { start, end }: core::ops::Range<u64>,
  buffer: &mut hb_buffer_t,
) -> Result<(), ::console_core_never::Never> {
  use super::ot_shaper_indic_machine::SyllableType;

  let syllable_type = match match buffer.info.font_record(start) {
    Ok(element) => element,
    Err(_out_of_bounds) => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
  }
  .layout
  .syllable
    & 0x0F
  {
    0 => SyllableType::ConsonantSyllable,
    1 => SyllableType::VowelSyllable,
    2 => SyllableType::StandaloneCluster,
    3 => SyllableType::SymbolCluster,
    4 => SyllableType::BrokenCluster,
    5 => SyllableType::NonIndicCluster,
    _ => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
  };

  {
    match syllable_type {
      SyllableType::VowelSyllable | SyllableType::ConsonantSyllable => {
        let Ok(()) =
          initial_reordering_consonant_syllable(plan, indic_plan, font_funcs, start..end, buffer);
      }

      SyllableType::BrokenCluster | SyllableType::StandaloneCluster => {
        let Ok(()) =
          initial_reordering_standalone_cluster(plan, indic_plan, font_funcs, start..end, buffer);
      }
      SyllableType::SymbolCluster | SyllableType::NonIndicCluster => {}
    };

    Ok(())
  }
}

fn initial_reordering_consonant_syllable(
  plan: &ShapePlan,
  indic_plan: &IndicShapePlan,
  font_funcs: &mut FontFuncsDispatch,
  core::ops::Range { start, end }: core::ops::Range<u64>,
  buffer: &mut hb_buffer_t,
) -> Result<(), console_core_never::Never> {
  match initial_reordering_consonant_syllable_checked(
    plan,
    indic_plan,
    font_funcs,
    core::ops::Range { start, end },
    buffer,
  ) {
    Ok(()) => Ok(()),
    Err(limit) => buffer.record_limit(limit),
  }
}

fn initial_reordering_consonant_syllable_checked(
  plan: &ShapePlan,
  indic_plan: &IndicShapePlan,
  font_funcs: &mut FontFuncsDispatch,
  core::ops::Range { start, end }: core::ops::Range<u64>,
  buffer: &mut hb_buffer_t,
) -> Result<(), crate::BufferLimit> {
  let Ok(face) = font_funcs.font();

  match Requirements::from(
    buffer.script == Some(script::KANNADA) && end.within_limits_subtract(start) >= 3,
  ) {
    Requirements::Met => {
      reorder_kannada_prefix(buffer, start)?;
    }
    Requirements::Unmet => {}
  }

  let length = initial_reph_length(plan, indic_plan, face, buffer, start..end)?;
  let (mut base, has_reph) = find_initial_base(buffer, start..end, length)?;

  for i in start..base {
    let glyph_i_4 = buffer.info.glyph_record(i)?;
    let pos = glyph_i_4.shaper_auxiliary;
    let glyph_i_5 = buffer.info.glyph_record_mut(i)?;
    glyph_i_5.shaper_auxiliary = cmp::min(ot_position_t::POS_PRE_C, pos);
  }

  match LowerBound::from(base < end) {
    LowerBound::Below => {
      let glyph_base = buffer.info.glyph_record_mut(base)?;
      glyph_base.shaper_auxiliary = ot_position_t::POS_BASE_C;
    }
    LowerBound::NotBelow => {}
  }

  match has_reph {
    crate::explicit_answers::Presence::Present => {
      let glyph_start_2 = buffer.info.glyph_record_mut(start)?;
      glyph_start_2.shaper_auxiliary = ot_position_t::POS_RA_TO_BECOME_REPH;
    }
    crate::explicit_answers::Presence::Absent => {}
  }

  match Flag::from(indic_plan.is_old_spec) {
    Flag::Set => move_old_halant(buffer, base..end)?,
    Flag::Clear => {}
  }

  inherit_mark_positions(buffer, start..end)?;

  position_consonant_marks(buffer, base..end)?;

  let checked_value = sort_indic_syllable(indic_plan, buffer, start..end)?;
  base = checked_value;

  assign_indic_masks(indic_plan, buffer, start..end, base)?;

  mark_devanagari_below_forms(indic_plan, buffer, start..base)?;

  mark_pref_sequence(plan, indic_plan, face, buffer, base..end)?;

  disable_half_forms(indic_plan, buffer, start..end)?;

  Ok(())
}

fn initial_reordering_standalone_cluster(
  plan: &ShapePlan,
  indic_plan: &IndicShapePlan,
  face: &mut FontFuncsDispatch,
  core::ops::Range { start, end }: core::ops::Range<u64>,
  buffer: &mut hb_buffer_t,
) -> Result<(), ::console_core_never::Never> {
  let Ok(()) = initial_reordering_consonant_syllable(plan, indic_plan, face, start..end, buffer);
  Ok(())
}

fn final_reordering(
  plan: &ShapePlan,
  face: &mut FontFuncsDispatch,
  buffer: &mut hb_buffer_t,
) -> Result<GlyphChange, console_core_never::Never> {
  let Ok(is_empty) = buffer.is_empty();

  match is_empty {
    crate::explicit_answers::Emptiness::Empty => {
      return Ok(GlyphChange::from(false));
    }
    crate::explicit_answers::Emptiness::NonEmpty => {}
  }

  let mut cursor = 0;

  for _syllable in 0..buffer.len {
    let (start, end) = match buffer.take_syllable(&mut cursor) {
      Ok(Some(range)) => (range.start, range.end),
      Ok(None) => break,
    };

    let Ok(()) = final_reordering_impl(plan, face, start..end, buffer);
  }

  let Ok(()) = buffer.deallocate_var(GlyphInfo::INDIC_CATEGORY_VAR);
  let Ok(()) = buffer.deallocate_var(GlyphInfo::INDIC_POSITION_VAR);

  Ok(GlyphChange::from(false))
}

fn final_reordering_impl(
  plan: &ShapePlan,
  face: &mut FontFuncsDispatch,
  core::ops::Range { start, end }: core::ops::Range<u64>,
  buffer: &mut hb_buffer_t,
) -> Result<(), console_core_never::Never> {
  match final_reordering_impl_checked(plan, face, core::ops::Range { start, end }, buffer) {
    Ok(()) => Ok(()),
    Err(limit) => buffer.record_limit(limit),
  }
}

fn final_reordering_impl_checked(
  plan: &ShapePlan,
  face: &mut FontFuncsDispatch,
  core::ops::Range { start, end }: core::ops::Range<u64>,
  buffer: &mut hb_buffer_t,
) -> Result<(), crate::BufferLimit> {
  let indic_plan = plan.data::<IndicShapePlan>()?;

  let mut virama_glyph = None;

  match indic_plan.config.virama {
    0 => {}
    _ => {
      let Ok(explicit_value) = face.nominal_glyph(indic_plan.config.virama);

      match explicit_value {
        Some(g) => {
          let Ok(g_u32) = g.to_u32();
          virama_glyph = Some(g_u32);
        }
        None => {}
      }
    }
  }

  match virama_glyph {
    Some(virama_glyph_2) => {
      let Ok(indices) = console_core_number_conversion::indices(start..end);

      let glyphs = buffer
        .info
        .get_mut(indices)
        .ok_or(crate::BufferLimit::GlyphIndex)?;

      for info in glyphs {
        match Requirements::from(
          info.glyph_id == (virama_glyph_2)
            && matches!(
              {
                let Ok(explicit_value) = info.ligated();
                explicit_value
              },
              crate::explicit_answers::Ligation::Ligated
            )
            && matches!(
              {
                let Ok(explicit_value) = info.multiplied();
                explicit_value
              },
              crate::explicit_answers::Multiplication::Multiplied
            ),
        ) {
          Requirements::Met => {
            info.shaper_category = ot_category_t::OT_H;
            let Ok(()) = info.clear_ligated_and_multiplied();
          }
          Requirements::Unmet => {}
        }
      }
    }
    None => {}
  }

  let (mut base, try_pref) = base_after_substitution(indic_plan, buffer, start..end)?;

  match Requirements::from(
    base == end
      && start < base
      && matches!(
        {
          let Ok(explicit_value) = match buffer.info.get(
            match console_core_number_conversion::index(base.wrapping_sub(1)) {
              Ok(range) => range,
            },
          ) {
            Some(part) => part,
            None => return Err(crate::BufferLimit::GlyphIndex),
          }
          .is_one_of({
            let Ok(explicit_value) = rb_flag({
              let Ok(migrated_value) =
                console_core_number_conversion::wrapped::<_, u32>(ot_category_t::OT_ZWJ);
              migrated_value
            });
            explicit_value
          });
          explicit_value
        },
        Membership::Included
      ),
  ) {
    Requirements::Met => {
      base = base.wrapping_sub(1);
    }
    Requirements::Unmet => {}
  }

  match LowerBound::from(base < end) {
    LowerBound::Below => {
      let Ok(nukta) = category_flag(ot_category_t::OT_N);
      let Ok(halant) = category_flag(ot_category_t::OT_H);
      let candidates = start..base;

      for _candidate in candidates {
        let glyph = buffer.info.glyph_record(base)?;
        let Ok(membership) = glyph.is_one_of(nukta | halant);

        match membership {
          Membership::Included => base = base.wrapping_sub(1),
          Membership::Excluded => break,
        }
      }
    }
    LowerBound::NotBelow => {}
  }

  match Requirements::from(start.wrapping_add(1) < end && start < base) {
    Requirements::Met => {
      let checked_value_3 = move_pre_base_matras(buffer, start..end, base)?;
      base = checked_value_3;
    }
    Requirements::Unmet => {}
  }

  let after_reph = move_reph(indic_plan, buffer, start..end, base)?;
  base = after_reph;

  match Requirements::from(try_pref && base.wrapping_add(1) < end) {
    Requirements::Met => {
      move_pref_glyph(indic_plan, buffer, start..end, base)?;
    }
    Requirements::Unmet => {}
  }

  let glyph_start_2 = buffer.info.glyph_record(start)?;

  match Equality::from(glyph_start_2.shaper_auxiliary == ot_position_t::POS_PRE_M) {
    Equality::Equal => {
      let apply_initial = match start {
        0 => Alternatives::Any,
        _ => {
          let previous = buffer.info.glyph_record(start.wrapping_sub(1))?;
          let Ok(category) = previous.general_category();
          let Ok(value) = category.to_u8();
          let Ok(flag) = rb_flag_unsafe(u32::from(value));
          let Ok(marks) = rb_flag_range(crate::arguments::FlagRange {
            first: hb_gc::HB_UNICODE_GENERAL_CATEGORY_FORMAT,
            last: hb_gc::HB_UNICODE_GENERAL_CATEGORY_NON_SPACING_MARK,
          });
          Alternatives::from((flag & marks) == 0)
        }
      };

      match apply_initial {
        Alternatives::Any => {
          let glyph_start_3 = buffer.info.glyph_record_mut(start)?;
          let init_mask = indic_plan.mask_array.glyph_record(indic_feature::INIT)?;
          glyph_start_3.mask |= *init_mask;
        }
        Alternatives::None => {
          let Ok(()) =
            buffer.unsafe_to_break(Some(start.wrapping_sub(1)), Some(start.wrapping_add(1)));
        }
      }
    }
    Equality::Unequal => {}
  }

  Ok(())
}

fn initial_reph_length(
  plan: &ShapePlan,
  indic_plan: &IndicShapePlan,
  face: &Shaper,
  buffer: &mut hb_buffer_t,
  Range { start, end }: Range<u64>,
) -> Result<u64, crate::BufferLimit> {
  let leading = buffer.info.glyph_record(start)?;
  let mode = indic_plan.config.reph_mode;

  match mode {
    RephMode::LogRepha => {
      return match Equality::from(leading.shaper_category == ot_category_t::OT_Repha) {
        Equality::Equal => Ok(1),
        Equality::Unequal => Ok(0),
      };
    }
    RephMode::Implicit | RephMode::Explicit => {}
  }

  let mask = indic_plan.mask_array.glyph_record(indic_feature::RPHF)?;

  match Requirements::from(*mask != 0 && start.wrapping_add(3) <= end) {
    Requirements::Unmet => return Ok(0),
    Requirements::Met => {}
  }

  let third = buffer.info.glyph_record(start.wrapping_add(2))?;
  let Ok(joiner) = third.is_joiner();

  match Alternatives::from(
    (mode == RephMode::Implicit && matches!(joiner, JoinerClass::Joiner))
      || (mode == RephMode::Explicit && third.shaper_category != ot_category_t::OT_ZWJ),
  ) {
    Alternatives::Any => return Ok(0),
    Alternatives::None => {}
  }

  let second = buffer.info.glyph_record(start.wrapping_add(1))?;
  let Ok(first_id) = leading.as_glyph();
  let Ok(second_id) = second.as_glyph();
  let Ok(pair) = indic_plan
    .rphf
    .would_substitute(&plan.ot_map, face, &[first_id, second_id]);

  match pair {
    GlyphMatch::Matched => return Ok(2),
    GlyphMatch::Mismatched => {}
  }

  match mode {
    RephMode::Explicit => {
      let Ok(third_id) = third.as_glyph();
      let Ok(triple) =
        indic_plan
          .rphf
          .would_substitute(&plan.ot_map, face, &[first_id, second_id, third_id]);

      match triple {
        GlyphMatch::Matched => return Ok(2),
        GlyphMatch::Mismatched => {}
      }
    }
    RephMode::Implicit | RephMode::LogRepha => {}
  }

  Ok(0)
}

fn find_initial_base(
  buffer: &mut hb_buffer_t,
  Range { start, end }: Range<u64>,
  length: u64,
) -> Result<(u64, crate::explicit_answers::Presence), crate::BufferLimit> {
  let mut limit = start.wrapping_add(length);
  let mut base = end;

  match length {
    0 => {}
    _ => {
      base = start;
      let steps = limit..end;

      for _step in steps {
        let glyph = buffer.info.glyph_record(limit)?;
        let Ok(joiner) = glyph.is_joiner();

        match joiner {
          JoinerClass::Joiner => limit = limit.wrapping_add(1),
          JoinerClass::Other => break,
        }
      }
    }
  }

  let mut seen_below = false;

  for i in (limit.min(end.within_limits_subtract(1))..end).rev() {
    let glyph = buffer.info.glyph_record(i)?;
    let Ok(class) = glyph.is_consonant();

    match class {
      ConsonantClass::Consonant => {
        base = i;
        let position = glyph.shaper_auxiliary;

        match Requirements::from(
          position != ot_position_t::POS_BELOW_C
            && (position != ot_position_t::POS_POST_C || seen_below),
        ) {
          Requirements::Met => break,
          Requirements::Unmet => {}
        }

        seen_below |= position == ot_position_t::POS_BELOW_C;
      }
      ConsonantClass::Other => {
        match Requirements::from(start < i && glyph.shaper_category == ot_category_t::OT_ZWJ) {
          Requirements::Unmet => continue,
          Requirements::Met => {}
        }

        let prev = buffer.info.glyph_record(i.wrapping_sub(1))?;

        match Equality::from(prev.shaper_category == ot_category_t::OT_H) {
          Equality::Equal => break,
          Equality::Unequal => {}
        }
      }
    }
  }

  let reph = crate::explicit_answers::Presence::from(
    length != 0 && (base != start || limit.wrapping_sub(base) > 2),
  );

  Ok((base, reph))
}

fn move_old_halant(
  buffer: &mut hb_buffer_t,
  Range { start, end }: Range<u64>,
) -> Result<(), crate::BufferLimit> {
  let disallow_double_halants = buffer.script == Some(script::KANNADA);

  for i in start.wrapping_add(1)..end {
    let glyph_i_6 = buffer.info.glyph_record(i)?;

    match Equality::from(glyph_i_6.shaper_category == ot_category_t::OT_H) {
      Equality::Unequal => continue,
      Equality::Equal => {}
    }

    let mut j = end.wrapping_sub(1);

    'last_consonant: for _ in (::core::ops::Range { start: i, end: j }).rev() {
      let glyph_j = buffer.info.glyph_record(j)?;
      let Ok(is_consonant) = (*glyph_j).is_consonant();

      match Alternatives::from(
        matches!(is_consonant, ConsonantClass::Consonant)
          || (disallow_double_halants
            && ({
              let adjacent_6 = buffer.info.glyph_record(j)?;
              adjacent_6
            })
            .shaper_category
              == ot_category_t::OT_H),
      ) {
        Alternatives::Any => break 'last_consonant,
        Alternatives::None => {}
      }

      j = (::core::num::Wrapping(j) - ::core::num::Wrapping(1)).0;
    }

    let glyph_j_2 = buffer.info.glyph_record(j)?;

    match Requirements::from(glyph_j_2.shaper_category != ot_category_t::OT_H && j > i) {
      Requirements::Met => {
        let glyph_i_7 = buffer.info.glyph_record(i)?;
        let t = *glyph_i_7;

        for k in 0..j.wrapping_sub(i) {
          let glyph_4_source = buffer
            .info
            .glyph_record(k.wrapping_add(i).wrapping_add(1))?;
          let copied_glyph_4_source = *glyph_4_source;
          let glyph_4 = buffer.info.glyph_record_mut(k.wrapping_add(i))?;
          *glyph_4 = copied_glyph_4_source;
        }

        let glyph_j_3 = buffer.info.glyph_record_mut(j)?;
        *glyph_j_3 = t;
      }
      Requirements::Unmet => {}
    }

    break;
  }

  Ok(())
}

fn inherit_mark_positions(
  buffer: &mut hb_buffer_t,
  Range { start, end }: Range<u64>,
) -> Result<(), crate::BufferLimit> {
  let mut last_pos = ot_position_t::POS_START;

  for i in start..end {
    let inherits_position = ({
      let Ok(explicit_value) = rb_flag_unsafe({
        let glyph_i_8 = buffer.info.glyph_record(i)?;
        let Ok(migrated_value) =
          console_core_number_conversion::wrapped::<_, u32>(glyph_i_8.shaper_category);
        migrated_value
      });
      explicit_value
    }) & (({
      let Ok(explicit_value) = category_flag(ot_category_t::OT_ZWJ);
      explicit_value
    }) | ({
      let Ok(explicit_value) = category_flag(ot_category_t::OT_ZWNJ);
      explicit_value
    }) | ({
      let Ok(explicit_value) = category_flag(ot_category_t::OT_N);
      explicit_value
    }) | ({
      let Ok(explicit_value) = category_flag(ot_category_t::OT_RS);
      explicit_value
    }) | ({
      let Ok(explicit_value) = category_flag(ot_category_t::OT_CM);
      explicit_value
    }) | ({
      let Ok(explicit_value) = category_flag(ot_category_t::OT_H);
      explicit_value
    }))
      != 0;

    match Flag::from(inherits_position) {
      Flag::Set => {
        let glyph_i_9 = buffer.info.glyph_record_mut(i)?;
        glyph_i_9.shaper_auxiliary = last_pos;

        let glyph_i_10 = buffer.info.glyph_record(i)?;

        match Requirements::from(
          glyph_i_10.shaper_category == ot_category_t::OT_H
            && ({
              let adjacent_7 = buffer.info.glyph_record(i)?;
              adjacent_7
            })
            .shaper_auxiliary
              == ot_position_t::POS_PRE_M,
        ) {
          Requirements::Unmet => continue,
          Requirements::Met => {}
        }

        inherit_halant_position(buffer, start..i)?;

        continue;
      }
      Flag::Clear => {}
    }

    let glyph_i_12 = buffer.info.glyph_record(i)?;

    match Equality::from(glyph_i_12.shaper_auxiliary == ot_position_t::POS_SMVD) {
      Equality::Unequal => {
        let glyph_i_13 = buffer.info.glyph_record(i)?;

        match Requirements::from(
          glyph_i_13.shaper_category == ot_category_t::OT_MPst
            && i > start
            && ({
              let adjacent_8 = buffer.info.glyph_record(i.wrapping_sub(1))?;
              adjacent_8
            })
            .shaper_category
              == ot_category_t::OT_SM,
        ) {
          Requirements::Met => {
            let glyph_i_14 = buffer.info.glyph_record(i)?;
            let post_matra_position = glyph_i_14.shaper_auxiliary;
            let glyph_7 = buffer.info.glyph_record_mut(i.wrapping_sub(1))?;
            glyph_7.shaper_auxiliary = post_matra_position;
          }
          Requirements::Unmet => {}
        }

        let glyph_i_15 = buffer.info.glyph_record(i)?;
        last_pos = glyph_i_15.shaper_auxiliary;
      }
      Equality::Equal => {}
    }
  }

  Ok(())
}

fn position_consonant_marks(
  buffer: &mut hb_buffer_t,
  Range { start, end }: Range<u64>,
) -> Result<(), crate::BufferLimit> {
  let mut last = start;

  for i in start.wrapping_add(1)..end {
    let glyph_i_16 = buffer.info.glyph_record(i)?;
    let Ok(is_consonant) = (*glyph_i_16).is_consonant();

    match is_consonant {
      ConsonantClass::Consonant => {}
      ConsonantClass::Other => {
        match glyph_i_16.shaper_category {
          ot_category_t::OT_M | ot_category_t::OT_MPst => last = i,
          _ => {}
        }

        continue;
      }
    }

    for j in last.wrapping_add(1)..i {
      let glyph_j_4 = buffer.info.glyph_record(j)?;

      match LowerBound::from(glyph_j_4.shaper_auxiliary < ot_position_t::POS_SMVD) {
        LowerBound::Below => {
          let glyph_i_17 = buffer.info.glyph_record(i)?;
          let pos = glyph_i_17.shaper_auxiliary;
          let glyph_j_5 = buffer.info.glyph_record_mut(j)?;
          glyph_j_5.shaper_auxiliary = pos;
        }
        LowerBound::NotBelow => {}
      }
    }

    last = i;
  }

  Ok(())
}

fn merge_indic_permutations(
  buffer: &mut hb_buffer_t,
  Range { start, end }: Range<u64>,
  base: u64,
) -> Result<(), crate::BufferLimit> {
  for i in base..end {
    let glyph_i_22 = buffer.info.glyph_record(i)?;

    match Equality::from(glyph_i_22.layout.syllable == 255) {
      Equality::Equal => continue,
      Equality::Unequal => {}
    }

    let mut min = i;
    let mut max = i;
    let mut j = start.wrapping_add({
      let glyph_i_23 = buffer.info.glyph_record(i)?;
      let Ok(migrated_value) =
        console_core_number_conversion::wrapped::<_, u64>(glyph_i_23.layout.syllable);
      migrated_value
    });

    'permutation: for _visit in start..end {
      match j.cmp(&i) {
        core::cmp::Ordering::Equal => break 'permutation,
        core::cmp::Ordering::Less | core::cmp::Ordering::Greater => {}
      }

      match Flag::from((start..end).contains(&j)) {
        Flag::Set => {}
        Flag::Clear => {
          return Err(crate::BufferLimit::GlyphIndex);
        }
      }

      min = cmp::min(min, j);
      max = cmp::max(max, j);
      let next = start.wrapping_add({
        let glyph_j_7 = buffer.info.glyph_record(j)?;
        let Ok(migrated_value) =
          console_core_number_conversion::wrapped::<_, u64>(glyph_j_7.layout.syllable);
        migrated_value
      });
      let glyph_j_8 = buffer.info.glyph_record_mut(j)?;
      glyph_j_8.layout.syllable = 255;
      j = next;
    }

    match j.cmp(&i) {
      core::cmp::Ordering::Equal => {}
      core::cmp::Ordering::Less | core::cmp::Ordering::Greater => {
        return Err(crate::BufferLimit::GlyphIndex);
      }
    }

    let Ok(()) = buffer.merge_clusters(cmp::max(base, min)..max.wrapping_add(1));
  }

  Ok(())
}

fn reverse_left_matras(
  buffer: &mut hb_buffer_t,
  Range { start, end }: Range<u64>,
) -> Result<(), crate::BufferLimit> {
  let Ok(()) = buffer.reverse_range(start..end.wrapping_add(1));

  let mut i = start;

  for j in start..=end {
    match Equality::from(
      (({
        let Ok(explicit_value) = rb_flag_unsafe({
          let glyph_j_6 = buffer.info.glyph_record(j)?;
          let Ok(migrated_value) =
            console_core_number_conversion::wrapped::<_, u32>(glyph_j_6.shaper_category);
          migrated_value
        });
        explicit_value
      }) & (({
        let Ok(ot_category_t_u32_3) =
          console_core_number_conversion::wrapped::<_, u32>(ot_category_t::OT_M);
        let Ok(explicit_value) = rb_flag(ot_category_t_u32_3);
        explicit_value
      }) | ({
        let Ok(ot_category_t_u32_4) =
          console_core_number_conversion::wrapped::<_, u32>(ot_category_t::OT_MPst);
        let Ok(explicit_value) = rb_flag(ot_category_t_u32_4);
        explicit_value
      })))
        == 0,
    ) {
      Equality::Unequal => {
        let Ok(()) = buffer.reverse_range(i..j.wrapping_add(1));
        i = j.wrapping_add(1);
      }
      Equality::Equal => {}
    }
  }

  Ok(())
}

fn sort_indic_syllable(
  indic_plan: &IndicShapePlan,
  buffer: &mut hb_buffer_t,
  Range { start, end }: Range<u64>,
) -> Result<u64, crate::BufferLimit> {
  let glyph_start_3 = buffer.info.glyph_record(start)?;
  let syllable = glyph_start_3.layout.syllable;

  for i in start..end {
    let glyph_i_19 = buffer.info.glyph_record_mut(i)?;
    glyph_i_19.layout.syllable = {
      let Ok(migrated_value) =
        console_core_number_conversion::wrapped::<_, u8>(i.wrapping_sub(start));
      migrated_value
    };
  }

  let Ok(indices) = console_core_number_conversion::indices(start..end);
  let glyphs = buffer
    .info
    .get_mut(indices)
    .ok_or(crate::BufferLimit::GlyphIndex)?;
  (*glyphs).sort_by_key(|a| a.shaper_auxiliary);

  let mut first_left_mantra = end;
  let mut last_left_mantra = end;
  let mut base = end;

  for i in start..end {
    let info = buffer.info.glyph_record(i)?;

    match info.shaper_auxiliary {
      ot_position_t::POS_BASE_C => {
        base = i;
        break;
      }
      ot_position_t::POS_PRE_M => {
        match Equality::from(first_left_mantra == end) {
          Equality::Equal => first_left_mantra = i,
          Equality::Unequal => {}
        }

        last_left_mantra = i;
      }
      _ => {}
    }
  }

  match ::core::cmp::Ord::cmp(
    &::core::convert::identity(first_left_mantra),
    &::core::convert::identity(last_left_mantra),
  ) {
    ::core::cmp::Ordering::Less => {
      reverse_left_matras(buffer, first_left_mantra..last_left_mantra)?;
    }
    ::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater => {}
  }

  match Alternatives::from(indic_plan.is_old_spec || end.wrapping_sub(start) > 127) {
    Alternatives::Any => {
      let Ok(()) = buffer.merge_clusters(base..end);
    }
    Alternatives::None => {
      merge_indic_permutations(buffer, start..end, base)?;
    }
  }

  let Ok(end_range) = console_core_number_conversion::indices(start..end);

  let glyphs_2 = buffer
    .info
    .get_mut(end_range)
    .ok_or(crate::BufferLimit::GlyphIndex)?;

  for info in glyphs_2 {
    info.layout.syllable = syllable;
  }

  Ok(base)
}

fn assign_indic_masks(
  indic_plan: &IndicShapePlan,
  buffer: &mut hb_buffer_t,
  Range { start, end }: Range<u64>,
  base: u64,
) -> Result<(), crate::BufferLimit> {
  let Ok(indices) = console_core_number_conversion::indices(start..end);

  let glyphs_3 = buffer
    .info
    .get_mut(indices)
    .ok_or(crate::BufferLimit::GlyphIndex)?;

  for info in glyphs_3 {
    match Equality::from(info.shaper_auxiliary == ot_position_t::POS_RA_TO_BECOME_REPH) {
      Equality::Unequal => break,
      Equality::Equal => {}
    }

    let glyph_8 = indic_plan.mask_array.glyph_record(indic_feature::RPHF)?;
    info.mask |= *glyph_8;
  }

  let Ok(half) = console_core_number_conversion::index(indic_feature::HALF);
  let glyph_9 = indic_plan
    .mask_array
    .get(half)
    .ok_or(crate::BufferLimit::GlyphIndex)?;
  let mut mask = *glyph_9;

  match Requirements::from(
    !indic_plan.is_old_spec && indic_plan.config.blwf_mode == BlwfMode::PreAndPost,
  ) {
    Requirements::Met => {
      let glyph_10 = indic_plan.mask_array.glyph_record(indic_feature::BLWF)?;
      mask |= *glyph_10;
    }
    Requirements::Unmet => {}
  }

  let Ok(base_range) = console_core_number_conversion::indices(start..base);

  let glyphs_4 = buffer
    .info
    .get_mut(base_range)
    .ok_or(crate::BufferLimit::GlyphIndex)?;

  for info in glyphs_4 {
    info.mask |= mask;
  }

  mask = 0;

  match LowerBound::from(base < end) {
    LowerBound::Below => {
      let glyph_base_2 = buffer.info.glyph_record_mut(base)?;
      glyph_base_2.mask |= mask;
    }
    LowerBound::NotBelow => {}
  }

  let Ok(blwf) = console_core_number_conversion::index(indic_feature::BLWF);
  let glyph_11 = indic_plan
    .mask_array
    .get(blwf)
    .ok_or(crate::BufferLimit::GlyphIndex)?;
  let abvf_mask = indic_plan.mask_array.glyph_record(indic_feature::ABVF)?;
  let pstf_mask = indic_plan.mask_array.glyph_record(indic_feature::PSTF)?;
  mask = *glyph_11 | *abvf_mask | *pstf_mask;

  for i in base.wrapping_add(1)..end {
    let glyph_i_24 = buffer.info.glyph_record_mut(i)?;
    glyph_i_24.mask |= mask;
  }

  Ok(())
}

fn disable_half_forms(
  indic_plan: &IndicShapePlan,
  buffer: &mut hb_buffer_t,
  Range { start, end }: Range<u64>,
) -> Result<(), crate::BufferLimit> {
  for i in start.wrapping_add(1)..end {
    let glyph = buffer.info.glyph_record(i)?;

    match Equality::from(glyph.shaper_category == ot_category_t::OT_ZWNJ) {
      Equality::Unequal => continue,
      Equality::Equal => {}
    }

    let half_mask = indic_plan.mask_array.glyph_record(indic_feature::HALF)?;

    'preceding: for j in (start..i).rev() {
      let info = buffer.info.glyph_record_mut(j)?;
      info.mask &= !*half_mask;
      let Ok(class) = info.is_consonant();

      match class {
        ConsonantClass::Consonant => break 'preceding,
        ConsonantClass::Other => {}
      }
    }
  }

  Ok(())
}

fn pref_base(
  indic_plan: &IndicShapePlan,
  buffer: &mut hb_buffer_t,
  Range { start, end }: Range<u64>,
) -> Result<Option<u64>, crate::BufferLimit> {
  let mask = indic_plan.mask_array.glyph_record(indic_feature::PREF)?;

  for i in start.wrapping_add(1)..end {
    let info = buffer.info.glyph_record(i)?;

    match Equality::from(info.mask & *mask == 0) {
      Equality::Equal => continue,
      Equality::Unequal => {}
    }

    let Ok(substituted) = info.substituted();
    let Ok(ligature) = info.ligated_and_didnt_multiply();

    match (substituted, ligature) {
      (crate::explicit_answers::Substitution::Substituted, LigatureKind::Single) => break,
      _ => {}
    }

    'over_j_2_: for j in i..end {
      let glyph = buffer.info.glyph_record_mut(j)?;
      let Ok(class) = glyph.is_halant();

      match class {
        HalantClass::Halant => continue 'over_j_2_,
        HalantClass::Other => {}
      }

      glyph.shaper_auxiliary = ot_position_t::POS_BASE_C;
      return Ok(Some(j));
    }

    return Ok(Some(end));
  }

  Ok(None)
}

fn malayalam_base(
  buffer: &mut hb_buffer_t,
  Range { start, end }: Range<u64>,
) -> Result<u64, crate::BufferLimit> {
  let mut base = start;
  let mut cursor = start.wrapping_add(1);
  let steps = cursor..end;

  for _step in steps {
    let halant = skip_indic_joiners(buffer, cursor..end)?;

    match LowerBound::from(halant < end) {
      LowerBound::NotBelow => break,
      LowerBound::Below => {}
    }

    let info = buffer.info.glyph_record(halant)?;
    let Ok(class) = info.is_halant();

    match class {
      HalantClass::Other => break,
      HalantClass::Halant => {}
    }

    let i = skip_indic_joiners(buffer, halant.wrapping_add(1)..end)?;

    match LowerBound::from(i < end) {
      LowerBound::NotBelow => break,
      LowerBound::Below => {}
    }

    let candidate = buffer.info.glyph_record_mut(i)?;
    let Ok(consonant) = candidate.is_consonant();

    match Requirements::from(
      matches!(consonant, ConsonantClass::Consonant)
        && candidate.shaper_auxiliary == ot_position_t::POS_BELOW_C,
    ) {
      Requirements::Met => {
        base = i;
        candidate.shaper_auxiliary = ot_position_t::POS_BASE_C;
      }
      Requirements::Unmet => {}
    }

    cursor = i.wrapping_add(1);
  }

  Ok(base)
}

fn preceding_matra_or_halant(
  buffer: &hb_buffer_t,
  span: Range<u64>,
) -> Result<Option<u64>, crate::BufferLimit> {
  let Ok(m) = category_flag(ot_category_t::OT_M);
  let Ok(post) = category_flag(ot_category_t::OT_MPst);
  let Ok(halant) = category_flag(ot_category_t::OT_H);

  for i in span.rev() {
    let glyph = buffer.info.glyph_record(i)?;
    let Ok(member) = glyph.is_one_of(m | post | halant);

    match member {
      Membership::Included => return Ok(Some(i)),
      Membership::Excluded => {}
    }
  }

  Ok(None)
}

fn pre_base_matra_position(
  buffer: &mut hb_buffer_t,
  Range { start, end }: Range<u64>,
  base: u64,
) -> Result<u64, crate::BufferLimit> {
  let mut new_pos = match Equality::from(base == end) {
    Equality::Equal => base.wrapping_sub(2),
    Equality::Unequal => base.wrapping_sub(1),
  };

  match buffer.script {
    Some(script::MALAYALAM | script::TAMIL) => return Ok(new_pos),
    Some(_) | None => {}
  }

  for _step in start..=end {
    let checked_value =
      preceding_matra_or_halant(buffer, start.wrapping_add(1)..new_pos.wrapping_add(1))?;
    new_pos = match checked_value {
      Some(position) => position,
      None => start,
    };
    let info = buffer.info.glyph_record(new_pos)?;
    let Ok(halant) = info.is_halant();

    match Requirements::from(
      matches!(halant, HalantClass::Halant) && info.shaper_auxiliary != ot_position_t::POS_PRE_M,
    ) {
      Requirements::Unmet => return Ok(start),
      Requirements::Met => {}
    }

    match Requirements::from(new_pos.wrapping_add(1) < end && new_pos > start) {
      Requirements::Unmet => break,
      Requirements::Met => {}
    }

    let next = buffer.info.glyph_record(new_pos.wrapping_add(1))?;

    match Equality::from(next.shaper_category == ot_category_t::OT_ZWJ) {
      Equality::Unequal => break,
      Equality::Equal => new_pos = new_pos.wrapping_sub(1),
    }
  }

  Ok(new_pos)
}

fn move_pre_base_matras(
  buffer: &mut hb_buffer_t,
  Range { start, end }: Range<u64>,
  base: u64,
) -> Result<u64, crate::BufferLimit> {
  let mut base_2 = base;
  let mut new_pos = pre_base_matra_position(buffer, start..end, base_2)?;

  match Requirements::from(
    start < new_pos
      && ({
        let adjacent_13 = buffer.info.glyph_record(new_pos)?;
        adjacent_13
      })
      .shaper_auxiliary
        != ot_position_t::POS_PRE_M,
  ) {
    Requirements::Met => {
      for i in (start.wrapping_add(1)..=new_pos).rev() {
        let glyph_3 = buffer.info.glyph_record(u64::wrapping_sub(i, 1))?;

        match Equality::from(glyph_3.shaper_auxiliary == ot_position_t::POS_PRE_M) {
          Equality::Unequal => continue,
          Equality::Equal => {}
        }

        let old_pos = u64::wrapping_sub(i, 1);

        match Requirements::from((old_pos) < base_2 && base_2 <= new_pos) {
          Requirements::Met => {
            base_2 = base_2.wrapping_sub(1);
          }
          Requirements::Unmet => {}
        }

        let glyph_old_pos = buffer.info.glyph_record(old_pos)?;
        let tmp = *glyph_old_pos;

        for i_2 in 0..new_pos.wrapping_sub(old_pos) {
          let glyph_4_source = buffer
            .info
            .glyph_record(i_2.wrapping_add(old_pos).wrapping_add(1))?;
          let copied_glyph_4_source = *glyph_4_source;
          let glyph_4 = buffer.info.glyph_record_mut(i_2.wrapping_add(old_pos))?;
          *glyph_4 = copied_glyph_4_source;
        }

        let glyph_new_pos_2 = buffer.info.glyph_record_mut(new_pos)?;
        *glyph_new_pos_2 = tmp;

        let Ok(()) = buffer.merge_clusters(new_pos..cmp::min(end, base_2.wrapping_add(1)));

        new_pos = new_pos.wrapping_sub(1);
      }
    }
    Requirements::Unmet => {
      for i in start..base_2 {
        let glyph_i_3 = buffer.info.glyph_record(i)?;

        match Equality::from(glyph_i_3.shaper_auxiliary == ot_position_t::POS_PRE_M) {
          Equality::Equal => {
            let Ok(()) = buffer.merge_clusters(i..cmp::min(end, base_2.wrapping_add(1)));
            break;
          }
          Equality::Unequal => {}
        }
      }
    }
  }

  Ok(base_2)
}

fn reph_destination(
  indic_plan: &IndicShapePlan,
  buffer: &mut hb_buffer_t,
  Range { start, end }: Range<u64>,
  base: u64,
) -> Result<u64, crate::BufferLimit> {
  for i in start.wrapping_add(1)..base {
    let info = buffer.info.glyph_record(i)?;
    let Ok(class) = info.is_halant();

    match class {
      HalantClass::Other => continue,
      HalantClass::Halant => {}
    }

    let next = i.wrapping_add(1);

    match LowerBound::from(next < base) {
      LowerBound::NotBelow => return Ok(i),
      LowerBound::Below => {}
    }

    let following = buffer.info.glyph_record(next)?;
    let Ok(joiner) = following.is_joiner();
    return match joiner {
      JoinerClass::Joiner => Ok(next),
      JoinerClass::Other => Ok(i),
    };
  }

  let reph_pos = indic_plan.config.reph_pos;

  match Requirements::from(
    base < end && matches!(reph_pos, RephPosition::AfterMain | RephPosition::AfterSub),
  ) {
    Requirements::Met => {
      let mut pos = base;

      for i in base.wrapping_add(1)..end {
        let info = buffer.info.glyph_record(i)?;
        let value = info.shaper_auxiliary;

        match Alternatives::from(
          (reph_pos == RephPosition::AfterMain && value > ot_position_t::POS_AFTER_MAIN)
            || (reph_pos == RephPosition::AfterSub
              && matches!(
                value,
                ot_position_t::POS_POST_C
                  | ot_position_t::POS_AFTER_POST
                  | ot_position_t::POS_SMVD
              )),
        ) {
          Alternatives::Any => break,
          Alternatives::None => pos = i,
        }
      }

      return Ok(pos);
    }
    Requirements::Unmet => {}
  }

  let mut new_reph_pos = end.wrapping_sub(1);

  let new_reph_pos_steps_2 = start..new_reph_pos;

  for _new_reph_pos_step in new_reph_pos_steps_2 {
    let glyph_new_reph_pos = buffer.info.glyph_record(new_reph_pos)?;

    match Requirements::from(glyph_new_reph_pos.shaper_auxiliary == ot_position_t::POS_SMVD) {
      Requirements::Met => {}
      Requirements::Unmet => break,
    }

    new_reph_pos = u64::wrapping_sub(new_reph_pos, 1);
  }

  let glyph_new_reph_pos_2 = buffer.info.glyph_record(new_reph_pos)?;
  let Ok(is_halant) = (*glyph_new_reph_pos_2).is_halant();

  match is_halant {
    HalantClass::Halant => {
      let Ok(indices) =
        console_core_number_conversion::indices(base.wrapping_add(1)..new_reph_pos);

      let glyphs_2 = buffer
        .info
        .get(indices)
        .ok_or(crate::BufferLimit::GlyphIndex)?;

      for info in glyphs_2 {
        match info.shaper_category {
          ot_category_t::OT_M | ot_category_t::OT_MPst => {
            new_reph_pos = new_reph_pos.wrapping_sub(1)
          }
          _ => {}
        }
      }
    }
    HalantClass::Other => {}
  }

  Ok(new_reph_pos)
}

fn pref_destination(
  buffer: &mut hb_buffer_t,
  Range { start, end }: Range<u64>,
  base: u64,
) -> Result<u64, crate::BufferLimit> {
  let mut new_pos = base;

  match Requirements::from(
    buffer.script != Some(script::MALAYALAM) && buffer.script != Some(script::TAMIL),
  ) {
    Requirements::Met => {
      let checked_value = preceding_matra_or_halant(buffer, start..new_pos)?;
      new_pos = match checked_value {
        Some(pos) => pos.wrapping_add(1),
        None => start,
      };
    }
    Requirements::Unmet => {}
  }

  match Requirements::from(new_pos > start && new_pos < end) {
    Requirements::Met => {
      let prior = buffer.info.glyph_record(new_pos.wrapping_sub(1))?;
      let current = buffer.info.glyph_record(new_pos)?;
      let Ok(halant) = prior.is_halant();
      let Ok(joiner) = current.is_joiner();

      match (halant, joiner) {
        (HalantClass::Halant, JoinerClass::Joiner) => new_pos = new_pos.wrapping_add(1),
        _ => {}
      }
    }
    Requirements::Unmet => {}
  }

  Ok(new_pos)
}

fn move_pref_glyph(
  indic_plan: &IndicShapePlan,
  buffer: &mut hb_buffer_t,
  Range { start, end }: Range<u64>,
  base: u64,
) -> Result<(), crate::BufferLimit> {
  for i in base.wrapping_add(1)..end {
    let glyph_i_4 = buffer.info.glyph_record(i)?;
    let pref_mask_4 = indic_plan.mask_array.glyph_record(indic_feature::PREF)?;

    match Equality::from(glyph_i_4.mask & *pref_mask_4 == 0) {
      Equality::Equal => continue,
      Equality::Unequal => {}
    }

    let Ok(kind) = glyph_i_4.ligated_and_didnt_multiply();

    match kind {
      LigatureKind::Other => break,
      LigatureKind::Single => {}
    }

    let new_pos = pref_destination(buffer, start..end, base)?;
    let old_pos = i;

    let Ok(()) = buffer.merge_clusters(new_pos..old_pos.wrapping_add(1));
    let glyph_old_pos_2 = buffer.info.glyph_record(old_pos)?;
    let tmp = *glyph_old_pos_2;

    for i_3 in (0..old_pos.wrapping_sub(new_pos)).rev() {
      let glyph_8_source = buffer
        .info
        .glyph_record((::core::num::Wrapping(i_3) + ::core::num::Wrapping(new_pos)).0)?;
      let copied_glyph_8_source = *glyph_8_source;
      let glyph_8 = buffer
        .info
        .font_record_mut(
          (::core::num::Wrapping(i_3) + ::core::num::Wrapping(new_pos))
            .0
            .wrapping_add(1),
        )
        .map_err(|_bounds| crate::BufferLimit::GlyphIndex)?;
      *glyph_8 = copied_glyph_8_source;
    }

    let glyph_new_pos_3 = buffer.info.glyph_record_mut(new_pos)?;
    *glyph_new_pos_3 = tmp;
    break;
  }

  Ok(())
}

fn mark_pref_sequence(
  plan: &ShapePlan,
  indic_plan: &IndicShapePlan,
  face: &Shaper,
  buffer: &mut hb_buffer_t,
  Range { start, end }: Range<u64>,
) -> Result<(), crate::BufferLimit> {
  let pref_len = 2;

  let Ok(pref) = console_core_number_conversion::index(indic_feature::PREF);

  let glyph_13 = indic_plan
    .mask_array
    .get(pref)
    .ok_or(crate::BufferLimit::GlyphIndex)?;

  match Requirements::from(*glyph_13 != 0 && start.wrapping_add(pref_len) < end) {
    Requirements::Met => {
      for i in start.wrapping_add(1)..end.wrapping_sub(pref_len).wrapping_add(1) {
        let glyphs = &[
          ({
            let glyph_14 = buffer.info.glyph_record(i.wrapping_add(0))?;
            let Ok(explicit_value) = (*glyph_14).as_glyph();
            explicit_value
          }),
          ({
            let glyph_15 = buffer.info.glyph_record(i.wrapping_add(1))?;
            let Ok(explicit_value) = (*glyph_15).as_glyph();
            explicit_value
          }),
        ];

        let Ok(would_substitute) = indic_plan.pref.would_substitute(&plan.ot_map, face, glyphs);

        match would_substitute {
          GlyphMatch::Matched => {
            let glyph_16 = buffer.info.glyph_record_mut(i.wrapping_add(0))?;
            let pref_mask = indic_plan.mask_array.glyph_record(indic_feature::PREF)?;
            glyph_16.mask |= *pref_mask;
            let glyph_17 = buffer.info.glyph_record_mut(i.wrapping_add(1))?;
            let pref_mask_2 = indic_plan.mask_array.glyph_record(indic_feature::PREF)?;
            glyph_17.mask |= *pref_mask_2;
            break;
          }
          GlyphMatch::Mismatched => {}
        }
      }
    }
    Requirements::Unmet => {}
  }

  Ok(())
}

fn mark_devanagari_below_forms(
  indic_plan: &IndicShapePlan,
  buffer: &mut hb_buffer_t,
  Range { start, end }: Range<u64>,
) -> Result<(), crate::BufferLimit> {
  match Requirements::from(indic_plan.is_old_spec && buffer.script == Some(script::DEVANAGARI)) {
    Requirements::Met => {
      for i in start..end.within_limits_subtract(1) {
        let glyph_i_25 = buffer.info.glyph_record(i)?;

        match Requirements::from(
          glyph_i_25.shaper_category == ot_category_t::OT_Ra
            && ({
              let adjacent_9 = buffer.info.glyph_record(i.wrapping_add(1))?;
              adjacent_9
            })
            .shaper_category
              == ot_category_t::OT_H
            && (i.wrapping_add(2) == end
              || ({
                let adjacent_10 = buffer.info.glyph_record(i.wrapping_add(2))?;
                adjacent_10
              })
              .shaper_category
                != ot_category_t::OT_ZWJ),
        ) {
          Requirements::Met => {
            let glyph_i_26 = buffer.info.glyph_record_mut(i)?;
            let blwf_mask = indic_plan.mask_array.glyph_record(indic_feature::BLWF)?;
            glyph_i_26.mask |= *blwf_mask;
            let glyph_12 = buffer.info.glyph_record_mut(i.wrapping_add(1))?;
            let blwf_mask_2 = indic_plan.mask_array.glyph_record(indic_feature::BLWF)?;
            glyph_12.mask |= *blwf_mask_2;
          }
          Requirements::Unmet => {}
        }
      }
    }
    Requirements::Unmet => {}
  }

  Ok(())
}

fn base_after_substitution(
  indic_plan: &IndicShapePlan,
  buffer: &mut hb_buffer_t,
  Range { start, end }: Range<u64>,
) -> Result<(u64, bool), crate::BufferLimit> {
  let Ok(pref) = console_core_number_conversion::index(indic_feature::PREF);
  let glyph = indic_plan
    .mask_array
    .get(pref)
    .ok_or(crate::BufferLimit::GlyphIndex)?;
  let mut try_pref = *glyph != 0;

  let mut base = start;

  for i in start..end {
    let info = buffer.info.glyph_record(i)?;

    match LowerBound::from(info.shaper_auxiliary < ot_position_t::POS_BASE_C) {
      LowerBound::Below => {
        base = i.wrapping_add(1);
        continue;
      }
      LowerBound::NotBelow => {}
    }

    match Requirements::from(try_pref && base.wrapping_add(1) < end) {
      Requirements::Met => {
        let replacement = pref_base(indic_plan, buffer, base..end)?;

        match replacement {
          Some(position) => {
            base = position;
            try_pref = false;
          }
          None => {}
        }
      }
      Requirements::Unmet => {}
    }

    match Equality::from(buffer.script == Some(script::MALAYALAM)) {
      Equality::Equal => {
        let position = malayalam_base(buffer, base..end)?;
        base = position;
      }
      Equality::Unequal => {}
    }

    match LowerBound::from(start < base) {
      LowerBound::Below => {
        let current = buffer.info.glyph_record(base)?;

        match LowerBound::from(ot_position_t::POS_BASE_C < current.shaper_auxiliary) {
          LowerBound::Below => base = base.wrapping_sub(1),
          LowerBound::NotBelow => {}
        }
      }
      LowerBound::NotBelow => {}
    }

    break;
  }

  Ok((base, try_pref))
}

fn move_reph(
  indic_plan: &IndicShapePlan,
  buffer: &mut hb_buffer_t,
  Range { start, end }: Range<u64>,
  mut base: u64,
) -> Result<u64, crate::BufferLimit> {
  match Requirements::from(
    start.wrapping_add(1) < end
      && ({
        let adjacent_14 = buffer.info.glyph_record(start)?;
        adjacent_14
      })
      .shaper_auxiliary
        == ot_position_t::POS_RA_TO_BECOME_REPH
      && (({
        let adjacent_15 = buffer.info.glyph_record(start)?;
        adjacent_15
      })
      .shaper_category
        == ot_category_t::OT_Repha)
        ^ matches!(
          {
            let Ok(explicit_value) =
              match buffer
                .info
                .get(match console_core_number_conversion::index(start) {
                  Ok(range) => range,
                }) {
                Some(part) => part,
                None => return Err(crate::BufferLimit::GlyphIndex),
              }
              .ligated_and_didnt_multiply();
            explicit_value
          },
          LigatureKind::Single
        ),
  ) {
    Requirements::Met => {
      let new_reph_pos = reph_destination(indic_plan, buffer, start..end, base)?;

      let Ok(()) = buffer.merge_clusters(start..u64::wrapping_add(new_reph_pos, 1));

      let glyph_start = buffer.info.glyph_record(start)?;
      let reph = *glyph_start;

      for i in 0..(::core::num::Wrapping(new_reph_pos) - ::core::num::Wrapping(start)).0 {
        let glyph_7_source = buffer
          .info
          .glyph_record(i.wrapping_add(start).wrapping_add(1))?;
        let copied_glyph_7_source = *glyph_7_source;
        let glyph_7 = buffer.info.glyph_record_mut(i.wrapping_add(start))?;
        *glyph_7 = copied_glyph_7_source;
      }

      let glyph_new_reph_pos_3 = buffer.info.glyph_record_mut(new_reph_pos)?;
      *glyph_new_reph_pos_3 = reph;

      match Requirements::from(start < base && base <= new_reph_pos) {
        Requirements::Met => {
          base = base.wrapping_sub(1);
        }
        Requirements::Unmet => {}
      }
    }
    Requirements::Unmet => {}
  }

  Ok(base)
}

fn inherit_halant_position(
  buffer: &mut hb_buffer_t,
  Range { start, end }: Range<u64>,
) -> Result<(), crate::BufferLimit> {
  for j in (start.wrapping_add(1)..=end).rev() {
    let glyph_5 = buffer.info.glyph_record(u64::wrapping_sub(j, 1))?;

    match Equality::from(glyph_5.shaper_auxiliary == ot_position_t::POS_PRE_M) {
      Equality::Equal => continue,
      Equality::Unequal => {}
    }

    let glyph_6 = buffer.info.glyph_record(u64::wrapping_sub(j, 1))?;
    let pos = glyph_6.shaper_auxiliary;
    let glyph_i_11 = buffer.info.glyph_record_mut(end)?;
    glyph_i_11.shaper_auxiliary = pos;
    break;
  }

  Ok(())
}

fn skip_indic_joiners(
  buffer: &hb_buffer_t,
  range: Range<u64>,
) -> Result<u64, crate::BufferLimit> {
  let end = range.end;

  for i in range {
    let info = buffer.info.glyph_record(i)?;
    let Ok(class) = info.is_joiner();

    match class {
      JoinerClass::Joiner => {}
      JoinerClass::Other => return Ok(i),
    }
  }

  Ok(end)
}

fn reorder_kannada_prefix(
  buffer: &mut hb_buffer_t,
  start: u64,
) -> Result<(), crate::BufferLimit> {
  let Ok(at) = console_core_number_conversion::index(start);
  let (first, second, third) = match buffer.info.get(at..) {
    Some([first, second, third, ..]) => (first, second, third),
    Some(_) | None => return Err(crate::BufferLimit::GlyphIndex),
  };
  let Ok(ra) = category_flag(ot_category_t::OT_Ra);
  let Ok(halant) = category_flag(ot_category_t::OT_H);
  let Ok(joiner) = category_flag(ot_category_t::OT_ZWJ);
  let Ok(initial) = first.is_one_of(ra);
  let Ok(middle) = second.is_one_of(halant);
  let Ok(last) = third.is_one_of(joiner);

  match (initial, middle, last) {
    (Membership::Included, Membership::Included, Membership::Included) => {
      let Ok(()) = buffer.merge_clusters(start.wrapping_add(1)..start.wrapping_add(3));

      match buffer.info.get_mut(at..) {
        Some([_, second_2, third_2, ..]) => core::mem::swap(second_2, third_2),
        Some(_) | None => return Err(crate::BufferLimit::GlyphIndex),
      }
    }
    _ => {}
  }

  Ok(())
}
