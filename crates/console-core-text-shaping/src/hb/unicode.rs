use crate::explicit_answers::{LowerBound, Requirements};
use console_core_computer_concepts::Equality;
use console_core_font_reading::array::FontSlice;

use super::ucd_table::ucd::*;
use crate::Script;
use crate::hb::algs::*;

pub type Codepoint = u32;

pub mod hb_unicode_funcs_t {
  pub type space_t = u8;
  pub const NOT_SPACE: u8 = 0;
  pub const SPACE_EM: u8 = 1;
  pub const SPACE_EM_2: u8 = 2;
  pub const SPACE_EM_3: u8 = 3;
  pub const SPACE_EM_4: u8 = 4;
  pub const SPACE_EM_5: u8 = 5;
  pub const SPACE_EM_6: u8 = 6;
  pub const SPACE_EM_16: u8 = 16;
  pub const SPACE_4_EM_18: u8 = 17;
  pub const SPACE: u8 = 18;
  pub const SPACE_FIGURE: u8 = 19;
  pub const SPACE_PUNCTUATION: u8 = 20;
  pub const SPACE_NARROW: u8 = 21;
}

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub struct GeneralCategory(pub u8);

impl GeneralCategory {
  pub const FORMAT: Self = Self(
    ::console_core_number_conversion::const_wrapped_integer!(unsigned u32 => u8, hb_gc::HB_UNICODE_GENERAL_CATEGORY_FORMAT),
  );
  pub const LOWERCASE_LETTER: Self = Self(
    ::console_core_number_conversion::const_wrapped_integer!(unsigned u32 => u8, hb_gc::HB_UNICODE_GENERAL_CATEGORY_LOWERCASE_LETTER),
  );
  pub const MODIFIER_LETTER: Self = Self(
    ::console_core_number_conversion::const_wrapped_integer!(unsigned u32 => u8, hb_gc::HB_UNICODE_GENERAL_CATEGORY_MODIFIER_LETTER),
  );
  pub const OTHER_LETTER: Self = Self(
    ::console_core_number_conversion::const_wrapped_integer!(unsigned u32 => u8, hb_gc::HB_UNICODE_GENERAL_CATEGORY_OTHER_LETTER),
  );
  pub const TITLECASE_LETTER: Self = Self(
    ::console_core_number_conversion::const_wrapped_integer!(unsigned u32 => u8, hb_gc::HB_UNICODE_GENERAL_CATEGORY_TITLECASE_LETTER),
  );
  pub const UPPERCASE_LETTER: Self = Self(
    ::console_core_number_conversion::const_wrapped_integer!(unsigned u32 => u8, hb_gc::HB_UNICODE_GENERAL_CATEGORY_UPPERCASE_LETTER),
  );
  pub const SPACING_MARK: Self = Self(
    ::console_core_number_conversion::const_wrapped_integer!(unsigned u32 => u8, hb_gc::HB_UNICODE_GENERAL_CATEGORY_SPACING_MARK),
  );
  pub const ENCLOSING_MARK: Self = Self(
    ::console_core_number_conversion::const_wrapped_integer!(unsigned u32 => u8, hb_gc::HB_UNICODE_GENERAL_CATEGORY_ENCLOSING_MARK),
  );
  pub const NON_SPACING_MARK: Self = Self(
    ::console_core_number_conversion::const_wrapped_integer!(unsigned u32 => u8, hb_gc::HB_UNICODE_GENERAL_CATEGORY_NON_SPACING_MARK),
  );
  pub const DECIMAL_NUMBER: Self = Self(
    ::console_core_number_conversion::const_wrapped_integer!(unsigned u32 => u8, hb_gc::HB_UNICODE_GENERAL_CATEGORY_DECIMAL_NUMBER),
  );
  pub const MODIFIER_SYMBOL: Self = Self(
    ::console_core_number_conversion::const_wrapped_integer!(unsigned u32 => u8, hb_gc::HB_UNICODE_GENERAL_CATEGORY_MODIFIER_SYMBOL),
  );
  pub const SPACE_SEPARATOR: Self = Self(
    ::console_core_number_conversion::const_wrapped_integer!(unsigned u32 => u8, hb_gc::HB_UNICODE_GENERAL_CATEGORY_SPACE_SEPARATOR),
  );
}

