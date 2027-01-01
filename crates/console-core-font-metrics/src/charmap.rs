//! Mapping of characters (codepoints, not graphemes) to nominal glyph identifiers.
//!
//! If you have never run into character to glyph mapping before
//! [Glyph IDs and the 'cmap' table](https://rsheeter.github.io/font101/#glyph-ids-and-the-cmap-table)
//! might be informative.
//!
//! The functionality in this module provides a 1-to-1 mapping from Unicode
//! characters (or [Unicode variation sequences](http://unicode.org/faq/vs.html)) to
//! nominal or "default" internal glyph identifiers for a given font.
//! This is a necessary first step, but generally insufficient for proper layout of
//! [complex text](https://en.wikipedia.org/wiki/Complex_text_layout) or even
//! simple text containing diacritics and ligatures.
//!
//! Comprehensive mapping of characters to positioned glyphs requires a process called
//! shaping. For more detail, see: [Why do I need a shaping engine?](https://harfbuzz.github.io/why-do-i-need-a-shaping-engine.html)

use crate::explicit_answers::Presence;
use console_core_font_reading::{
  FontData, FontRef, TableProvider,
  tables::cmap::{
    self, Cmap, Cmap4, Cmap4Iter, Cmap12, Cmap12Iter, Cmap14, Cmap14Iter, CmapIterLimits,
    CmapSubtable, EncodingRecord, PlatformId,
  },
  types::GlyphId,
};
use console_core_never::Never;

pub use console_core_font_reading::tables::cmap::MapVariant;

#[doc = " Mapping of characters to nominal glyph identifiers."]
#[doc = ""]
#[doc = " The mappings are derived from the [cmap](https://learn.microsoft.com/en-us/typography/opentype/spec/cmap)"]
#[doc = " table. Depending on the font, the returned mapping may have entries that point to virtual/phantom glyph"]
#[doc = " ids beyond the `num_glyphs` entry of the `maxp` table, which are only used during the shaping process,"]
#[doc = " for example."]
#[doc = ""]
#[doc = " ## Obtaining a Charmap"]
#[doc = ""]
#[doc = " Typically a Charmap is acquired by calling [charmap](crate::MetadataProvider::charmap) on a [FontRef]."]
#[doc = ""]
#[doc = " ## Selection strategy"]
#[doc = ""]
#[doc = " Fonts may contain multiple subtables in various formats supporting different encodings. The selection"]
#[doc = " strategy implemented here is designed to choose mappings that capture the broadest available Unicode"]
#[doc = " coverage:"]
#[doc = ""]
#[doc = " * Unicode characters: a symbol mapping subtable is selected if available. Otherwise, subtables supporting"]
#[doc = "   the Unicode full repertoire or Basic Multilingual Plane (BMP) are preferred, in that order. Formats"]
#[doc = "   [4](https://learn.microsoft.com/en-us/typography/opentype/spec/cmap#format-4-segment-mapping-to-delta-values)"]
#[doc = "   and [12](https://learn.microsoft.com/en-us/typography/opentype/spec/cmap#format-12-segmented-coverage) are"]
#[doc = "   supported."]
#[doc = ""]
#[doc = " * Unicode variation sequences: these are provided by a format"]
#[doc = "   [14](https://learn.microsoft.com/en-us/typography/opentype/spec/cmap#format-14-unicode-variation-sequences)"]
#[doc = "   subtable."]
#[doc = ""]
#[derive(Clone, Default)]
pub struct Charmap<'a> {
  codepoint_subtable: Option<CodepointSubtable<'a>>,
  variant_subtable: Option<Cmap14<'a>>,
  cmap12_limits: CmapIterLimits,
}

impl<'a> Charmap<'a> {
  #[doc = " Creates a new character map from the given font."]
  #[must_use]
  pub fn new(font: &FontRef<'a>) -> Result<Self, Never> {
    let cmap = match font.cmap() {
      Ok(cmap) => cmap,
      Err(_missing_cmap_table) => {
        return Ok(Default::default());
      }
    };
    let Ok(selection) = MappingSelection::new(font, &cmap);

    Ok(Self {
      codepoint_subtable: selection
        .codepoint_subtable
        .map(|subtable| CodepointSubtable {
          subtable,
          is_symbol: matches!(
            selection.mapping_index.codepoint_subtable,
            Some(MappingRecord::Symbol(_))
          ),
        }),
      variant_subtable: selection.variant_subtable,
      cmap12_limits: selection.mapping_index.cmap12_limits,
    })
  }

