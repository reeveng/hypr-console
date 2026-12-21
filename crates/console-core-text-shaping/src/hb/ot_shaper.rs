use super::buffer::*;
use super::common::TagExt;
use super::font_funcs::FontFuncsDispatch;
use super::ot_shape::*;
use super::ot_shape_normalize::*;
use super::ot_shape_plan::ShapePlan;
use super::unicode::Codepoint;
use super::{Direction, Script, Tag, script};
use crate::explicit_answers::Alternatives;
use alloc::boxed::Box;
use core::any::Any;

impl GlyphInfo {
  pub(crate) const OT_SHAPER_VAR_U8_CATEGORY_VAR: super::buffer::GlyphStorage =
    super::buffer::GlyphStorage(0b0100_0000);
  pub(crate) const OT_SHAPER_VAR_U8_AUXILIARY_VAR: super::buffer::GlyphStorage =
    super::buffer::GlyphStorage(0b1000_0000);
}

pub const MAX_COMBINING_MARKS: u64 = 32;

pub type hb_ot_shape_zero_width_marks_type_t = u32;
pub const HB_OT_SHAPE_ZERO_WIDTH_MARKS_NONE: u32 = 0;
pub const HB_OT_SHAPE_ZERO_WIDTH_MARKS_BY_GDEF_EARLY: u32 = 1;
pub const HB_OT_SHAPE_ZERO_WIDTH_MARKS_BY_GDEF_LATE: u32 = 2;

pub type DecomposeFn =
  fn(&hb_ot_shape_normalize_context_t, Codepoint) -> Option<(Codepoint, Codepoint)>;
pub type ComposeFn =
  fn(&hb_ot_shape_normalize_context_t, crate::arguments::Composition) -> Option<Codepoint>;

pub const DEFAULT_SHAPER: hb_ot_shaper_t = hb_ot_shaper_t {
  collect_features: None,
  override_features: None,
  create_data: None,
  preprocess_text: None,
  postprocess_glyphs: None,
  normalization_preference: HB_OT_SHAPE_NORMALIZATION_MODE_AUTO,
  decompose: None,
  compose: None,
  setup_masks: None,
  gpos_tag: None,
  reorder_marks: None,
  zero_width_marks: HB_OT_SHAPE_ZERO_WIDTH_MARKS_BY_GDEF_LATE,
  fallback_position: true,
};

type CreateData = fn(&ShapePlan) -> Box<dyn Any + Send + Sync>;

#[cfg_attr(
  dylint_lib = "explicit048_no_unreal_state",
  expect(
    explicit048_no_unreal_state,
    reason = "Script shapers independently select their callbacks, positioning tag and fallback positioning policy"
  )
)]
pub struct hb_ot_shaper_t {
  #[doc = " Called during `shape_plan()`."]
  #[doc = " Shapers should use plan.map to add their features and callbacks."]
  pub collect_features: Option<fn(&mut hb_ot_shape_planner_t)>,

  #[doc = " Called during `shape_plan()`."]
  #[doc = " Shapers should use plan.map to override features and add callbacks after"]
  #[doc = " common features are added."]
  pub override_features: Option<fn(&mut hb_ot_shape_planner_t)>,

  #[doc = " Called at the end of `shape_plan()`."]
  #[doc = " Whatever shapers return will be accessible through `plan.data()` later."]
  pub create_data: Option<CreateData>,

  #[doc = " Called during `shape()`."]
  #[doc = " Shapers can use to modify text before shaping starts."]
  pub preprocess_text: Option<fn(&ShapePlan, &mut FontFuncsDispatch, &mut hb_buffer_t)>,

  #[doc = " Called during `shape()`."]
  #[doc = " Shapers can use to modify text before shaping starts."]
  pub postprocess_glyphs: Option<fn(&ShapePlan, &mut FontFuncsDispatch, &mut hb_buffer_t)>,

  #[doc = " How to normalize."]
  pub normalization_preference: hb_ot_shape_normalization_mode_t,