impl GeneralCategory {
  #[must_use]
  pub fn to_u8(self) -> Result<u8, console_core_never::Never> {
    Ok(self.0)
  }

  #[must_use]
  pub fn is_mark(&self) -> Result<crate::explicit_answers::MarkClass, console_core_never::Never> {
    Ok(crate::explicit_answers::MarkClass::from(matches!(
      *self,
      Self::SPACING_MARK | Self::ENCLOSING_MARK | Self::NON_SPACING_MARK
    )))
  }

  #[must_use]
  pub fn is_letter(
    &self,
  ) -> Result<crate::explicit_answers::LetterClass, console_core_never::Never> {
    Ok(crate::explicit_answers::LetterClass::from(matches!(
      *self,
      Self::LOWERCASE_LETTER
        | Self::MODIFIER_LETTER
        | Self::OTHER_LETTER
        | Self::TITLECASE_LETTER
        | Self::UPPERCASE_LETTER
    )))
  }
}

pub mod combining_class {
  pub const NotReordered: u8 = 0;
  pub const Overlay: u8 = 1;
  pub const Nukta: u8 = 7;
  pub const KanaVoicing: u8 = 8;
  pub const Virama: u8 = 9;

  pub const AttachedBelowLeft: u8 = 200;
  pub const AttachedBelow: u8 = 202;
  pub const AttachedAbove: u8 = 214;
  pub const AttachedAboveRight: u8 = 216;
  pub const BelowLeft: u8 = 218;
  pub const Below: u8 = 220;
  pub const BelowRight: u8 = 222;
  pub const Left: u8 = 224;
  pub const Right: u8 = 226;
  pub const AboveLeft: u8 = 228;
  pub const Above: u8 = 230;
  pub const AboveRight: u8 = 232;
  pub const DoubleBelow: u8 = 233;
  pub const DoubleAbove: u8 = 234;

  pub const IotaSubscript: u8 = 240;

  pub const Invalid: u8 = 255;
}

pub mod modified_combining_class {

  pub const CCC10: u8 = 22;
  pub const CCC11: u8 = 15;
  pub const CCC12: u8 = 16;
  pub const CCC13: u8 = 17;
  pub const CCC14: u8 = 23;
  pub const CCC15: u8 = 18;
  pub const CCC16: u8 = 19;
  pub const CCC17: u8 = 20;
  pub const CCC18: u8 = 21;
  pub const CCC19: u8 = 14;
  pub const CCC20: u8 = 24;
  pub const CCC21: u8 = 12;
  pub const CCC22: u8 = 25;
  pub const CCC23: u8 = 13;
  pub const CCC24: u8 = 10;
  pub const CCC25: u8 = 11;
  pub const CCC26: u8 = 26;

  pub const CCC27: u8 = 28;
  pub const CCC28: u8 = 29;
  pub const CCC29: u8 = 30;
  pub const CCC30: u8 = 31;
  pub const CCC31: u8 = 32;
  pub const CCC32: u8 = 33;
  pub const CCC33: u8 = 27;
  pub const CCC34: u8 = 34;
  pub const CCC35: u8 = 35;

  pub const CCC36: u8 = 36;

  pub const CCC84: u8 = 0;
  pub const CCC91: u8 = 0;

  pub const CCC103: u8 = 3;
  pub const CCC107: u8 = 107;

  pub const CCC118: u8 = 118;
  pub const CCC122: u8 = 122;

  pub const CCC129: u8 = 129;
  pub const CCC130: u8 = 132;
  pub const CCC132: u8 = 131;
}