  #[doc = " Returns true if a suitable Unicode character mapping is available."]
  #[must_use]
  pub fn has_map(&self) -> Result<Presence, Never> {
    Ok(Presence::from(self.codepoint_subtable.is_some()))
  }

  #[doc = " Returns true if a symbol mapping was selected."]
  #[must_use]
  pub fn is_symbol(&self) -> Result<crate::explicit_answers::SymbolClass, Never> {
    Ok(crate::explicit_answers::SymbolClass::from(
      match self.codepoint_subtable.as_ref().map(|x| x.is_symbol) {
        Some(present) => present,
        None => false,
      },
    ))
  }

  #[doc = " Returns true if a Unicode variation sequence mapping is available."]
  #[must_use]
  pub fn has_variant_map(&self) -> Result<Presence, Never> {
    Ok(Presence::from(self.variant_subtable.is_some()))
  }

  #[doc = " Maps a character to a nominal glyph identifier."]
  #[doc = ""]
  #[doc = " Returns `None` if a mapping does not exist."]
  #[must_use]
  pub fn map(&self, ch: impl Into<u32>) -> Result<Option<GlyphId>, Never> {
    let checked_value = match self.codepoint_subtable.as_ref() {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };

    checked_value.map(<_ as ::core::convert::Into<u32>>::into(ch))
  }

  #[doc = " Returns an iterator over all mappings of codepoint to nominal glyph"]
  #[doc = " identifiers in the character map."]
  #[must_use]
  pub fn mappings(&self) -> Result<Mappings<'a>, Never> {
    Ok(
      match self.codepoint_subtable.as_ref().map(|subtable| {
        Mappings(match &subtable.subtable {
          SupportedSubtable::Format4(cmap4) => MappingsInner::Format4({
            let Ok(parsed) = cmap4.iter();
            parsed
          }),
          SupportedSubtable::Format12(cmap12) => MappingsInner::Format12({
            let Ok(parsed) = cmap12.iter_with_limits(self.cmap12_limits);
            parsed
          }),
        })
      }) {
        Some(found_value) => found_value,
        None => Mappings(MappingsInner::None),
      },
    )
  }

  #[doc = " Maps a character and variation selector to a nominal glyph identifier."]
  #[doc = ""]
  #[doc = " Returns `None` if a mapping does not exist."]
  #[must_use]
  pub fn map_variant(
    &self,
    ch: impl Into<u32>,
    selector: impl Into<u32>,
  ) -> Result<Option<MapVariant>, Never> {
    let checked_value = match self.variant_subtable.as_ref() {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };

    let Ok(parsed_map_variant) = checked_value.map_variant(ch, selector);
    Ok(parsed_map_variant)
  }

  #[doc = " Returns an iterator over all mappings of character and variation"]
  #[doc = " selector to nominal glyph identifier in the character map."]
  #[must_use]
  pub fn variant_mappings(&self) -> Result<VariantMappings<'a>, Never> {
    Ok(VariantMappings(self.variant_subtable.clone().map(
      |cmap14| {
        let Ok(parsed) = cmap14.iter();
        parsed
      },
    )))
  }
}

#[doc = " Cacheable indices of selected mapping tables for materializing a character"]
#[doc = " map."]
#[doc = ""]
#[doc = " Since [`Charmap`] carries a lifetime, it is difficult to store in a cache."]
#[doc = " This type serves as an acceleration structure that allows for construction"]
#[doc = " of a character map while skipping the search for the most suitable Unicode"]
#[doc = " mappings."]
#[derive(Copy, Clone, Default, Debug)]
pub struct MappingIndex {
  #[doc = " Index of Unicode or symbol mapping subtable."]
  codepoint_subtable: Option<MappingRecord>,
  #[doc = " Index of Unicode variation selector subtable."]
  variant_subtable: Option<u16>,
  #[doc = " Limits for iterating a cmap format 12 subtable."]
  cmap12_limits: CmapIterLimits,
}

