use crate::explicit_answers::{CursorEnd, Emptiness, Flow, Orientation, Requirements};
use console_core_arithmetic::WithinLimitsSubtract;
use console_core_never::Never;
use core::{
  ops::{Bound, RangeBounds},
  str::FromStr,
};

use console_core_font_reading::types::Tag;

use super::text_parser::TextParser;

pub const HB_FEATURE_GLOBAL_START: u32 = 0;
pub const HB_FEATURE_GLOBAL_END: u32 = u32::MAX;

#[doc = " Defines the direction in which text is to be read."]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Direction {
  #[doc = " Initial, unset direction."]
  Invalid,
  #[doc = " Text is set horizontally from left to right."]
  LeftToRight,
  #[doc = " Text is set horizontally from right to left."]
  RightToLeft,
  #[doc = " Text is set vertically from top to bottom."]
  TopToBottom,
  #[doc = " Text is set vertically from bottom to top."]
  BottomToTop,
}

impl Direction {
  #[inline]
  #[must_use]
  pub(crate) fn is_horizontal(self) -> Result<Orientation, Never> {
    Ok(Orientation::from(match self {
      Direction::Invalid => false,
      Direction::LeftToRight => true,
      Direction::RightToLeft => true,
      Direction::TopToBottom => false,
      Direction::BottomToTop => false,
    }))
  }

  #[inline]
  #[must_use]
  pub(crate) fn is_vertical(self) -> Result<Orientation, Never> {
    let Ok(is_horizontal) = self.is_horizontal();

    Ok(match is_horizontal {
      Orientation::Vertical => Orientation::Vertical,
      Orientation::Horizontal => Orientation::Horizontal,
    })
  }

  #[inline]
  #[must_use]
  pub(crate) fn is_forward(self) -> Result<Flow, Never> {
    Ok(Flow::from(match self {
      Direction::Invalid => false,
      Direction::LeftToRight => true,
      Direction::RightToLeft => false,
      Direction::TopToBottom => true,
      Direction::BottomToTop => false,
    }))
  }

  #[inline]
  #[must_use]
  pub(crate) fn is_backward(self) -> Result<Flow, Never> {
    let Ok(is_forward) = self.is_forward();

    Ok(match is_forward {
      Flow::Backward => Flow::Backward,
      Flow::Forward => Flow::Forward,
    })
  }

  #[inline]
  #[must_use]
  pub(crate) fn reverse(self) -> Result<Self, Never> {
    Ok(match self {
      Direction::Invalid => Direction::Invalid,
      Direction::LeftToRight => Direction::RightToLeft,
      Direction::RightToLeft => Direction::LeftToRight,
      Direction::TopToBottom => Direction::BottomToTop,
      Direction::BottomToTop => Direction::TopToBottom,
    })
  }

  #[must_use]
  pub(crate) fn from_script(script: Script) -> Result<Option<Self>, Never> {
    Ok(match script {
      script::ARABIC
      | script::HEBREW
      | script::SYRIAC
      | script::THAANA
      | script::CYPRIOT
      | script::KHAROSHTHI
      | script::PHOENICIAN
      | script::NKO
      | script::LYDIAN
      | script::AVESTAN
      | script::IMPERIAL_ARAMAIC
      | script::INSCRIPTIONAL_PAHLAVI
      | script::INSCRIPTIONAL_PARTHIAN
      | script::OLD_SOUTH_ARABIAN
      | script::OLD_TURKIC
      | script::SAMARITAN
      | script::MANDAIC
      | script::MEROITIC_CURSIVE
      | script::MEROITIC_HIEROGLYPHS
      | script::MANICHAEAN
      | script::MENDE_KIKAKUI
      | script::NABATAEAN
      | script::OLD_NORTH_ARABIAN
      | script::PALMYRENE
      | script::PSALTER_PAHLAVI
      | script::HATRAN
      | script::ADLAM
      | script::HANIFI_ROHINGYA
      | script::OLD_SOGDIAN
      | script::SOGDIAN
      | script::ELYMAIC
      | script::CHORASMIAN
      | script::YEZIDI
      | script::OLD_UYGHUR
      | script::GARAY
      | script::SIDETIC => Some(Direction::RightToLeft),

      script::OLD_HUNGARIAN | script::OLD_ITALIC | script::RUNIC | script::TIFINAGH => None,

      _ => Some(Direction::LeftToRight),
    })
  }
}

impl Default for Direction {
  #[inline]
  fn default() -> Self {
    Direction::Invalid
  }
}

impl FromStr for Direction {
  type Err = &'static str;

  fn from_str(s: &str) -> Result<Self, Self::Err> {
    let first = match s.as_bytes().first() {
      Some(byte) => byte,
      None => return Err("invalid direction"),
    };

    match first.to_ascii_lowercase() {
      b'l' => Ok(Direction::LeftToRight),
      b'r' => Ok(Direction::RightToLeft),
      b't' => Ok(Direction::TopToBottom),
      b'b' => Ok(Direction::BottomToTop),
      _ => Err("invalid direction"),
    }
  }
}

#[doc = " A language tag."]
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Language(console_core_bytes::Bytes);

impl Language {
  #[doc = " Creates a new language from the given bytes."]
  #[inline]
  #[must_use]
  pub fn new(bytes: impl AsRef<[u8]>) -> Result<Option<Self>, Never> {
    let bytes_2 = bytes.as_ref();

    Ok((!bytes_2.is_empty()).then(|| {
      let Ok(explicit_value) = Language::from_bytes(bytes_2);
      explicit_value
    }))
  }