#[rustfmt::skip]
static MODIFIED_COMBINING_CLASS: &[u8; 256] = &[
    combining_class::NotReordered,
    combining_class::Overlay,
    2, 3, 4, 5, 6,
    combining_class::Nukta,
    combining_class::KanaVoicing,
    combining_class::Virama,


    modified_combining_class::CCC10,
    modified_combining_class::CCC11,
    modified_combining_class::CCC12,
    modified_combining_class::CCC13,
    modified_combining_class::CCC14,
    modified_combining_class::CCC15,
    modified_combining_class::CCC16,
    modified_combining_class::CCC17,
    modified_combining_class::CCC18,
    modified_combining_class::CCC19,
    modified_combining_class::CCC20,
    modified_combining_class::CCC21,
    modified_combining_class::CCC22,
    modified_combining_class::CCC23,
    modified_combining_class::CCC24,
    modified_combining_class::CCC25,
    modified_combining_class::CCC26,


    modified_combining_class::CCC27,
    modified_combining_class::CCC28,
    modified_combining_class::CCC29,
    modified_combining_class::CCC30,
    modified_combining_class::CCC31,
    modified_combining_class::CCC32,
    modified_combining_class::CCC33,
    modified_combining_class::CCC34,
    modified_combining_class::CCC35,


    modified_combining_class::CCC36,

    37, 38, 39,
    40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 58, 59,
    60, 61, 62, 63, 64, 65, 66, 67, 68, 69, 70, 71, 72, 73, 74, 75, 76, 77, 78, 79,
    80, 81, 82, 83,


    modified_combining_class::CCC84,
    85, 86, 87, 88, 89, 90,
    modified_combining_class::CCC91,
    92, 93, 94, 95, 96, 97, 98, 99, 100, 101, 102,


    modified_combining_class::CCC103,
    104, 105, 106,
    modified_combining_class::CCC107,
    108, 109, 110, 111, 112, 113, 114, 115, 116, 117,


    modified_combining_class::CCC118,
    119, 120, 121,
    modified_combining_class::CCC122,
    123, 124, 125, 126, 127, 128,


    modified_combining_class::CCC129,
    modified_combining_class::CCC130,
    131,
    modified_combining_class::CCC132,
    133, 134, 135, 136, 137, 138, 139,


    140, 141, 142, 143, 144, 145, 146, 147, 148, 149,
    150, 151, 152, 153, 154, 155, 156, 157, 158, 159,
    160, 161, 162, 163, 164, 165, 166, 167, 168, 169,
    170, 171, 172, 173, 174, 175, 176, 177, 178, 179,
    180, 181, 182, 183, 184, 185, 186, 187, 188, 189,
    190, 191, 192, 193, 194, 195, 196, 197, 198, 199,

    combining_class::AttachedBelowLeft,
    201,
    combining_class::AttachedBelow,
    203, 204, 205, 206, 207, 208, 209, 210, 211, 212, 213,
    combining_class::AttachedAbove,
    215,
    combining_class::AttachedAboveRight,
    217,
    combining_class::BelowLeft,
    219,
    combining_class::Below,
    221,
    combining_class::BelowRight,
    223,
    combining_class::Left,
    225,
    combining_class::Right,
    227,
    combining_class::AboveLeft,
    229,
    combining_class::Above,
    231,
    combining_class::AboveRight,
    combining_class::DoubleBelow,
    combining_class::DoubleAbove,
    235, 236, 237, 238, 239,
    combining_class::IotaSubscript,
    241, 242, 243, 244, 245, 246, 247, 248, 249, 250, 251, 252, 253, 254,
    combining_class::Invalid,
];

pub trait CharExt {
  fn script(self) -> Script;

  fn general_category(self) -> GeneralCategory;

  fn space_fallback(self) -> hb_unicode_funcs_t::space_t;

  fn combining_class(self) -> u8;

  fn modified_combining_class(self) -> u8;

  fn mirrored(self) -> Option<Codepoint>;

  fn is_emoji_extended_pictographic(&self) -> crate::explicit_answers::Pictograph;

  fn is_default_ignorable(&self) -> crate::explicit_answers::DefaultHandling;

  fn is_variation_selector(&self) -> crate::explicit_answers::VariationRole;

  fn vertical(self) -> Option<Codepoint>;
}

impl CharExt for Codepoint {
  fn script(self) -> Script {
    let script = _hb_ucd_sc(self)
      .and_then(|index| super::unicode_table::entry(&_hb_ucd_sc_map, u32::from(index)));

    match script {
      Ok(value) => value,
      Err(super::unicode_table::MissingProperty) => super::common::script::UNKNOWN,
    }
  }

  fn general_category(self) -> GeneralCategory {
    GeneralCategory(match _hb_ucd_gc(self) {
      Ok(category) => category,
      Err(super::unicode_table::MissingProperty) => 2,
    })
  }

