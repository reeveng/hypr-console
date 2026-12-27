//! Styles, scripts and glyph style mapping.

use console_core_arithmetic::WithinLimitsSubtract;
use console_core_font_reading::array::FontSlice;
use console_core_never::Never;

use super::metrics::BlueZones;
use super::shape::{ShaperCoverageKind, VisitedLookupSet};
use alloc::vec::Vec;
use console_core_font_reading::types::{GlyphId, Tag};

#[doc = " Defines the script and style associated with a single glyph."]
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
#[repr(transparent)]
pub struct GlyphStyle(pub(super) u16);

impl GlyphStyle {
  const STYLE_INDEX_MASK: u16 = 0xFF;
  const UNASSIGNED: u16 = Self::STYLE_INDEX_MASK;

  const NON_BASE: u16 = 0x100;
  const DIGIT: u16 = 0x200;

  const FROM_GSUB_OUTPUT: u16 = 0x8000;

  #[doc = " Constructs a new glyph style from the given style index and properties."]
  #[must_use]
  pub const fn from_raw_parts(
    style_index: u16,
    role: crate::explicit_answers::GlyphRole,
    digit_class: crate::explicit_answers::DigitClass,
  ) -> core::result::Result<Self, console_core_never::Never> {
    let base = match role {
      crate::explicit_answers::GlyphRole::Other => Self::NON_BASE,
      crate::explicit_answers::GlyphRole::Base => 0,
    };
    let digit = match digit_class {
      crate::explicit_answers::DigitClass::Digit => Self::DIGIT,
      crate::explicit_answers::DigitClass::Other => 0,
    };

    Ok(Self((style_index & Self::STYLE_INDEX_MASK) | base | digit))
  }

  #[doc = " Returns true if this glyph doesn't have an assigned style."]
  #[must_use]
  pub const fn is_unassigned(
    self,
  ) -> core::result::Result<crate::explicit_answers::GlyphAssignment, console_core_never::Never>
  {
    Ok(match !self.0 & Self::STYLE_INDEX_MASK {
      0 => crate::explicit_answers::GlyphAssignment::Unassigned,
      _ => crate::explicit_answers::GlyphAssignment::Assigned,
    })
  }

  #[doc = " Returns true if this glyph is a non-base (usually a mark)."]
  #[must_use]
  pub const fn is_non_base(
    self,
  ) -> core::result::Result<crate::explicit_answers::GlyphRole, console_core_never::Never> {
    Ok(match self.0 & Self::NON_BASE {
      0 => crate::explicit_answers::GlyphRole::Base,
      _ => crate::explicit_answers::GlyphRole::Other,
    })
  }

  #[doc = " Returns true if this glyph is a digit."]
  #[must_use]
  pub const fn is_digit(
    self,
  ) -> core::result::Result<crate::explicit_answers::DigitClass, console_core_never::Never> {
    Ok(match self.0 & Self::DIGIT {
      0 => crate::explicit_answers::DigitClass::Other,
      _ => crate::explicit_answers::DigitClass::Digit,
    })
  }

  #[doc = " Returns the associated style class for this glyph."]
  #[must_use]
  pub fn style_class(
    self,
  ) -> core::result::Result<Option<&'static StyleClass>, console_core_never::Never> {
    let checked_value = {
      let Ok(explicit_value) = self.style_index();

      match explicit_value {
        Some(explicit_value_2) => explicit_value_2,
        None => return Ok(None),
      }
    };

