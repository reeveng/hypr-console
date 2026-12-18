//! Styles, scripts and glyph style mapping.

use super::metrics::BlueZones;
use super::shape::{ShaperCoverageKind, VisitedLookupSet};
use alloc::vec::Vec;
use console_core_font_reading::types::{GlyphId, Tag};

/// Defines the script and style associated with a single glyph.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
#[repr(transparent)]
pub struct GlyphStyle(pub(super) u16);

impl GlyphStyle {
  const STYLE_INDEX_MASK: u16 = 0xFF;
  const UNASSIGNED: u16 = Self::STYLE_INDEX_MASK;

  const NON_BASE: u16 = 0x100;
  const DIGIT: u16 = 0x200;

  const FROM_GSUB_OUTPUT: u16 = 0x8000;

  /// Constructs a new glyph style from the given style index and properties.
  pub const fn from_raw_parts(style_index: u16, is_non_base: bool, is_digit: bool) -> Self {
    let base = is_non_base as u16 * Self::NON_BASE;
    let digit = is_digit as u16 * Self::DIGIT;
    Self((style_index & Self::STYLE_INDEX_MASK) | base | digit)
  }

  /// Returns true if this glyph doesn't have an assigned style.
  pub const fn is_unassigned(self) -> bool {
    self.0 & Self::STYLE_INDEX_MASK == Self::UNASSIGNED
  }

  /// Returns true if this glyph is a non-base (usually a mark).
  pub const fn is_non_base(self) -> bool {
    self.0 & Self::NON_BASE != 0
  }

  /// Returns true if this glyph is a digit.
  pub const fn is_digit(self) -> bool {
    self.0 & Self::DIGIT != 0
  }

  /// Returns the associated style class for this glyph.
  pub fn style_class(self) -> Option<&'static StyleClass> {
    StyleClass::from_index(self.style_index()?)
  }

  /// Returns the index of the style class for this class.
  pub const fn style_index(self) -> Option<u16> {
    let ix = self.0 & Self::STYLE_INDEX_MASK;
    match ix != Self::UNASSIGNED {
      true => Some(ix),
      false => None,
    }
  }

  fn maybe_assign(&mut self, other: Self) {
    match other.0 & Self::STYLE_INDEX_MASK <= self.0 & Self::STYLE_INDEX_MASK {
      true => {
        self.0 = (self.0 & !Self::STYLE_INDEX_MASK) | other.0;
      }
      false => {}
    }
  }

  pub(super) fn set_from_gsub_output(&mut self) {
    self.0 |= Self::FROM_GSUB_OUTPUT
  }

  pub(super) fn clear_from_gsub(&mut self) {
    self.0 &= !Self::FROM_GSUB_OUTPUT;
  }

  /// Assign a style if we've been marked as GSUB output _and_ the
  /// we don't currently have an assigned style.
  ///
  /// This also clears the GSUB output bit.
  ///
  /// Returns `true` if this style was applied.
  pub(super) fn maybe_assign_gsub_output_style(&mut self, style: &StyleClass) -> bool {
    let style_ix = ({
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u16>(style.index);
      migrated_value
    });
    match self.0 & Self::FROM_GSUB_OUTPUT != 0 && self.is_unassigned() {
      true => {
        self.clear_from_gsub();
        self.0 = (self.0 & !Self::STYLE_INDEX_MASK) | style_ix;
        true
      }
      false => false,
    }
  }
}

impl Default for GlyphStyle {
  fn default() -> Self {
    Self(Self::UNASSIGNED)
  }
}

/// Sentinel for unused styles in [`GlyphStyleMap::metrics_map`].
const UNMAPPED_STYLE: u8 = 0xFF;

/// Maps glyph identifiers to glyph styles.
///
/// Also keeps track of the styles that are actually used so we can allocate
/// an appropriately sized metrics array.
#[derive(Debug)]
pub(crate) struct GlyphStyleMap {
  /// List of styles, indexed by glyph id.
  styles: Vec<GlyphStyle>,
  /// Maps an actual style class index into a compacted index for the
  /// metrics table.
  ///
  /// Uses `0xFF` to signify unused styles.
  metrics_map: [u8; MAX_STYLES],
  /// Number of metrics styles in use.
  metrics_count: u8,
}