  #[doc = " Called during `shape()`'s normalization."]
  pub decompose: Option<DecomposeFn>,

  #[doc = " Called during `shape()`'s normalization."]
  pub compose: Option<ComposeFn>,

  #[doc = " Called during `shape()`."]
  #[doc = " Shapers should use map to get feature masks and set on buffer."]
  #[doc = " Shapers may NOT modify characters."]
  pub setup_masks: Option<fn(&ShapePlan, &mut FontFuncsDispatch, &mut hb_buffer_t)>,

  #[doc = " If not `None`, then must match found GPOS script tag for"]
  #[doc = " GPOS to be applied.  Otherwise, fallback positioning will be used."]
  pub gpos_tag: Option<Tag>,

  #[doc = " Called during `shape()`."]
  #[doc = " Shapers can use to modify ordering of combining marks."]
  pub reorder_marks: Option<fn(&ShapePlan, &mut hb_buffer_t, u64, u64)>,

  #[doc = " If and when to zero-width marks."]
  pub zero_width_marks: hb_ot_shape_zero_width_marks_type_t,

  #[doc = " Whether to use fallback mark positioning."]
  pub fallback_position: bool,
}

pub const DUMBER_SHAPER: hb_ot_shaper_t = hb_ot_shaper_t {
  collect_features: None,
  override_features: None,
  create_data: None,
  preprocess_text: None,
  postprocess_glyphs: None,
  normalization_preference: HB_OT_SHAPE_NORMALIZATION_MODE_AUTO,
  decompose: None,
  compose: None,
  setup_masks: None,
  gpos_tag: None,
  reorder_marks: None,
  zero_width_marks: HB_OT_SHAPE_ZERO_WIDTH_MARKS_NONE,
  fallback_position: false,
};