  #[doc = " Returns the language as bytes."]
  #[inline]
  #[must_use]
  pub fn as_bytes(&self) -> Result<&[u8], Never> {
    Ok(&self.0)
  }

  #[doc = " Returns the language as a string."]
  #[inline]
  #[must_use]
  pub fn as_str(&self) -> Result<&str, Never> {
    Ok(match core::str::from_utf8(&self.0) {
      Ok(value) => value,
      Err(_invalid_utf8) => Default::default(),
    })
  }

  #[must_use]
  fn from_bytes(bytes: &[u8]) -> Result<Self, Never> {
    Ok(match bytes {
      [] => Language(console_core_bytes::Bytes::default()),
      [_, ..] => {
        let mut bytes_2 = bytes.to_vec();

        bytes_2.make_ascii_lowercase();

        for byte in &mut bytes_2 {
          match byte {
            b'_' => *byte = b'-',
            _ => {}
          }
        }

        Language(console_core_bytes::Bytes::from(bytes_2))
      }
    })
  }
}

impl FromStr for Language {
  type Err = &'static str;

  fn from_str(s: &str) -> Result<Self, Self::Err> {
    match Emptiness::from(s.is_empty()) {
      Emptiness::NonEmpty => Ok({
        let Ok(explicit_value) = Language::from_bytes(s.as_bytes());
        explicit_value
      }),
      Emptiness::Empty => Err("invalid language"),
    }
  }
}

fn parse_feature_settings(
  p: &mut TextParser,
  tag: Tag,
  mut value: u32,
) -> Result<Option<Feature>, Never> {
  let (start, end) = match crate::explicit_answers::Presence::from(
    ({
      let Ok(explicit_value) = p.consume_byte(b'[');
      explicit_value
    })
    .is_some(),
  ) {
    crate::explicit_answers::Presence::Present => {
      let Ok(range) = feature_range(p);

      match range {
        Some(bounds) => bounds,
        None => return Ok(None),
      }
    }
    crate::explicit_answers::Presence::Absent => (0, u32::MAX),
  };

  let had_equal = ({
    let Ok(explicit_value) = p.consume_byte(b'=');
    explicit_value
  })
  .is_some();
  let Ok(value1) = parse_consume_i(p);

  match (
    Requirements::from(had_equal),
    Requirements::from(value1.is_none()),
  ) {
    (Requirements::Met, Requirements::Met) => return Ok(None),
    (Requirements::Unmet, _) | (_, Requirements::Unmet) => {}
  }

  let Ok(at_end) = parse_at_end(p, &mut value, value1);

  match at_end {
    CursorEnd::BeforeEnd => return Ok(None),
    CursorEnd::End => {}
  }

  Ok(Some(Feature {
    tag,
    value,
    start,
    end,
  }))
}

fn parse_consume_i(p: &mut TextParser) -> Result<Option<i32>, Never> {
  let Ok(number) = p.consume_i32();
  Ok(match number {
    Some(parsed) => Some(parsed),
    None => {
      let Ok(setting) = p.consume_switch();
      setting
    }
  })
}

fn parse_at_end(
  p: &mut TextParser,
  value: &mut u32,
  value1: Option<i32>,
) -> Result<CursorEnd, Never> {
  match value1 {
    Some(parsed_value) => {
      let Ok(value1_u32) = console_core_number_conversion::wrapped::<_, u32>(parsed_value);
      *value = value1_u32;
    }
    None => {}
  }

  let Ok(()) = p.skip_spaces();

  p.at_end()
}

fn parse_feature_end(p: &mut TextParser) -> Result<u32, console_core_never::Never> {
  let Ok(()) = p.advance(1);
  let Ok(parsed) = p.consume_i32();
  let end = match parsed {
    Some(value) => value,
    None => -1,
  };
  let Ok(limit) = console_core_number_conversion::wrapped::<_, u32>(end);
  Ok(limit)
}

fn feature_range(p: &mut TextParser) -> Result<Option<(u32, u32)>, console_core_never::Never> {
  let Ok(start_opt) = p.consume_i32();
  let Ok(start) = console_core_number_conversion::wrapped::<_, u32>(match start_opt {
    Some(present) => present,
    None => 0,
  });

  let Ok(end) = feature_range_start_opt(p, start_opt, start);

  (match p.consume_byte(b']') {
    Ok(Some(explicit_value)) => explicit_value,
    Ok(None) => return Ok(None),
  });

  Ok(Some((start, end)))
}

fn feature_range_start_opt(
  p: &mut TextParser,
  start_opt: Option<i32>,
  start: u32,
) -> core::result::Result<u32, Never> {
  Ok(
    match crate::explicit_answers::PatternMatch::from(matches!(
      {
        let Ok(explicit_value) = p.curr_byte();
        explicit_value
      },
      Some(b':' | b';')
    )) {
      crate::explicit_answers::PatternMatch::Matched => {
        let Ok(limit) = parse_feature_end(p);
        limit
      }
      crate::explicit_answers::PatternMatch::Mismatched => {
        match (
          Requirements::from(start_opt.is_some()),
          Requirements::from(start != HB_FEATURE_GLOBAL_END),
        ) {
          (Requirements::Met, Requirements::Met) => u32::wrapping_add(start, 1),
          (Requirements::Unmet, _) | (_, Requirements::Unmet) => u32::MAX,
        }
      }
    },
  )
}

#[cfg(test)]
mod tests_language {
  use super::*;
  use alloc::string::String;
  use alloc::vec::Vec;