impl GlyphStyleMap {
  /// Computes a new glyph style map for the given glyph count and character
  /// map.
  ///
  /// Roughly based on <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/afglobal.c#L126>
  pub fn new(glyph_count: u32, shaper: &Shaper) -> Self {
    let lookup_count = ({
      let Ok(migrated_value) =
        console_core_number_conversion::wrapped_index(shaper.lookup_count());
      migrated_value
    });
    match lookup_count > 0 {
      true => {
        let lookup_set_byte_size = lookup_count.div_ceil(8);
        super::super::memory::with_temporary_memory(lookup_set_byte_size, |bytes| {
          Self::new_inner(glyph_count, shaper, VisitedLookupSet::new(bytes))
        })
      }
      false => Self::new_inner(glyph_count, shaper, VisitedLookupSet::new(&mut [])),
    }
  }

  fn new_inner(glyph_count: u32, shaper: &Shaper, mut visited_set: VisitedLookupSet) -> Self {
    let mut map = Self {
      styles: vec![
        GlyphStyle::default();
        ({
          let Ok(migrated_value) = console_core_number_conversion::wrapped_index(glyph_count);
          migrated_value
        })
      ],
      metrics_map: [UNMAPPED_STYLE; MAX_STYLES],
      metrics_count: 0,
    };

    for style in super::style::STYLE_CLASSES {
      match style.feature.is_some()
        && shaper.compute_coverage(
          style,
          ShaperCoverageKind::Script,
          &mut map.styles,
          &mut visited_set,
        ) {
        true => {
          map.use_style(style.index);
        }
        false => {}
      }
    }

    let mut last_range: Option<(usize, StyleRange)> = None;
    for (ch, gid) in shaper.charmap().mappings() {
      let style = match map.styles.get_mut(
        ({
          let Ok(migrated_value) = console_core_number_conversion::wrapped_index({
            let Ok(value) = gid.to_u32();
            value
          });
          migrated_value
        }),
      ) {
        Some(style) => style,
        None => {
          continue;
        }
      };

      match last_range {
        Some(last) => match last.1.contains(ch) {
          true => {
            style.maybe_assign(last.1.style);
            continue;
          }
          false => {}
        },
        None => {}
      }
      let ix = match STYLE_RANGES.binary_search_by(|x| x.first.cmp(&ch)) {
        Ok(i) => i,
        Err(i) => i.saturating_sub(1),
      };
      let range = match (STYLE_RANGES.get(ix)).copied() {
        Some(range) => range,
        None => {
          continue;
        }
      };
      match range.contains(ch) {
        true => {
          style.maybe_assign(range.style);
          match range.style.style_index() {
            Some(style_ix) => {
              map.use_style(
                ({
                  let Ok(migrated_value) =
                    console_core_number_conversion::wrapped_index(style_ix);
                  migrated_value
                }),
              );
            }
            None => {}
          }
          last_range = Some((ix, range));
        }
        false => {}
      }
    }

    for style in super::style::STYLE_CLASSES {
      match style.feature.is_none()
        && shaper.compute_coverage(
          style,
          ShaperCoverageKind::Script,
          &mut map.styles,
          &mut visited_set,
        ) {
        true => {
          map.use_style(style.index);
        }
        false => {}
      }
    }

    let default_style = &STYLE_CLASSES[StyleClass::LATN];
    match shaper.compute_coverage(
      default_style,
      ShaperCoverageKind::Default,
      &mut map.styles,
      &mut visited_set,
    ) {
      true => {
        map.use_style(default_style.index);
      }
      false => {}
    }

    let mut need_hani = false;
    for style in map.styles.iter_mut() {
      match style.is_unassigned() {
        true => {
          style.0 &= !GlyphStyle::STYLE_INDEX_MASK;
          style.0 |= ({
            let Ok(migrated_value) =
              console_core_number_conversion::wrapped::<_, u16>(StyleClass::HANI);
            migrated_value
          });
          need_hani = true;
        }
        false => {}
      }
    }
    match need_hani {
      true => {
        map.use_style(StyleClass::HANI);
      }
      false => {}
    }

    for digit_char in '0'..='9' {
      match shaper.charmap().map(digit_char).and_then(|gid| {
        map.styles.get_mut(
          ({
            let Ok(migrated_value) = console_core_number_conversion::wrapped_index({
              let Ok(value) = gid.to_u32();
              value
            });
            migrated_value
          }),
        )
      }) {
        Some(style) => {
          style.0 |= GlyphStyle::DIGIT;
        }
        None => {}
      }
    }
    map
  }

