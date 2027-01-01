//! Name detection for fonts that require hinting to be run for correct
//! contours (FreeType calls these "tricky" fonts).

use crate::explicit_answers::HintReliance;
use crate::{FontRef, MetadataProvider, Tag, string::NameId};
use console_core_arithmetic::WithinLimitsAdd;
use console_core_never::Never;

#[must_use]
pub(super) fn require_interpreter(
  font: &FontRef,
) -> Result<crate::explicit_answers::HintRequirement, Never> {
  use crate::explicit_answers::HintRequirement;
  let Ok(by_name) = is_hint_reliant_by_name(font);

  match by_name {
    HintReliance::Reliant => Ok(HintRequirement::Required),
    HintReliance::Independent => {
      let Ok(id) = FontId::from_font(font);
      let Ok(by_id) = matches_hint_reliant_id_list(id);
      Ok(match by_id {
        HintReliance::Reliant => HintRequirement::Required,
        HintReliance::Independent => HintRequirement::Optional,
      })
    }
  }
}

#[must_use]
fn is_hint_reliant_by_name(font: &FontRef) -> Result<HintReliance, Never> {
  let Ok(family) = font
    .localized_strings(NameId::FAMILY_NAME)
    .english_or_first();

  match family {
    Some(name) => family_name_is_reliant(name),
    None => Ok(HintReliance::Independent),
  }
}

fn family_name_is_reliant(
  name: crate::string::LocalizedString<'_>,
) -> Result<HintReliance, Never> {
  let mut buf = [0u8;
    match console_core_number_conversion::const_u8_index(MAX_HINT_RELIANT_NAME_LEN) {
      Ok(size) => size,
    }];
  let Ok(mut chars) = name.chars();
  let Ok(len) = fill_family_bytes(&mut buf, &mut chars);

  match (len, chars.next()) {
    (Some(used), None) => reliant_from_bytes(&buf, used),
    (None, _) | (Some(_), Some(_)) => Ok(HintReliance::Independent),
  }
}

fn reliant_from_bytes(buf: &[u8], len: u64) -> Result<HintReliance, Never> {
  let Ok(family) = family_bytes_as_str(buf, len);

  match family {
    Some(name) => matches_hint_reliant_name_list(name),
    None => Ok(HintReliance::Independent),
  }
}

fn fill_family_bytes(
  buf: &mut [u8],
  chars: &mut crate::string::Chars<'_>,
) -> Result<Option<u64>, Never> {
  let mut len = 0u64;

  for (slot, ch) in buf.iter_mut().zip(chars.by_ref()) {
    *slot = match u8::try_from(ch) {
      Ok(byte) => byte,
      Err(_outside_byte_range) => return Ok(None),
    };
    len = len.within_limits_add(1);
  }

  Ok(Some(len))
}

fn family_bytes_as_str<'a>(buf: &'a [u8], len: u64) -> Result<Option<&'a str>, Never> {
  let Ok(indices_to) = console_core_number_conversion::indices_to(..len);
  let bytes = match buf.get(indices_to) {
    Some(prefix) => prefix,
    None => return Ok(None),
  };

  Ok(match core::str::from_utf8(bytes) {
    Ok(family) => Some(family),
    Err(_invalid_name) => None,
  })
}

#[doc = " Is this name on the list of fonts that require hinting?"]
#[doc = ""]
#[doc = " <https://gitlab.freedesktop.org/freetype/freetype/-/blob/80a507a6b8e3d2906ad2c8ba69329bd2fb2a85ef/src/truetype/ttobjs.c#L174>"]
#[must_use]
fn matches_hint_reliant_name_list(name: &str) -> Result<HintReliance, Never> {
  let Ok(name_2) = skip_pdf_random_tag(name);

  Ok(HintReliance::from(
    HINT_RELIANT_NAMES
      .iter()
      .any(|tricky_name| name_2.contains(*tricky_name)),
  ))
}

