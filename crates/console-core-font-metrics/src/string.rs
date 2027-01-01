//! Localized strings describing font names and other metadata.
//!
//! This provides higher level interfaces for accessing the data in the
//! OpenType [name](https://learn.microsoft.com/en-us/typography/opentype/spec/name)
//! table.
//!
//! # Example
//! The following function will print all localized strings from the set
//! of predefined identifiers in a font:
//! ```
//! use console_core_font_metrics::{string::NameId, MetadataProvider};
//!
//! fn print_well_known_strings<'a>(font: &impl MetadataProvider<'a>) {
//!     let Ok(names) = NameId::predefined();
//!     for id in names {
//!         let strings = font.localized_strings(id);
//!         if strings.clone().next().is_some() {
//!             println!("[{:?}]", id);
//!             for string in font.localized_strings(id) {
//!                 println!("{:?} {}", string.language(), string.to_string());
//!             }
//!         }
//!     }
//! }
//! ```

use console_core_font_reading::array::FontSlice;
use console_core_iteration::reject::*;

use console_core_font_reading::{
  FontRef, TableProvider,
  tables::name::{CharIter, Name, NameRecord, NameString},
};

use core::fmt;

#[doc(inline)]
pub use console_core_font_reading::types::NameId;

#[doc = " Iterator over the characters of a string."]
#[derive(Clone)]
pub struct Chars<'a> {
  inner: Option<CharIter<'a>>,
}

impl Iterator for Chars<'_> {
  type Item = char;

  fn next(&mut self) -> Option<Self::Item> {
    let inner = self.inner.as_mut()?;

    inner.next()
  }
}

#[doc = " Iterator over a collection of localized strings for a specific identifier."]
#[derive(Clone)]
pub struct LocalizedStrings<'a> {
  name: Option<Name<'a>>,
  records: core::slice::Iter<'a, NameRecord>,
  id: NameId,
}

impl<'a> LocalizedStrings<'a> {
  #[doc = " Creates a new localized string iterator from the given font and string identifier."]
  #[must_use]
  pub fn new(
    font: &FontRef<'a>,
    id: NameId,
  ) -> core::result::Result<Self, console_core_never::Never> {
    let name = match font.name() {
      Ok(value) => Some(value),
      Err(_missing_name_table) => None,
    };
    let records = match name.as_ref().map(|name_2| {
      let Ok(name_record) = name_2.name_record();

      name_record.iter()
    }) {
      Some(found_value) => found_value,
      None => [].iter(),
    };

    Ok(Self { name, records, id })
  }

  #[doc = " Returns the informational string identifier for this iterator."]
  #[must_use]
  pub fn id(&self) -> core::result::Result<NameId, console_core_never::Never> {
    Ok(self.id)
  }

  #[doc = " Returns the best available English string or the first string in the sequence."]
  #[doc = ""]
  #[doc = " This prefers the following languages, in order: \"en-US\", \"en\","]
  #[doc = " \"\" (empty, for bare Unicode platform strings which don't have an associated"]
  #[doc = " language)."]
  #[doc = ""]
  #[doc = " If none of these are found, returns the first string, or `None` if the sequence"]
  #[doc = " is empty."]
  #[must_use]
  pub fn english_or_first(
    self,
  ) -> core::result::Result<Option<LocalizedString<'a>>, console_core_never::Never> {
    let mut best = None;

    for (i, string) in self.enumerate() {
      let Ok(index) = console_core_number_conversion::fixed_index(i);
      let Ok(step) = english_step(index, string);

      match step {
        EnglishStep::Found(string_2) => return Ok(Some(string_2)),
        EnglishStep::Rank(rank, string_3) => {
          let Ok(chosen) = consider_english(best, rank, string_3);
          best = Some(chosen);
        }
        EnglishStep::Skip => {}
      }
    }

    Ok(best.map(|(_, string)| string))
  }
}

