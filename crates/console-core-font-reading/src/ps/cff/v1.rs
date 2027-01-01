//! CFF version 1.

include!("../../../../../generated/console-core-font-reading/generated_cff.rs");

use crate::ps::{
  cff::{charset::Charset, dict},
  error::Error,
  string::Sid,
};

#[derive(Clone)]
pub struct Cff<'a> {
  header: CffHeader<'a>,
  names: Index<'a>,
  top_dicts: Index<'a>,
  strings: Index<'a>,
  global_subrs: Index<'a>,
}

impl<'a> Cff<'a> {
  pub fn offset_data(&self) -> Result<FontData<'a>, console_core_never::Never> {
    let Ok(value_1) = self.header.offset_data();

    Ok(value_1)
  }

  pub fn header(&self) -> Result<CffHeader<'a>, console_core_never::Never> {
    Ok(self.header.clone())
  }

  pub fn names(&self) -> Result<Index<'a>, console_core_never::Never> {
    Ok(self.names.clone())
  }

  pub fn name(&self, index: u64) -> Result<Option<&'a [u8]>, console_core_never::Never> {
    Ok(match self.names.get(index) {
      Ok(value) => Some(value),
      Err(_invalid_name_index) => None,
    })
  }

  pub fn top_dicts(&self) -> Result<Index<'a>, console_core_never::Never> {
    Ok(self.top_dicts.clone())
  }

  pub fn strings(&self) -> Result<Index<'a>, console_core_never::Never> {
    Ok(self.strings.clone())
  }

  pub fn string(&self, id: Sid) -> Result<Option<&'a [u8]>, console_core_never::Never> {
    Ok(match id.resolve_standard() {
      Ok(name) => Some(name),
      Err(ix) => match self.strings.get(ix) {
        Ok(value) => Some(value),
        Err(_invalid_string_index) => None,
      },
    })
  }

  pub fn global_subrs(&self) -> Result<Index<'a>, console_core_never::Never> {
    Ok(self.global_subrs.clone())
  }

  pub fn charset(&self, top_dict_index: u64) -> Result<Option<Charset<'a>>, Error> {
    let Ok(parsed_top_dicts) = self.top_dicts();
    let top_dict = parsed_top_dicts.get(top_dict_index)?;
    let Ok(offset_data) = self.offset_data();
    let mut charset_offset: Option<u64> = None;
    let mut num_glyphs: Option<u32> = None;

    let Ok(parsed_entries) = dict::entries(top_dict, None);

    for entry in parsed_entries {
      match entry {
        Ok(dict::Entry::Charset(offset)) => {
          charset_offset = Some(offset);
        }
        Ok(dict::Entry::CharstringsOffset(offset)) => {
          let Ok(charstrings) = offset_data.split_off(offset);
          let charstrings_data = charstrings.ok_or(ReadError::OutOfBounds)?;
          let index = Index::read(charstrings_data)?;
          let Ok(count) = index.count();
          num_glyphs = Some(u32::from(count));
        }

        Ok(dict::Entry::Ros { .. }) => {
          return Ok(None);
        }
        Ok(_) => {}
        Err(_unreadable_dict_entry) => continue,
      }
    }

    match charset_offset.zip(num_glyphs) {
      Some((offset, count)) => {
        let charset = Charset::new(offset_data, offset, count)?;

        Ok(Some(charset))
      }
      None => Ok(None),
    }
  }
}

impl TopLevelTable for Cff<'_> {
  const TAG: Tag = ({
    let Ok(value) = Tag::new(b"CFF ");
    value
  });
}