#[doc = " Fonts embedded in PDFs add random prefixes. Strip these"]
#[doc = " for tricky font comparison purposes."]
#[doc = ""]
#[doc = " <https://gitlab.freedesktop.org/freetype/freetype/-/blob/80a507a6b8e3d2906ad2c8ba69329bd2fb2a85ef/src/truetype/ttobjs.c#L153>"]
#[must_use]
fn skip_pdf_random_tag(name: &str) -> Result<&str, Never> {
  let bytes = name.as_bytes();
  let Ok(prefix) = pdf_prefix_state(bytes);

  match prefix {
    crate::explicit_answers::Alternatives::Any => return Ok(name),
    crate::explicit_answers::Alternatives::None => {}
  }

  pdf_name_tail(name, bytes)
}

fn pdf_prefix_state(bytes: &[u8]) -> Result<crate::explicit_answers::Alternatives, Never> {
  Ok(match bytes {
    [
      b'A'..=b'Z',
      b'A'..=b'Z',
      b'A'..=b'Z',
      b'A'..=b'Z',
      b'A'..=b'Z',
      b'A'..=b'Z',
      b'+',
      _,
      ..,
    ] => crate::explicit_answers::Alternatives::None,
    _ => crate::explicit_answers::Alternatives::Any,
  })
}

fn pdf_name_tail<'a>(name: &'a str, bytes: &'a [u8]) -> Result<&'a str, Never> {
  Ok(
    match core::str::from_utf8(match bytes.get(7..) {
      Some(element) => element,
      None => return Ok(name),
    }) {
      Ok(value) => value,
      Err(_invalid_utf8) => name,
    },
  )
}

#[doc = " <https://gitlab.freedesktop.org/freetype/freetype/-/blob/80a507a6b8e3d2906ad2c8ba69329bd2fb2a85ef/src/truetype/ttobjs.c#L180>"]
#[rustfmt::skip]
const HINT_RELIANT_NAMES: &[&str] = &[
    "cpop",
    "DFGirl-W6-WIN-BF",
    "DFGothic-EB",
    "DFGyoSho-Lt",
    "DFHei",


    "DFHSGothic-W5",
    "DFHSMincho-W3",
    "DFHSMincho-W7",
    "DFKaiSho-SB",
    "DFKaiShu",
    "DFKai-SB",

    "DFMing",


    "DLC",








    "HuaTianKaiTi?",
    "HuaTianSongTi?",
    "Ming(for ISO10646)",

    "MingLiU",

    "MingMedium",
    "PMingLiU",
    "MingLi43",
];

const MAX_HINT_RELIANT_NAME_LEN: u8 = 18;

#[derive(Copy, Clone, PartialEq, Default, Debug)]
struct TableId {
  checksum: u32,
  len: u32,
}

fn table_bytes<'a>(
  font: &FontRef<'a>,
  tag: Tag,
) -> Result<Option<console_core_font_reading::FontData<'a>>, Never> {
  Ok(
    match match font.table_data(tag) {
      Ok(value_) => Some(value_),
      Err(_unreadable_font_data) => None,
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    },
  )
}

impl TableId {
  #[must_use]
  fn from_font_and_tag(font: &FontRef, tag: Tag) -> Result<Option<Self>, Never> {
    let Ok(data) = table_bytes(font, tag);
    let data_2 = match data {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };
    let Ok(bytes) = data_2.as_bytes();
    let Ok(length) = data_2.len();
    let Ok(len) = console_core_number_conversion::fitted::<_, u32>(length);

    Ok(Some(Self {
      checksum: {
        let Ok(parsed) = console_core_font_reading::tables::compute_checksum(bytes);
        parsed
      },
      len,
    }))
  }
}

#[derive(Copy, Clone, PartialEq, Default, Debug)]
struct FontId {
  cvt: TableId,
  fpgm: TableId,
  prep: TableId,
}

fn table_id_or_default(font: &FontRef, tag: &[u8; 4]) -> Result<TableId, Never> {
  let Ok(tag_2) = Tag::new(tag);
  let Ok(explicit_value) = TableId::from_font_and_tag(font, tag_2);

  Ok(match explicit_value {
    Some(found_value) => found_value,
    None => Default::default(),
  })
}