    StyleClass::from_index(checked_value)
  }

  #[doc = " Returns the index of the style class for this class."]
  #[must_use]
  pub const fn style_index(self) -> core::result::Result<Option<u16>, console_core_never::Never> {
    let ix = self.0 & Self::STYLE_INDEX_MASK;

    Ok(match ix {
      Self::UNASSIGNED => None,
      _ => Some(ix),
    })
  }

  fn maybe_assign(&mut self, other: Self) -> core::result::Result<(), console_core_never::Never> {
    match crate::explicit_answers::Maximum::from(
      other.0 & Self::STYLE_INDEX_MASK <= self.0 & Self::STYLE_INDEX_MASK,
    ) {
      crate::explicit_answers::Maximum::Within => {
        self.0 = (self.0 & !Self::STYLE_INDEX_MASK) | other.0;
      }
      crate::explicit_answers::Maximum::Outside => {}
    };

    Ok(())
  }

  pub(super) fn set_from_gsub_output(
    &mut self,
  ) -> core::result::Result<(), console_core_never::Never> {
    self.0 |= Self::FROM_GSUB_OUTPUT;
    Ok(())
  }

  pub(super) fn clear_from_gsub(
    &mut self,
  ) -> core::result::Result<(), console_core_never::Never> {
    self.0 &= !Self::FROM_GSUB_OUTPUT;

    Ok(())
  }

  #[doc = " Assign a style if we've been marked as GSUB output _and_ the"]
  #[doc = " we don't currently have an assigned style."]
  #[doc = ""]
  #[doc = " This also clears the GSUB output bit."]
  #[doc = ""]
  #[doc = " Returns `true` if this style was applied."]
  pub(super) fn maybe_assign_gsub_output_style(
    &mut self,
    style: &StyleClass,
  ) -> core::result::Result<crate::explicit_answers::StyleAssignment, console_core_never::Never>
  {
    Ok(crate::explicit_answers::StyleAssignment::from({
      let Ok(style_ix) = console_core_number_conversion::wrapped::<_, u16>(style.index);

      match crate::explicit_answers::Requirements::from(
        self.0 & Self::FROM_GSUB_OUTPUT != 0
          && matches!(
            {
              let Ok(explicit_value) = self.is_unassigned();
              explicit_value
            },
            crate::explicit_answers::GlyphAssignment::Unassigned
          ),
      ) {
        crate::explicit_answers::Requirements::Met => {
          let Ok(()) = self.clear_from_gsub();
          self.0 = (self.0 & !Self::STYLE_INDEX_MASK) | style_ix;
          true
        }
        crate::explicit_answers::Requirements::Unmet => false,
      }
    }))
  }
}

impl Default for GlyphStyle {
  fn default() -> Self {
    Self(Self::UNASSIGNED)
  }
}

#[doc = " Sentinel for unused styles in [`GlyphStyleMap::metrics_map`]."]
const UNMAPPED_STYLE: u8 = 0xFF;

#[doc = " Maps glyph identifiers to glyph styles."]
#[doc = ""]
#[doc = " Also keeps track of the styles that are actually used so we can allocate"]
#[doc = " an appropriately sized metrics array."]
#[derive(Debug)]
pub(crate) struct GlyphStyleMap {
  #[doc = " List of styles, indexed by glyph id."]
  styles: Vec<GlyphStyle>,
  #[doc = " Maps an actual style class index into a compacted index for the"]
  #[doc = " metrics table."]
  #[doc = ""]
  #[doc = " Uses `0xFF` to signify unused styles."]
  metrics_map: [u8; STYLE_CLASSES.len()],
  #[doc = " Number of metrics styles in use."]
  metrics_count: u8,
}