  fn space_fallback(self) -> hb_unicode_funcs_t::space_t {
    use hb_unicode_funcs_t::*;

    match self {
      0x0020 => SPACE,
      0x00A0 => SPACE,
      0x2000 => SPACE_EM_2,
      0x2001 => SPACE_EM,
      0x2002 => SPACE_EM_2,
      0x2003 => SPACE_EM,
      0x2004 => SPACE_EM_3,
      0x2005 => SPACE_EM_4,
      0x2006 => SPACE_EM_6,
      0x2007 => SPACE_FIGURE,
      0x2008 => SPACE_PUNCTUATION,
      0x2009 => SPACE_EM_5,
      0x200A => SPACE_EM_16,
      0x202F => SPACE_NARROW,
      0x205F => SPACE_4_EM_18,
      0x3000 => SPACE_EM,
      _ => NOT_SPACE,
    }
  }

  fn combining_class(self) -> u8 {
    match _hb_ucd_ccc(self) {
      Ok(value) => value,
      Err(super::unicode_table::MissingProperty) => 0,
    }
  }

  fn modified_combining_class(self) -> u8 {
    let u = self;

    match u {
      0x1A60 => return 254,
      _ => {}
    }

    match u {
      0x0FC6 => return 254,
      _ => {}
    }

    match u {
      0x0F39 => return 127,
      _ => {}
    }

    let k = u.combining_class();

    *match MODIFIED_COMBINING_CLASS.font_record(u64::from(k)) {
      Ok(item) => item,
      Err(_out_of_bounds) => return k,
    }
  }

  fn mirrored(self) -> Option<Codepoint> {
    let delta = match _hb_ucd_bmg(self) {
      Ok(value) => value,
      Err(super::unicode_table::MissingProperty) => 0,
    };

    match delta {
      0 => None,
      _ => Some({
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(
          ({
            let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, i32>(self);
            migrated_value
          })
          .wrapping_add({
            let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, i32>(delta);
            migrated_value
          }),
        );
        migrated_value
      }),
    }
  }

  fn is_emoji_extended_pictographic(&self) -> crate::explicit_answers::Pictograph {
    crate::explicit_answers::Pictograph::from(matches!(
      super::unicode_emoji_table::_hb_emoji_is_Extended_Pictographic_u8(*self),
      Ok(1)
    ))
  }

