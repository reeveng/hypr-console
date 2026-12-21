use super::map;
use super::{layout_kerx_table, layout_morx_table, layout_trak_table};
use crate::Feature;
use crate::explicit_answers::GlyphStatus;
use crate::hb::aat::layout_common::{AatApplyContext, HB_BUFFER_SCRATCH_FLAG_AAT_HAS_DELETED};
use crate::hb::{
  GlyphInfo, Shaper, Tag, buffer::hb_buffer_t, face::Scale, ot_shape_plan::ShapePlan,
};
use console_core_never::Never;

pub type FeatureType = u8;

pub const FEATURE_TYPE_LIGATURES: u8 = 1;
pub const FEATURE_TYPE_LETTER_CASE: u8 = 3;
pub const FEATURE_TYPE_VERTICAL_SUBSTITUTION: u8 = 4;
pub const FEATURE_TYPE_NUMBER_SPACING: u8 = 6;
pub const FEATURE_TYPE_VERTICAL_POSITION: u8 = 10;
pub const FEATURE_TYPE_FRACTIONS: u8 = 11;
pub const FEATURE_TYPE_TYPOGRAPHIC_EXTRAS: u8 = 14;
pub const FEATURE_TYPE_MATHEMATICAL_EXTRAS: u8 = 15;
pub const FEATURE_TYPE_CHARACTER_ALTERNATIVES: u8 = 17;
pub const FEATURE_TYPE_STYLE_OPTIONS: u8 = 19;
pub const FEATURE_TYPE_CHARACTER_SHAPE: u8 = 20;
pub const FEATURE_TYPE_NUMBER_CASE: u8 = 21;
pub const FEATURE_TYPE_TEXT_SPACING: u8 = 22;
pub const FEATURE_TYPE_TRANSLITERATION: u8 = 23;
pub const FEATURE_TYPE_RUBY_KANA: u8 = 28;
pub const FEATURE_TYPE_ITALIC_CJK_ROMAN: u8 = 32;
pub const FEATURE_TYPE_CASE_SENSITIVE_LAYOUT: u8 = 33;
pub const FEATURE_TYPE_ALTERNATE_KANA: u8 = 34;
pub const FEATURE_TYPE_STYLISTIC_ALTERNATIVES: u8 = 35;
pub const FEATURE_TYPE_CONTEXTUAL_ALTERNATIVES: u8 = 36;
pub const FEATURE_TYPE_LOWER_CASE: u8 = 37;
pub const FEATURE_TYPE_UPPER_CASE: u8 = 38;

pub const FEATURE_SELECTOR_REQUIRED_LIGATURES_ON: u8 = 0;
pub const FEATURE_SELECTOR_REQUIRED_LIGATURES_OFF: u8 = 1;
pub const FEATURE_SELECTOR_COMMON_LIGATURES_ON: u8 = 2;
pub const FEATURE_SELECTOR_COMMON_LIGATURES_OFF: u8 = 3;
pub const FEATURE_SELECTOR_RARE_LIGATURES_ON: u8 = 4;
pub const FEATURE_SELECTOR_RARE_LIGATURES_OFF: u8 = 5;
pub const FEATURE_SELECTOR_CONTEXTUAL_LIGATURES_ON: u8 = 18;
pub const FEATURE_SELECTOR_CONTEXTUAL_LIGATURES_OFF: u8 = 19;
pub const FEATURE_SELECTOR_HISTORICAL_LIGATURES_ON: u8 = 20;
pub const FEATURE_SELECTOR_HISTORICAL_LIGATURES_OFF: u8 = 21;

pub const FEATURE_SELECTOR_SMALL_CAPS: u8 = 3;

pub const FEATURE_SELECTOR_SUBSTITUTE_VERTICAL_FORMS_ON: u8 = 0;
pub const FEATURE_SELECTOR_SUBSTITUTE_VERTICAL_FORMS_OFF: u8 = 1;

pub const FEATURE_SELECTOR_MONOSPACED_NUMBERS: u8 = 0;
pub const FEATURE_SELECTOR_PROPORTIONAL_NUMBERS: u8 = 1;

pub const FEATURE_SELECTOR_NORMAL_POSITION: u8 = 0;
pub const FEATURE_SELECTOR_SUPERIORS: u8 = 1;
pub const FEATURE_SELECTOR_INFERIORS: u8 = 2;
pub const FEATURE_SELECTOR_ORDINALS: u8 = 3;
pub const FEATURE_SELECTOR_SCIENTIFIC_INFERIORS: u8 = 4;

pub const FEATURE_SELECTOR_NO_FRACTIONS: u8 = 0;
pub const FEATURE_SELECTOR_VERTICAL_FRACTIONS: u8 = 1;
pub const FEATURE_SELECTOR_DIAGONAL_FRACTIONS: u8 = 2;