impl GlyphStyleMap {
  #[doc = " Computes a new glyph style map for the given glyph count and character"]
  #[doc = " map."]
  #[doc = ""]
  #[doc = " Roughly based on <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/afglobal.c#L126>"]
  #[must_use]
  pub fn new(
    glyph_count: u32,
    shaper: &Shaper,
  ) -> core::result::Result<Self, console_core_never::Never> {
    let lookup_count = {
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>({
        let Ok(explicit_value) = shaper.lookup_count();
        explicit_value
      });
      migrated_value
    };

    Ok(
      match crate::explicit_answers::UpperBound::from((lookup_count) > 0) {
        crate::explicit_answers::UpperBound::Above => {
          let lookup_set_byte_size = (lookup_count).div_ceil(8);

          {
            let Ok(explicit_value) =
              super::super::memory::with_temporary_memory(lookup_set_byte_size, |bytes| {
                let Ok(explicit_value) = Self::new_inner(glyph_count, shaper, {
                  let Ok(explicit_value) = VisitedLookupSet::new(bytes);
                  explicit_value
                });
                explicit_value
              });
            explicit_value
          }
        }
        crate::explicit_answers::UpperBound::NotAbove => {
          let Ok(explicit_value) = Self::new_inner(glyph_count, shaper, {
            let Ok(explicit_value) = VisitedLookupSet::new(&mut []);
            explicit_value
          });
          explicit_value
        }
      },
    )
  }

  #[must_use]
  fn new_inner(
    glyph_count: u32,
    shaper: &Shaper,
    mut visited_set: VisitedLookupSet,
  ) -> core::result::Result<Self, console_core_never::Never> {
    let Ok(count) = console_core_number_conversion::index(glyph_count);
    let mut map = Self {
      styles: vec![GlyphStyle::default(); count.min(65_535)],
      metrics_map: [UNMAPPED_STYLE; STYLE_CLASSES.len()],
      metrics_count: 0,
    };

    let Ok(()) = map.assign_script_styles(
      shaper,
      &mut visited_set,
      crate::explicit_answers::Presence::Present,
    );
    let Ok(()) = map.assign_ranges(shaper);
    let Ok(()) = map.assign_script_styles(
      shaper,
      &mut visited_set,
      crate::explicit_answers::Presence::Absent,
    );

    let default_style = StyleClass::LATN;

    let Ok(compute_coverage) = shaper.compute_coverage(
      default_style,
      ShaperCoverageKind::Default,
      &mut map.styles,
      &mut visited_set,
    );

    match compute_coverage {
      crate::explicit_answers::Application::Applied => {
        ({
          let Ok(fixed_index) = console_core_number_conversion::fixed_index(default_style.index);
          let Ok(explicit_value) = map.use_style(fixed_index);
          explicit_value
        });
      }
      crate::explicit_answers::Application::Skipped => {}
    }

    let mut need_hani = false;

    for style in map.styles.iter_mut() {
      let Ok(is_unassigned) = style.is_unassigned();

      match is_unassigned {
        crate::explicit_answers::GlyphAssignment::Unassigned => {
          style.0 &= !GlyphStyle::STYLE_INDEX_MASK;
          let Ok(index_u16) =
            console_core_number_conversion::wrapped::<_, u16>(StyleClass::HANI.index);
          style.0 |= index_u16;
          need_hani = true;
        }
        crate::explicit_answers::GlyphAssignment::Assigned => {}
      }
    }

    match crate::explicit_answers::Flag::from(need_hani) {
      crate::explicit_answers::Flag::Set => {
        ({
          let Ok(fixed_index) =
            console_core_number_conversion::fixed_index(StyleClass::HANI.index);
          let Ok(explicit_value) = map.use_style(fixed_index);
          explicit_value
        });
      }
      crate::explicit_answers::Flag::Clear => {}
    }

    let Ok(charmap) = shaper.charmap();

    for digit_char in '0'..='9' {
      let Ok(mapped) = charmap.map(digit_char);
      let gid = match mapped {
        Some(id) => id,
        None => continue,
      };
      let Ok(key) = gid.to_u32();
      let Ok(index) = console_core_number_conversion::index(u64::from(key));

      match map.styles.get_mut(index) {
        Some(style) => style.0 |= GlyphStyle::DIGIT,
        None => {}
      }
    }

    Ok(map)
  }