impl FontId {
  #[must_use]
  fn from_font(font: &FontRef) -> Result<Self, Never> {
    Ok(Self {
      cvt: {
        let Ok(value) = table_id_or_default(font, b"cvt ");
        value
      },
      fpgm: {
        let Ok(value) = table_id_or_default(font, b"fpgm");
        value
      },
      prep: {
        let Ok(value) = table_id_or_default(font, b"prep");
        value
      },
    })
  }
}

#[doc = " Checks for fonts that require hinting based on the length and checksum of"]
#[doc = " the cvt, fpgm and prep tables."]
#[doc = ""]
#[doc = " Roughly equivalent to <https://gitlab.freedesktop.org/freetype/freetype/-/blob/80a507a6b8e3d2906ad2c8ba69329bd2fb2a85ef/src/truetype/ttobjs.c#L309>"]
#[must_use]
fn matches_hint_reliant_id_list(font_id: FontId) -> Result<HintReliance, Never> {
  Ok(HintReliance::from(HINT_RELIANT_IDS.contains(&font_id)))
}

#[doc = " <https://gitlab.freedesktop.org/freetype/freetype/-/blob/80a507a6b8e3d2906ad2c8ba69329bd2fb2a85ef/src/truetype/ttobjs.c#L314>"]
#[rustfmt::skip]
const HINT_RELIANT_IDS: &[FontId] = &[

    FontId {
        cvt: TableId { checksum: 0x05BCF058, len: 0x000002E4 },
        fpgm: TableId { checksum: 0x28233BF1, len: 0x000087C4 },
        prep: TableId { checksum: 0xA344A1EA, len: 0x000001E1 },
    },

    FontId {
        cvt: TableId { checksum: 0x05BCF058, len: 0x000002E4 },
        fpgm: TableId { checksum: 0x28233BF1, len: 0x000087C4 },
        prep: TableId { checksum: 0xA344A1EB, len: 0x000001E1 },
    },

    FontId {
        cvt: TableId { checksum: 0x12C3EBB2, len: 0x00000350 },
        fpgm: TableId { checksum: 0xB680EE64, len: 0x000087A7 },
        prep: TableId { checksum: 0xCE939563, len: 0x00000758 },
    },

    FontId {
        cvt: TableId { checksum: 0x11E5EAD4, len: 0x00000350 },
        fpgm: TableId { checksum: 0xCE5956E9, len: 0x0000BC85 },
        prep: TableId { checksum: 0x8272F416, len: 0x00000045 },
    },

    FontId {
        cvt: TableId { checksum: 0x1257EB46, len: 0x00000350 },
        fpgm: TableId { checksum: 0xF699D160, len: 0x0000715F },
        prep: TableId { checksum: 0xD222F568, len: 0x000003BC },
    },

    FontId {
        cvt: TableId { checksum: 0x1262EB4E, len: 0x00000350 },
        fpgm: TableId { checksum: 0xE86A5D64, len: 0x00007940 },
        prep: TableId { checksum: 0x7850F729, len: 0x000005FF },
    },

    FontId {
        cvt: TableId { checksum: 0x122DEB0A, len: 0x00000350 },
        fpgm: TableId { checksum: 0x3D16328A, len: 0x0000859B },
        prep: TableId { checksum: 0xA93FC33B, len: 0x000002CB },
    },

    FontId {
        cvt: TableId { checksum: 0x125FEB26, len: 0x00000350 },
        fpgm: TableId { checksum: 0xA5ACC982, len: 0x00007EE1 },
        prep: TableId { checksum: 0x90999196, len: 0x0000041F },
    },

    FontId {
        cvt: TableId { checksum: 0x11E5EAD4, len: 0x00000350 },
        fpgm: TableId { checksum: 0x5A30CA3B, len: 0x00009063 },
        prep: TableId { checksum: 0x13A42602, len: 0x0000007E },
    },

    FontId {
        cvt: TableId { checksum: 0x11E5EAD4, len: 0x00000350 },
        fpgm: TableId { checksum: 0xA6E78C01, len: 0x00008998 },
        prep: TableId { checksum: 0x13A42602, len: 0x0000007E },
    },

    FontId {
        cvt: TableId { checksum: 0x11E5EAD4, len: 0x00000360 },
        fpgm: TableId { checksum: 0x9DB282B2, len: 0x0000C06E },
        prep: TableId { checksum: 0x53E6D7CA, len: 0x00000082 },
    },

    FontId {
        cvt: TableId { checksum: 0x1243EB18, len: 0x00000350 },
        fpgm: TableId { checksum: 0xBA0A8C30, len: 0x000074AD },
        prep: TableId { checksum: 0xF3D83409, len: 0x0000037B },
    },

    FontId {
        cvt: TableId { checksum: 0x07DCF546, len: 0x00000308 },
        fpgm: TableId { checksum: 0x40FE7C90, len: 0x00008E2A },
        prep: TableId { checksum: 0x608174B5, len: 0x0000007A },
    },

    FontId {
        cvt: TableId { checksum: 0xEB891238, len: 0x00000308 },
        fpgm: TableId { checksum: 0xD2E4DCD4, len: 0x0000676F },
        prep: TableId { checksum: 0x8EA5F293, len: 0x000003B8 },
    },

    FontId {
        cvt: TableId { checksum: 0xFFFBFFFC, len: 0x00000008 },
        fpgm: TableId { checksum: 0x9C9E48B8, len: 0x0000BEA2 },
        prep: TableId { checksum: 0x70020112, len: 0x00000008 },
    },

    FontId {
        cvt: TableId { checksum: 0xFFFBFFFC, len: 0x00000008 },
        fpgm: TableId { checksum: 0x0A5A0483, len: 0x00017C39 },
        prep: TableId { checksum: 0x70020112, len: 0x00000008 },
    },

    FontId {
        cvt: TableId { checksum: 0x00000000, len: 0x00000000 },
        fpgm: TableId { checksum: 0x40C92555, len: 0x000000E5 },
        prep: TableId { checksum: 0xA39B58E3, len: 0x0000117C },
    },

    FontId {
        cvt: TableId { checksum: 0x00000000, len: 0x00000000 },
        fpgm: TableId { checksum: 0x33C41652, len: 0x000000E5 },
        prep: TableId { checksum: 0x26D6C52A, len: 0x00000F6A },
    },

    FontId {
        cvt: TableId { checksum: 0x00000000, len: 0x00000000 },
        fpgm: TableId { checksum: 0x6DB1651D, len: 0x0000019D },
        prep: TableId { checksum: 0x6C6E4B03, len: 0x00002492 },
    },

    FontId {
        cvt: TableId { checksum: 0x00000000, len: 0x00000000 },
        fpgm: TableId { checksum: 0x40C92555, len: 0x000000E5 },
        prep: TableId { checksum: 0xDE51FAD0, len: 0x0000117C },
    },

    FontId {
        cvt: TableId { checksum: 0x00000000, len: 0x00000000 },
        fpgm: TableId { checksum: 0x85E47664, len: 0x000000E5 },
        prep: TableId { checksum: 0xA6C62831, len: 0x00001CAA },
    },

    FontId {
        cvt: TableId { checksum: 0x00000000, len: 0x00000000 },
        fpgm: TableId { checksum: 0x2D891CFD, len: 0x0000019D },
        prep: TableId { checksum: 0xA0604633, len: 0x00001DE8 },
    },

    FontId {
        cvt: TableId { checksum: 0x00000000, len: 0x00000000 },
        fpgm: TableId { checksum: 0x40AA774C, len: 0x000001CB },
        prep: TableId { checksum: 0x9B5CAA96, len: 0x00001F9A },
    },

    FontId {
        cvt: TableId { checksum: 0x00000000, len: 0x00000000 },
        fpgm: TableId { checksum: 0x0D3DE9CB, len: 0x00000141 },
        prep: TableId { checksum: 0xD4127766, len: 0x00002280 },
    },

    FontId {
        cvt: TableId { checksum: 0x00000000, len: 0x00000000 },
        fpgm: TableId { checksum: 0x4A692698, len: 0x000001F0 },
        prep: TableId { checksum: 0x340D4346, len: 0x00001FCA },
    },

    FontId {
        cvt: TableId { checksum: 0x00000000, len: 0x00000000 },
        fpgm: TableId { checksum: 0xCD34C604, len: 0x00000166 },
        prep: TableId { checksum: 0x6CF31046, len: 0x000022B0 },
    },

    FontId {
        cvt: TableId { checksum: 0x00000000, len: 0x00000000 },
        fpgm: TableId { checksum: 0x5DA75315, len: 0x0000019D },
        prep: TableId { checksum: 0x40745A5F, len: 0x000022E0 },
    },

    FontId {
        cvt: TableId { checksum: 0x00000000, len: 0x00000000 },
        fpgm: TableId { checksum: 0xF055FC48, len: 0x000001C2 },
        prep: TableId { checksum: 0x3900DED3, len: 0x00001E18 },
    },

    FontId {
        cvt: TableId { checksum: 0x00170003, len: 0x00000060 },
        fpgm: TableId { checksum: 0xDBB4306E, len: 0x000058AA },
        prep: TableId { checksum: 0xD643482A, len: 0x00000035 },
    },

    FontId {
        cvt: TableId { checksum: 0x1269EB58, len: 0x00000350 },
        fpgm: TableId { checksum: 0x5CD5957A, len: 0x00006A4E },
        prep: TableId { checksum: 0xF758323A, len: 0x00000380 },
    },

    FontId {
        cvt: TableId { checksum: 0x122FEB0B, len: 0x00000350 },
        fpgm: TableId { checksum: 0x7F10919A, len: 0x000070A9 },
        prep: TableId { checksum: 0x7CD7E7B7, len: 0x0000025C },
    },
];

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn ensure_max_name_len() {
    let max_len = HINT_RELIANT_NAMES.iter().fold(0, |acc, name| {
      let Ok(fixed_index) = console_core_number_conversion::fixed_index(name.len());

      acc.max(fixed_index)
    });
    assert_eq!(max_len, u64::from(MAX_HINT_RELIANT_NAME_LEN));
  }

  #[test]
  fn skip_pdf_tags() {
    assert_eq!(
      ({
        let Ok(explicit_value) = skip_pdf_random_tag("ABCDEF+");
        explicit_value
      }),
      "ABCDEF+"
    );

    assert_eq!(
      ({
        let Ok(explicit_value) = skip_pdf_random_tag("AbCdEF+Arial");
        explicit_value
      }),
      "AbCdEF+Arial"
    );

    assert_eq!(
      ({
        let Ok(explicit_value) = skip_pdf_random_tag("Ab12EF+Arial");
        explicit_value
      }),
      "Ab12EF+Arial"
    );

    assert_eq!(
      ({
        let Ok(explicit_value) = skip_pdf_random_tag("ABCDEFArial");
        explicit_value
      }),
      "ABCDEFArial"
    );

    assert_eq!(
      ({
        let Ok(explicit_value) = skip_pdf_random_tag("ABCDEFG+Arial");
        explicit_value
      }),
      "ABCDEFG+Arial"
    );

    assert_eq!(
      ({
        let Ok(explicit_value) = skip_pdf_random_tag("ABCDE+Arial");
        explicit_value
      }),
      "ABCDE+Arial"
    );

    assert_eq!(
      ({
        let Ok(explicit_value) = skip_pdf_random_tag("ABCDEF+Arial");
        explicit_value
      }),
      "Arial"
    );
  }

  #[test]
  fn all_hint_reliant_names() {
    for name in HINT_RELIANT_NAMES {
      assert!(matches!(
        {
          let Ok(explicit_value) = matches_hint_reliant_name_list(name);
          explicit_value
        },
        HintReliance::Reliant
      ));
    }
  }

  #[test]
  fn non_hint_reliant_names() {
    for not_tricky in ["Roboto", "Arial", "Helvetica", "Blah", ""] {
      assert!(!matches!(
        {
          let Ok(explicit_value) = matches_hint_reliant_name_list(not_tricky);
          explicit_value
        },
        HintReliance::Reliant
      ));
    }
  }
}