pub const FEATURE_SELECTOR_SLASHED_ZERO_ON: u8 = 4;
pub const FEATURE_SELECTOR_SLASHED_ZERO_OFF: u8 = 5;

pub const FEATURE_SELECTOR_MATHEMATICAL_GREEK_ON: u8 = 10;
pub const FEATURE_SELECTOR_MATHEMATICAL_GREEK_OFF: u8 = 11;

pub const FEATURE_SELECTOR_NO_STYLE_OPTIONS: u8 = 0;
pub const FEATURE_SELECTOR_TITLING_CAPS: u8 = 4;

pub const FEATURE_SELECTOR_TRADITIONAL_CHARACTERS: u8 = 0;
pub const FEATURE_SELECTOR_SIMPLIFIED_CHARACTERS: u8 = 1;
pub const FEATURE_SELECTOR_JIS1978_CHARACTERS: u8 = 2;
pub const FEATURE_SELECTOR_JIS1983_CHARACTERS: u8 = 3;
pub const FEATURE_SELECTOR_JIS1990_CHARACTERS: u8 = 4;
pub const FEATURE_SELECTOR_EXPERT_CHARACTERS: u8 = 10;
pub const FEATURE_SELECTOR_JIS2004_CHARACTERS: u8 = 11;
pub const FEATURE_SELECTOR_HOJO_CHARACTERS: u8 = 12;
pub const FEATURE_SELECTOR_NLCCHARACTERS: u8 = 13;
pub const FEATURE_SELECTOR_TRADITIONAL_NAMES_CHARACTERS: u8 = 14;

pub const FEATURE_SELECTOR_LOWER_CASE_NUMBERS: u8 = 0;
pub const FEATURE_SELECTOR_UPPER_CASE_NUMBERS: u8 = 1;

pub const FEATURE_SELECTOR_PROPORTIONAL_TEXT: u8 = 0;
pub const FEATURE_SELECTOR_MONOSPACED_TEXT: u8 = 1;
pub const FEATURE_SELECTOR_HALF_WIDTH_TEXT: u8 = 2;
pub const FEATURE_SELECTOR_THIRD_WIDTH_TEXT: u8 = 3;
pub const FEATURE_SELECTOR_QUARTER_WIDTH_TEXT: u8 = 4;
pub const FEATURE_SELECTOR_ALT_PROPORTIONAL_TEXT: u8 = 5;
pub const FEATURE_SELECTOR_ALT_HALF_WIDTH_TEXT: u8 = 6;

pub const FEATURE_SELECTOR_NO_TRANSLITERATION: u8 = 0;
pub const FEATURE_SELECTOR_HANJA_TO_HANGUL: u8 = 1;

pub const FEATURE_SELECTOR_RUBY_KANA_ON: u8 = 2;
pub const FEATURE_SELECTOR_RUBY_KANA_OFF: u8 = 3;

pub const FEATURE_SELECTOR_CJK_ITALIC_ROMAN_ON: u8 = 2;
pub const FEATURE_SELECTOR_CJK_ITALIC_ROMAN_OFF: u8 = 3;

pub const FEATURE_SELECTOR_CASE_SENSITIVE_LAYOUT_ON: u8 = 0;
pub const FEATURE_SELECTOR_CASE_SENSITIVE_LAYOUT_OFF: u8 = 1;
pub const FEATURE_SELECTOR_CASE_SENSITIVE_SPACING_ON: u8 = 2;
pub const FEATURE_SELECTOR_CASE_SENSITIVE_SPACING_OFF: u8 = 3;

pub const FEATURE_SELECTOR_ALTERNATE_HORIZ_KANA_ON: u8 = 0;
pub const FEATURE_SELECTOR_ALTERNATE_HORIZ_KANA_OFF: u8 = 1;
pub const FEATURE_SELECTOR_ALTERNATE_VERT_KANA_ON: u8 = 2;
pub const FEATURE_SELECTOR_ALTERNATE_VERT_KANA_OFF: u8 = 3;