  #[test]
  fn new_empty() {
    assert_eq!(
      ({
        let Ok(explicit_value) = Language::new("");
        explicit_value
      }),
      None
    );
  }

  #[test]
  fn new_basic() -> Result<(), &'static str> {
    let lang = match Language::new("en") {
      Ok(Some(read_value)) => read_value,
      Ok(None) => {
        return Err(::core::concat!(
          ::core::file!(),
          ":",
          ::core::line!(),
          ": expected Some, found None"
        ));
      }
    };
    assert_eq!(
      ({
        let Ok(explicit_value) = lang.as_str();
        explicit_value
      }),
      "en"
    );
    assert_eq!(
      ({
        let Ok(explicit_value) = lang.as_bytes();
        explicit_value
      }),
      b"en"
    );
    Ok(())
  }

  #[test]
  fn new_lowercases() -> Result<(), &'static str> {
    let lang = match Language::new("EN-US") {
      Ok(Some(read_value)) => read_value,
      Ok(None) => {
        return Err(::core::concat!(
          ::core::file!(),
          ":",
          ::core::line!(),
          ": expected Some, found None"
        ));
      }
    };
    assert_eq!(
      ({
        let Ok(explicit_value) = lang.as_str();
        explicit_value
      }),
      "en-us"
    );
    assert_eq!(
      ({
        let Ok(explicit_value) = lang.as_bytes();
        explicit_value
      }),
      b"en-us"
    );
    Ok(())
  }

  #[test]
  fn new_replaces_underscore() -> Result<(), &'static str> {
    let lang = match Language::new("en_US") {
      Ok(Some(read_value)) => read_value,
      Ok(None) => {
        return Err(::core::concat!(
          ::core::file!(),
          ":",
          ::core::line!(),
          ": expected Some, found None"
        ));
      }
    };
    assert_eq!(
      ({
        let Ok(explicit_value) = lang.as_str();
        explicit_value
      }),
      "en-us"
    );
    assert_eq!(
      ({
        let Ok(explicit_value) = lang.as_bytes();
        explicit_value
      }),
      b"en-us"
    );
    Ok(())
  }

  #[test]
  fn new_accepts_str() -> Result<(), &'static str> {
    let lang = match Language::new("zh-Hant") {
      Ok(Some(read_value)) => read_value,
      Ok(None) => {
        return Err(::core::concat!(
          ::core::file!(),
          ":",
          ::core::line!(),
          ": expected Some, found None"
        ));
      }
    };
    assert_eq!(
      ({
        let Ok(explicit_value) = lang.as_str();
        explicit_value
      }),
      "zh-hant"
    );
    Ok(())
  }

  #[test]
  fn new_accepts_byte_slice() -> Result<(), &'static str> {
    let lang = match Language::new(b"zh-Hant".as_slice()) {
      Ok(Some(read_value)) => read_value,
      Ok(None) => {
        return Err(::core::concat!(
          ::core::file!(),
          ":",
          ::core::line!(),
          ": expected Some, found None"
        ));
      }
    };
    assert_eq!(
      ({
        let Ok(explicit_value) = lang.as_str();
        explicit_value
      }),
      "zh-hant"
    );
    Ok(())
  }

  #[test]
  fn new_accepts_byte_array() -> Result<(), &'static str> {
    let lang = match Language::new(*b"zh-Hant") {
      Ok(Some(read_value)) => read_value,
      Ok(None) => {
        return Err(::core::concat!(
          ::core::file!(),
          ":",
          ::core::line!(),
          ": expected Some, found None"
        ));
      }
    };
    assert_eq!(
      ({
        let Ok(explicit_value) = lang.as_str();
        explicit_value
      }),
      "zh-hant"
    );
    Ok(())
  }

  #[test]
  fn new_accepts_string() -> Result<(), &'static str> {
    let lang = match Language::new(String::from("zh-Hant")) {
      Ok(Some(read_value)) => read_value,
      Ok(None) => {
        return Err(::core::concat!(
          ::core::file!(),
          ":",
          ::core::line!(),
          ": expected Some, found None"
        ));
      }
    };
    assert_eq!(
      ({
        let Ok(explicit_value) = lang.as_str();
        explicit_value
      }),
      "zh-hant"
    );
    Ok(())
  }

  #[test]
  fn new_accepts_vec() -> Result<(), &'static str> {
    let lang = match Language::new(Vec::from(b"zh-Hant".as_slice())) {
      Ok(Some(read_value)) => read_value,
      Ok(None) => {
        return Err(::core::concat!(
          ::core::file!(),
          ":",
          ::core::line!(),
          ": expected Some, found None"
        ));
      }
    };
    assert_eq!(
      ({
        let Ok(explicit_value) = lang.as_str();
        explicit_value
      }),
      "zh-hant"
    );
    Ok(())
  }

  #[test]
  fn new_matches_from_str() -> Result<(), &'static str> {
    for tag in ["en-US", "zh_Hant_TW"] {
      let parsed = Language::from_str(tag)?;
      assert_eq!(Language::new(tag), Ok(Some(parsed)));
    }

    Ok(())
  }

  #[test]
  fn new_empty_matches_from_str() {
    assert_eq!(
      ({
        let Ok(explicit_value) = Language::new("");
        explicit_value
      }),
      None
    );
    assert_eq!(Language::from_str(""), Err("invalid language"));
  }
}

#[doc = " A text script."]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct Script(pub(crate) Tag);

impl Script {
  #[inline]
  #[must_use]
  pub(crate) const fn from_bytes(bytes: &[u8; 4]) -> Result<Self, Never> {
    Ok(Script({
      let Ok(value) = Tag::new(bytes);
      value
    }))
  }