impl<'a> FontRead<'a> for Cff<'a> {
  fn read(data: FontData<'a>) -> Result<Self, ReadError> {
    let header = CffHeader::read(data)?;
    let Ok(trailing_data) = header.trailing_data();
    let Ok(mut data_2) = FontData::new(trailing_data);
    let names = Index::read(data_2)?;
    let size_in_bytes = names.size_in_bytes()?;
    let Ok(value_3) = data_2.split_off(size_in_bytes);

    let top_dict_index_data = value_3.ok_or(ReadError::OutOfBounds)?;
    data_2 = top_dict_index_data;
    let top_dicts = Index::read(data_2)?;
    let top_dicts_size_in_bytes = top_dicts.size_in_bytes()?;
    let Ok(value_4) = data_2.split_off(top_dicts_size_in_bytes);

    let string_index_data = value_4.ok_or(ReadError::OutOfBounds)?;
    data_2 = string_index_data;
    let strings = Index::read(data_2)?;
    let strings_size_in_bytes = strings.size_in_bytes()?;
    let Ok(value_5) = data_2.split_off(strings_size_in_bytes);

    let global_subroutine_data = value_5.ok_or(ReadError::OutOfBounds)?;
    data_2 = global_subroutine_data;
    let global_subrs = Index::read(data_2)?;
    Ok(Self {
      header,
      names,
      top_dicts,
      strings,
      global_subrs,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::{FontRef, TableProvider};

  #[test]
  fn read_noto_serif_display_cff() -> ::core::result::Result<(), crate::test_support::Failure> {
    let font = FontRef::new(console_core_font_fixtures::NOTO_SERIF_DISPLAY_TRIMMED)?;
    let cff = font.cff()?;
    let Ok(header) = cff.header();
    assert_eq!(header.major(), Ok(1));
    assert_eq!(header.minor(), Ok(0));
    let Ok(top_dicts) = cff.top_dicts();
    let Ok(names) = cff.names();
    let Ok(strings) = cff.strings();
    assert_eq!(top_dicts.count(), Ok(1));
    assert_eq!(names.count(), Ok(1));
    assert_eq!(cff.global_subrs.count(), Ok(17));
    let name = crate::test_support::fixture_value(names.get(0), "font name")?;
    assert_eq!(name, b"NotoSerifDisplay-Regular");
    assert_eq!(strings.count(), Ok(5));

    for (id, expected) in [
      (391, "2.9"),
      (392, "Noto is a trademark of Google LLC."),
      (
        393,
        "Copyright 2022 The Noto Project Authors https:github.comnotofontslatin-greek-cyrillic",
      ),
      (394, "Noto Serif Display Regular"),
      (395, "Noto Serif Display"),
    ] {
      let Ok(sid) = Sid::new(id);
      assert_eq!(cff.string(sid), Ok(Some(expected.as_bytes())));
    }

    ::core::result::Result::Ok(())
  }

  #[test]
  fn glyph_names() -> Result<(), crate::test_support::Failure> {
    test_glyph_names(
      console_core_font_fixtures::NOTO_SERIF_DISPLAY_TRIMMED,
      &[".notdef", "i", "j", "k", "l"],
    )
  }

  #[test]
  fn icons_glyph_names() -> Result<(), crate::test_support::Failure> {
    test_glyph_names(
      console_core_font_fixtures::MATERIAL_ICONS_SUBSET,
      &[".notdef", "_10k"],
    )
  }

  fn test_glyph_names(
    font_data: &[u8],
    expected_names: &[&str],
  ) -> Result<(), crate::test_support::Failure> {
    let font = FontRef::new(font_data)?;
    let cff = font.cff()?;
    let maybe_charset = cff.charset(0)?;
    let charset = crate::test_support::fixture_value(maybe_charset, "CFF charset")?;
    test_charset(expected_names, cff, charset)
  }

  fn test_charset(
    expected_names: &[&str],
    cff: Cff<'_>,
    charset: Charset<'_>,
  ) -> Result<(), crate::test_support::Failure> {
    let name_for_sid = |sid| -> Result<&str, crate::test_support::Failure> {
      let Ok(parsed_string) = cff.string(sid);
      let bytes = crate::test_support::fixture_value(parsed_string, "CFF string ID")?;
      let name = core::str::from_utf8(bytes)?;
      Ok(name)
    };
    let names_by_lookup = (0..{
      let Ok(parsed) = charset.num_glyphs();
      parsed
    })
      .map(|id| {
        let Ok(glyph) = GlyphId::new(id);
        let sid = charset.string_id(glyph)?;
        name_for_sid(sid)
      })
      .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(names_by_lookup, expected_names);
    let Ok(parsed_iter) = charset.iter();
    let names_by_iter = parsed_iter
      .map(|(_glyph, sid)| name_for_sid(sid))
      .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(names_by_iter, expected_names);
    Ok(())
  }
}