  #[must_use]
  pub fn style(
    &self,
    glyph_id: GlyphId,
  ) -> core::result::Result<Option<GlyphStyle>, console_core_never::Never> {
    Ok(
      (self.styles.get({
        let Ok(position) = console_core_number_conversion::index({
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>({
            let Ok(value) = glyph_id.to_u32();
            value
          });
          migrated_value
        });
        position
      }))
      .copied(),
    )
  }

  #[doc = " Returns a compacted metrics index for the given glyph style."]
  #[must_use]
  pub fn metrics_index(
    &self,
    style: GlyphStyle,
  ) -> core::result::Result<Option<u64>, console_core_never::Never> {
    let ix = {
      let checked_value = {
        let Ok(explicit_value) = style.style_index();

        match explicit_value {
          Some(explicit_value_2) => explicit_value_2,
          None => return Ok(None),
        }
      };
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(checked_value);
      migrated_value
    };
    let metrics_ix = {
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(
        *(match self.metrics_map.font_record(ix) {
          Ok(explicit_value) => explicit_value,
          Err(_out_of_bounds) => return Ok(None),
        }),
      );
      migrated_value
    };

    Ok(
      match console_core_computer_concepts::Equality::from(
        (metrics_ix)
          == ({
            let Ok(migrated_value) =
              console_core_number_conversion::fitted::<_, u64>(UNMAPPED_STYLE);
            migrated_value
          }),
      ) {
        console_core_computer_concepts::Equality::Unequal => Some(metrics_ix),
        console_core_computer_concepts::Equality::Equal => None,
      },
    )
  }

  #[doc = " Returns the required size of the compacted metrics array."]
  #[must_use]
  pub fn metrics_count(&self) -> core::result::Result<u64, console_core_never::Never> {
    let Ok(migrated_value) =
      console_core_number_conversion::wrapped::<_, u64>(self.metrics_count);

    Ok(migrated_value)
  }

  #[doc = " Returns an ordered iterator yielding each style class referenced by"]
  #[doc = " this map."]
  #[must_use = "iterators are lazy and must be consumed"]
  #[cfg(any(test, not(feature = "std")))]
  pub fn metrics_styles(
    &self,
  ) -> core::result::Result<
    impl Iterator<Item = &'static StyleClass> + '_,
    console_core_never::Never,
  > {
    let mut reverse_map = [UNMAPPED_STYLE; STYLE_CLASSES.len()];

    for (ix, &entry) in self.metrics_map.iter().enumerate() {
      match console_core_computer_concepts::Equality::from(entry == UNMAPPED_STYLE) {
        console_core_computer_concepts::Equality::Unequal => {
          let Ok(position) = console_core_number_conversion::index(entry);
          let Ok(style) = console_core_number_conversion::wrapped::<_, u8>(ix);

          match reverse_map.get_mut(position) {
            Some(slot) => *slot = style,
            None => continue,
          }
        }
        console_core_computer_concepts::Equality::Equal => {}
      }
    }

    Ok(
      reverse_map
        .into_iter()
        .enumerate()
        .flat_map(
          move |(mapped, style_ix)| match console_core_computer_concepts::Equality::from(
            mapped
              == ({
                let Ok(migrated_value) = console_core_number_conversion::index(UNMAPPED_STYLE);
                migrated_value
              }),
          ) {
            console_core_computer_concepts::Equality::Equal => None,
            console_core_computer_concepts::Equality::Unequal => STYLE_CLASSES.get({
              let Ok(position) = console_core_number_conversion::index({
                let Ok(migrated_value) =
                  console_core_number_conversion::wrapped::<_, u64>(style_ix);
                migrated_value
              });
              position
            }),
          },
        ),
    )
  }