  #[doc = " Converts an ISO 15924 script tag to a corresponding `Script`."]
  #[must_use]
  pub const fn from_iso15924_tag(tag: Tag) -> Result<Option<Script>, Never> {
    let tag_2 = u32::from_be_bytes({
      let Ok(value) = tag.to_be_bytes();
      value
    });

    match tag_2 {
      0 => return Ok(None),
      _ => {}
    }

    let tag_3 = (tag_2 & 0xDFDF_DFDF) | 0x0020_2020;

    match tag_3 & 0xE0E0_E0E0 {
      0x4060_6060 => {}
      _ => return Ok(Some(script::UNKNOWN)),
    }

    Ok(Some(match &tag_3.to_be_bytes() {
      b"Qaai" => script::INHERITED,
      b"Qaac" => script::COPTIC,

      b"Aran" => script::ARABIC,
      b"Cyrs" => script::CYRILLIC,
      b"Geok" => script::GEORGIAN,
      b"Hans" | b"Hant" => script::HAN,
      b"Jamo" => script::HANGUL,
      b"Latf" | b"Latg" => script::LATIN,
      b"Syre" | b"Syrj" | b"Syrn" => script::SYRIAC,
      &t => Script({
        let Ok(value) = Tag::from_be_bytes(t);
        value
      }),
    }))
  }

  #[doc = " Returns script's tag."]
  #[inline]
  #[must_use]
  pub fn tag(&self) -> Result<Tag, Never> {
    Ok(self.0)
  }
}

impl FromStr for Script {
  type Err = &'static str;

  fn from_str(s: &str) -> Result<Self, Self::Err> {
    let tag = Tag::from_bytes_lossy(s.as_bytes());
    ({
      let Ok(explicit_value) = Script::from_iso15924_tag(tag);
      explicit_value
    })
    .ok_or("invalid script")
  }
}