#[derive(Copy, Clone, Debug)]
enum MappingRecord {
  Symbol(u16),
  Unicode(u16),
}

impl MappingIndex {
  #[doc = " Finds the indices of the most suitable Unicode mapping tables in the"]
  #[doc = " given font."]
  #[must_use]
  pub fn new(font: &FontRef) -> Result<Self, Never> {
    let cmap = match font.cmap() {
      Ok(cmap) => cmap,
      Err(_missing_cmap_table) => {
        return Ok(Default::default());
      }
    };

    Ok(
      ({
        let Ok(explicit_value) = MappingSelection::new(font, &cmap);
        explicit_value
      })
      .mapping_index,
    )
  }

  #[doc = " Creates a new character map for the given font using the tables referenced by"]
  #[doc = " the precomputed indices."]
  #[doc = ""]
  #[doc = " The font should be the same as the one used to construct this object."]
  #[must_use]
  pub fn charmap<'a>(&self, font: &FontRef<'a>) -> Result<Charmap<'a>, Never> {
    match font.cmap() {
      Ok(cmap) => charmap_from_cmap(self, &cmap),
      Err(_missing_cmap_table) => Ok(Default::default()),
    }
  }
}

#[doc = " Iterator over all mappings of character to nominal glyph identifier"]
#[doc = " in a character map."]
#[doc = ""]
#[doc = " This is created with the [`Charmap::mappings`] method."]
#[derive(Clone)]
pub struct Mappings<'a>(MappingsInner<'a>);

impl Iterator for Mappings<'_> {
  type Item = (u32, GlyphId);

  fn next(&mut self) -> Option<Self::Item> {
    match &mut self.0 {
      MappingsInner::None => None,
      MappingsInner::Format4(iter) => iter.find(|item| item.1 != GlyphId::NOTDEF),
      MappingsInner::Format12(iter) => iter.find(|item| item.1 != GlyphId::NOTDEF),
    }
  }
}

#[derive(Clone)]
enum MappingsInner<'a> {
  None,
  Format4(Cmap4Iter<'a>),
  Format12(Cmap12Iter<'a>),
}

#[doc = " Iterator over all mappings of character and variation selector to"]
#[doc = " nominal glyph identifier in a character map."]
#[doc = ""]
#[doc = " This is created with the [`Charmap::variant_mappings`] method."]
#[derive(Clone)]
pub struct VariantMappings<'a>(Option<Cmap14Iter<'a>>);

impl Iterator for VariantMappings<'_> {
  type Item = (u32, u32, MapVariant);

  fn next(&mut self) -> Option<Self::Item> {
    let strikes = self.0.as_mut()?;
    strikes.next()
  }
}

#[must_use]
fn mapping_index_of(record: MappingRecord) -> Result<u16, Never> {
  Ok(match record {
    MappingRecord::Symbol(index) | MappingRecord::Unicode(index) => index,
  })
}

fn codepoint_subtable_from_record<'a>(
  record: MappingRecord,
  data: FontData<'a>,
  records: &[EncodingRecord],
) -> Result<Option<CodepointSubtable<'a>>, Never> {
  let Ok(index) = mapping_index_of(record);
  let Ok(raw) = get_subtable(data, records, index);

  match raw {
    Some(selected) => supported_codepoint_subtable(record, selected),
    None => Ok(None),
  }
}

fn supported_codepoint_subtable<'a>(
  record: MappingRecord,
  selected: CmapSubtable<'a>,
) -> Result<Option<CodepointSubtable<'a>>, Never> {
  let Ok(subtable) = SupportedSubtable::new(selected);

  Ok(match subtable {
    Some(supported) => Some(CodepointSubtable {
      subtable: supported,
      is_symbol: matches!(record, MappingRecord::Symbol(_)),
    }),
    None => None,
  })
}

fn variant_subtable_from_index<'a>(
  index: u16,
  data: FontData<'a>,
  records: &[EncodingRecord],
) -> Result<Option<Cmap14<'a>>, Never> {
  let Ok(found) = get_subtable(data, records, index);

  Ok(match found {
    Some(subtable) => {
      let Ok(found_2) = format14_subtable(subtable);
      found_2
    }
    None => None,
  })
}