  pub fn style(&self, glyph_id: GlyphId) -> Option<GlyphStyle> {
    (self.styles.get(
      ({
        let Ok(migrated_value) = console_core_number_conversion::wrapped_index({
          let Ok(value) = glyph_id.to_u32();
          value
        });
        migrated_value
      }),
    ))
    .copied()
  }

  /// Returns a compacted metrics index for the given glyph style.
  pub fn metrics_index(&self, style: GlyphStyle) -> Option<usize> {
    let ix = ({
      let Ok(migrated_value) =
        console_core_number_conversion::wrapped_index(style.style_index()?);
      migrated_value
    });
    let metrics_ix = ({
      let Ok(migrated_value) =
        console_core_number_conversion::wrapped_index(*(self.metrics_map.get(ix))?);
      migrated_value
    });
    match metrics_ix
      != ({
        let Ok(migrated_value) = console_core_number_conversion::wrapped_index(UNMAPPED_STYLE);
        migrated_value
      }) {
      true => Some(metrics_ix),
      false => None,
    }
  }

  /// Returns the required size of the compacted metrics array.
  pub fn metrics_count(&self) -> usize {
    ({
      let Ok(migrated_value) = console_core_number_conversion::wrapped_index(self.metrics_count);
      migrated_value
    })
  }

  /// Returns an ordered iterator yielding each style class referenced by
  /// this map.
  pub fn metrics_styles(&self) -> impl Iterator<Item = &'static StyleClass> + '_ {
    let mut reverse_map = [UNMAPPED_STYLE; MAX_STYLES];
    for (ix, &entry) in self.metrics_map.iter().enumerate() {
      match entry != UNMAPPED_STYLE {
        true => {
          reverse_map[({
            let Ok(migrated_value) = console_core_number_conversion::wrapped_index(entry);
            migrated_value
          })] = ({
            let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u8>(ix);
            migrated_value
          });
        }
        false => {}
      }
    }
    reverse_map
      .into_iter()
      .enumerate()
      .filter_map(move |(mapped, style_ix)| {
        match mapped
          == ({
            let Ok(migrated_value) =
              console_core_number_conversion::wrapped_index(UNMAPPED_STYLE);
            migrated_value
          }) {
          true => None,
          false => {
            (STYLE_CLASSES.get(
              ({
                let Ok(migrated_value) = console_core_number_conversion::wrapped_index(style_ix);
                migrated_value
              }),
            ))
          }
        }
      })
  }

  fn use_style(&mut self, style_ix: usize) {
    let mapped = &mut self.metrics_map[style_ix];
    match *mapped == UNMAPPED_STYLE {
      true => {
        *mapped = self.metrics_count;
        self.metrics_count += 1;
      }
      false => {}
    }
  }
}

impl Default for GlyphStyleMap {
  fn default() -> Self {
    Self {
      styles: Default::default(),
      metrics_map: [UNMAPPED_STYLE; MAX_STYLES],
      metrics_count: 0,
    }
  }
}

/// Determines which algorithms the autohinter will use while generating
/// metrics and processing a glyph outline.
#[derive(Copy, Clone, PartialEq, Eq, Default, Debug)]
pub enum ScriptGroup {
  /// All scripts that are not CJK or Indic.
  ///
  /// FreeType calls this Latin.
  #[default]
  Default,
  Cjk,
  Indic,
}

/// Defines the basic properties for each script supported by the
/// autohinter.
#[derive(Clone, Debug)]
pub struct ScriptClass {
  /// The name of the script class.
  pub name: &'static str,
  /// Group that defines how glyphs belonging to this script are hinted.
  pub group: ScriptGroup,
  /// Unicode tag for the script.
  pub tag: Tag,
  /// True if outline edges are processed top to bottom.
  pub hint_top_to_bottom: bool,
  /// Characters used to define standard width and height of stems.
  pub std_chars: &'static str,
  /// "Blue" characters used to define alignment zones.
  pub blues: &'static [(&'static str, BlueZones)],
}

/// Defines the basic properties for each style supported by the
/// autohinter.
///
/// There's mostly a 1:1 correspondence between styles and scripts except
/// in the cases where style coverage is determined by OpenType feature
/// coverage.
#[derive(Clone, Debug)]
pub struct StyleClass {
  /// The name of the style class.
  pub name: &'static str,
  /// Index of self in the STYLE_CLASSES array.
  pub index: usize,
  /// Associated Unicode script.
  pub script: &'static ScriptClass,
  /// OpenType feature tag for styles that derive coverage from layout
  /// tables.
  #[allow(unused)]
  pub feature: Option<Tag>,
}