#[doc = " Predefined scripts."]
pub mod script {
  #![expect(
    missing_docs,
    reason = "the registered script tags are identified by their ISO codes"
  )]

  use crate::Script;

  pub const COMMON: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Zyyy");
    explicit_value
  };
  pub const INHERITED: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Zinh");
    explicit_value
  };
  pub const ARABIC: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Arab");
    explicit_value
  };
  pub const ARMENIAN: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Armn");
    explicit_value
  };
  pub const BENGALI: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Beng");
    explicit_value
  };
  pub const CYRILLIC: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Cyrl");
    explicit_value
  };
  pub const DEVANAGARI: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Deva");
    explicit_value
  };
  pub const GEORGIAN: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Geor");
    explicit_value
  };
  pub const GREEK: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Grek");
    explicit_value
  };
  pub const GUJARATI: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Gujr");
    explicit_value
  };
  pub const GURMUKHI: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Guru");
    explicit_value
  };
  pub const HANGUL: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Hang");
    explicit_value
  };
  pub const HAN: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Hani");
    explicit_value
  };
  pub const HEBREW: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Hebr");
    explicit_value
  };
  pub const HIRAGANA: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Hira");
    explicit_value
  };
  pub const KANNADA: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Knda");
    explicit_value
  };
  pub const KATAKANA: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Kana");
    explicit_value
  };
  pub const LAO: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Laoo");
    explicit_value
  };
  pub const LATIN: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Latn");
    explicit_value
  };
  pub const MALAYALAM: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Mlym");
    explicit_value
  };
  pub const ORIYA: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Orya");
    explicit_value
  };
  pub const TAMIL: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Taml");
    explicit_value
  };
  pub const TELUGU: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Telu");
    explicit_value
  };
  pub const THAI: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Thai");
    explicit_value
  };

  pub const TIBETAN: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Tibt");
    explicit_value
  };

  pub const BOPOMOFO: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Bopo");
    explicit_value
  };
  pub const BRAILLE: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Brai");
    explicit_value
  };
  pub const CANADIAN_SYLLABICS: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Cans");
    explicit_value
  };
  pub const CHEROKEE: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Cher");
    explicit_value
  };
  pub const ETHIOPIC: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Ethi");
    explicit_value
  };
  pub const KHMER: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Khmr");
    explicit_value
  };
  pub const MONGOLIAN: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Mong");
    explicit_value
  };
  pub const MYANMAR: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Mymr");
    explicit_value
  };
  pub const OGHAM: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Ogam");
    explicit_value
  };
  pub const RUNIC: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Runr");
    explicit_value
  };
  pub const SINHALA: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Sinh");
    explicit_value
  };
  pub const SYRIAC: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Syrc");
    explicit_value
  };
  pub const THAANA: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Thaa");
    explicit_value
  };
  pub const YI: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Yiii");
    explicit_value
  };

  pub const DESERET: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Dsrt");
    explicit_value
  };
  pub const GOTHIC: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Goth");
    explicit_value
  };
  pub const OLD_ITALIC: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Ital");
    explicit_value
  };

  pub const BUHID: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Buhd");
    explicit_value
  };
  pub const HANUNOO: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Hano");
    explicit_value
  };
  pub const TAGALOG: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Tglg");
    explicit_value
  };
  pub const TAGBANWA: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Tagb");
    explicit_value
  };

  pub const CYPRIOT: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Cprt");
    explicit_value
  };
  pub const LIMBU: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Limb");
    explicit_value
  };
  pub const LINEAR_B: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Linb");
    explicit_value
  };
  pub const OSMANYA: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Osma");
    explicit_value
  };
  pub const SHAVIAN: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Shaw");
    explicit_value
  };
  pub const TAI_LE: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Tale");
    explicit_value
  };
  pub const UGARITIC: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Ugar");
    explicit_value
  };

  pub const BUGINESE: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Bugi");
    explicit_value
  };
  pub const COPTIC: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Copt");
    explicit_value
  };
  pub const GLAGOLITIC: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Glag");
    explicit_value
  };
  pub const KHAROSHTHI: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Khar");
    explicit_value
  };
  pub const NEW_TAI_LUE: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Talu");
    explicit_value
  };
  pub const OLD_PERSIAN: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Xpeo");
    explicit_value
  };
  pub const SYLOTI_NAGRI: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Sylo");
    explicit_value
  };
  pub const TIFINAGH: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Tfng");
    explicit_value
  };

  pub const UNKNOWN: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Zzzz");
    explicit_value
  };
  pub const BALINESE: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Bali");
    explicit_value
  };
  pub const CUNEIFORM: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Xsux");
    explicit_value
  };
  pub const NKO: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Nkoo");
    explicit_value
  };
  pub const PHAGS_PA: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Phag");
    explicit_value
  };
  pub const PHOENICIAN: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Phnx");
    explicit_value
  };

  pub const CARIAN: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Cari");
    explicit_value
  };
  pub const CHAM: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Cham");
    explicit_value
  };
  pub const KAYAH_LI: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Kali");
    explicit_value
  };
  pub const LEPCHA: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Lepc");
    explicit_value
  };
  pub const LYCIAN: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Lyci");
    explicit_value
  };
  pub const LYDIAN: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Lydi");
    explicit_value
  };
  pub const OL_CHIKI: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Olck");
    explicit_value
  };
  pub const REJANG: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Rjng");
    explicit_value
  };
  pub const SAURASHTRA: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Saur");
    explicit_value
  };
  pub const SUNDANESE: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Sund");
    explicit_value
  };
  pub const VAI: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Vaii");
    explicit_value
  };

  pub const AVESTAN: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Avst");
    explicit_value
  };
  pub const BAMUM: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Bamu");
    explicit_value
  };
  pub const EGYPTIAN_HIEROGLYPHS: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Egyp");
    explicit_value
  };
  pub const IMPERIAL_ARAMAIC: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Armi");
    explicit_value
  };
  pub const INSCRIPTIONAL_PAHLAVI: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Phli");
    explicit_value
  };
  pub const INSCRIPTIONAL_PARTHIAN: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Prti");
    explicit_value
  };
  pub const JAVANESE: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Java");
    explicit_value
  };
  pub const KAITHI: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Kthi");
    explicit_value
  };
  pub const LISU: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Lisu");
    explicit_value
  };
  pub const MEETEI_MAYEK: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Mtei");
    explicit_value
  };
  pub const OLD_SOUTH_ARABIAN: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Sarb");
    explicit_value
  };
  pub const OLD_TURKIC: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Orkh");
    explicit_value
  };
  pub const SAMARITAN: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Samr");
    explicit_value
  };
  pub const TAI_THAM: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Lana");
    explicit_value
  };
  pub const TAI_VIET: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Tavt");
    explicit_value
  };

  pub const BATAK: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Batk");
    explicit_value
  };
  pub const BRAHMI: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Brah");
    explicit_value
  };
  pub const MANDAIC: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Mand");
    explicit_value
  };

  pub const CHAKMA: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Cakm");
    explicit_value
  };
  pub const MEROITIC_CURSIVE: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Merc");
    explicit_value
  };
  pub const MEROITIC_HIEROGLYPHS: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Mero");
    explicit_value
  };
  pub const MIAO: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Plrd");
    explicit_value
  };
  pub const SHARADA: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Shrd");
    explicit_value
  };
  pub const SORA_SOMPENG: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Sora");
    explicit_value
  };
  pub const TAKRI: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Takr");
    explicit_value
  };

  pub const BASSA_VAH: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Bass");
    explicit_value
  };
  pub const CAUCASIAN_ALBANIAN: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Aghb");
    explicit_value
  };
  pub const DUPLOYAN: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Dupl");
    explicit_value
  };
  pub const ELBASAN: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Elba");
    explicit_value
  };
  pub const GRANTHA: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Gran");
    explicit_value
  };
  pub const KHOJKI: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Khoj");
    explicit_value
  };
  pub const KHUDAWADI: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Sind");
    explicit_value
  };
  pub const LINEAR_A: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Lina");
    explicit_value
  };
  pub const MAHAJANI: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Mahj");
    explicit_value
  };
  pub const MANICHAEAN: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Mani");
    explicit_value
  };
  pub const MENDE_KIKAKUI: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Mend");
    explicit_value
  };
  pub const MODI: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Modi");
    explicit_value
  };
  pub const MRO: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Mroo");
    explicit_value
  };
  pub const NABATAEAN: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Nbat");
    explicit_value
  };
  pub const OLD_NORTH_ARABIAN: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Narb");
    explicit_value
  };
  pub const OLD_PERMIC: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Perm");
    explicit_value
  };
  pub const PAHAWH_HMONG: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Hmng");
    explicit_value
  };
  pub const PALMYRENE: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Palm");
    explicit_value
  };
  pub const PAU_CIN_HAU: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Pauc");
    explicit_value
  };
  pub const PSALTER_PAHLAVI: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Phlp");
    explicit_value
  };
  pub const SIDDHAM: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Sidd");
    explicit_value
  };
  pub const TIRHUTA: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Tirh");
    explicit_value
  };
  pub const WARANG_CITI: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Wara");
    explicit_value
  };

  pub const AHOM: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Ahom");
    explicit_value
  };
  pub const ANATOLIAN_HIEROGLYPHS: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Hluw");
    explicit_value
  };
  pub const HATRAN: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Hatr");
    explicit_value
  };
  pub const MULTANI: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Mult");
    explicit_value
  };
  pub const OLD_HUNGARIAN: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Hung");
    explicit_value
  };
  pub const SIGNWRITING: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Sgnw");
    explicit_value
  };

  pub const ADLAM: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Adlm");
    explicit_value
  };
  pub const BHAIKSUKI: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Bhks");
    explicit_value
  };
  pub const MARCHEN: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Marc");
    explicit_value
  };
  pub const OSAGE: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Osge");
    explicit_value
  };
  pub const TANGUT: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Tang");
    explicit_value
  };
  pub const NEWA: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Newa");
    explicit_value
  };

  pub const MASARAM_GONDI: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Gonm");
    explicit_value
  };
  pub const NUSHU: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Nshu");
    explicit_value
  };
  pub const SOYOMBO: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Soyo");
    explicit_value
  };
  pub const ZANABAZAR_SQUARE: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Zanb");
    explicit_value
  };

  pub const DOGRA: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Dogr");
    explicit_value
  };
  pub const GUNJALA_GONDI: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Gong");
    explicit_value
  };
  pub const HANIFI_ROHINGYA: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Rohg");
    explicit_value
  };
  pub const MAKASAR: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Maka");
    explicit_value
  };
  pub const MEDEFAIDRIN: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Medf");
    explicit_value
  };
  pub const OLD_SOGDIAN: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Sogo");
    explicit_value
  };
  pub const SOGDIAN: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Sogd");
    explicit_value
  };

  pub const ELYMAIC: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Elym");
    explicit_value
  };
  pub const NANDINAGARI: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Nand");
    explicit_value
  };
  pub const NYIAKENG_PUACHUE_HMONG: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Hmnp");
    explicit_value
  };
  pub const WANCHO: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Wcho");
    explicit_value
  };

  pub const CHORASMIAN: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Chrs");
    explicit_value
  };
  pub const DIVES_AKURU: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Diak");
    explicit_value
  };
  pub const KHITAN_SMALL_SCRIPT: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Kits");
    explicit_value
  };
  pub const YEZIDI: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Yezi");
    explicit_value
  };

  pub const CYPRO_MINOAN: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Cpmn");
    explicit_value
  };
  pub const OLD_UYGHUR: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Ougr");
    explicit_value
  };
  pub const TANGSA: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Tnsa");
    explicit_value
  };
  pub const TOTO: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Toto");
    explicit_value
  };
  pub const VITHKUQI: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Vith");
    explicit_value
  };

  pub const KAWI: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Kawi");
    explicit_value
  };
  pub const NAG_MUNDARI: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Nagm");
    explicit_value
  };

  pub const GARAY: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Gara");
    explicit_value
  };
  pub const GURUNG_KHEMA: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Gukh");
    explicit_value
  };
  pub const KIRAT_RAI: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Krai");
    explicit_value
  };
  pub const OL_ONAL: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Onao");
    explicit_value
  };
  pub const SUNUWAR: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Sunu");
    explicit_value
  };
  pub const TODHRI: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Todr");
    explicit_value
  };
  pub const TULU_TIGALARI: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Tutg");
    explicit_value
  };

  pub const BERIA_ERFE: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Berf");
    explicit_value
  };
  pub const SIDETIC: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Sidt");
    explicit_value
  };
  pub const TAI_YO: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Tayo");
    explicit_value
  };
  pub const TOLONG_SIKI: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Tols");
    explicit_value
  };

  pub const MATH: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Zmth");
    explicit_value
  };

  pub const MYANMAR_ZAWGYI: Script = {
    let Ok(explicit_value) = Script::from_bytes(b"Qaag");
    explicit_value
  };
}