fn format14_subtable(subtable: CmapSubtable<'_>) -> Result<Option<Cmap14<'_>>, Never> {
  Ok(match subtable {
    CmapSubtable::Format14(cmap14) => Some(cmap14),
    CmapSubtable::Format0(_)
    | CmapSubtable::Format2(_)
    | CmapSubtable::Format4(_)
    | CmapSubtable::Format6(_)
    | CmapSubtable::Format8(_)
    | CmapSubtable::Format10(_)
    | CmapSubtable::Format12(_)
    | CmapSubtable::Format13(_) => None,
  })
}

fn charmap_from_cmap<'a>(index: &MappingIndex, cmap: &Cmap<'a>) -> Result<Charmap<'a>, Never> {
  let Ok(records) = cmap.encoding_records();
  let Ok(data) = cmap.offset_data();
  let codepoint_subtable = match index.codepoint_subtable {
    Some(record) => {
      let Ok(found) = codepoint_subtable_from_record(record, data, records);
      found
    }
    None => None,
  };
  let variant_subtable = match index.variant_subtable {
    Some(variant_index) => {
      let Ok(found) = variant_subtable_from_index(variant_index, data, records);
      found
    }
    None => None,
  };

  Ok(Charmap {
    codepoint_subtable,
    variant_subtable,
    cmap12_limits: index.cmap12_limits,
  })
}

fn get_subtable<'a>(
  data: FontData<'a>,
  records: &[EncodingRecord],
  index: u16,
) -> Result<Option<CmapSubtable<'a>>, Never> {
  Ok(
    (records.get({
      let Ok(position) = console_core_number_conversion::index({
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(index);
        migrated_value
      });
      position
    }))
    .and_then(|record| match record.subtable(data) {
      Ok(value_) => Some(value_),
      Err(_unreadable_font_data) => None,
    }),
  )
}

#[derive(Clone)]
struct CodepointSubtable<'a> {
  subtable: SupportedSubtable<'a>,
  #[doc = " True if the subtable is a symbol mapping."]
  is_symbol: bool,
}

impl CodepointSubtable<'_> {
  #[must_use]
  fn map(&self, codepoint: u32) -> Result<Option<GlyphId>, Never> {
    Ok(
      ({
        let Ok(explicit_value) = self.map_impl(codepoint);
        explicit_value
      })
      .or_else(|| match (self.is_symbol, codepoint) {
        (true, ..=0x00FF) => {
          let Ok(explicit_value) = self.map_impl(u32::wrapping_add(codepoint, 0xF000));
          explicit_value
        }
        _ => None,
      }),
    )
  }

  #[must_use]
  fn map_impl(&self, codepoint: u32) -> Result<Option<GlyphId>, Never> {
    let gid = match match &self.subtable {
      SupportedSubtable::Format4(subtable) => {
        let Ok(parsed) = subtable.map_codepoint(codepoint);
        parsed
      }
      SupportedSubtable::Format12(subtable) => {
        let Ok(parsed) = subtable.map_codepoint(codepoint);
        parsed
      }
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };

    Ok((gid != GlyphId::NOTDEF).then_some(gid))
  }
}