enum EnglishStep<'a> {
  Found(LocalizedString<'a>),
  Rank(i32, LocalizedString<'a>),
  Skip,
}

fn english_step<'a>(
  index: u64,
  string: LocalizedString<'a>,
) -> core::result::Result<EnglishStep<'a>, console_core_never::Never> {
  Ok(
    match (
      index,
      ({
        let Ok(explicit_value) = string.language();
        explicit_value
      }),
    ) {
      (_, Some("en-US")) => EnglishStep::Found(string),
      (_, Some("en")) => EnglishStep::Rank(2, string),
      (_, None) => EnglishStep::Rank(1, string),
      (0, _) => EnglishStep::Rank(0, string),
      _ => EnglishStep::Skip,
    },
  )
}

fn consider_english<'a>(
  best: Option<(i32, LocalizedString<'a>)>,
  rank: i32,
  string: LocalizedString<'a>,
) -> Result<(i32, LocalizedString<'a>), console_core_never::Never> {
  Ok(match best.reject(|(previous, _)| *previous < rank) {
    Some(previous) => previous,
    None => (rank, string),
  })
}

impl<'a> Iterator for LocalizedStrings<'a> {
  type Item = LocalizedString<'a>;

  fn next(&mut self) -> Option<Self::Item> {
    let name = self.name.as_ref()?;

    let record = self.records.find(|item| {
      let Ok(name_id) = item.name_id();
      name_id == self.id
    })?;
    let Ok(localized) = LocalizedString::new(name, record);

    Some(localized)
  }
}

impl Default for LocalizedStrings<'_> {
  fn default() -> Self {
    Self {
      name: None,
      records: [].iter(),
      id: NameId::default(),
    }
  }
}

#[doc = " String containing a name or other font metadata in a specific language."]
#[derive(Clone, Debug)]
pub struct LocalizedString<'a> {
  language: Option<Language>,
  value: Option<NameString<'a>>,
}

impl<'a> LocalizedString<'a> {
  #[must_use]
  pub fn new(
    name: &Name<'a>,
    record: &NameRecord,
  ) -> core::result::Result<Self, console_core_never::Never> {
    let Ok(language) = Language::new(name, record);
    let value = match record.string({
      let Ok(value) = name.string_data();
      value
    }) {
      Ok(value) => Some(value),
      Err(_invalid_string) => None,
    };

    Ok(Self { language, value })
  }

  #[doc = " Returns the BCP-47 language identifier for the localized string."]
  #[must_use]
  pub fn language(&self) -> core::result::Result<Option<&str>, console_core_never::Never> {
    Ok(self.language.as_ref().map(|language| {
      let Ok(explicit_value) = language.as_str();
      explicit_value
    }))
  }

  #[doc = " Returns an iterator over the characters of the localized string."]
  #[must_use]
  pub fn chars(&self) -> core::result::Result<Chars<'a>, console_core_never::Never> {
    Ok(Chars {
      inner: self.value.map(|value| {
        let Ok(parsed) = value.chars();
        parsed
      }),
    })
  }
}

impl fmt::Display for LocalizedString<'_> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    for ch in {
      let Ok(explicit_value) = self.chars();
      explicit_value
    } {
      ch.fmt(f)?;
    }

    Ok(())
  }
}

#[doc = " This value is chosen arbitrarily to accommodate common language tags that"]
#[doc = " are almost always <= 11 bytes (LLL-SSSS-RR where L is primary language, S"]
#[doc = " is script and R is region) and to keep the Language enum at a reasonable"]
#[doc = " 32 bytes in size."]
const MAX_INLINE_LANGUAGE_LEN: u8 = 30;