#[doc = " A feature tag with an accompanying range specifying on which subslice of"]
#[doc = " `shape`s input it should be applied."]
#[repr(C)]
#[expect(
  missing_docs,
  reason = "the registered script tags are identified by their ISO codes"
)]
#[derive(Clone, Copy, PartialEq, Hash, Debug)]
#[cfg_attr(
  dylint_lib = "explicit065_checked_constructors",
  expect(
    explicit065_checked_constructors,
    reason = "The parser validates text syntax while every numeric tag, value and cluster range can be supplied directly"
  )
)]
pub struct Feature {
  pub tag: Tag,
  pub value: u32,
  pub start: u32,
  pub end: u32,
}

impl Feature {
  #[doc = " Create a new `Feature` struct."]
  #[must_use]
  pub fn new(
    tag: Tag,
    value: u32,
    range: impl RangeBounds<
      ::console_core_application_programming_interface_compatibility::NativeSize,
    >,
  ) -> Result<Feature, Never> {
    let Ok(max) = console_core_number_conversion::index(u32::MAX);
    let start = match range.start_bound() {
      Bound::Included(&included) => {
        let Ok(migrated_value) =
          console_core_number_conversion::wrapped::<_, u32>(included.min(max));
        migrated_value
      }
      Bound::Excluded(&excluded) => u32::wrapping_add(
        {
          let Ok(migrated_value) =
            console_core_number_conversion::wrapped::<_, u32>(excluded.min(max.wrapping_sub(1)));
          migrated_value
        },
        1,
      ),
      Bound::Unbounded => 0,
    };
    let end = match range.end_bound() {
      Bound::Included(&included) => {
        let Ok(migrated_value) =
          console_core_number_conversion::wrapped::<_, u32>(included.min(max));
        migrated_value
      }
      Bound::Excluded(&excluded) => {
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(
          excluded.within_limits_subtract(1).min(max),
        );
        migrated_value
      }
      Bound::Unbounded => {
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(max);
        migrated_value
      }
    };

    Ok(Feature {
      tag,
      value,
      start,
      end,
    })
  }