#[derive(Clone)]
enum SupportedSubtable<'a> {
  Format4(Cmap4<'a>),
  Format12(Cmap12<'a>),
}

impl<'a> SupportedSubtable<'a> {
  #[must_use]
  fn new(subtable: CmapSubtable<'a>) -> Result<Option<Self>, Never> {
    Ok(Some(match subtable {
      CmapSubtable::Format4(cmap4) => Self::Format4(cmap4),
      CmapSubtable::Format12(cmap12) => Self::Format12(cmap12),
      CmapSubtable::Format0(_)
      | CmapSubtable::Format2(_)
      | CmapSubtable::Format6(_)
      | CmapSubtable::Format8(_)
      | CmapSubtable::Format10(_)
      | CmapSubtable::Format13(_)
      | CmapSubtable::Format14(_) => return Ok(None),
    }))
  }

  #[must_use]
  fn from_cmap_record(
    cmap: &Cmap<'a>,
    record: &cmap::EncodingRecord,
  ) -> Result<Option<Self>, Never> {
    let Ok(explicit_value) = Self::new(
      match match record.subtable({
        let Ok(value) = cmap.offset_data();
        value
      }) {
        Ok(value_) => Some(value_),
        Err(_unreadable_font_data) => None,
      } {
        Some(explicit_value) => explicit_value,
        None => return Ok(None),
      },
    );

    Ok(explicit_value)
  }
}

#[doc = " The mapping kind of a cmap subtable."]
#[doc = ""]
#[doc = " The ordering is significant and determines the priority of subtable"]
#[doc = " selection (greater is better)."]
#[derive(Copy, Clone, PartialEq, PartialOrd)]
enum MappingKind {
  None,
  UnicodeBmp,
  UnicodeFull,
  Symbol,
}

#[doc = " The result of searching the cmap table for the \"best\" available"]
#[doc = " subtables."]
#[doc = ""]
#[doc = " For `codepoint_subtable`, best means either symbol (which is preferred)"]
#[doc = " or a Unicode subtable with the greatest coverage."]
#[doc = ""]
#[doc = " For `variant_subtable`, best means a format 14 subtable."]
struct MappingSelection<'a> {
  #[doc = " The mapping index accelerator that holds indices of the following"]
  #[doc = " subtables."]
  mapping_index: MappingIndex,
  #[doc = " Either a symbol subtable or the Unicode subtable with the"]
  #[doc = " greatest coverage."]
  codepoint_subtable: Option<SupportedSubtable<'a>>,
  #[doc = " Subtable that supports mapping Unicode variation sequences."]
  variant_subtable: Option<Cmap14<'a>>,
}

impl<'a> MappingSelection<'a> {
  #[must_use]
  fn new(font: &FontRef<'a>, cmap: &Cmap<'a>) -> Result<Self, Never> {
    let mut mapping_index = MappingIndex::default();
    let mut chosen = (MappingKind::None, None, None);
    let mut variant_subtable = None;
    let Ok(encoding_records) = cmap.encoding_records();

    for (i, record) in encoding_records.iter().enumerate().rev() {
      let Ok(index) = console_core_number_conversion::wrapped::<_, u64>(i);
      let Ok(()) = consider_encoding_record(
        cmap,
        record,
        index,
        MappingChoice {
          mapping_index: &mut mapping_index,
          chosen: &mut chosen,
          variant_subtable: &mut variant_subtable,
        },
      );
    }

    finish_mapping_selection(font, mapping_index, chosen, variant_subtable)
  }
}

struct MappingChoice<'a, 'b> {
  mapping_index: &'b mut MappingIndex,
  chosen: &'b mut (MappingKind, Option<u16>, Option<SupportedSubtable<'a>>),
  variant_subtable: &'b mut Option<Cmap14<'a>>,
}

fn choose_mapping<'a>(
  current: &mut (MappingKind, Option<u16>, Option<SupportedSubtable<'a>>),
  kind: MappingKind,
  index: u64,
  subtable: SupportedSubtable<'a>,
) -> Result<(), Never> {
  match crate::explicit_answers::UpperBound::from(kind > current.0) {
    crate::explicit_answers::UpperBound::Above => {
      let Ok(slot) = console_core_number_conversion::wrapped::<_, u16>(index);
      *current = (kind, Some(slot), Some(subtable));
    }
    crate::explicit_answers::UpperBound::NotAbove => {}
  }

  Ok(())
}

fn consider_supported_record<'a>(
  cmap: &Cmap<'a>,
  record: &EncodingRecord,
  index: u64,
  kind: MappingKind,
  chosen: &mut (MappingKind, Option<u16>, Option<SupportedSubtable<'a>>),
) -> Result<(), Never> {
  let Ok(explicit_value) = SupportedSubtable::from_cmap_record(cmap, record);

  match explicit_value {
    Some(subtable) => choose_mapping(chosen, kind, index, subtable),
    None => Ok(()),
  }
}