#[derive(Copy, Clone, Debug)]
#[repr(u8)]
enum Language {
  Inline {
    buf: [u8; match console_core_number_conversion::const_u8_index(MAX_INLINE_LANGUAGE_LEN) {
      Ok(size) => size,
    }],
    len: u8,
  },
  Static(&'static str),
}

fn language_from_tag(
  name: &Name,
  language_id: u16,
) -> core::result::Result<Option<Language>, console_core_never::Never> {
  const BASE_LANGUAGE_TAG_ID: u16 = 0x8000;
  let index = {
    let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(
      u16::wrapping_sub(language_id, BASE_LANGUAGE_TAG_ID),
    );
    migrated_value
  };
  let Ok(lang_tag_record) = name.lang_tag_record();
  let checked_value = match lang_tag_record {
    Some(explicit_value) => explicit_value,
    None => return Ok(None),
  };
  let record = checked_value.font_record(index);
  let Ok(language_string) = language_string_at(name, record);
  let language_string_2 = match language_string {
    Some(explicit_value) => explicit_value,
    None => return Ok(None),
  };

  Language::from_name_string(&language_string_2)
}

fn language_string_at<'a>(
  name: &Name<'a>,
  record: Result<
    &'a console_core_font_reading::tables::name::LangTagRecord,
    console_core_font_reading::ReadError,
  >,
) -> core::result::Result<Option<NameString<'a>>, console_core_never::Never> {
  let record_2 = match record {
    Ok(explicit_value) => explicit_value,
    Err(_out_of_bounds) => return Ok(None),
  };
  let language_string = match record_2.lang_tag({
    let Ok(parsed) = name.string_data();
    parsed
  }) {
    Ok(value) => Some(value),
    Err(_invalid_language_tag) => None,
  };

  Ok(language_string)
}

fn language_from_platform(
  record: &NameRecord,
  language_id: u16,
) -> core::result::Result<Option<Language>, console_core_never::Never> {
  let Ok(platform_id) = record.platform_id();

  Ok(match platform_id {
    1 | 3 => {
      let Ok(explicit_value) = Language::from_language_id(language_id);
      explicit_value
    }
    _ => None,
  })
}

enum LanguagePush {
  Wrote(u64),
  Reject,
}

fn language_char_rejected(
  ch: char,
  len: u64,
) -> core::result::Result<crate::explicit_answers::Alternatives, console_core_never::Never> {
  Ok(
    match (ch.is_ascii(), len == u64::from(MAX_INLINE_LANGUAGE_LEN)) {
      (true, false) => crate::explicit_answers::Alternatives::None,
      _ => crate::explicit_answers::Alternatives::Any,
    },
  )
}

fn write_language_char(
  buf: &mut [u8],
  len: u64,
  ch: char,
) -> core::result::Result<LanguagePush, console_core_never::Never> {
  *match buf.font_record_mut(len) {
    Ok(element) => element,
    Err(_out_of_bounds) => return Ok(LanguagePush::Reject),
  } = match u8::try_from(ch) {
    Ok(byte) => byte,
    Err(_non_ascii) => return Ok(LanguagePush::Reject),
  };

  Ok(LanguagePush::Wrote(u64::wrapping_add(len, 1)))
}

impl Language {
  #[must_use]
  fn new(
    name: &Name,
    record: &NameRecord,
  ) -> core::result::Result<Option<Self>, console_core_never::Never> {
    let Ok(language_id) = record.language_id();

    const BASE_LANGUAGE_TAG_ID: u16 = 0x8000;
    let Ok(version) = name.version();

    match (version, language_id) {
      (1, BASE_LANGUAGE_TAG_ID..) => language_from_tag(name, language_id),
      _ => language_from_platform(record, language_id),
    }
  }

  #[doc = " Decodes a language tag string into an inline ASCII byte sequence."]
  #[must_use]
  fn from_name_string(
    s: &NameString,
  ) -> core::result::Result<Option<Self>, console_core_never::Never> {
    let mut buf = [0u8;
      match console_core_number_conversion::const_u8_index(MAX_INLINE_LANGUAGE_LEN) {
        Ok(size) => size,
      }];
    let mut len = 0;

    let Ok(parsed_chars) = s.chars();

    for ch in parsed_chars {
      let Ok(pushed) = Self::push_language_char(&mut buf, len, ch);

      match pushed {
        LanguagePush::Wrote(next) => len = next,
        LanguagePush::Reject => return Ok(None),
      }
    }

    Ok(Some(Self::Inline {
      buf,
      len: ({
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u8>(len);
        migrated_value
      }),
    }))
  }

  #[must_use]
  fn push_language_char(
    buf: &mut [u8],
    len: u64,
    ch: char,
  ) -> core::result::Result<LanguagePush, console_core_never::Never> {
    let Ok(rejected) = language_char_rejected(ch, len);

    match rejected {
      crate::explicit_answers::Alternatives::Any => Ok(LanguagePush::Reject),
      crate::explicit_answers::Alternatives::None => write_language_char(buf, len, ch),
    }
  }