impl StyleClass {
  pub(crate) fn from_index(index: u16) -> Option<&'static StyleClass> {
    (STYLE_CLASSES.get(
      ({
        let Ok(migrated_value) = console_core_number_conversion::wrapped_index(index);
        migrated_value
      }),
    ))
  }
}

/// Associates a basic glyph style with a range of codepoints.
#[derive(Copy, Clone, Debug)]
pub(super) struct StyleRange {
  pub first: u32,
  pub last: u32,
  pub style: GlyphStyle,
}

impl StyleRange {
  pub fn contains(&self, ch: u32) -> bool {
    (self.first..=self.last).contains(&ch)
  }
}

const fn base_range(first: u32, last: u32, style_index: u16) -> StyleRange {
  StyleRange {
    first,
    last,
    style: GlyphStyle(style_index),
  }
}

const fn non_base_range(first: u32, last: u32, style_index: u16) -> StyleRange {
  StyleRange {
    first,
    last,
    style: GlyphStyle(style_index | GlyphStyle::NON_BASE),
  }
}

const MAX_STYLES: usize = STYLE_CLASSES.len();

use super::shape::Shaper;

include!("../../../../../generated/console-core-font-metrics/generated_autohint_styles.rs");

#[cfg(test)]
mod tests {
  use super::{super::shape::ShaperMode, *};
  use crate::{FontRef, MetadataProvider, console_core_font_reading::TableProvider};

  /// Ensure that style mapping accurately applies the DIGIT bit to
  /// ASCII digit glyphs.
  #[test]
  fn capture_digit_styles() {
    let font = FontRef::new(console_core_font_fixtures::AHEM).unwrap();
    let shaper = Shaper::new(&font, ShaperMode::Nominal);
    let num_glyphs = ({
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(
        ({
          let Ok(value) = font.maxp().unwrap().num_glyphs();
          value
        }),
      );
      migrated_value
    });
    let style_map = GlyphStyleMap::new(num_glyphs, &shaper);
    let charmap = font.charmap();
    let mut digit_count = 0;
    for (ch, gid) in charmap.mappings() {
      let style = style_map.style(gid).unwrap();
      let is_char_digit = char::from_u32(ch).unwrap().is_ascii_digit();
      assert_eq!(style.is_digit(), is_char_digit);
      digit_count += u32::from(is_char_digit);
    }

    assert_eq!(digit_count, 10);
  }