pub const FEATURE_SELECTOR_STYLISTIC_ALT_ONE_ON: u8 = 2;
pub const FEATURE_SELECTOR_STYLISTIC_ALT_ONE_OFF: u8 = 3;
pub const FEATURE_SELECTOR_STYLISTIC_ALT_TWO_ON: u8 = 4;
pub const FEATURE_SELECTOR_STYLISTIC_ALT_TWO_OFF: u8 = 5;
pub const FEATURE_SELECTOR_STYLISTIC_ALT_THREE_ON: u8 = 6;
pub const FEATURE_SELECTOR_STYLISTIC_ALT_THREE_OFF: u8 = 7;
pub const FEATURE_SELECTOR_STYLISTIC_ALT_FOUR_ON: u8 = 8;
pub const FEATURE_SELECTOR_STYLISTIC_ALT_FOUR_OFF: u8 = 9;
pub const FEATURE_SELECTOR_STYLISTIC_ALT_FIVE_ON: u8 = 10;
pub const FEATURE_SELECTOR_STYLISTIC_ALT_FIVE_OFF: u8 = 11;
pub const FEATURE_SELECTOR_STYLISTIC_ALT_SIX_ON: u8 = 12;
pub const FEATURE_SELECTOR_STYLISTIC_ALT_SIX_OFF: u8 = 13;
pub const FEATURE_SELECTOR_STYLISTIC_ALT_SEVEN_ON: u8 = 14;
pub const FEATURE_SELECTOR_STYLISTIC_ALT_SEVEN_OFF: u8 = 15;
pub const FEATURE_SELECTOR_STYLISTIC_ALT_EIGHT_ON: u8 = 16;
pub const FEATURE_SELECTOR_STYLISTIC_ALT_EIGHT_OFF: u8 = 17;
pub const FEATURE_SELECTOR_STYLISTIC_ALT_NINE_ON: u8 = 18;
pub const FEATURE_SELECTOR_STYLISTIC_ALT_NINE_OFF: u8 = 19;
pub const FEATURE_SELECTOR_STYLISTIC_ALT_TEN_ON: u8 = 20;
pub const FEATURE_SELECTOR_STYLISTIC_ALT_TEN_OFF: u8 = 21;
pub const FEATURE_SELECTOR_STYLISTIC_ALT_ELEVEN_ON: u8 = 22;
pub const FEATURE_SELECTOR_STYLISTIC_ALT_ELEVEN_OFF: u8 = 23;
pub const FEATURE_SELECTOR_STYLISTIC_ALT_TWELVE_ON: u8 = 24;
pub const FEATURE_SELECTOR_STYLISTIC_ALT_TWELVE_OFF: u8 = 25;
pub const FEATURE_SELECTOR_STYLISTIC_ALT_THIRTEEN_ON: u8 = 26;
pub const FEATURE_SELECTOR_STYLISTIC_ALT_THIRTEEN_OFF: u8 = 27;
pub const FEATURE_SELECTOR_STYLISTIC_ALT_FOURTEEN_ON: u8 = 28;
pub const FEATURE_SELECTOR_STYLISTIC_ALT_FOURTEEN_OFF: u8 = 29;
pub const FEATURE_SELECTOR_STYLISTIC_ALT_FIFTEEN_ON: u8 = 30;
pub const FEATURE_SELECTOR_STYLISTIC_ALT_FIFTEEN_OFF: u8 = 31;
pub const FEATURE_SELECTOR_STYLISTIC_ALT_SIXTEEN_ON: u8 = 32;
pub const FEATURE_SELECTOR_STYLISTIC_ALT_SIXTEEN_OFF: u8 = 33;
pub const FEATURE_SELECTOR_STYLISTIC_ALT_SEVENTEEN_ON: u8 = 34;
pub const FEATURE_SELECTOR_STYLISTIC_ALT_SEVENTEEN_OFF: u8 = 35;
pub const FEATURE_SELECTOR_STYLISTIC_ALT_EIGHTEEN_ON: u8 = 36;
pub const FEATURE_SELECTOR_STYLISTIC_ALT_EIGHTEEN_OFF: u8 = 37;
pub const FEATURE_SELECTOR_STYLISTIC_ALT_NINETEEN_ON: u8 = 38;
pub const FEATURE_SELECTOR_STYLISTIC_ALT_NINETEEN_OFF: u8 = 39;
pub const FEATURE_SELECTOR_STYLISTIC_ALT_TWENTY_ON: u8 = 40;
pub const FEATURE_SELECTOR_STYLISTIC_ALT_TWENTY_OFF: u8 = 41;

pub const FEATURE_SELECTOR_CONTEXTUAL_ALTERNATES_ON: u8 = 0;
pub const FEATURE_SELECTOR_CONTEXTUAL_ALTERNATES_OFF: u8 = 1;
pub const FEATURE_SELECTOR_SWASH_ALTERNATES_ON: u8 = 2;
pub const FEATURE_SELECTOR_SWASH_ALTERNATES_OFF: u8 = 3;
pub const FEATURE_SELECTOR_CONTEXTUAL_SWASH_ALTERNATES_ON: u8 = 4;
pub const FEATURE_SELECTOR_CONTEXTUAL_SWASH_ALTERNATES_OFF: u8 = 5;