#[must_use]
pub fn hb_ot_shape_complex_categorize(
  script: Script,
  direction: Direction,
  gsub_script: Option<Tag>,
) -> Result<&'static hb_ot_shaper_t, console_core_never::Never> {
  Ok(match script {
    script::ARABIC | script::SYRIAC => {
      match crate::explicit_answers::Requirements::from(
        (gsub_script != Some(Tag::default_script()) || script == script::ARABIC)
          && matches!(
            {
              let Ok(explicit_value) = direction.is_horizontal();
              explicit_value
            },
            crate::explicit_answers::Orientation::Horizontal
          ),
      ) {
        crate::explicit_answers::Requirements::Met => &crate::hb::ot_shaper_arabic::ARABIC_SHAPER,
        crate::explicit_answers::Requirements::Unmet => &DEFAULT_SHAPER,
      }
    }

    script::THAI | script::LAO => &crate::hb::ot_shaper_thai::THAI_SHAPER,

    script::HANGUL => &crate::hb::ot_shaper_hangul::HANGUL_SHAPER,

    script::HEBREW => &crate::hb::ot_shaper_hebrew::HEBREW_SHAPER,

    script::BENGALI
    | script::DEVANAGARI
    | script::GUJARATI
    | script::GURMUKHI
    | script::KANNADA
    | script::MALAYALAM
    | script::ORIYA
    | script::TAMIL
    | script::TELUGU => match Alternatives::from(
      gsub_script == Some(Tag::default_script())
        || gsub_script
          == Some({
            let Ok(value) = Tag::new(b"latn");
            value
          }),
    ) {
      Alternatives::Any => &DEFAULT_SHAPER,
      Alternatives::None => {
        match crate::explicit_answers::PatternMatch::from(gsub_script.is_some_and(|tag| {
          let Ok([_, _, _, version]) = tag.to_be_bytes();
          version == b'3'
        })) {
          crate::explicit_answers::PatternMatch::Matched => {
            &crate::hb::ot_shaper_use::UNIVERSAL_SHAPER
          }
          crate::explicit_answers::PatternMatch::Mismatched => {
            &crate::hb::ot_shaper_indic::INDIC_SHAPER
          }
        }
      }
    },

    script::KHMER => &crate::hb::ot_shaper_khmer::KHMER_SHAPER,

    script::MYANMAR => {
      match Alternatives::from(
        gsub_script == Some(Tag::default_script())
          || gsub_script
            == Some({
              let Ok(value) = Tag::new(b"latn");
              value
            })
          || gsub_script
            == Some({
              let Ok(value) = Tag::new(b"mymr");
              value
            }),
      ) {
        Alternatives::Any => &DEFAULT_SHAPER,
        Alternatives::None => &crate::hb::ot_shaper_myanmar::MYANMAR_SHAPER,
      }
    }

    script::MYANMAR_ZAWGYI => &crate::hb::ot_shaper_myanmar::MYANMAR_ZAWGYI_SHAPER,

    script::TIBETAN
    | script::MONGOLIAN
    | script::SINHALA
    | script::BUHID
    | script::HANUNOO
    | script::TAGALOG
    | script::TAGBANWA
    | script::LIMBU
    | script::TAI_LE
    | script::BUGINESE
    | script::KHAROSHTHI
    | script::SYLOTI_NAGRI
    | script::TIFINAGH
    | script::BALINESE
    | script::NKO
    | script::PHAGS_PA
    | script::CHAM
    | script::KAYAH_LI
    | script::LEPCHA
    | script::REJANG
    | script::SAURASHTRA
    | script::SUNDANESE
    | script::EGYPTIAN_HIEROGLYPHS
    | script::JAVANESE
    | script::KAITHI
    | script::MEETEI_MAYEK
    | script::TAI_THAM
    | script::TAI_VIET
    | script::BATAK
    | script::BRAHMI
    | script::MANDAIC
    | script::CHAKMA
    | script::MIAO
    | script::SHARADA
    | script::TAKRI
    | script::DUPLOYAN
    | script::GRANTHA
    | script::KHOJKI
    | script::KHUDAWADI
    | script::MAHAJANI
    | script::MANICHAEAN
    | script::MODI
    | script::PAHAWH_HMONG
    | script::PSALTER_PAHLAVI
    | script::SIDDHAM
    | script::TIRHUTA
    | script::AHOM
    | script::MULTANI
    | script::ADLAM
    | script::BHAIKSUKI
    | script::MARCHEN
    | script::NEWA
    | script::MASARAM_GONDI
    | script::SOYOMBO
    | script::ZANABAZAR_SQUARE
    | script::DOGRA
    | script::GUNJALA_GONDI
    | script::HANIFI_ROHINGYA
    | script::MAKASAR
    | script::MEDEFAIDRIN
    | script::OLD_SOGDIAN
    | script::SOGDIAN
    | script::ELYMAIC
    | script::NANDINAGARI
    | script::NYIAKENG_PUACHUE_HMONG
    | script::WANCHO
    | script::CHORASMIAN
    | script::DIVES_AKURU
    | script::KHITAN_SMALL_SCRIPT
    | script::YEZIDI
    | script::CYPRO_MINOAN
    | script::OLD_UYGHUR
    | script::TANGSA
    | script::TOTO
    | script::VITHKUQI
    | script::KAWI
    | script::NAG_MUNDARI
    | script::GARAY
    | script::GURUNG_KHEMA
    | script::KIRAT_RAI
    | script::OL_ONAL
    | script::SUNUWAR
    | script::TODHRI
    | script::TULU_TIGALARI
    | script::BERIA_ERFE
    | script::SIDETIC
    | script::TAI_YO
    | script::TOLONG_SIKI => {
      match Alternatives::from(
        gsub_script == Some(Tag::default_script())
          || gsub_script
            == Some({
              let Ok(value) = Tag::new(b"latn");
              value
            }),
      ) {
        Alternatives::Any => &DEFAULT_SHAPER,
        Alternatives::None => &crate::hb::ot_shaper_use::UNIVERSAL_SHAPER,
      }
    }

    _ => &DEFAULT_SHAPER,
  })
}