  #[test]
  fn glyph_styles() {
    let expected = &[
      (0, Some(("CJKV ideographs", false))),
      (1, Some(("Latin", true))),
      (2, Some(("Armenian", true))),
      (3, Some(("Hebrew", true))),
      (4, Some(("Arabic", false))),
      (5, Some(("Arabic", false))),
      (6, Some(("Arabic", true))),
      (7, Some(("Devanagari", true))),
      (8, Some(("Devanagari", false))),
      (9, Some(("Bengali", true))),
      (10, Some(("Bengali", false))),
      (11, Some(("Gurmukhi", true))),
      (12, Some(("Gurmukhi", false))),
      (13, Some(("Gujarati", true))),
      (14, Some(("Gujarati", true))),
      (15, Some(("Oriya", true))),
      (16, Some(("Oriya", false))),
      (17, Some(("Tamil", true))),
      (18, Some(("Tamil", false))),
      (19, Some(("Telugu", true))),
      (20, Some(("Telugu", false))),
      (21, Some(("Kannada", true))),
      (22, Some(("Kannada", false))),
      (23, Some(("Malayalam", true))),
      (24, Some(("Malayalam", false))),
      (25, Some(("Sinhala", true))),
      (26, Some(("Sinhala", false))),
      (27, Some(("Thai", true))),
      (28, Some(("Thai", false))),
      (29, Some(("Lao", true))),
      (30, Some(("Lao", false))),
      (31, Some(("Tibetan", true))),
      (32, Some(("Tibetan", false))),
      (33, Some(("Myanmar", true))),
      (34, Some(("Ethiopic", true))),
      (35, Some(("Buhid", true))),
      (36, Some(("Buhid", false))),
      (37, Some(("Khmer", true))),
      (38, Some(("Khmer", false))),
      (39, Some(("Mongolian", true))),
      (40, Some(("Canadian Syllabics", false))),
      (41, Some(("Limbu", true))),
      (42, Some(("Limbu", false))),
      (43, Some(("Khmer Symbols", false))),
      (44, Some(("Sundanese", true))),
      (45, Some(("Ol Chiki", false))),
      (46, Some(("Georgian (Mkhedruli)", false))),
      (47, Some(("Sundanese", false))),
      (48, Some(("Latin Superscript Fallback", false))),
      (49, Some(("Latin", true))),
      (50, Some(("Greek", true))),
      (51, Some(("Greek", false))),
      (52, Some(("Latin Subscript Fallback", false))),
      (53, Some(("Coptic", true))),
      (54, Some(("Coptic", false))),
      (55, Some(("Georgian (Khutsuri)", false))),
      (56, Some(("Tifinagh", false))),
      (57, Some(("Ethiopic", false))),
      (58, Some(("Cyrillic", true))),
      (59, Some(("CJKV ideographs", true))),
      (60, Some(("CJKV ideographs", false))),
      (61, Some(("Lisu", false))),
      (62, Some(("Vai", false))),
      (63, Some(("Cyrillic", true))),
      (64, Some(("Bamum", true))),
      (65, Some(("Syloti Nagri", true))),
      (66, Some(("Syloti Nagri", false))),
      (67, Some(("Saurashtra", true))),
      (68, Some(("Saurashtra", false))),
      (69, Some(("Kayah Li", true))),
      (70, Some(("Kayah Li", false))),
      (71, Some(("Myanmar", false))),
      (72, Some(("Tai Viet", true))),
      (73, Some(("Tai Viet", false))),
      (74, Some(("Cherokee", false))),
      (75, Some(("Armenian", false))),
      (76, Some(("Hebrew", false))),
      (77, Some(("Arabic", false))),
      (78, Some(("Carian", false))),
      (79, Some(("Gothic", false))),
      (80, Some(("Deseret", false))),
      (81, Some(("Shavian", false))),
      (82, Some(("Osmanya", false))),
      (83, Some(("Osage", false))),
      (84, Some(("Cypriot", false))),
      (85, Some(("Avestan", true))),
      (86, Some(("Avestan", true))),
      (87, Some(("Old Turkic", false))),
      (88, Some(("Hanifi Rohingya", false))),
      (89, Some(("Chakma", true))),
      (90, Some(("Chakma", false))),
      (91, Some(("Mongolian", false))),
      (92, Some(("CJKV ideographs", false))),
      (93, Some(("Medefaidrin", false))),
      (94, Some(("Glagolitic", true))),
      (95, Some(("Glagolitic", true))),
      (96, Some(("Adlam", true))),
      (97, Some(("Adlam", false))),
    ];
    check_styles(console_core_font_fixtures::AUTOHINT_CMAP, ShaperMode::Nominal, expected);
  }

  #[test]
  fn shaped_glyph_styles() {
    let expected = &[
      (0, Some(("CJKV ideographs", false))),
      (1, Some(("Latin", false))),
      (2, Some(("Latin", false))),
      (3, Some(("Latin", false))),
      (4, Some(("Latin", false))),
      (5, Some(("Cyrillic", false))),
      (6, Some(("Cyrillic", false))),
      (7, Some(("Cyrillic", false))),
      (8, Some(("Latin small capitals from capitals", false))),
    ];
    check_styles(
      console_core_font_fixtures::NOTOSERIF_AUTOHINT_SHAPING,
      ShaperMode::BestEffort,
      expected,
    );
  }

  fn check_styles(font_data: &[u8], mode: ShaperMode, expected: &[(u32, Option<(&str, bool)>)]) {
    let font = FontRef::new(font_data).unwrap();
    let shaper = Shaper::new(&font, mode);
    let num_glyphs = ({
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(
        ({
          let Ok(value) = font.maxp().unwrap().num_glyphs();
          value
        }),
      );
      migrated_value
    });
    let style_map = GlyphStyleMap::new(num_glyphs, &shaper);
    let results = style_map
      .styles
      .iter()
      .enumerate()
      .map(|(gid, style)| {
        (
          ({
            let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(gid);
            migrated_value
          }),
          style
            .style_class()
            .map(|style_class| (style_class.name, style.is_non_base())),
        )
      })
      .collect::<Vec<_>>();
    for (i, result) in results.iter().enumerate() {
      assert_eq!(result, &expected[i]);
    }

    for style in &style_map.styles {
      style_map.metrics_index(*style).unwrap();
    }
  }
}