  fn from_language_id(
    language_id: u16,
  ) -> core::result::Result<Option<Self>, console_core_never::Never> {
    let checked_value = {
      let Ok(explicit_value) = language_id_to_bcp47(language_id);

      match explicit_value {
        Some(explicit_value_2) => explicit_value_2,
        None => return Ok(None),
      }
    };

    Ok(Some(Self::Static(checked_value)))
  }

  #[must_use]
  fn as_str(&self) -> core::result::Result<&str, console_core_never::Never> {
    match self {
      Self::Inline { buf: data, len } => Self::inline_str(data, *len),
      Self::Static(str) => Ok(str),
    }
  }

  fn inline_str(data: &[u8], len: u8) -> core::result::Result<&str, console_core_never::Never> {
    let Ok(indices_to) = console_core_number_conversion::indices_to(
      ..({
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(len);
        migrated_value
      }),
    );
    let data_2 = match data.get(indices_to) {
      Some(item) => item,
      None => return Ok(""),
    };

    Ok(match core::str::from_utf8(data_2) {
      Ok(value) => value,
      Err(_invalid_utf8) => "",
    })
  }
}

#[doc = " Converts an OpenType language identifier to a BCP-47 language tag."]
#[must_use]
fn language_id_to_bcp47(
  language_id: u16,
) -> core::result::Result<Option<&'static str>, console_core_never::Never> {
  Ok(
    match LANGUAGE_ID_TO_BCP47.binary_search_by(|entry| entry.0.cmp(&language_id)) {
      Ok(ix) => (LANGUAGE_ID_TO_BCP47.get({
        let Ok(position) = console_core_number_conversion::index(ix);
        position
      }))
      .map(|entry| entry.1),
      ::core::result::Result::Err(_insertion_point) => None,
    },
  )
}