pub const FEATURE_SELECTOR_DEFAULT_LOWER_CASE: u8 = 0;
pub const FEATURE_SELECTOR_LOWER_CASE_SMALL_CAPS: u8 = 1;
pub const FEATURE_SELECTOR_LOWER_CASE_PETITE_CAPS: u8 = 2;

pub const FEATURE_SELECTOR_DEFAULT_UPPER_CASE: u8 = 0;
pub const FEATURE_SELECTOR_UPPER_CASE_SMALL_CAPS: u8 = 1;
pub const FEATURE_SELECTOR_UPPER_CASE_PETITE_CAPS: u8 = 2;

#[doc = " HB: hb_aat_feature_mapping_t"]
#[doc = ""]
#[doc = " See <https://github.com/harfbuzz/harfbuzz/blob/2c22a65f0cb99544c36580b9703a43b5dc97a9e1/src/hb-aat-layout.hh#L38>"]
pub struct FeatureMapping {
  pub ot_feature_tag: Tag,
  pub aat_feature_type: FeatureType,
  pub selector_to_enable: u8,
  pub selector_to_disable: u8,
}

impl FeatureMapping {
  #[must_use]
  const fn new(
    ot_feature_tag: &[u8; 4],
    crate::arguments::FeatureSelectors {
      aat_feature_type,
      selector_to_enable,
      selector_to_disable,
    }: crate::arguments::FeatureSelectors,
  ) -> Result<Self, Never> {
    Ok(FeatureMapping {
      ot_feature_tag: ({
        let Ok(value) = Tag::new(ot_feature_tag);
        value
      }),
      aat_feature_type,
      selector_to_enable,
      selector_to_disable,
    })
  }
}