  #[doc = " Default_Ignorable codepoints:"]
  #[doc = ""]
  #[doc = " Note: While U+115F, U+1160, U+3164 and U+FFA0 are Default_Ignorable,"]
  #[doc = " we do NOT want to hide them, as the way Uniscribe has implemented them"]
  #[doc = " is with regular spacing glyphs, and that's the way fonts are made to work."]
  #[doc = " As such, we make exceptions for those four."]
  #[doc = " Also ignoring U+1BCA0..1BCA3. https://github.com/harfbuzz/harfbuzz/issues/503"]
  #[doc = ""]
  #[doc = " Unicode 14.0:"]
  #[doc = " $ grep '; Default_Ignorable_Code_Point ' DerivedCoreProperties.txt | sed 's/;.*#/#/'"]
  #[doc = " 00AD          # Cf       SOFT HYPHEN"]
  #[doc = " 034F          # Mn       COMBINING GRAPHEME JOINER"]
  #[doc = " 061C          # Cf       ARABIC LETTER MARK"]
  #[doc = " 115F..1160    # Lo   [2] HANGUL CHOSEONG FILLER..HANGUL JUNGSEONG FILLER"]
  #[doc = " 17B4..17B5    # Mn   [2] KHMER VOWEL INHERENT AQ..KHMER VOWEL INHERENT AA"]
  #[doc = " 180B..180D    # Mn   [3] MONGOLIAN FREE VARIATION SELECTOR ONE..MONGOLIAN FREE VARIATION SELECTOR THREE"]
  #[doc = " 180E          # Cf       MONGOLIAN VOWEL SEPARATOR"]
  #[doc = " 180F          # Mn       MONGOLIAN FREE VARIATION SELECTOR FOUR"]
  #[doc = " 200B..200F    # Cf   [5] ZERO WIDTH SPACE..RIGHT-TO-LEFT MARK"]
  #[doc = " 202A..202E    # Cf   [5] LEFT-TO-RIGHT EMBEDDING..RIGHT-TO-LEFT OVERRIDE"]
  #[doc = " 2060..2064    # Cf   [5] WORD JOINER..INVISIBLE PLUS"]
  #[doc = " 2065          # Cn       <reserved-2065>"]
  #[doc = " 2066..206F    # Cf  [10] LEFT-TO-RIGHT ISOLATE..NOMINAL DIGIT SHAPES"]
  #[doc = " 3164          # Lo       HANGUL FILLER"]
  #[doc = " FE00..FE0F    # Mn  [16] VARIATION SELECTOR-1..VARIATION SELECTOR-16"]
  #[doc = " FEFF          # Cf       ZERO WIDTH NO-BREAK SPACE"]
  #[doc = " FFA0          # Lo       HALFWIDTH HANGUL FILLER"]
  #[doc = " FFF0..FFF8    # Cn   [9] <reserved-FFF0>..<reserved-FFF8>"]
  #[doc = " 1BCA0..1BCA3  # Cf   [4] SHORTHAND FORMAT LETTER OVERLAP..SHORTHAND FORMAT UP STEP"]
  #[doc = " 1D173..1D17A  # Cf   [8] MUSICAL SYMBOL BEGIN BEAM..MUSICAL SYMBOL END PHRASE"]
  #[doc = " E0000         # Cn       <reserved-E0000>"]
  #[doc = " E0001         # Cf       LANGUAGE TAG"]
  #[doc = " E0002..E001F  # Cn  [30] <reserved-E0002>..<reserved-E001F>"]
  #[doc = " E0020..E007F  # Cf  [96] TAG SPACE..CANCEL TAG"]
  #[doc = " E0080..E00FF  # Cn [128] <reserved-E0080>..<reserved-E00FF>"]
  #[doc = " E0100..E01EF  # Mn [240] VARIATION SELECTOR-17..VARIATION SELECTOR-256"]
  #[doc = " E01F0..E0FFF  # Cn [3600] <reserved-E01F0>..<reserved-E0FFF>"]
  fn is_default_ignorable(&self) -> crate::explicit_answers::DefaultHandling {
    crate::explicit_answers::DefaultHandling::from(matches!(*self,
      0x00AD | 0x034F | 0x061C | 0x17B4..=0x17B5 | 0x180B..=0x180E |
      0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x206F |
      0xFE00..=0xFE0F | 0xFEFF | 0xFFF0..=0xFFF8 | 0x1D173..=0x1D17A | 0xE0000..=0xE0FFF
    ))
  }

  fn is_variation_selector(&self) -> crate::explicit_answers::VariationRole {
    crate::explicit_answers::VariationRole::from(
      matches!(*self, 0xFE00..=0xFE0F | 0xE0100..=0xE01EF),
    )
  }

  fn vertical(self) -> Option<Codepoint> {
    Some(match u32::wrapping_shr(self, 8_u32) {
      0x20 => match self {
        0x2013 => 0xfe32,
        0x2014 => 0xfe31,
        0x2025 => 0xfe30,
        0x2026 => 0xfe19,
        _ => return None,
      },
      0x30 => match self {
        0x3001 => 0xfe11,
        0x3002 => 0xfe12,
        0x3008 => 0xfe3f,
        0x3009 => 0xfe40,
        0x300a => 0xfe3d,
        0x300b => 0xfe3e,
        0x300c => 0xfe41,
        0x300d => 0xfe42,
        0x300e => 0xfe43,
        0x300f => 0xfe44,
        0x3010 => 0xfe3b,
        0x3011 => 0xfe3c,
        0x3014 => 0xfe39,
        0x3015 => 0xfe3a,
        0x3016 => 0xfe17,
        0x3017 => 0xfe18,
        _ => return None,
      },
      0xfe => match self {
        0xfe4f => 0xfe34,
        _ => return None,
      },
      0xff => match self {
        0xff01 => 0xfe15,
        0xff08 => 0xfe35,
        0xff09 => 0xfe36,
        0xff0c => 0xfe10,
        0xff1a => 0xfe13,
        0xff1b => 0xfe14,
        0xff1f => 0xfe16,
        0xff3b => 0xfe47,
        0xff3d => 0xfe48,
        0xff3f => 0xfe33,
        0xff5b => 0xfe37,
        0xff5d => 0xfe38,
        _ => return None,
      },
      _ => return None,
    })
  }
}