#[doc = " Mapping of OpenType name table language identifier to BCP-47 language tag."]
#[doc = " Borrowed from Skia: <https://skia.googlesource.com/skia/+/refs/heads/main/src/sfnt/SkOTTable_name.cpp#98>"]
const LANGUAGE_ID_TO_BCP47: &[(u16, &str)] = &[
  (0, "en"),
  (1, "fr"),
  (2, "de"),
  (3, "it"),
  (4, "nl"),
  (5, "sv"),
  (6, "es"),
  (7, "da"),
  (8, "pt"),
  (9, "nb"),
  (10, "he"),
  (11, "ja"),
  (12, "ar"),
  (13, "fi"),
  (14, "el"),
  (15, "is"),
  (16, "mt"),
  (17, "tr"),
  (18, "hr"),
  (19, "zh-Hant"),
  (20, "ur"),
  (21, "hi"),
  (22, "th"),
  (23, "ko"),
  (24, "lt"),
  (25, "pl"),
  (26, "hu"),
  (27, "et"),
  (28, "lv"),
  (29, "se"),
  (30, "fo"),
  (31, "fa"),
  (32, "ru"),
  (33, "zh-Hans"),
  (34, "nl"),
  (35, "ga"),
  (36, "sq"),
  (37, "ro"),
  (38, "cs"),
  (39, "sk"),
  (40, "sl"),
  (41, "yi"),
  (42, "sr"),
  (43, "mk"),
  (44, "bg"),
  (45, "uk"),
  (46, "be"),
  (47, "uz"),
  (48, "kk"),
  (49, "az-Cyrl"),
  (50, "az-Arab"),
  (51, "hy"),
  (52, "ka"),
  (53, "mo"),
  (54, "ky"),
  (55, "tg"),
  (56, "tk"),
  (57, "mn-Mong"),
  (58, "mn-Cyrl"),
  (59, "ps"),
  (60, "ku"),
  (61, "ks"),
  (62, "sd"),
  (63, "bo"),
  (64, "ne"),
  (65, "sa"),
  (66, "mr"),
  (67, "bn"),
  (68, "as"),
  (69, "gu"),
  (70, "pa"),
  (71, "or"),
  (72, "ml"),
  (73, "kn"),
  (74, "ta"),
  (75, "te"),
  (76, "si"),
  (77, "my"),
  (78, "km"),
  (79, "lo"),
  (80, "vi"),
  (81, "id"),
  (82, "tl"),
  (83, "ms-Latn"),
  (84, "ms-Arab"),
  (85, "am"),
  (86, "ti"),
  (87, "om"),
  (88, "so"),
  (89, "sw"),
  (90, "rw"),
  (91, "rn"),
  (92, "ny"),
  (93, "mg"),
  (94, "eo"),
  (128, "cy"),
  (129, "eu"),
  (130, "ca"),
  (131, "la"),
  (132, "qu"),
  (133, "gn"),
  (134, "ay"),
  (135, "tt"),
  (136, "ug"),
  (137, "dz"),
  (138, "jv-Latn"),
  (139, "su-Latn"),
  (140, "gl"),
  (141, "af"),
  (142, "br"),
  (143, "iu"),
  (144, "gd"),
  (145, "gv"),
  (146, "ga"),
  (147, "to"),
  (148, "el"),
  (149, "kl"),
  (150, "az-Latn"),
  (151, "nn"),
  (0x0401, "ar-SA"),
  (0x0402, "bg-BG"),
  (0x0403, "ca-ES"),
  (0x0404, "zh-TW"),
  (0x0405, "cs-CZ"),
  (0x0406, "da-DK"),
  (0x0407, "de-DE"),
  (0x0408, "el-GR"),
  (0x0409, "en-US"),
  (0x040a, "es-ES_tradnl"),
  (0x040b, "fi-FI"),
  (0x040c, "fr-FR"),
  (0x040d, "he-IL"),
  (0x040d, "he"),
  (0x040e, "hu-HU"),
  (0x040e, "hu"),
  (0x040f, "is-IS"),
  (0x0410, "it-IT"),
  (0x0411, "ja-JP"),
  (0x0412, "ko-KR"),
  (0x0413, "nl-NL"),
  (0x0414, "nb-NO"),
  (0x0415, "pl-PL"),
  (0x0416, "pt-BR"),
  (0x0417, "rm-CH"),
  (0x0418, "ro-RO"),
  (0x0419, "ru-RU"),
  (0x041a, "hr-HR"),
  (0x041b, "sk-SK"),
  (0x041c, "sq-AL"),
  (0x041d, "sv-SE"),
  (0x041e, "th-TH"),
  (0x041f, "tr-TR"),
  (0x0420, "ur-PK"),
  (0x0421, "id-ID"),
  (0x0422, "uk-UA"),
  (0x0423, "be-BY"),
  (0x0424, "sl-SI"),
  (0x0425, "et-EE"),
  (0x0426, "lv-LV"),
  (0x0427, "lt-LT"),
  (0x0428, "tg-Cyrl-TJ"),
  (0x0429, "fa-IR"),
  (0x042a, "vi-VN"),
  (0x042b, "hy-AM"),
  (0x042c, "az-Latn-AZ"),
  (0x042d, "eu-ES"),
  (0x042e, "hsb-DE"),
  (0x042f, "mk-MK"),
  (0x0432, "tn-ZA"),
  (0x0434, "xh-ZA"),
  (0x0435, "zu-ZA"),
  (0x0436, "af-ZA"),
  (0x0437, "ka-GE"),
  (0x0438, "fo-FO"),
  (0x0439, "hi-IN"),
  (0x043a, "mt-MT"),
  (0x043b, "se-NO"),
  (0x043e, "ms-MY"),
  (0x043f, "kk-KZ"),
  (0x0440, "ky-KG"),
  (0x0441, "sw-KE"),
  (0x0442, "tk-TM"),
  (0x0443, "uz-Latn-UZ"),
  (0x0443, "uz"),
  (0x0444, "tt-RU"),
  (0x0445, "bn-IN"),
  (0x0446, "pa-IN"),
  (0x0447, "gu-IN"),
  (0x0448, "or-IN"),
  (0x0449, "ta-IN"),
  (0x044a, "te-IN"),
  (0x044b, "kn-IN"),
  (0x044c, "ml-IN"),
  (0x044d, "as-IN"),
  (0x044e, "mr-IN"),
  (0x044f, "sa-IN"),
  (0x0450, "mn-Cyrl"),
  (0x0451, "bo-CN"),
  (0x0452, "cy-GB"),
  (0x0453, "km-KH"),
  (0x0454, "lo-LA"),
  (0x0456, "gl-ES"),
  (0x0457, "kok-IN"),
  (0x045a, "syr-SY"),
  (0x045b, "si-LK"),
  (0x045d, "iu-Cans-CA"),
  (0x045e, "am-ET"),
  (0x0461, "ne-NP"),
  (0x0462, "fy-NL"),
  (0x0463, "ps-AF"),
  (0x0464, "fil-PH"),
  (0x0465, "dv-MV"),
  (0x0468, "ha-Latn-NG"),
  (0x046a, "yo-NG"),
  (0x046b, "quz-BO"),
  (0x046c, "nso-ZA"),
  (0x046d, "ba-RU"),
  (0x046e, "lb-LU"),
  (0x046f, "kl-GL"),
  (0x0470, "ig-NG"),
  (0x0478, "ii-CN"),
  (0x047a, "arn-CL"),
  (0x047c, "moh-CA"),
  (0x047e, "br-FR"),
  (0x0480, "ug-CN"),
  (0x0481, "mi-NZ"),
  (0x0482, "oc-FR"),
  (0x0483, "co-FR"),
  (0x0484, "gsw-FR"),
  (0x0485, "sah-RU"),
  (0x0486, "qut-GT"),
  (0x0487, "rw-RW"),
  (0x0488, "wo-SN"),
  (0x048c, "prs-AF"),
  (0x0491, "gd-GB"),
  (0x0801, "ar-IQ"),
  (0x0804, "zh-Hans"),
  (0x0807, "de-CH"),
  (0x0809, "en-GB"),
  (0x080a, "es-MX"),
  (0x080c, "fr-BE"),
  (0x0810, "it-CH"),
  (0x0813, "nl-BE"),
  (0x0814, "nn-NO"),
  (0x0816, "pt-PT"),
  (0x081a, "sr-Latn-CS"),
  (0x081d, "sv-FI"),
  (0x082c, "az-Cyrl-AZ"),
  (0x082e, "dsb-DE"),
  (0x082e, "dsb"),
  (0x083b, "se-SE"),
  (0x083c, "ga-IE"),
  (0x083e, "ms-BN"),
  (0x0843, "uz-Cyrl-UZ"),
  (0x0845, "bn-BD"),
  (0x0850, "mn-Mong-CN"),
  (0x085d, "iu-Latn-CA"),
  (0x085f, "tzm-Latn-DZ"),
  (0x086b, "quz-EC"),
  (0x0c01, "ar-EG"),
  (0x0c04, "zh-Hant"),
  (0x0c07, "de-AT"),
  (0x0c09, "en-AU"),
  (0x0c0a, "es-ES"),
  (0x0c0c, "fr-CA"),
  (0x0c1a, "sr-Cyrl-CS"),
  (0x0c3b, "se-FI"),
  (0x0c6b, "quz-PE"),
  (0x1001, "ar-LY"),
  (0x1004, "zh-SG"),
  (0x1007, "de-LU"),
  (0x1009, "en-CA"),
  (0x100a, "es-GT"),
  (0x100c, "fr-CH"),
  (0x101a, "hr-BA"),
  (0x103b, "smj-NO"),
  (0x1401, "ar-DZ"),
  (0x1404, "zh-MO"),
  (0x1407, "de-LI"),
  (0x1409, "en-NZ"),
  (0x140a, "es-CR"),
  (0x140c, "fr-LU"),
  (0x141a, "bs-Latn-BA"),
  (0x141a, "bs"),
  (0x143b, "smj-SE"),
  (0x143b, "smj"),
  (0x1801, "ar-MA"),
  (0x1809, "en-IE"),
  (0x180a, "es-PA"),
  (0x180c, "fr-MC"),
  (0x181a, "sr-Latn-BA"),
  (0x183b, "sma-NO"),
  (0x1c01, "ar-TN"),
  (0x1c09, "en-ZA"),
  (0x1c0a, "es-DO"),
  (0x1c1a, "sr-Cyrl-BA"),
  (0x1c3b, "sma-SE"),
  (0x1c3b, "sma"),
  (0x2001, "ar-OM"),
  (0x2009, "en-JM"),
  (0x200a, "es-VE"),
  (0x201a, "bs-Cyrl-BA"),
  (0x201a, "bs-Cyrl"),
  (0x203b, "sms-FI"),
  (0x203b, "sms"),
  (0x2401, "ar-YE"),
  (0x2409, "en-029"),
  (0x240a, "es-CO"),
  (0x241a, "sr-Latn-RS"),
  (0x243b, "smn-FI"),
  (0x2801, "ar-SY"),
  (0x2809, "en-BZ"),
  (0x280a, "es-PE"),
  (0x281a, "sr-Cyrl-RS"),
  (0x2c01, "ar-JO"),
  (0x2c09, "en-TT"),
  (0x2c0a, "es-AR"),
  (0x2c1a, "sr-Latn-ME"),
  (0x3001, "ar-LB"),
  (0x3009, "en-ZW"),
  (0x300a, "es-EC"),
  (0x301a, "sr-Cyrl-ME"),
  (0x3401, "ar-KW"),
  (0x3409, "en-PH"),
  (0x340a, "es-CL"),
  (0x3801, "ar-AE"),
  (0x380a, "es-UY"),
  (0x3c01, "ar-BH"),
  (0x3c0a, "es-PY"),
  (0x4001, "ar-QA"),
  (0x4009, "en-IN"),
  (0x400a, "es-BO"),
  (0x4409, "en-MY"),
  (0x440a, "es-SV"),
  (0x4809, "en-SG"),
  (0x480a, "es-HN"),
  (0x4c0a, "es-NI"),
  (0x500a, "es-PR"),
  (0x540a, "es-US"),
];