#[doc = " Mapping from OpenType feature tags to AAT feature names and selectors."]
#[doc = ""]
#[doc = " Table data courtesy of Apple."]
#[doc = " Converted from mnemonics to integers when moving to this file."]
#[rustfmt::skip]
pub static feature_mappings: &[FeatureMapping] = &[
    ({ let Ok(explicit_value) = FeatureMapping::new(b"afrc", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_FRACTIONS, selector_to_enable: FEATURE_SELECTOR_VERTICAL_FRACTIONS, selector_to_disable: FEATURE_SELECTOR_NO_FRACTIONS }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"c2pc", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_UPPER_CASE, selector_to_enable: FEATURE_SELECTOR_UPPER_CASE_PETITE_CAPS, selector_to_disable: FEATURE_SELECTOR_DEFAULT_UPPER_CASE }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"c2sc", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_UPPER_CASE, selector_to_enable: FEATURE_SELECTOR_UPPER_CASE_SMALL_CAPS, selector_to_disable: FEATURE_SELECTOR_DEFAULT_UPPER_CASE }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"calt", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_CONTEXTUAL_ALTERNATIVES, selector_to_enable: FEATURE_SELECTOR_CONTEXTUAL_ALTERNATES_ON, selector_to_disable: FEATURE_SELECTOR_CONTEXTUAL_ALTERNATES_OFF }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"case", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_CASE_SENSITIVE_LAYOUT, selector_to_enable: FEATURE_SELECTOR_CASE_SENSITIVE_LAYOUT_ON, selector_to_disable: FEATURE_SELECTOR_CASE_SENSITIVE_LAYOUT_OFF }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"clig", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_LIGATURES, selector_to_enable: FEATURE_SELECTOR_CONTEXTUAL_LIGATURES_ON, selector_to_disable: FEATURE_SELECTOR_CONTEXTUAL_LIGATURES_OFF }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"cpsp", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_CASE_SENSITIVE_LAYOUT, selector_to_enable: FEATURE_SELECTOR_CASE_SENSITIVE_SPACING_ON, selector_to_disable: FEATURE_SELECTOR_CASE_SENSITIVE_SPACING_OFF }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"cswh", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_CONTEXTUAL_ALTERNATIVES, selector_to_enable: FEATURE_SELECTOR_CONTEXTUAL_SWASH_ALTERNATES_ON, selector_to_disable: FEATURE_SELECTOR_CONTEXTUAL_SWASH_ALTERNATES_OFF }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"dlig", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_LIGATURES, selector_to_enable: FEATURE_SELECTOR_RARE_LIGATURES_ON, selector_to_disable: FEATURE_SELECTOR_RARE_LIGATURES_OFF }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"expt", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_CHARACTER_SHAPE, selector_to_enable: FEATURE_SELECTOR_EXPERT_CHARACTERS, selector_to_disable: 16 }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"frac", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_FRACTIONS, selector_to_enable: FEATURE_SELECTOR_DIAGONAL_FRACTIONS, selector_to_disable: FEATURE_SELECTOR_NO_FRACTIONS }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"fwid", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_TEXT_SPACING, selector_to_enable: FEATURE_SELECTOR_MONOSPACED_TEXT, selector_to_disable: 7 }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"halt", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_TEXT_SPACING, selector_to_enable: FEATURE_SELECTOR_ALT_HALF_WIDTH_TEXT, selector_to_disable: 7 }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"hist", crate::arguments::FeatureSelectors { aat_feature_type: 40, selector_to_enable: 0, selector_to_disable: 1 }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"hkna", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_ALTERNATE_KANA, selector_to_enable: FEATURE_SELECTOR_ALTERNATE_HORIZ_KANA_ON, selector_to_disable: FEATURE_SELECTOR_ALTERNATE_HORIZ_KANA_OFF }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"hlig", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_LIGATURES, selector_to_enable: FEATURE_SELECTOR_HISTORICAL_LIGATURES_ON, selector_to_disable: FEATURE_SELECTOR_HISTORICAL_LIGATURES_OFF }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"hngl", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_TRANSLITERATION, selector_to_enable: FEATURE_SELECTOR_HANJA_TO_HANGUL, selector_to_disable: FEATURE_SELECTOR_NO_TRANSLITERATION }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"hojo", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_CHARACTER_SHAPE, selector_to_enable: FEATURE_SELECTOR_HOJO_CHARACTERS, selector_to_disable: 16 }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"hwid", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_TEXT_SPACING, selector_to_enable: FEATURE_SELECTOR_HALF_WIDTH_TEXT, selector_to_disable: 7 }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"ital", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_ITALIC_CJK_ROMAN, selector_to_enable: FEATURE_SELECTOR_CJK_ITALIC_ROMAN_ON, selector_to_disable: FEATURE_SELECTOR_CJK_ITALIC_ROMAN_OFF }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"jp04", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_CHARACTER_SHAPE, selector_to_enable: FEATURE_SELECTOR_JIS2004_CHARACTERS, selector_to_disable: 16 }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"jp78", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_CHARACTER_SHAPE, selector_to_enable: FEATURE_SELECTOR_JIS1978_CHARACTERS, selector_to_disable: 16 }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"jp83", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_CHARACTER_SHAPE, selector_to_enable: FEATURE_SELECTOR_JIS1983_CHARACTERS, selector_to_disable: 16 }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"jp90", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_CHARACTER_SHAPE, selector_to_enable: FEATURE_SELECTOR_JIS1990_CHARACTERS, selector_to_disable: 16 }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"liga", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_LIGATURES, selector_to_enable: FEATURE_SELECTOR_COMMON_LIGATURES_ON, selector_to_disable: FEATURE_SELECTOR_COMMON_LIGATURES_OFF }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"lnum", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_NUMBER_CASE, selector_to_enable: FEATURE_SELECTOR_UPPER_CASE_NUMBERS, selector_to_disable: 2 }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"mgrk", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_MATHEMATICAL_EXTRAS, selector_to_enable: FEATURE_SELECTOR_MATHEMATICAL_GREEK_ON, selector_to_disable: FEATURE_SELECTOR_MATHEMATICAL_GREEK_OFF }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"nlck", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_CHARACTER_SHAPE, selector_to_enable: FEATURE_SELECTOR_NLCCHARACTERS, selector_to_disable: 16 }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"onum", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_NUMBER_CASE, selector_to_enable: FEATURE_SELECTOR_LOWER_CASE_NUMBERS, selector_to_disable: 2 }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"ordn", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_VERTICAL_POSITION, selector_to_enable: FEATURE_SELECTOR_ORDINALS, selector_to_disable: FEATURE_SELECTOR_NORMAL_POSITION }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"palt", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_TEXT_SPACING, selector_to_enable: FEATURE_SELECTOR_ALT_PROPORTIONAL_TEXT, selector_to_disable: 7 }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"pcap", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_LOWER_CASE, selector_to_enable: FEATURE_SELECTOR_LOWER_CASE_PETITE_CAPS, selector_to_disable: FEATURE_SELECTOR_DEFAULT_LOWER_CASE }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"pkna", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_TEXT_SPACING, selector_to_enable: FEATURE_SELECTOR_PROPORTIONAL_TEXT, selector_to_disable: 7 }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"pnum", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_NUMBER_SPACING, selector_to_enable: FEATURE_SELECTOR_PROPORTIONAL_NUMBERS, selector_to_disable: 4 }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"pwid", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_TEXT_SPACING, selector_to_enable: FEATURE_SELECTOR_PROPORTIONAL_TEXT, selector_to_disable: 7 }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"qwid", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_TEXT_SPACING, selector_to_enable: FEATURE_SELECTOR_QUARTER_WIDTH_TEXT, selector_to_disable: 7 }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"rlig", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_LIGATURES, selector_to_enable: FEATURE_SELECTOR_REQUIRED_LIGATURES_ON, selector_to_disable: FEATURE_SELECTOR_REQUIRED_LIGATURES_OFF }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"ruby", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_RUBY_KANA, selector_to_enable: FEATURE_SELECTOR_RUBY_KANA_ON, selector_to_disable: FEATURE_SELECTOR_RUBY_KANA_OFF }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"sinf", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_VERTICAL_POSITION, selector_to_enable: FEATURE_SELECTOR_SCIENTIFIC_INFERIORS, selector_to_disable: FEATURE_SELECTOR_NORMAL_POSITION }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"smcp", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_LOWER_CASE, selector_to_enable: FEATURE_SELECTOR_LOWER_CASE_SMALL_CAPS, selector_to_disable: FEATURE_SELECTOR_DEFAULT_LOWER_CASE }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"smpl", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_CHARACTER_SHAPE, selector_to_enable: FEATURE_SELECTOR_SIMPLIFIED_CHARACTERS, selector_to_disable: 16 }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"ss01", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_STYLISTIC_ALTERNATIVES, selector_to_enable: FEATURE_SELECTOR_STYLISTIC_ALT_ONE_ON, selector_to_disable: FEATURE_SELECTOR_STYLISTIC_ALT_ONE_OFF }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"ss02", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_STYLISTIC_ALTERNATIVES, selector_to_enable: FEATURE_SELECTOR_STYLISTIC_ALT_TWO_ON, selector_to_disable: FEATURE_SELECTOR_STYLISTIC_ALT_TWO_OFF }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"ss03", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_STYLISTIC_ALTERNATIVES, selector_to_enable: FEATURE_SELECTOR_STYLISTIC_ALT_THREE_ON, selector_to_disable: FEATURE_SELECTOR_STYLISTIC_ALT_THREE_OFF }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"ss04", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_STYLISTIC_ALTERNATIVES, selector_to_enable: FEATURE_SELECTOR_STYLISTIC_ALT_FOUR_ON, selector_to_disable: FEATURE_SELECTOR_STYLISTIC_ALT_FOUR_OFF }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"ss05", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_STYLISTIC_ALTERNATIVES, selector_to_enable: FEATURE_SELECTOR_STYLISTIC_ALT_FIVE_ON, selector_to_disable: FEATURE_SELECTOR_STYLISTIC_ALT_FIVE_OFF }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"ss06", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_STYLISTIC_ALTERNATIVES, selector_to_enable: FEATURE_SELECTOR_STYLISTIC_ALT_SIX_ON, selector_to_disable: FEATURE_SELECTOR_STYLISTIC_ALT_SIX_OFF }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"ss07", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_STYLISTIC_ALTERNATIVES, selector_to_enable: FEATURE_SELECTOR_STYLISTIC_ALT_SEVEN_ON, selector_to_disable: FEATURE_SELECTOR_STYLISTIC_ALT_SEVEN_OFF }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"ss08", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_STYLISTIC_ALTERNATIVES, selector_to_enable: FEATURE_SELECTOR_STYLISTIC_ALT_EIGHT_ON, selector_to_disable: FEATURE_SELECTOR_STYLISTIC_ALT_EIGHT_OFF }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"ss09", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_STYLISTIC_ALTERNATIVES, selector_to_enable: FEATURE_SELECTOR_STYLISTIC_ALT_NINE_ON, selector_to_disable: FEATURE_SELECTOR_STYLISTIC_ALT_NINE_OFF }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"ss10", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_STYLISTIC_ALTERNATIVES, selector_to_enable: FEATURE_SELECTOR_STYLISTIC_ALT_TEN_ON, selector_to_disable: FEATURE_SELECTOR_STYLISTIC_ALT_TEN_OFF }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"ss11", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_STYLISTIC_ALTERNATIVES, selector_to_enable: FEATURE_SELECTOR_STYLISTIC_ALT_ELEVEN_ON, selector_to_disable: FEATURE_SELECTOR_STYLISTIC_ALT_ELEVEN_OFF }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"ss12", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_STYLISTIC_ALTERNATIVES, selector_to_enable: FEATURE_SELECTOR_STYLISTIC_ALT_TWELVE_ON, selector_to_disable: FEATURE_SELECTOR_STYLISTIC_ALT_TWELVE_OFF }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"ss13", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_STYLISTIC_ALTERNATIVES, selector_to_enable: FEATURE_SELECTOR_STYLISTIC_ALT_THIRTEEN_ON, selector_to_disable: FEATURE_SELECTOR_STYLISTIC_ALT_THIRTEEN_OFF }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"ss14", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_STYLISTIC_ALTERNATIVES, selector_to_enable: FEATURE_SELECTOR_STYLISTIC_ALT_FOURTEEN_ON, selector_to_disable: FEATURE_SELECTOR_STYLISTIC_ALT_FOURTEEN_OFF }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"ss15", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_STYLISTIC_ALTERNATIVES, selector_to_enable: FEATURE_SELECTOR_STYLISTIC_ALT_FIFTEEN_ON, selector_to_disable: FEATURE_SELECTOR_STYLISTIC_ALT_FIFTEEN_OFF }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"ss16", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_STYLISTIC_ALTERNATIVES, selector_to_enable: FEATURE_SELECTOR_STYLISTIC_ALT_SIXTEEN_ON, selector_to_disable: FEATURE_SELECTOR_STYLISTIC_ALT_SIXTEEN_OFF }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"ss17", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_STYLISTIC_ALTERNATIVES, selector_to_enable: FEATURE_SELECTOR_STYLISTIC_ALT_SEVENTEEN_ON, selector_to_disable: FEATURE_SELECTOR_STYLISTIC_ALT_SEVENTEEN_OFF }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"ss18", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_STYLISTIC_ALTERNATIVES, selector_to_enable: FEATURE_SELECTOR_STYLISTIC_ALT_EIGHTEEN_ON, selector_to_disable: FEATURE_SELECTOR_STYLISTIC_ALT_EIGHTEEN_OFF }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"ss19", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_STYLISTIC_ALTERNATIVES, selector_to_enable: FEATURE_SELECTOR_STYLISTIC_ALT_NINETEEN_ON, selector_to_disable: FEATURE_SELECTOR_STYLISTIC_ALT_NINETEEN_OFF }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"ss20", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_STYLISTIC_ALTERNATIVES, selector_to_enable: FEATURE_SELECTOR_STYLISTIC_ALT_TWENTY_ON, selector_to_disable: FEATURE_SELECTOR_STYLISTIC_ALT_TWENTY_OFF }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"subs", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_VERTICAL_POSITION, selector_to_enable: FEATURE_SELECTOR_INFERIORS, selector_to_disable: FEATURE_SELECTOR_NORMAL_POSITION }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"sups", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_VERTICAL_POSITION, selector_to_enable: FEATURE_SELECTOR_SUPERIORS, selector_to_disable: FEATURE_SELECTOR_NORMAL_POSITION }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"swsh", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_CONTEXTUAL_ALTERNATIVES, selector_to_enable: FEATURE_SELECTOR_SWASH_ALTERNATES_ON, selector_to_disable: FEATURE_SELECTOR_SWASH_ALTERNATES_OFF }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"titl", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_STYLE_OPTIONS, selector_to_enable: FEATURE_SELECTOR_TITLING_CAPS, selector_to_disable: FEATURE_SELECTOR_NO_STYLE_OPTIONS }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"tnam", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_CHARACTER_SHAPE, selector_to_enable: FEATURE_SELECTOR_TRADITIONAL_NAMES_CHARACTERS, selector_to_disable: 16 }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"tnum", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_NUMBER_SPACING, selector_to_enable: FEATURE_SELECTOR_MONOSPACED_NUMBERS, selector_to_disable: 4 }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"trad", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_CHARACTER_SHAPE, selector_to_enable: FEATURE_SELECTOR_TRADITIONAL_CHARACTERS, selector_to_disable: 16 }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"twid", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_TEXT_SPACING, selector_to_enable: FEATURE_SELECTOR_THIRD_WIDTH_TEXT, selector_to_disable: 7 }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"unic", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_LETTER_CASE, selector_to_enable: 14, selector_to_disable: 15 }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"valt", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_TEXT_SPACING, selector_to_enable: FEATURE_SELECTOR_ALT_PROPORTIONAL_TEXT, selector_to_disable: 7 }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"vert", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_VERTICAL_SUBSTITUTION, selector_to_enable: FEATURE_SELECTOR_SUBSTITUTE_VERTICAL_FORMS_ON, selector_to_disable: FEATURE_SELECTOR_SUBSTITUTE_VERTICAL_FORMS_OFF }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"vhal", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_TEXT_SPACING, selector_to_enable: FEATURE_SELECTOR_ALT_HALF_WIDTH_TEXT, selector_to_disable: 7 }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"vkna", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_ALTERNATE_KANA, selector_to_enable: FEATURE_SELECTOR_ALTERNATE_VERT_KANA_ON, selector_to_disable: FEATURE_SELECTOR_ALTERNATE_VERT_KANA_OFF }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"vpal", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_TEXT_SPACING, selector_to_enable: FEATURE_SELECTOR_ALT_PROPORTIONAL_TEXT, selector_to_disable: 7 }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"vrt2", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_VERTICAL_SUBSTITUTION, selector_to_enable: FEATURE_SELECTOR_SUBSTITUTE_VERTICAL_FORMS_ON, selector_to_disable: FEATURE_SELECTOR_SUBSTITUTE_VERTICAL_FORMS_OFF }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"vrtr", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_VERTICAL_SUBSTITUTION, selector_to_enable: 2, selector_to_disable: 3 }); explicit_value }),
    ({ let Ok(explicit_value) = FeatureMapping::new(b"zero", crate::arguments::FeatureSelectors { aat_feature_type: FEATURE_TYPE_TYPOGRAPHIC_EXTRAS, selector_to_enable: FEATURE_SELECTOR_SLASHED_ZERO_ON, selector_to_disable: FEATURE_SELECTOR_SLASHED_ZERO_OFF }); explicit_value }),
];