const S_BASE: u32 = 0xAC00;
const L_BASE: u32 = 0x1100;
const V_BASE: u32 = 0x1161;
const T_BASE: u32 = 0x11A7;
const L_COUNT: u32 = 19;
const V_COUNT: u32 = 21;
const T_COUNT: u32 = 28;
const N_COUNT: u32 = V_COUNT * T_COUNT;
const S_COUNT: u32 = L_COUNT * N_COUNT;

#[must_use]
pub fn compose(
  crate::arguments::Composition { base: a, next: b }: crate::arguments::Composition,
) -> Result<Option<Codepoint>, console_core_never::Never> {
  match compose_hangul(crate::arguments::Composition { base: a, next: b }) {
    Ok(Some(ab)) => {
      return Ok(Some(ab));
    }
    Ok(None) => {}
  }

  let u: u32;

  match Requirements::from((a & 0xFFFF_F800, b & 0xFFFF_FF80) == (0, 0x0300)) {
    Requirements::Met => {
      let Ok(k) = HB_CODEPOINT_ENCODE3_11_7_14(crate::arguments::PackedFields {
        high: a,
        middle: b,
        low: 0,
      });
      let v = _hb_ucd_dm2_u32_map
        .binary_search_by(|probe| {
          let key = probe
            & ({
              let Ok(explicit_value) =
                HB_CODEPOINT_ENCODE3_11_7_14(crate::arguments::PackedFields {
                  high: 0x001F_FFFF,
                  middle: 0x001F_FFFF,
                  low: 0,
                });
              explicit_value
            });
          key.cmp(&k)
        })
        .map_or_else(|_insertion_position| None, Some)
        .and_then(|index| {
          <[_]>::get(&_hb_ucd_dm2_u32_map, {
            let Ok(position) = console_core_number_conversion::index(index);
            position
          })
          .copied()
        });

      match v {
        Some(value) => {
          u = {
            let Ok(explicit_value) = HB_CODEPOINT_DECODE3_11_7_14_3(value);
            explicit_value
          };
        }
        None => return Ok(None),
      }
    }
    Requirements::Unmet => {
      let Ok(k) = HB_CODEPOINT_ENCODE3(crate::arguments::PackedFields {
        high: a,
        middle: b,
        low: 0,
      });
      let v = _hb_ucd_dm2_u64_map
        .binary_search_by(|probe| {
          let key = probe
            & ({
              let Ok(explicit_value) = HB_CODEPOINT_ENCODE3(crate::arguments::PackedFields {
                high: 0x001F_FFFF,
                middle: 0x001F_FFFF,
                low: 0,
              });
              explicit_value
            });
          key.cmp(&k)
        })
        .map_or_else(|_insertion_position| None, Some)
        .and_then(|index| {
          <[_]>::get(&_hb_ucd_dm2_u64_map, {
            let Ok(position) = console_core_number_conversion::index(index);
            position
          })
          .copied()
        });

      match v {
        Some(value) => {
          u = {
            let Ok(explicit_value) = HB_CODEPOINT_DECODE3_3(value);
            explicit_value
          };
        }
        None => return Ok(None),
      }
    }
  }

  Ok(match Equality::from(u == 0) {
    Equality::Equal => None,
    Equality::Unequal => Some(u),
  })
}

#[must_use]
fn compose_hangul(
  crate::arguments::Composition { base: a, next: b }: crate::arguments::Composition,
) -> Result<Option<Codepoint>, ::console_core_never::Never> {
  let leading = a.wrapping_sub(L_BASE);
  let vowel = b.wrapping_sub(V_BASE);
  let syllable = a.wrapping_sub(S_BASE);
  let trailing = b.wrapping_sub(T_BASE);

  Ok(match (leading, vowel, syllable, trailing) {
    (..L_COUNT, ..V_COUNT, ..) => Some(
      S_BASE
        .wrapping_add(leading.wrapping_mul(N_COUNT))
        .wrapping_add(vowel.wrapping_mul(T_COUNT)),
    ),
    (_, _, ..S_COUNT, ..T_COUNT) => {
      (syllable.wrapping_rem(T_COUNT) == 0).then(|| a.wrapping_add(trailing))
    }
    _ => None,
  })
}

