use crate::hb::tables::{SelectedCmapSubtable, TableRanges};
use console_core_iteration::reject::*;
use console_core_never::Never;

use super::cache::hb_cache_t;
use console_core_font_reading::{
  FontRef, TableProvider,
  tables::cmap::{Cmap, Cmap14, CmapSubtable, LegacyEncoding, MapVariant},
  types::GlyphId,
};

pub type cache_t = hb_cache_t<21, 19, 256, 32>;

#[derive(Clone)]
pub struct Charmap<'a> {
  subtable: Option<(SelectedCmapSubtable, CmapSubtable<'a>)>,
  vs_subtable: Option<Cmap14<'a>>,
}

impl<'a> Charmap<'a> {
  #[must_use]
  pub fn new(font: &FontRef<'a>, table_ranges: &TableRanges) -> Result<Self, Never> {
    let Ok(explicit_value) = table_ranges.cmap.resolve_table::<Cmap>(font);

    Ok(match explicit_value {
      Some(cmap) => {
        let Ok(data) = cmap.offset_data();
        let Ok(records) = cmap.encoding_records();
        let subtable = table_ranges.cmap_subtable.and_then(|s| {
          let stored = {
            let Ok(s_index) = console_core_number_conversion::index({
              let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(s.index);
              migrated_value
            });
            let checked_value = records.get(s_index)?;
            checked_value
          }
          .subtable(data)
          .map_or_else(|_unreadable_font_data_| None, Some)?;
          Some((s, stored))
        });
        let vs_subtable = table_ranges
          .cmap_vs_subtable
          .and_then(|index| {
            records.get({
              let Ok(position) = console_core_number_conversion::index({
                let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(index);
                migrated_value
              });
              position
            })
          })
          .and_then(|rec| {
            rec
              .subtable(data)
              .map_or_else(|_unreadable_font_data| None, Some)
          })
          .and_then(|subtable_2| match subtable_2 {
            CmapSubtable::Format14(table) => Some(table),
            CmapSubtable::Format0(_)
            | CmapSubtable::Format2(_)
            | CmapSubtable::Format4(_)
            | CmapSubtable::Format6(_)
            | CmapSubtable::Format8(_)
            | CmapSubtable::Format10(_)
            | CmapSubtable::Format12(_)
            | CmapSubtable::Format13(_) => None,
          });
        Self {
          subtable,
          vs_subtable,
        }
      }
      None => Self {
        subtable: None,
        vs_subtable: None,
      },
    })
  }

  #[must_use]
  pub fn from_tables(font: &impl TableProvider<'a>) -> Result<Self, Never> {
    Ok(match font.cmap() {
      Ok(cmap) => {
        let Ok(parsed_best_subtable) = cmap.best_subtable();
        let subtable = parsed_best_subtable.map(|(index, record, subtable)| {
          let Ok(legacy_encoding) = record.legacy_encoding();

          (
            SelectedCmapSubtable {
              index,
              legacy_encoding,
            },
            subtable,
          )
        });
        Self {
          subtable,
          vs_subtable: {
            let Ok(parsed) = cmap.uvs_subtable();
            parsed
          }
          .map(|(_, subtable_2)| subtable_2),
        }
      }
      Err(_missing_cmap_table) => Self {
        subtable: None,
        vs_subtable: None,
      },
    })
  }

  #[must_use]
  pub fn map(&self, mut c: u32) -> Result<Option<GlyphId>, Never> {
    let subtable = match self.subtable.as_ref() {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };

    match (subtable.0.legacy_encoding, c) {
      (LegacyEncoding::MacRoman, 0x80..) => {
        c = {
          let Ok(explicit_value) = unicode_to_macintosh_roman(c);
          explicit_value
        }
      }
      (_, _) => {}
    }

    let Ok(result) = Self::map_codepoint(&subtable.1, c);

    Self::map_with_subtable(c, subtable, result)
  }