  fn use_style(&mut self, style_ix: u64) -> core::result::Result<(), console_core_never::Never> {
    let mapped = match self.metrics_map.font_record_mut(style_ix) {
      Ok(element) => element,
      Err(_out_of_bounds) => return Ok(()),
    };

    match console_core_computer_concepts::Equality::from(*mapped == UNMAPPED_STYLE) {
      console_core_computer_concepts::Equality::Equal => {
        *mapped = self.metrics_count;
        self.metrics_count = u8::wrapping_add(self.metrics_count, 1);
      }
      console_core_computer_concepts::Equality::Unequal => {}
    }

    Ok(())
  }
}

impl Default for GlyphStyleMap {
  fn default() -> Self {
    Self {
      styles: Default::default(),
      metrics_map: [UNMAPPED_STYLE; STYLE_CLASSES.len()],
      metrics_count: 0,
    }
  }
}

#[doc = " Determines which algorithms the autohinter will use while generating"]
#[doc = " metrics and processing a glyph outline."]
#[derive(Copy, Clone, PartialEq, Eq, Default, Debug)]
pub enum ScriptGroup {
  #[doc = " All scripts that are not CJK or Indic."]
  #[doc = ""]
  #[doc = " FreeType calls this Latin."]
  #[default]
  Default,
  Cjk,
  Indic,
}

#[doc = " Defines the basic properties for each script supported by the"]
#[doc = " autohinter."]
#[derive(Clone, Debug)]
pub struct ScriptClass {
  #[doc = " The name of the script class."]
  pub name: &'static str,
  #[doc = " Group that defines how glyphs belonging to this script are hinted."]
  pub group: ScriptGroup,
  #[doc = " Unicode tag for the script."]
  pub tag: Tag,
  #[doc = " True if outline edges are processed top to bottom."]
  pub hint_top_to_bottom: bool,
  #[doc = " Characters used to define standard width and height of stems."]
  pub std_chars: &'static str,
  #[doc = " \"Blue\" characters used to define alignment zones."]
  pub blues: &'static [(&'static str, BlueZones)],
}

#[doc = " Defines the basic properties for each style supported by the"]
#[doc = " autohinter."]
#[doc = ""]
#[doc = " There's mostly a 1:1 correspondence between styles and scripts except"]
#[doc = " in the cases where style coverage is determined by OpenType feature"]
#[doc = " coverage."]
#[derive(Clone, Debug)]
pub struct StyleClass {
  #[doc = " The name of the style class."]
  pub name: &'static str,
  #[doc = " Index of self in the STYLE_CLASSES array."]
  pub index: ::console_core_application_programming_interface_compatibility::NativeSize,
  #[doc = " Associated Unicode script."]
  pub script: &'static ScriptClass,
  #[doc = " OpenType feature tag for styles that derive coverage from layout"]
  #[doc = " tables."]
  pub feature: Option<Tag>,
}

impl StyleClass {
  #[must_use]
  pub(crate) fn from_index(
    index: u16,
  ) -> core::result::Result<Option<&'static StyleClass>, console_core_never::Never> {
    Ok(STYLE_CLASSES.get({
      let Ok(position) = console_core_number_conversion::index({
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(index);
        migrated_value
      });
      position
    }))
  }
}

#[doc = " Associates a basic glyph style with a range of codepoints."]
#[derive(Copy, Clone, Debug)]
pub(super) struct StyleRange {
  pub first: u32,
  pub last: u32,
  pub style: GlyphStyle,
}

impl StyleRange {
  #[must_use]
  pub fn contains(
    &self,
    ch: u32,
  ) -> core::result::Result<crate::explicit_answers::Membership, console_core_never::Never> {
    Ok(crate::explicit_answers::Membership::from(
      (self.first..=self.last).contains(&ch),
    ))
  }
}

#[must_use]
const fn base_range(
  crate::arguments::CodepointRange { first, last }: crate::arguments::CodepointRange,
  style_index: u16,
) -> core::result::Result<StyleRange, console_core_never::Never> {
  Ok(StyleRange {
    first,
    last,
    style: GlyphStyle(style_index),
  })
}