#[must_use]
pub fn decompose(
  ab: Codepoint,
) -> Result<Option<(Codepoint, Codepoint)>, console_core_never::Never> {
  match decompose_hangul(ab) {
    Ok(Some(pair)) => return Ok(Some(pair)),
    Ok(None) => {}
  }

  let mapping = match _hb_ucd_dm(ab) {
    Ok(value) => value,
    Err(super::unicode_table::MissingProperty) => return Ok(None),
  };
  let Ok(mut i) = console_core_number_conversion::fitted::<_, u64>(mapping);

  match i {
    0 => return Ok(None),
    _ => {}
  }

  i = i.wrapping_sub(1);

  let Ok(fixed_index) = console_core_number_conversion::fixed_index(_hb_ucd_dm1_p0_map.len());

  match LowerBound::from(
    i < fixed_index.wrapping_add({
      let Ok(length) = console_core_number_conversion::fixed_index(_hb_ucd_dm1_p2_map.len());
      length
    }),
  ) {
    LowerBound::Below => {
      let Ok(len_count) = console_core_number_conversion::fixed_index(_hb_ucd_dm1_p0_map.len());
      let a = match LowerBound::from(i < len_count) {
        LowerBound::Below => {
          let Ok(migrated_value) =
            console_core_number_conversion::wrapped::<_, u32>(*match _hb_ucd_dm1_p0_map
              .font_record(i)
            {
              Ok(element) => element,
              Err(_out_of_bounds) => return Ok(None),
            });
          migrated_value
        }
        LowerBound::NotBelow => {
          let j = i.wrapping_sub(len_count);
          let glyph = match _hb_ucd_dm1_p2_map.font_record(j) {
            Ok(value) => *value,
            Err(_out_of_bounds) => return Ok(None),
          };
          let Ok(offset) = console_core_number_conversion::wrapped::<_, u32>(glyph);
          0x20000 | offset
        }
      };
      return Ok(Some((a, 0)));
    }
    LowerBound::NotBelow => {}
  }

  {
    let amount = {
      let Ok(length) = console_core_number_conversion::fixed_index(_hb_ucd_dm1_p0_map.len());
      length
    }
    .wrapping_add({
      let Ok(length) = console_core_number_conversion::fixed_index(_hb_ucd_dm1_p2_map.len());
      length
    });
    i = i.wrapping_sub(amount);
  };

  match LowerBound::from(
    i < {
      let Ok(length) = console_core_number_conversion::fixed_index(_hb_ucd_dm2_u32_map.len());
      length
    },
  ) {
    LowerBound::Below => {
      let v = *match _hb_ucd_dm2_u32_map.font_record(i) {
        Ok(element) => element,
        Err(_out_of_bounds) => return Ok(None),
      };
      let Ok(a) = HB_CODEPOINT_DECODE3_11_7_14_1(v);
      let Ok(b) = HB_CODEPOINT_DECODE3_11_7_14_2(v);
      return Ok(Some((a, b)));
    }
    LowerBound::NotBelow => {}
  }

  {
    let amount = {
      let Ok(length) = console_core_number_conversion::fixed_index(_hb_ucd_dm2_u32_map.len());
      length
    };
    i = i.wrapping_sub(amount);
  };

  decompose_hb_codepoint_decode3(i)
}

fn decompose_hb_codepoint_decode3(
  i: u64,
) -> Result<Option<(Codepoint, Codepoint)>, console_core_never::Never> {
  let v = *match _hb_ucd_dm2_u64_map.font_record(i) {
    Ok(element) => element,
    Err(_out_of_bounds) => return Ok(None),
  };
  let Ok(a) = HB_CODEPOINT_DECODE3_1(v);
  let Ok(b) = HB_CODEPOINT_DECODE3_2(v);

  Ok(Some((a, b)))
}

#[must_use]
pub fn decompose_hangul(
  ab: Codepoint,
) -> Result<Option<(Codepoint, Codepoint)>, console_core_never::Never> {
  let si = ab.wrapping_sub(S_BASE);

  match crate::explicit_answers::Minimum::from(si >= S_COUNT) {
    crate::explicit_answers::Minimum::Reached => return Ok(None),
    crate::explicit_answers::Minimum::NotReached => {}
  }

  let (a, b) = match Equality::from(si.wrapping_rem(T_COUNT) == 0) {
    Equality::Unequal => (
      u32::wrapping_add(S_BASE, u32::wrapping_mul(si.wrapping_div(T_COUNT), T_COUNT)),
      u32::wrapping_add(T_BASE, si.wrapping_rem(T_COUNT)),
    ),
    Equality::Equal => (
      u32::wrapping_add(L_BASE, si.wrapping_div(N_COUNT)),
      u32::wrapping_add(V_BASE, si.wrapping_rem(N_COUNT).wrapping_div(T_COUNT)),
    ),
  };

  Ok(Some((a, b)))
}