pub const DELETED_GLYPH: u32 = 0xFFFF;

#[doc = " HB: hb_aat_layout_substitute"]
#[doc = ""]
#[doc = " See <https://github.com/harfbuzz/harfbuzz/blob/main/src/hb-aat-layout.cc#L285>"]
#[doc(alias = "hb_aat_layout_substitute")]
pub fn substitute(
  plan: &ShapePlan,
  face: &Shaper,
  buffer: &mut hb_buffer_t,
  features: &[Feature],
) -> Result<(), Never> {
  let mut aat_map = map::AatMap::default();

  match features {
    [_, ..] => {
      let mut builder = map::AatMapBuilder::default();

      for feature in features {
        let Ok(_feature) = builder.add_feature(face, feature);
      }

      let Ok(()) = builder.compile(face, &mut aat_map);
    }
    [] => {}
  }

  let Ok(mut c) = AatApplyContext::new(plan, face, Scale::default(), buffer);
  let Ok(_application) = layout_morx_table::apply(
    &mut c,
    match features {
      [] => &plan.aat_map,
      [_, ..] => &aat_map,
    },
  );

  Ok(())
}

#[must_use]
fn is_deleted_glyph(info: &GlyphInfo) -> Result<GlyphStatus, Never> {
  let Ok(is_aat_deleted) = info.is_aat_deleted();

  Ok(GlyphStatus::from(matches!(
    is_aat_deleted,
    GlyphStatus::Deleted
  )))
}