fn consider_variant_record<'a>(
  cmap: &Cmap<'a>,
  record: &EncodingRecord,
  index: u64,
  mapping_index: &mut MappingIndex,
  variant_subtable: &mut Option<Cmap14<'a>>,
) -> Result<(), Never> {
  match crate::explicit_answers::Presence::from(variant_subtable.is_some()) {
    crate::explicit_answers::Presence::Present => Ok(()),
    crate::explicit_answers::Presence::Absent => {
      read_variant_record(cmap, record, index, mapping_index, variant_subtable)
    }
  }
}

fn read_variant_record<'a>(
  cmap: &Cmap<'a>,
  record: &EncodingRecord,
  index: u64,
  mapping_index: &mut MappingIndex,
  variant_subtable: &mut Option<Cmap14<'a>>,
) -> Result<(), Never> {
  let Ok(cmap_offset_data) = cmap.offset_data();

  match record.subtable(cmap_offset_data) {
    Ok(subtable) => keep_format14_variant(subtable, index, mapping_index, variant_subtable),
    Err(_invalid_variation_record) => Ok(()),
  }
}

fn keep_format14_variant<'a>(
  subtable: CmapSubtable<'a>,
  index: u64,
  mapping_index: &mut MappingIndex,
  variant_subtable: &mut Option<Cmap14<'a>>,
) -> Result<(), Never> {
  match subtable {
    CmapSubtable::Format14(found) => {
      let Ok(i_u16) = console_core_number_conversion::wrapped::<_, u16>(index);
      mapping_index.variant_subtable = Some(i_u16);
      *variant_subtable = Some(found);
      Ok(())
    }
    CmapSubtable::Format0(_)
    | CmapSubtable::Format2(_)
    | CmapSubtable::Format4(_)
    | CmapSubtable::Format6(_)
    | CmapSubtable::Format8(_)
    | CmapSubtable::Format10(_)
    | CmapSubtable::Format12(_)
    | CmapSubtable::Format13(_) => Ok(()),
  }
}

fn consider_encoding_record<'a>(
  cmap: &Cmap<'a>,
  record: &EncodingRecord,
  index: u64,
  MappingChoice {
    mapping_index,
    chosen,
    variant_subtable,
  }: MappingChoice<'a, '_>,
) -> Result<(), Never> {
  const ENCODING_MS_SYMBOL: u16 = 0;
  const ENCODING_MS_UNICODE_CS: u16 = 1;
  const ENCODING_APPLE_ID_UNICODE_32: u16 = 4;
  const ENCODING_APPLE_ID_VARIANT_SELECTOR: u16 = 5;
  const ENCODING_MS_ID_UCS_4: u16 = 10;
  let match_value = {
    let Ok(platform) = record.platform_id();
    let Ok(encoding) = record.encoding_id();
    (platform, encoding)
  };

  match match_value {
    (PlatformId::Unicode, ENCODING_APPLE_ID_VARIANT_SELECTOR) => {
      consider_variant_record(cmap, record, index, mapping_index, variant_subtable)
    }
    (PlatformId::Windows, ENCODING_MS_SYMBOL) => {
      consider_supported_record(cmap, record, index, MappingKind::Symbol, chosen)
    }
    (PlatformId::Windows, ENCODING_MS_ID_UCS_4)
    | (PlatformId::Unicode, ENCODING_APPLE_ID_UNICODE_32) => {
      consider_supported_record(cmap, record, index, MappingKind::UnicodeFull, chosen)
    }
    (PlatformId::ISO, _)
    | (PlatformId::Unicode, _)
    | (PlatformId::Windows, ENCODING_MS_UNICODE_CS) => {
      consider_supported_record(cmap, record, index, MappingKind::UnicodeBmp, chosen)
    }
    _ => Ok(()),
  }
}