#[must_use]
const fn non_base_range(
  crate::arguments::CodepointRange { first, last }: crate::arguments::CodepointRange,
  style_index: u16,
) -> core::result::Result<StyleRange, console_core_never::Never> {
  Ok(StyleRange {
    first,
    last,
    style: GlyphStyle(style_index | GlyphStyle::NON_BASE),
  })
}

use super::shape::Shaper;

include!("../../../../../generated/console-core-font-metrics/generated_autohint_styles.rs");

impl GlyphStyleMap {
  fn assign_ranges(&mut self, shaper: &Shaper) -> Result<(), Never> {
    let mut last_range: Option<(u64, StyleRange)> = None;

    for (ch, gid) in {
      let Ok(shaper_charmap) = shaper.charmap();
      let Ok(explicit_value) = shaper_charmap.mappings();
      explicit_value
    } {
      let style = match self.styles.get_mut({
        let Ok(position) = console_core_number_conversion::index({
          let Ok(gid_u32) = gid.to_u32();
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(gid_u32);
          migrated_value
        });
        position
      }) {
        Some(style) => style,
        None => continue,
      };

      match last_range {
        Some(last) => {
          let Ok(contains) = last.1.contains(ch);

          match contains {
            crate::explicit_answers::Membership::Included => {
              let Ok(()) = style.maybe_assign(last.1.style);
              continue;
            }
            crate::explicit_answers::Membership::Excluded => {}
          }
        }
        None => {}
      }

      let ::core::result::Result::Ok(ix) = ::console_core_number_conversion::fixed_index(
        match Ok::<_, console_core_never::Never>(
          match STYLE_RANGES.binary_search_by(|x| x.first.cmp(&ch)) {
            Ok(i) => i,
            Err(i) => i.within_limits_subtract(1),
          },
        ) {
          ::core::result::Result::Ok(ix) => ix,
        },
      );
      let range = match (STYLE_RANGES.get({
        let Ok(position) = console_core_number_conversion::index({
          let Ok(native_position) = console_core_number_conversion::fitted::<_, u64>(
            match ::console_core_number_conversion::index(ix) {
              ::core::result::Result::Ok(native_position_) => native_position_,
            },
          );
          native_position
        });
        position
      }))
      .copied()
      {
        Some(range) => range,
        None => continue,
      };

      let Ok(contains) = range.contains(ch);

      match contains {
        crate::explicit_answers::Membership::Excluded => continue,
        crate::explicit_answers::Membership::Included => {}
      }

      let Ok(()) = style.maybe_assign(range.style);

      let Ok(explicit_value) = range.style.style_index();

      match explicit_value {
        Some(style_ix) => {
          let Ok(style_ix_u64) = console_core_number_conversion::wrapped::<_, u64>(style_ix);
          let Ok(()) = self.use_style(style_ix_u64);
        }
        None => {}
      }

      last_range = Some((
        {
          let Ok(native_position) = console_core_number_conversion::fitted::<_, u64>(
            match ::console_core_number_conversion::index(ix) {
              ::core::result::Result::Ok(native_position_) => native_position_,
            },
          );
          native_position
        },
        range,
      ));
    }

    Ok(())
  }