#[doc = " HB: hb_aat_layout_remove_deleted_glyphs"]
#[doc = ""]
#[doc = " See <https://github.com/harfbuzz/harfbuzz/blob/2c22a65f0cb99544c36580b9703a43b5dc97a9e1/src/hb-aat-layout.cc#L337>"]
#[doc(alias = "hb_aat_layout_remove_deleted_glyphs")]
pub fn remove_deleted_glyphs(buffer: &mut hb_buffer_t) -> Result<(), Never> {
  match console_core_computer_concepts::Equality::from(
    (buffer.scratch_flags & HB_BUFFER_SCRATCH_FLAG_AAT_HAS_DELETED) == 0,
  ) {
    console_core_computer_concepts::Equality::Unequal => {
      let Ok(()) = buffer.delete_glyphs_inplace(|explicit_argument_0| {
        matches!(
          {
            let Ok(explicit_value) = is_deleted_glyph(explicit_argument_0);
            explicit_value
          },
          GlyphStatus::Deleted
        )
      });
    }
    console_core_computer_concepts::Equality::Equal => {}
  };

  Ok(())
}

#[doc = " HB: hb_aat_layout_position"]
#[doc = ""]
#[doc = " See <https://github.com/harfbuzz/harfbuzz/blob/2c22a65f0cb99544c36580b9703a43b5dc97a9e1/src/hb-aat-layout.cc#L363>"]
#[doc(alias = "hb_aat_layout_position")]
pub fn position(
  plan: &ShapePlan,
  face: &Shaper,
  scale: Scale,
  buffer: &mut hb_buffer_t,
) -> Result<(), Never> {
  let Ok(mut c) = AatApplyContext::new(plan, face, scale, buffer);
  let Ok(_application) = layout_kerx_table::apply(&mut c);

  Ok(())
}

#[doc = " HB: hb_aat_layout_track"]
#[doc = ""]
#[doc = " See <https://github.com/harfbuzz/harfbuzz/blob/2c22a65f0cb99544c36580b9703a43b5dc97a9e1/src/hb-aat-layout.cc#L398>"]
#[doc(alias = "hb_aat_layout_track")]
pub fn track(
  plan: &ShapePlan,
  face: &Shaper,
  scale: Scale,
  point_size: Option<f32>,
  buffer: &mut hb_buffer_t,
) -> Result<(), Never> {
  let Ok(_application) = layout_trak_table::apply(plan, face, scale, point_size, buffer);

  Ok(())
}