  fn map_with_subtable(
    c: u32,
    subtable: &(SelectedCmapSubtable, CmapSubtable<'_>),
    result: Option<GlyphId>,
  ) -> Result<Option<GlyphId>, Never> {
    match (result, subtable.0.legacy_encoding, c) {
      (None, LegacyEncoding::WindowsSymbol, ..=0x00FF) => {
        Self::map_codepoint(&subtable.1, c.wrapping_add(0xF000))
      }
      (mapping, _, _) => Ok(mapping),
    }
  }

  fn map_codepoint(table: &CmapSubtable<'_>, c: u32) -> Result<Option<GlyphId>, Never> {
    Ok(match table {
      CmapSubtable::Format0(table_2) => {
        let Ok(parsed) = table_2.map_codepoint(c);
        parsed
      }
      CmapSubtable::Format6(table_3) => {
        let Ok(parsed) = table_3.map_codepoint(c);
        parsed
      }
      CmapSubtable::Format10(table_4) => {
        let Ok(start_char_code) = table_4.start_char_code();

        let index = match c.checked_sub(start_char_code) {
          Some(offset) => offset,
          None => return Ok(None),
        };
        let Ok(count) = table_4.num_chars();

        match crate::explicit_answers::LowerBound::from(index < count) {
          crate::explicit_answers::LowerBound::NotBelow => None,
          crate::explicit_answers::LowerBound::Below => {
            let Ok(glyphs) = table_4.glyph_id_array();
            let Ok(position) = console_core_number_conversion::index(u64::from(index));
            glyphs.get(position).map(|gid| {
              let Ok(value) = gid.get();
              GlyphId::from(value)
            })
          }
        }
      }
      CmapSubtable::Format4(table_5) => {
        let Ok(parsed) = table_5.map_codepoint(c);
        parsed
      }
      CmapSubtable::Format12(table_6) => {
        let Ok(parsed) = table_6.map_codepoint(c);
        parsed
      }
      CmapSubtable::Format13(table_7) => {
        let Ok(parsed) = table_7.map_codepoint(c);
        parsed
      }
      CmapSubtable::Format2(_) | CmapSubtable::Format8(_) | CmapSubtable::Format14(_) => None,
    })
  }

  #[must_use]
  pub fn map_variant(
    &self,
    crate::arguments::VariationGlyph {
      codepoint: c,
      selector: vs,
    }: crate::arguments::VariationGlyph,
  ) -> Result<Option<GlyphId>, Never> {
    Ok(self.vs_subtable.as_ref().and_then(|subtable| {
      let Ok(parsed_map_variant) = subtable.map_variant(c, vs);
      let checked_value = parsed_map_variant?;

      match checked_value {
        MapVariant::UseDefault => {
          let Ok(explicit_value) = self.map(c);
          explicit_value
        }
        MapVariant::Variant(gid) => Some(gid),
      }
    }))
  }
}

#[must_use]
fn unicode_to_macintosh_roman(c: u32) -> Result<u32, Never> {
  let Ok(code) = console_core_macintosh_roman::encode(c);

  Ok(match code.reject(|code_2| *code_2 < 0x80) {
    Some(code_3) => u32::from(code_3),
    None => 0,
  })
}

#[cfg(test)]
mod tests {
  use super::unicode_to_macintosh_roman;

  #[test]
  fn only_extended_macintosh_roman_codes_are_remapped() {
    assert_eq!(
      ({
        let Ok(explicit_value) = unicode_to_macintosh_roman(u32::from('Ä'));
        explicit_value
      }),
      0x80
    );
    assert_eq!(
      ({
        let Ok(explicit_value) = unicode_to_macintosh_roman(u32::from('é'));
        explicit_value
      }),
      0x8e
    );
    assert_eq!(
      ({
        let Ok(explicit_value) = unicode_to_macintosh_roman(u32::from('⌘'));
        explicit_value
      }),
      0
    );
    assert_eq!(
      ({
        let Ok(explicit_value) = unicode_to_macintosh_roman(0x100c4);
        explicit_value
      }),
      0
    );
  }
}