pub mod hb_gc {
  pub const HB_UNICODE_GENERAL_CATEGORY_FORMAT: u32 = 1;
  pub const HB_UNICODE_GENERAL_CATEGORY_UNASSIGNED: u32 = 2;
  pub const HB_UNICODE_GENERAL_CATEGORY_PRIVATE_USE: u32 = 3;
  pub const HB_UNICODE_GENERAL_CATEGORY_LOWERCASE_LETTER: u32 = 5;
  pub const HB_UNICODE_GENERAL_CATEGORY_MODIFIER_LETTER: u32 = 6;
  pub const HB_UNICODE_GENERAL_CATEGORY_OTHER_LETTER: u32 = 7;
  pub const HB_UNICODE_GENERAL_CATEGORY_TITLECASE_LETTER: u32 = 8;
  pub const HB_UNICODE_GENERAL_CATEGORY_UPPERCASE_LETTER: u32 = 9;
  pub const HB_UNICODE_GENERAL_CATEGORY_SPACING_MARK: u32 = 10;
  pub const HB_UNICODE_GENERAL_CATEGORY_ENCLOSING_MARK: u32 = 11;
  pub const HB_UNICODE_GENERAL_CATEGORY_NON_SPACING_MARK: u32 = 12;
  pub const HB_UNICODE_GENERAL_CATEGORY_DECIMAL_NUMBER: u32 = 13;
  pub const HB_UNICODE_GENERAL_CATEGORY_LETTER_NUMBER: u32 = 14;
  pub const HB_UNICODE_GENERAL_CATEGORY_OTHER_NUMBER: u32 = 15;
  pub const HB_UNICODE_GENERAL_CATEGORY_CURRENCY_SYMBOL: u32 = 23;
  pub const HB_UNICODE_GENERAL_CATEGORY_MODIFIER_SYMBOL: u32 = 24;
  pub const HB_UNICODE_GENERAL_CATEGORY_MATH_SYMBOL: u32 = 25;
  pub const HB_UNICODE_GENERAL_CATEGORY_OTHER_SYMBOL: u32 = 26;
  pub const HB_UNICODE_GENERAL_CATEGORY_SPACE_SEPARATOR: u32 = 29;
}

#[cfg(test)]
mod tests {
  use super::{CharExt, compose_hangul, decompose_hangul};
  use crate::arguments::Composition;
  use crate::explicit_answers::{DefaultHandling, VariationRole};

  #[test]
  fn every_precomposed_hangul_syllable_round_trips() -> Result<(), &'static str> {
    for syllable in 0xAC00..=0xD7A3 {
      let Ok(pair) = decompose_hangul(syllable);
      let (base, next) = pair.ok_or("missing Hangul decomposition")?;
      let Ok(composed) = compose_hangul(Composition { base, next });
      assert_eq!(composed, Some(syllable));
    }

    Ok(())
  }

  #[test]
  fn hangul_composition_rejects_out_of_range_jamo_and_a_second_final() {
    for (base, next) in [
      (0x10FF, 0x1161),
      (0x1113, 0x1161),
      (0x1100, 0x1160),
      (0x1100, 0x1176),
      (0xAC01, 0x11A8),
      (0xAC00, 0x11C3),
      (0xD7A4, 0x11A8),
    ] {
      let Ok(composed) = compose_hangul(Composition { base, next });
      assert_eq!(composed, None);
    }
  }

  #[test]
  fn variation_selectors_are_a_subset_of_default_ignorables() {
    for code in [0xFE00_u32, 0xFE0F, 0xE0100, 0xE01EF] {
      assert_eq!(code.is_variation_selector(), VariationRole::Selector);
      assert_eq!(code.is_default_ignorable(), DefaultHandling::Ignorable);
    }

    for code in [0x200B_u32, 0xFEFF, 0xE00FF, 0xE01F0] {
      assert_eq!(code.is_variation_selector(), VariationRole::Other);
      assert_eq!(code.is_default_ignorable(), DefaultHandling::Ignorable);
    }
  }
}