fn finish_mapping_selection<'a>(
  font: &FontRef<'a>,
  mut mapping_index: MappingIndex,
  chosen: (MappingKind, Option<u16>, Option<SupportedSubtable<'a>>),
  variant_subtable: Option<Cmap14<'a>>,
) -> Result<MappingSelection<'a>, Never> {
  let (kind, index, codepoint_subtable) = chosen;
  mapping_index.codepoint_subtable = match kind {
    MappingKind::None => None,
    MappingKind::Symbol => index.map(MappingRecord::Symbol),
    MappingKind::UnicodeFull | MappingKind::UnicodeBmp => index.map(MappingRecord::Unicode),
  };
  mapping_index.cmap12_limits = {
    let Ok(parsed) = CmapIterLimits::default_for_font(font);
    parsed
  };

  Ok(MappingSelection {
    mapping_index,
    codepoint_subtable,
    variant_subtable,
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::MetadataProvider;
  use console_core_font_reading::FontRef;

  #[test]
  fn choose_format_12_over_4() -> Result<(), console_core_font_reading::ReadError> {
    let font = FontRef::new(console_core_font_fixtures::CMAP12_FONT1)?;
    let charmap = font.charmap();
    let codepoint_subtable =
      charmap
        .codepoint_subtable
        .ok_or(console_core_font_reading::ReadError::MalformedData(
          "missing glyph fixture data",
        ))?;
    assert!(matches!(
      codepoint_subtable.subtable,
      SupportedSubtable::Format12(..)
    ));
    Ok(())
  }

  #[test]
  fn choose_format_4() -> Result<(), console_core_font_reading::ReadError> {
    let font = FontRef::new(console_core_font_fixtures::VAZIRMATN_VAR)?;
    let charmap = font.charmap();
    let codepoint_subtable =
      charmap
        .codepoint_subtable
        .ok_or(console_core_font_reading::ReadError::MalformedData(
          "missing glyph fixture data",
        ))?;
    assert!(matches!(
      codepoint_subtable.subtable,
      SupportedSubtable::Format4(..)
    ));
    Ok(())
  }

  #[test]
  fn choose_symbol() -> Result<(), console_core_font_reading::ReadError> {
    let font = FontRef::new(console_core_font_fixtures::CMAP4_SYMBOL_PUA)?;
    let charmap = font.charmap();
    let Ok(is_symbol) = charmap.is_symbol();
    assert!(matches!(
      is_symbol,
      crate::explicit_answers::SymbolClass::Symbol
    ));
    let codepoint_subtable =
      charmap
        .codepoint_subtable
        .ok_or(console_core_font_reading::ReadError::MalformedData(
          "missing glyph fixture data",
        ))?;
    assert!(matches!(
      codepoint_subtable.subtable,
      SupportedSubtable::Format4(..)
    ));
    Ok(())
  }

  #[test]
  fn map_format_4() -> Result<(), console_core_font_reading::ReadError> {
    let font = FontRef::new(console_core_font_fixtures::VAZIRMATN_VAR)?;
    let charmap = font.charmap();
    assert_eq!(
      ({
        let Ok(explicit_value) = charmap.map('A');
        explicit_value
      }),
      Some({
        let Ok(value) = GlyphId::new(1);
        value
      })
    );
    assert_eq!(
      ({
        let Ok(explicit_value) = charmap.map('À');
        explicit_value
      }),
      Some({
        let Ok(value) = GlyphId::new(2);
        value
      })
    );
    assert_eq!(
      ({
        let Ok(explicit_value) = charmap.map('`');
        explicit_value
      }),
      Some({
        let Ok(value) = GlyphId::new(3);
        value
      })
    );
    assert_eq!(
      ({
        let Ok(explicit_value) = charmap.map('B');
        explicit_value
      }),
      None
    );
    Ok(())
  }

  #[test]
  fn map_format_12() -> Result<(), console_core_font_reading::ReadError> {
    let font = FontRef::new(console_core_font_fixtures::CMAP12_FONT1)?;
    let charmap = font.charmap();
    assert_eq!(
      ({
        let Ok(explicit_value) = charmap.map(' ');
        explicit_value
      }),
      None
    );
    assert_eq!(
      ({
        let Ok(explicit_value) = charmap.map(0x101723_u32);
        explicit_value
      }),
      Some({
        let Ok(value) = GlyphId::new(1);
        value
      })
    );
    assert_eq!(
      ({
        let Ok(explicit_value) = charmap.map(0x101725_u32);
        explicit_value
      }),
      Some({
        let Ok(value) = GlyphId::new(3);
        value
      })
    );
    assert_eq!(
      ({
        let Ok(explicit_value) = charmap.map(0x102523_u32);
        explicit_value
      }),
      Some({
        let Ok(value) = GlyphId::new(6);
        value
      })
    );
    assert_eq!(
      ({
        let Ok(explicit_value) = charmap.map(0x102526_u32);
        explicit_value
      }),
      Some({
        let Ok(value) = GlyphId::new(9);
        value
      })
    );
    assert_eq!(
      ({
        let Ok(explicit_value) = charmap.map(0x102527_u32);
        explicit_value
      }),
      Some({
        let Ok(value) = GlyphId::new(10);
        value
      })
    );
    Ok(())
  }

  #[test]
  fn map_symbol_pua() -> Result<(), console_core_font_reading::ReadError> {
    let font = FontRef::new(console_core_font_fixtures::CMAP4_SYMBOL_PUA)?;
    let charmap = font.charmap();
    let codepoint_subtable = charmap.codepoint_subtable.as_ref().ok_or(
      console_core_font_reading::ReadError::MalformedData("missing glyph fixture data"),
    )?;
    assert!(codepoint_subtable.is_symbol);

    for (codepoint, id) in [(0x01_u32, 1), (0x02, 2), (0x03, 3), (0xfe, 4)] {
      let Ok(expected) = GlyphId::new(id);

      for code in [codepoint, codepoint | 0xf000] {
        let Ok(mapped) = charmap.map(code);
        assert_eq!(mapped, Some(expected));
      }
    }

    Ok(())
  }

  #[test]
  fn map_variants() -> Result<(), console_core_font_reading::ReadError> {
    use super::MapVariant::*;
    let font = FontRef::new(console_core_font_fixtures::CMAP14_FONT1)?;
    let charmap = font.charmap();
    let selector = '\u{e0100}';
    assert_eq!(
      ({
        let Ok(explicit_value) = charmap.map_variant('a', selector);
        explicit_value
      }),
      None
    );
    assert_eq!(
      ({
        let Ok(explicit_value) = charmap.map_variant('\u{4e00}', selector);
        explicit_value
      }),
      Some(UseDefault)
    );
    assert_eq!(
      ({
        let Ok(explicit_value) = charmap.map_variant('\u{4e06}', selector);
        explicit_value
      }),
      Some(UseDefault)
    );
    assert_eq!(
      ({
        let Ok(explicit_value) = charmap.map_variant('\u{4e08}', selector);
        explicit_value
      }),
      Some(Variant({
        let Ok(value) = GlyphId::new(25);
        value
      }))
    );
    assert_eq!(
      ({
        let Ok(explicit_value) = charmap.map_variant('\u{4e09}', selector);
        explicit_value
      }),
      Some(Variant({
        let Ok(value) = GlyphId::new(26);
        value
      }))
    );
    Ok(())
  }

  #[test]
  fn mappings() -> Result<(), crate::outline::error::DrawError> {
    for font_data in [
      console_core_font_fixtures::VAZIRMATN_VAR,
      console_core_font_fixtures::CMAP12_FONT1,
      console_core_font_fixtures::SIMPLE_GLYF,
      console_core_font_fixtures::CMAP4_SYMBOL_PUA,
    ] {
      let font = FontRef::new(font_data)?;
      let charmap = font.charmap();

      for (codepoint, glyph_id) in {
        let Ok(explicit_value) = charmap.mappings();
        explicit_value
      } {
        assert_ne!(
          glyph_id,
          GlyphId::NOTDEF,
          "we should never encounter notdef glyphs"
        );
        assert_eq!(
          ({
            let Ok(explicit_value) = charmap.map(codepoint);
            explicit_value
          }),
          Some(glyph_id)
        );
      }
    }

    Ok(())
  }

  #[test]
  fn variant_mappings() -> Result<(), crate::outline::error::DrawError> {
    let font = FontRef::new(console_core_font_fixtures::CMAP14_FONT1)?;
    let charmap = font.charmap();

    for (codepoint, selector, variant) in {
      let Ok(explicit_value) = charmap.variant_mappings();
      explicit_value
    } {
      assert_eq!(
        ({
          let Ok(explicit_value) = charmap.map_variant(codepoint, selector);
          explicit_value
        }),
        Some(variant)
      );
    }

    Ok(())
  }
}