  fn assign_script_styles(
    &mut self,
    shaper: &Shaper,
    visited_set: &mut VisitedLookupSet,
    features: crate::explicit_answers::Presence,
  ) -> Result<(), Never> {
    for style in super::style::STYLE_CLASSES {
      match console_core_computer_concepts::Equality::from(
        crate::explicit_answers::Presence::from(style.feature.is_some()) == features,
      ) {
        console_core_computer_concepts::Equality::Unequal => continue,
        console_core_computer_concepts::Equality::Equal => {}
      }

      let Ok(applied) = shaper.compute_coverage(
        style,
        ShaperCoverageKind::Script,
        &mut self.styles,
        visited_set,
      );

      match applied {
        crate::explicit_answers::Application::Applied => {
          let Ok(index) = console_core_number_conversion::fixed_index(style.index);
          let Ok(()) = self.use_style(index);
        }
        crate::explicit_answers::Application::Skipped => {}
      }
    }

    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::{super::shape::ShaperMode, *};
  use crate::{FontRef, MetadataProvider, console_core_font_reading::TableProvider};

  #[doc = " Ensure that style mapping accurately applies the DIGIT bit to"]
  #[doc = " ASCII digit glyphs."]
  #[test]
  fn capture_digit_styles() -> ::core::result::Result<(), console_core_font_reading::ReadError> {
    let font = FontRef::new(console_core_font_fixtures::AHEM)?;
    let Ok(shaper) = Shaper::new(&font, ShaperMode::Nominal);
    let Ok(num_glyphs) = console_core_number_conversion::wrapped::<_, u32>({
      let maxp = font.maxp()?;
      let Ok(value) = maxp.num_glyphs();
      value
    });
    let Ok(style_map) = GlyphStyleMap::new(num_glyphs, &shaper);
    let charmap = font.charmap();
    let mut digit_count = 0;

    for (ch, gid) in {
      let Ok(explicit_value) = charmap.mappings();
      explicit_value
    } {
      let style = ({
        let Ok(explicit_value) = style_map.style(gid);
        explicit_value
      })
      .ok_or(console_core_font_reading::ReadError::MalformedData(
        "missing glyph fixture data",
      ))?;
      let character = char::from_u32(ch).ok_or(
        console_core_font_reading::ReadError::MalformedData("missing glyph fixture data"),
      )?;
      let is_char_digit = character.is_ascii_digit();
      let Ok(is_digit) = style.is_digit();
      assert_eq!(
        matches!(is_digit, crate::explicit_answers::DigitClass::Digit),
        is_char_digit
      );

      {
        let amount = u32::from(is_char_digit);
        digit_count = u32::wrapping_add(digit_count, amount);
      };
    }

    assert_eq!(digit_count, 10);
    ::core::result::Result::Ok(())
  }

  const EXPECTED_STYLES: &[(u32, Option<(&str, bool)>)] = &[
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

  #[test]
  fn glyph_styles() -> Result<(), crate::outline::error::DrawError> {
    check_styles(
      console_core_font_fixtures::AUTOHINT_CMAP,
      ShaperMode::Nominal,
      EXPECTED_STYLES,
    )?;
    Ok(())
  }

  #[test]
  fn shaped_glyph_styles() -> Result<(), crate::outline::error::DrawError> {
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
    )?;
    Ok(())
  }

  fn check_styles(
    font_data: &[u8],
    mode: ShaperMode,
    expected: &[(u32, Option<(&str, bool)>)],
  ) -> core::result::Result<(), crate::outline::error::DrawError> {
    let font = FontRef::new(font_data)?;
    let Ok(shaper) = Shaper::new(&font, mode);
    let Ok(num_glyphs) = console_core_number_conversion::wrapped::<_, u32>({
      let maxp = font.maxp()?;
      let Ok(value) = maxp.num_glyphs();
      value
    });
    let Ok(style_map) = GlyphStyleMap::new(num_glyphs, &shaper);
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
          ({
            let Ok(explicit_value) = style.style_class();
            explicit_value
          })
          .map(|style_class| {
            let Ok(is_non_base) = style.is_non_base();

            (
              style_class.name,
              matches!(is_non_base, crate::explicit_answers::GlyphRole::Other),
            )
          }),
        )
      })
      .collect::<Vec<_>>();

    assert_eq!(results.as_slice(), expected);

    for style in &style_map.styles {
      ({
        let Ok(explicit_value) = style_map.metrics_index(*style);
        explicit_value
      })
      .ok_or(console_core_font_reading::ReadError::MalformedData(
        "missing style metrics",
      ))?;
    }

    Ok(())
  }
}