  #[must_use]
  pub(crate) fn is_global(&self) -> Result<crate::explicit_answers::Scope, Never> {
    Ok(crate::explicit_answers::Scope::from(matches!(
      (self.start, self.end),
      (0, HB_FEATURE_GLOBAL_END)
    )))
  }
}

impl FromStr for Feature {
  type Err = &'static str;

  #[doc = " Parses a `Feature` form a string."]
  #[doc = ""]
  #[doc = " Possible values:"]
  #[doc = ""]
  #[doc = " - `kern` -> kern .. 1"]
  #[doc = " - `+kern` -> kern .. 1"]
  #[doc = " - `-kern` -> kern .. 0"]
  #[doc = " - `kern=0` -> kern .. 0"]
  #[doc = " - `kern=1` -> kern .. 1"]
  #[doc = " - `aalt=2` -> altr .. 2"]
  #[doc = " - `kern[]` -> kern .. 1"]
  #[doc = " - `kern[:]` -> kern .. 1"]
  #[doc = " - `kern[5:]` -> kern 5.. 1"]
  #[doc = " - `kern[:5]` -> kern ..=5 1"]
  #[doc = " - `kern[3:5]` -> kern 3..=5 1"]
  #[doc = " - `kern[3]` -> kern 3..=4 1"]
  #[doc = " - `aalt[3:5]=2` -> kern 3..=5 1"]
  fn from_str(s: &str) -> Result<Self, Self::Err> {
    #[must_use]
    fn parse(s: &str) -> Result<Option<Feature>, Never> {
      match Emptiness::from(s.is_empty()) {
        Emptiness::Empty => return Ok(None),
        Emptiness::NonEmpty => {}
      }

      let Ok(mut p) = TextParser::new(s);

      let mut value = 1;

      let checked_value = {
        let Ok(explicit_value) = p.curr_byte();

        match explicit_value {
          Some(parsed) => parsed,
          None => return Ok(None),
        }
      };

      match checked_value {
        b'-' => {
          value = 0;
          let Ok(()) = p.advance(1);
        }
        b'+' => {
          value = 1;
          let Ok(()) = p.advance(1);
        }
        _ => {}
      }

      let Ok(()) = p.skip_spaces();
      let Ok(quote) = p.consume_quote();

      let tag = {
        let Ok(explicit_value) = p.consume_tag();

        match explicit_value {
          Some(parsed) => parsed,
          None => return Ok(None),
        }
      };

      match quote {
        Some(delimiter) => {
          (match p.consume_byte(delimiter) {
            Ok(Some(explicit_value)) => explicit_value,
            Ok(None) => return Ok(None),
          });
        }
        None => {}
      }

      let Ok(()) = p.skip_spaces();

      parse_feature_settings(&mut p, tag, value)
    }

    ({
      let Ok(explicit_value) = parse(s);
      explicit_value
    })
    .ok_or("invalid feature")
  }
}

#[cfg(test)]
mod tests_features {
  use super::*;
  use core::str::FromStr;

  #[cfg_attr(
    dylint_lib = "explicit080_macro_budget",
    expect(
      explicit080_macro_budget,
      reason = "Each of 20 feature strings uses the same parsing and range assertions with a different expected record"
    )
  )]
  macro_rules! test {
    ($name:ident, $text:expr, $tag:expr, $value:expr, $range:expr) => {
      #[test]
      fn $name() {
        assert_eq!(
          Feature::from_str($text),
          Ok({
            let Ok(feature) = Feature::new(
              ({
                let Ok(value) = Tag::new($tag);
                value
              }),
              $value,
              $range,
            );
            feature
          })
        );
      }
    };
  }

  test!(parse_01, "kern", b"kern", 1, ..);
  test!(parse_02, "+kern", b"kern", 1, ..);
  test!(parse_03, "-kern", b"kern", 0, ..);
  test!(parse_04, "kern=0", b"kern", 0, ..);
  test!(parse_05, "kern=1", b"kern", 1, ..);
  test!(parse_06, "kern=2", b"kern", 2, ..);
  test!(parse_07, "kern[]", b"kern", 1, ..);
  test!(parse_08, "kern[:]", b"kern", 1, ..);
  test!(parse_09, "kern[5:]", b"kern", 1, 5..);
  test!(parse_10, "kern[:5]", b"kern", 1, ..=5);
  test!(parse_11, "kern[3:5]", b"kern", 1, 3..=5);
  test!(parse_12, "kern[3]", b"kern", 1, 3..=4);
  test!(parse_13, "kern[3:5]=2", b"kern", 2, 3..=5);
  test!(parse_14, "kern[3;5]=2", b"kern", 2, 3..=5);
  test!(parse_15, "kern[:-1]", b"kern", 1, ..);
  test!(
    parse_16,
    "kern[-1]",
    b"kern",
    1,
    match console_core_number_conversion::indices_from(
      match console_core_number_conversion::index(u32::MAX) {
        Ok(converted_position) => converted_position,
      }..
    ) {
      Ok(range) => range,
    }
  );
  test!(parse_17, "kern=on", b"kern", 1, ..);
  test!(parse_18, "kern=off", b"kern", 0, ..);
  test!(parse_19, "kern=oN", b"kern", 1, ..);
  test!(parse_20, "kern=oFf", b"kern", 0, ..);
}

