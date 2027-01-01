//! Font format detection.

use crate::{FileRef, FontRead};

#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug)]
pub enum FontFormat {
  Sfnt(u32),
  Type1,
  Cff(u32),
}

#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug)]
pub enum FontContainer {
  Sfnt,
  Standalone,
}

impl FontFormat {
  pub fn new(data: &[u8]) -> Result<Option<Self>, console_core_never::Never> {
    Ok(match sfnt_format(data) {
      Ok(Some(format)) => Some(format),
      Ok(None) => {
        let Ok(answer) = standalone_format(data);

        answer
      }
    })
  }

  pub fn container(&self) -> Result<FontContainer, console_core_never::Never> {
    Ok(match self {
      Self::Sfnt(_) => FontContainer::Sfnt,
      Self::Type1 | Self::Cff(_) => FontContainer::Standalone,
    })
  }

  pub fn num_fonts(&self) -> Result<u32, console_core_never::Never> {
    Ok(match self {
      Self::Sfnt(n) | Self::Cff(n) => *n,
      Self::Type1 => 1,
    })
  }
}

#[must_use]
fn type1_header(data: &[u8]) -> Result<Option<&[u8]>, console_core_never::Never> {
  Ok(
    data
      .strip_prefix(b"%!PS-AdobeFont")
      .or_else(|| data.strip_prefix(b"%!FontType")),
  )
}

fn sfnt_format(data: &[u8]) -> Result<Option<FontFormat>, console_core_never::Never> {
  Ok(match FileRef::new(data) {
    Ok(FileRef::Collection(collection)) => {
      let Ok(count) = collection.len();
      Some(FontFormat::Sfnt(count))
    }
    Ok(FileRef::Font(_font)) => Some(FontFormat::Sfnt(1)),
    Err(_unreadable_sfnt_header) => None,
  })
}

fn standalone_format(data: &[u8]) -> Result<Option<FontFormat>, console_core_never::Never> {
  match type1_format(data) {
    Ok(Some(format)) => Ok(Some(format)),
    Ok(None) => cff_format(data),
  }
}

fn type1_format(data: &[u8]) -> Result<Option<FontFormat>, console_core_never::Never> {
  let Ok(direct_header) = type1_header(data);

  match direct_header {
    Some(_header) => Ok(Some(FontFormat::Type1)),
    None => {
      let payload = match data.get(6..) {
        Some(bytes) => bytes,
        None => return Ok(None),
      };
      let Ok(header) = type1_header(payload);

      Ok(header.map(|_| FontFormat::Type1))
    }
  }
}

fn cff_format(data: &[u8]) -> Result<Option<FontFormat>, console_core_never::Never> {
  let Ok(font_data) = crate::FontData::new(data);

  Ok(match crate::ps::cff::v1::Cff::read(font_data) {
    Ok(cff) => {
      let Ok(parsed_top_dicts) = cff.top_dicts();
      let Ok(count) = parsed_top_dicts.count();
      Some(FontFormat::Cff(u32::from(count)))
    }
    Err(_unreadable_cff_header) => None,
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::{FontRef, TableProvider};

  #[test]
  fn check_formats() -> ::core::result::Result<(), crate::test_support::Failure> {
    let Ok(pure_cff) = {
      let Ok(parsed) =
        match match FontRef::new(console_core_font_fixtures::MATERIAL_ICONS_SUBSET) {
          ::core::result::Result::Ok(read_value) => read_value,
          ::core::result::Result::Err(read_error) => {
            return ::core::result::Result::Err(crate::test_support::Failure::from(read_error));
          }
        }
        .cff()
        {
          ::core::result::Result::Ok(read_value) => read_value,
          ::core::result::Result::Err(read_error) => {
            return ::core::result::Result::Err(crate::test_support::Failure::from(read_error));
          }
        }
        .offset_data();
      parsed
    }
    .as_bytes();
    use FontFormat::*;

    #[rustfmt::skip]
        let pairs = [
            (console_core_font_fixtures::CANTARELL_VF_TRIMMED, Sfnt(1)),
            (console_core_font_fixtures::TINOS_SUBSET, Sfnt(1)),
            (pure_cff, Cff(1)),
            (console_core_font_fixtures::ttc::TTC, Sfnt(2)),
            (console_core_font_fixtures::type1::NOTO_SERIF_REGULAR_SUBSET_PFA, Type1),
        ];
    check_pairs(pairs)
  }

  #[cfg(test)]
  fn check_pairs(
    pairs: [(&[u8], FontFormat); 5],
  ) -> ::core::result::Result<(), crate::test_support::Failure> {
    for (data, expected_format) in pairs {
      let Ok(parsed_new) = FontFormat::new(data);
      let fixture_value = crate::test_support::fixture_value(parsed_new, "fixture value")?;
      assert_eq!(fixture_value, expected_format);
    }

    assert!(
      {
        let Ok(parsed) = FontFormat::new(b"I'm not a font");
        parsed
      }
      .is_none()
    );
    ::core::result::Result::Ok(())
  }
}
