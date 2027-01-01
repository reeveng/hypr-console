//! CFF version 2.

include!("../../../../../generated/console-core-font-reading/generated_cff2.rs");

#[derive(Clone)]
pub struct Cff2<'a> {
  header: Cff2Header<'a>,
  global_subrs: Index<'a>,
}

impl<'a> Cff2<'a> {
  pub fn offset_data(&self) -> Result<FontData<'a>, console_core_never::Never> {
    let Ok(value_1) = self.header.offset_data();

    Ok(value_1)
  }

  pub fn header(&self) -> Result<&Cff2Header<'a>, console_core_never::Never> {
    Ok(&self.header)
  }

  pub fn top_dict_data(&self) -> Result<&'a [u8], console_core_never::Never> {
    let Ok(top_dict_data) = self.header.top_dict_data();

    Ok(top_dict_data)
  }

  pub fn global_subrs(&self) -> Result<Index<'a>, console_core_never::Never> {
    Ok(self.global_subrs.clone())
  }
}

impl TopLevelTable for Cff2<'_> {
  const TAG: Tag = ({
    let Ok(value) = Tag::new(b"CFF2");
    value
  });
}

impl<'a> FontRead<'a> for Cff2<'a> {
  fn read(data: FontData<'a>) -> Result<Self, ReadError> {
    let header = Cff2Header::read(data)?;
    let Ok(trailing_data) = header.trailing_data();
    let Ok(value_2) = FontData::new(trailing_data);

    let global_subrs = Index::read(value_2)?;
    Ok(Self {
      header,
      global_subrs,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::{FontData, FontRead, FontRef, TableProvider};

  #[test]
  fn read_example_cff2_table() -> ::core::result::Result<(), crate::read::ReadError> {
    let cff2 = Cff2::read({
      let Ok(explicit_value) = FontData::new(console_core_font_fixtures::cff2::EXAMPLE);
      explicit_value
    })?;
    assert_eq!(
      {
        let Ok(parsed) = cff2.header();
        parsed
      }
      .major_version(),
      Ok(2)
    );
    assert_eq!(
      {
        let Ok(parsed) = cff2.header();
        parsed
      }
      .minor_version(),
      Ok(0)
    );
    assert_eq!(
      {
        let Ok(parsed) = cff2.header();
        parsed
      }
      .header_size(),
      Ok(5)
    );
    assert_eq!(
      {
        let Ok(parsed) = cff2.top_dict_data();
        parsed
      }
      .len(),
      7
    );
    assert_eq!(
      {
        let Ok(parsed) = cff2.global_subrs();
        parsed
      }
      .count(),
      Ok(0)
    );
    ::core::result::Result::Ok(())
  }

  #[test]
  fn read_cantarell() -> ::core::result::Result<(), crate::read::ReadError> {
    let font = FontRef::new(console_core_font_fixtures::CANTARELL_VF_TRIMMED)?;
    let cff2 = font.cff2()?;
    assert_eq!(
      {
        let Ok(parsed) = cff2.header();
        parsed
      }
      .major_version(),
      Ok(2)
    );
    assert_eq!(
      {
        let Ok(parsed) = cff2.header();
        parsed
      }
      .minor_version(),
      Ok(0)
    );
    assert_eq!(
      {
        let Ok(parsed) = cff2.header();
        parsed
      }
      .header_size(),
      Ok(5)
    );
    assert_eq!(
      {
        let Ok(parsed) = cff2.top_dict_data();
        parsed
      }
      .len(),
      7
    );
    assert_eq!(
      {
        let Ok(parsed) = cff2.global_subrs();
        parsed
      }
      .count(),
      Ok(0)
    );
    ::core::result::Result::Ok(())
  }
}