#[doc = " A font variation."]
#[repr(C)]
#[expect(
  missing_docs,
  reason = "the registered script tags are identified by their ISO codes"
)]
#[derive(Clone, Copy, PartialEq, Debug)]
#[cfg_attr(
  dylint_lib = "explicit065_checked_constructors",
  expect(
    explicit065_checked_constructors,
    reason = "Parsing validates the spelling of an axis setting while the font determines its accepted range"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "The tag supplies the axis specific numeric domain for this variation coordinate"
  )
)]
pub struct Variation {
  pub tag: Tag,
  pub value: f32,
}

impl FromStr for Variation {
  type Err = &'static str;

  fn from_str(s: &str) -> Result<Self, Self::Err> {
    #[must_use]
    fn parse(s: &str) -> Result<Option<Variation>, Never> {
      match Emptiness::from(s.is_empty()) {
        Emptiness::Empty => return Ok(None),
        Emptiness::NonEmpty => {}
      }

      let Ok(mut p) = TextParser::new(s);

      let Ok(()) = p.skip_spaces();
      let Ok(quote) = p.consume_quote();

      let tag = {
        let Ok(explicit_value) = p.consume_tag();

        match explicit_value {
          Some(parsed) => parsed,
          None => return Ok(None),
        }
      };

      match quote {
        Some(delimiter) => {
          (match p.consume_byte(delimiter) {
            Ok(Some(explicit_value)) => explicit_value,
            Ok(None) => return Ok(None),
          });
        }
        None => {}
      }

      let _ = {
        let Ok(explicit_value) = p.consume_byte(b'=');
        explicit_value
      };
      let value = {
        let Ok(explicit_value) = p.consume_f32();

        match explicit_value {
          Some(parsed) => parsed,
          None => return Ok(None),
        }
      };
      let Ok(()) = p.skip_spaces();

      let Ok(at_end) = p.at_end();

      match at_end {
        CursorEnd::BeforeEnd => return Ok(None),
        CursorEnd::End => {}
      }

      Ok(Some(Variation { tag, value }))
    }

    ({
      let Ok(explicit_value) = parse(s);
      explicit_value
    })
    .ok_or("invalid variation")
  }
}

impl From<&Variation> for Variation {
  fn from(value: &Variation) -> Self {
    *value
  }
}

impl From<(&str, f32)> for Variation {
  fn from(value: (&str, f32)) -> Self {
    Self {
      tag: match Tag::from_str(value.0) {
        Ok(value_2) => value_2,
        Err(_invalid_tag) => Default::default(),
      },
      value: value.1,
    }
  }
}

impl From<&(&str, f32)> for Variation {
  fn from(value: &(&str, f32)) -> Self {
    <crate::hb::common::Variation as ::core::convert::From<(&str, f32)>>::from(*value)
  }
}

impl From<(Tag, f32)> for Variation {
  fn from(value: (Tag, f32)) -> Self {
    Self {
      tag: value.0,
      value: value.1,
    }
  }
}

impl From<&(Tag, f32)> for Variation {
  fn from(value: &(Tag, f32)) -> Self {
    <crate::hb::common::Variation as ::core::convert::From<(
      ::console_core_font_reading::types::Tag,
      f32,
    )>>::from(*value)
  }
}

pub trait TagExt {
  fn from_bytes_lossy(bytes: &[u8]) -> Self;

  fn as_u32(&self) -> u32;

  fn is_null(&self) -> crate::explicit_answers::NullTag;

  fn default_script() -> Self;

  fn default_language() -> Self;

  #[cfg(test)]
  fn to_lowercase(&self) -> Self;

  fn to_uppercase(&self) -> Self;
}

impl TagExt for Tag {
  fn from_bytes_lossy(bytes: &[u8]) -> Self {
    let mut array = [b' '; 4];

    for (src, dest) in bytes.iter().zip(&mut array) {
      *dest = *src;
    }

    {
      let Ok(value) = Tag::new(&array);
      value
    }
  }

  fn as_u32(&self) -> u32 {
    u32::from_be_bytes({
      let Ok(value) = self.to_be_bytes();
      value
    })
  }

  fn is_null(&self) -> crate::explicit_answers::NullTag {
    crate::explicit_answers::NullTag::from(
      ({
        let Ok(bytes) = self.to_be_bytes();
        bytes
      }) == [0, 0, 0, 0],
    )
  }

  #[inline]
  fn default_script() -> Self {
    let Ok(value) = Tag::new(b"DFLT");
    value
  }

  #[inline]
  fn default_language() -> Self {
    let Ok(value) = Tag::new(b"dflt");
    value
  }

  #[doc = " Converts tag to lowercase."]
  #[cfg(test)]
  #[inline]
  fn to_lowercase(&self) -> Self {
    let Ok(bytes) = self.to_be_bytes();
    let Ok(tag) = Tag::new(&bytes.map(|byte| byte.to_ascii_lowercase()));

    tag
  }

  #[doc = " Converts tag to uppercase."]
  #[inline]
  fn to_uppercase(&self) -> Self {
    let Ok(bytes) = self.to_be_bytes();
    let Ok(tag) = Tag::new(&bytes.map(|byte| byte.to_ascii_uppercase()));

    tag
  }
}