#[cfg(test)]
mod tests {
  use crate::MetadataProvider;

  use super::*;
  use console_core_font_reading::FontRef;

  #[test]
  fn localized() -> ::core::result::Result<(), console_core_font_reading::ReadError> {
    let font = FontRef::new(console_core_font_fixtures::NAMES_ONLY)?;
    let mut subfamily_names = Vec::new();

    for entry in font.localized_strings(NameId::SUBFAMILY_NAME) {
      let Ok(language) = entry.language();
      let tag = language.ok_or(console_core_font_reading::ReadError::MalformedData(
        "missing language tag",
      ))?;
      subfamily_names.push((tag.to_string(), entry.to_string()));
    }

    subfamily_names.sort_by(|a, b| a.0.cmp(&b.0));
    let expected = [
      (String::from("ar-SA"), String::from("عادي")),
      (String::from("el-GR"), String::from("Κανονικά")),
      (String::from("en"), String::from("Regular")),
      (String::from("eu-ES"), String::from("Arrunta")),
      (String::from("pl-PL"), String::from("Normalny")),
      (String::from("zh-Hans"), String::from("正常")),
    ];
    assert_eq!(subfamily_names.as_slice(), expected);
    ::core::result::Result::Ok(())
  }

  #[test]
  fn find_by_language() -> ::core::result::Result<(), console_core_font_reading::ReadError> {
    let font = FontRef::new(console_core_font_fixtures::NAMES_ONLY)?;
    let find = font
      .localized_strings(NameId::SUBFAMILY_NAME)
      .find(|s| {
        ({
          let Ok(explicit_value) = s.language();
          explicit_value
        }) == Some("pl-PL")
      })
      .ok_or(console_core_font_reading::ReadError::MalformedData(
        "missing glyph fixture data",
      ))?;
    assert_eq!(find.to_string(), "Normalny");
    ::core::result::Result::Ok(())
  }

  #[test]
  fn english_or_first() -> ::core::result::Result<(), console_core_font_reading::ReadError> {
    let font = FontRef::new(console_core_font_fixtures::NAMES_ONLY)?;
    let english_or_first = ({
      let Ok(explicit_value) = font
        .localized_strings(NameId::SUBFAMILY_NAME)
        .english_or_first();
      explicit_value
    })
    .ok_or(console_core_font_reading::ReadError::MalformedData(
      "missing glyph fixture data",
    ))?;
    assert_eq!(english_or_first.to_string(), "Regular");
    ::core::result::Result::Ok(())
  }
}
