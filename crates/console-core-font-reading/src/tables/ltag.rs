//! The [language tag](https://developer.apple.com/fonts/TrueType-Reference-Manual/RM06/Chap6ltag.html) table.

use console_core_schema::{Identity, Schema};
include!("../../../../generated/console-core-font-reading/generated_ltag.rs");

impl<'a> Ltag<'a> {
  #[must_use = "iterators are lazy and must be consumed"]
  pub fn tag_indices(
    &self,
  ) -> Result<impl Iterator<Item = (u32, &'a str)> + use<'a>, console_core_never::Never> {
    let Ok(value_1) = self.offset_data();

    let Ok(table_data) = value_1.as_bytes();
    let Ok(tag_ranges) = self.tag_ranges();

    Ok(
      tag_ranges
        .iter()
        .enumerate()
        .flat_map(move |(index, range)| {
          let start = {
            let Ok(offset) = range.offset();
            let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(offset);
            migrated_value
          };

          let range_2 = start..::core::primitive::u64::wrapping_add(start, {
            let Ok(length) = range.length();
            let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(length);
            migrated_value
          });
          let Ok(value_2) = console_core_number_conversion::indices(range_2);

          let string_bytes = table_data.get(value_2)?;
          let s = match core::str::from_utf8(string_bytes) {
            ::core::result::Result::Ok(value__) => ::core::option::Option::Some(value__),
            ::core::result::Result::Err(_invalid_utf8) => ::core::option::Option::None,
          }?;
          Some((
            ({
              let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(index);
              migrated_value
            }),
            s,
          ))
        }),
    )
  }

  pub fn index_for_tag(&self, tag: &str) -> Result<Option<u32>, console_core_never::Never> {
    let Ok(mut parsed_tag_indices) = self.tag_indices();
    Ok(parsed_tag_indices.find_map(|(index, candidate)| {
      let Ok(found) = Identity::<&str>::SCHEMA.when_equivalent(&candidate, &tag, || index);
      found
    }))
  }
}

#[cfg(test)]
mod tests {

  use super::*;

  #[test]
  fn tags() -> ::core::result::Result<(), crate::read::ReadError> {
    let mut buf = console_core_font_fixtures::bebuffer::BeBuffer::default();

    buf.extend([1u32, 0, 3]);

    buf.extend([24u16, 2, 26, 2, 28, 2]);

    buf.extend("enspsr".as_bytes().iter().copied());
    let expected_tags = [(0, "en"), (1, "sp"), (2, "sr")];
    let ltag = Ltag::read(<crate::font_data::FontData<'_> as ::core::convert::From<
      &[::core::primitive::u8],
    >>::from(&*buf))?;
    let Ok(parsed_tag_indices_2) = ltag.tag_indices();
    let tags = parsed_tag_indices_2.collect::<Vec<_>>();
    assert_eq!(tags, expected_tags);
    assert_eq!(ltag.index_for_tag("en"), Ok(Some(0)));
    assert_eq!(ltag.index_for_tag("sp"), Ok(Some(1)));
    assert_eq!(ltag.index_for_tag("sr"), Ok(Some(2)));
    assert_eq!(ltag.index_for_tag("ar"), Ok(None));
    assert_eq!(ltag.index_for_tag("hi"), Ok(None));
    ::core::result::Result::Ok(())
  }
}
