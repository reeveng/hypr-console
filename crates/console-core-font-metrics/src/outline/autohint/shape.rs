//! Shaping support for autohinting.

use crate::explicit_answers::{Application, Flag, Insertion, Presence, Requirements, UpperBound};
use console_core_computer_concepts::Equality;
use console_core_font_reading::array::FontSlice;
use console_core_never::Never;

use super::style::{GlyphStyle, StyleClass};
use crate::{FontRef, GlyphId, MetadataProvider, charmap::Charmap};
use alloc::vec::Vec;
use console_core_font_reading::{
  ReadError, TableProvider,
  tables::{
    gsub::{
      ChainedSequenceContext, Gsub, SequenceContext, SingleSubst, SubstitutionLookupList,
      SubstitutionSubtables,
    },
    layout::{Feature, ScriptTags},
    varc::CoverageTable,
  },
  types::Tag,
};
use core::ops::Range;

const MAX_NESTING_DEPTH: u8 = 64;

#[doc = " Determines the fidelity with which we apply shaping in the"]
#[doc = " autohinter."]
#[doc = ""]
#[doc = " Shaping only affects glyph style classification and the glyphs that"]
#[doc = " are chosen for metrics computations. We keep the `Nominal` mode around"]
#[doc = " to enable validation of internal algorithms against a configuration that"]
#[doc = " is known to match FreeType. The `BestEffort` mode should always be"]
#[doc = " used for actual rendering."]
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub(crate) enum ShaperMode {
  #[doc = " Characters are mapped to nominal glyph identifiers and layout tables"]
  #[doc = " are not used for style coverage."]
  #[doc = ""]
  #[doc = " This matches FreeType when HarfBuzz support is not enabled."]
  Nominal,
  #[doc = " Simple substitutions are applied according to script rules and layout"]
  #[doc = " tables are used to extend style coverage beyond the character map."]
  BestEffort,
}

#[derive(Copy, Clone, Default, Debug)]
pub(crate) struct ShapedGlyph {
  pub id: GlyphId,
  #[doc = " This may be used for computing vertical alignment zones, particularly"]
  #[doc = " for glyphs like super/subscripts which might have adjustments in GPOS."]
  #[doc = ""]
  #[doc = " Note that we don't do the same in the horizontal direction which"]
  #[doc = " means that we don't care about the x-offset."]
  pub y_offset: i32,
}

#[doc = " Container for storing the result of shaping a cluster."]
#[doc = ""]
#[doc = " Some of our input \"characters\" for metrics computations are actually"]
#[doc = " multi-character [grapheme clusters](https://www.unicode.org/reports/tr29/#Grapheme_Cluster_Boundaries)"]
#[doc = " that may expand to multiple glyphs."]
pub(crate) type ShapedCluster = Vec<ShapedGlyph>;

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub(crate) enum ShaperCoverageKind {
  #[doc = " Shaper coverage that traverses a specific script."]
  Script,
  #[doc = " Shaper coverage that also includes the `Dflt` script."]
  #[doc = ""]
  #[doc = " This is used as a catch all after all styles are processed."]
  Default,
}

#[doc = " Maps characters to glyphs and handles extended style coverage beyond"]
#[doc = " glyphs that are available in the character map."]
#[doc = ""]
#[doc = " Roughly covers the functionality in <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/afshaper.c>."]
pub(crate) struct Shaper<'a> {
  font: FontRef<'a>,
  mode: ShaperMode,
  charmap: Charmap<'a>,
  gsub: Option<Gsub<'a>>,
}

impl<'a> Shaper<'a> {
  #[must_use]
  pub fn new(font: &FontRef<'a>, mode: ShaperMode) -> core::result::Result<Self, Never> {
    let charmap = font.charmap();
    let gsub = (mode != ShaperMode::Nominal)
      .then(|| match font.gsub() {
        ::core::result::Result::Ok(value_) => Some(value_),
        ::core::result::Result::Err(_unreadable_font_data) => None,
      })
      .flatten();

    Ok(Self {
      font: font.clone(),
      mode,
      charmap,
      gsub,
    })
  }

  #[must_use]
  pub fn font(&self) -> core::result::Result<&FontRef<'a>, Never> {
    Ok(&self.font)
  }

  #[must_use]
  pub fn charmap(&self) -> core::result::Result<&Charmap<'a>, Never> {
    Ok(&self.charmap)
  }

  #[must_use]
  pub fn lookup_count(&self) -> core::result::Result<u16, Never> {
    let explicit_value = match self
      .gsub
      .as_ref()
      .and_then(|gsub| match gsub.lookup_list() {
        ::core::result::Result::Ok(value__) => Some(value__),
        ::core::result::Result::Err(_unreadable_font_data_) => None,
      })
      .map(|list| {
        let Ok(lookup_count) = list.lookup_count();

        lookup_count
      }) {
      Some(option_value) => option_value,
      None => 0,
    };

    Ok(explicit_value)
  }

  #[must_use]
  pub fn cluster_shaper(
    &'a self,
    style: &StyleClass,
  ) -> core::result::Result<ClusterShaper<'a>, Never> {
    match Equality::from(self.mode == ShaperMode::BestEffort) {
      Equality::Equal => match style.feature {
        Some(feature_tag) => {
          match self.gsub.as_ref().and_then(|gsub| {
            let script_list = match gsub.script_list() {
              ::core::result::Result::Ok(value__) => Some(value__),
              ::core::result::Result::Err(_unreadable_font_data_) => None,
            }?;
            let selected_script =
              script_list.select(&ScriptTags::from_unicode(style.script.tag))?;
            let script = match script_list.get(selected_script.index) {
              ::core::result::Result::Ok(value__) => Some(value__),
              ::core::result::Result::Err(_unreadable_font_data_) => None,
            }?;
            let default_language = match script.default_lang_sys() {
              ::core::result::Result::Ok(value__) => Some(value__),
              ::core::result::Result::Err(_unreadable_font_data_) => None,
            }?;
            let lang_sys = default_language?;
            let feature_list = match gsub.feature_list() {
              ::core::result::Result::Ok(value__) => Some(value__),
              ::core::result::Result::Err(_unreadable_font_data_) => None,
            }?;
            let feature_ix = lang_sys.feature_index_for_tag(&feature_list, feature_tag)?;
            let feature_record = match feature_list.get(feature_ix) {
              ::core::result::Result::Ok(value__) => Some(value__),
              ::core::result::Result::Err(_unreadable_font_data_) => None,
            }?;
            let feature = feature_record.element;
            let lookup_list = match gsub.lookup_list() {
              ::core::result::Result::Ok(value__) => Some(value__),
              ::core::result::Result::Err(_unreadable_font_data_) => None,
            }?;
            Some((lookup_list, feature))
          }) {
            Some((lookup_list, feature)) => {
              return Ok(ClusterShaper {
                shaper: self,
                lookup_list: Some(lookup_list),
                kind: ClusterShaperKind::SingleFeature(feature),
              });
            }
            None => {}
          }
        }
        None => {}
      },
      Equality::Unequal => {}
    }

    Ok(ClusterShaper {
      shaper: self,
      lookup_list: None,
      kind: ClusterShaperKind::Nominal,
    })
  }

  #[doc = " Uses layout tables to compute coverage for the given style."]
  #[doc = ""]
  #[doc = " Returns `true` if any glyph styles were updated for this style."]
  #[doc = ""]
  #[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/afshaper.c#L99>"]
  pub(crate) fn compute_coverage(
    &self,
    style: &StyleClass,
    coverage_kind: ShaperCoverageKind,
    glyph_styles: &mut [GlyphStyle],
    visited_set: &mut VisitedLookupSet<'_>,
  ) -> core::result::Result<Application, Never> {
    let gsub = match self.gsub.as_ref() {
      Some(gsub) => gsub,
      None => return Ok(Application::from(false)),
    };

    let script_list = match gsub.script_list() {
      Ok(list) => list,
      Err(_invalid_script_list) => {
        return Ok(Application::from(false));
      }
    };
    let feature_list = match gsub.feature_list() {
      Ok(list) => list,
      Err(_invalid_feature_list) => {
        return Ok(Application::from(false));
      }
    };
    let lookup_list = match gsub.lookup_list() {
      Ok(list) => list,
      Err(_invalid_lookup_list) => {
        return Ok(Application::from(false));
      }
    };
    let Ok(tags) = coverage_tags(style, coverage_kind);
    let script_tags = match tags {
      Some(tags_2) => tags_2,
      None => return Ok(Application::from(false)),
    };

    let Ok(mut gsub_handler) = GsubHandler::new(
      &self.charmap,
      &lookup_list,
      style,
      glyph_styles,
      visited_set,
    );

    for script in script_tags.iter().filter_map(|tag| {
      tag
        .and_then(|tag_2| script_list.index_for_tag(tag_2))
        .and_then(|ix| {
          let Ok(script_records) = script_list.script_records();

          script_records.get({
            let Ok(ix_u64) = console_core_number_conversion::wrapped::<_, u64>(ix);
            let Ok(position) = console_core_number_conversion::index(ix_u64);
            position
          })
        })
        .and_then(|rec| {
          let Ok(script_list_offset_data) = script_list.offset_data();

          match rec.script(script_list_offset_data) {
            ::core::result::Result::Ok(value_) => Some(value_),
            ::core::result::Result::Err(_unreadable_font_data) => None,
          }
        })
    }) {
      let Ok(lang_sys_records) = script.lang_sys_records();

      for langsys in lang_sys_records
        .iter()
        .filter_map(|rec| {
          let Ok(script_offset_data) = script.offset_data();

          match rec.lang_sys(script_offset_data) {
            ::core::result::Result::Ok(value_) => Some(value_),
            ::core::result::Result::Err(_unreadable_font_data) => None,
          }
        })
        .chain(
          match script.default_lang_sys() {
            Ok(value) => Some(value),
            Err(_missing_language_system) => None,
          }
          .flatten(),
        )
      {
        let Ok(()) = gsub_handler.process_features(&langsys, &feature_list);
      }
    }

    let Ok(output) = gsub_handler.finish();
    let range = match output {
      Some(range) => range,
      None => return Ok(Application::Skipped),
    };
    let Ok(indices) = console_core_number_conversion::indices(range);
    let targets = match glyph_styles.get_mut(indices) {
      Some(values) => values,
      None => return Ok(Application::Skipped),
    };
    let mut result = false;

    for glyph_style in targets {
      let Ok(assigned) = glyph_style.maybe_assign_gsub_output_style(style);
      result |= matches!(assigned, crate::explicit_answers::StyleAssignment::Assigned);
    }

    Ok(Application::from(result))
  }
}

pub(crate) struct ClusterShaper<'a> {
  shaper: &'a Shaper<'a>,
  lookup_list: Option<SubstitutionLookupList<'a>>,
  kind: ClusterShaperKind<'a>,
}

impl ClusterShaper<'_> {
  pub(crate) fn shape(
    &mut self,
    input: &str,
    output: &mut ShapedCluster,
  ) -> core::result::Result<(), Never> {
    output.clear();

    for ch in input.chars() {
      output.push(ShapedGlyph {
        id: match self.shaper.charmap.map(ch) {
          Ok(Some(found_value)) => found_value,
          Ok(None) => Default::default(),
        },
        y_offset: 0,
      });
    }

    match self.kind.clone() {
      ClusterShaperKind::Nominal => {
        match Requirements::from(
          self.shaper.mode == ShaperMode::Nominal && {
            let Ok(length) = console_core_number_conversion::fixed_index(output.len());
            length
          } > 1,
        ) {
          Requirements::Met => {
            output.clear();
          }
          Requirements::Unmet => {}
        }
      }
      ClusterShaperKind::SingleFeature(feature) => {
        let mut did_subst = false;
        let Ok(lookup_list_indices) = feature.lookup_list_indices();

        for lookup_ix in lookup_list_indices {
          let Ok(glyph_count) = console_core_number_conversion::fixed_index(output.len());

          'over_glyph_ix_2: for glyph_ix in 0..glyph_count {
            let Ok(remaining) = console_core_number_conversion::fixed_index(output.len());

            match crate::explicit_answers::Minimum::from(glyph_ix >= remaining) {
              crate::explicit_answers::Minimum::Reached => break 'over_glyph_ix_2,
              crate::explicit_answers::Minimum::NotReached => (),
            }

            let Ok(index) = lookup_ix.get();
            let Ok(substitution) = self.apply_lookup(
              index,
              output,
              crate::arguments::GlyphVisit {
                glyph_ix,
                nesting_depth: 0,
              },
            );
            did_subst |= matches!(substitution, Application::Applied);
          }
        }

        match Flag::from(did_subst) {
          Flag::Clear => {
            output.clear();
          }
          Flag::Set => {}
        }
      }
    }

    Ok(())
  }

  fn apply_lookup(
    &self,
    lookup_index: u16,
    cluster: &mut ShapedCluster,
    crate::arguments::GlyphVisit {
      glyph_ix,
      nesting_depth,
    }: crate::arguments::GlyphVisit,
  ) -> core::result::Result<Application, Never> {
    match UpperBound::from(nesting_depth > u64::from(MAX_NESTING_DEPTH)) {
      UpperBound::Above => {
        return Ok(Application::from(false));
      }
      UpperBound::NotAbove => {}
    }

    let glyph = match cluster.font_record_mut(glyph_ix) {
      Ok(glyph) => glyph,
      Err(_out_of_bounds) => {
        return Ok(Application::from(false));
      }
    };
    let subtables = match self
      .lookup_list
      .as_ref()
      .and_then(|list| {
        let Ok(lookups) = list.lookups();

        let Ok(lookup_index_u64) =
          console_core_number_conversion::wrapped::<_, u64>(lookup_index);

        match lookups.get(lookup_index_u64) {
          ::core::result::Result::Ok(value_) => Some(value_),
          ::core::result::Result::Err(_unreadable_font_data) => None,
        }
      })
      .and_then(|lookup| match lookup.subtables() {
        ::core::result::Result::Ok(value_) => Some(value_),
        ::core::result::Result::Err(_unreadable_font_data) => None,
      }) {
      Some(subtables) => subtables,
      None => {
        return Ok(Application::from(false));
      }
    };

    match subtables {
      SubstitutionSubtables::Single(tables) => {
        return apply_single_substitution(glyph, tables.iter());
      }
      SubstitutionSubtables::Multiple(_tables) => {}
      SubstitutionSubtables::Ligature(_tables) => {}
      SubstitutionSubtables::Alternate(_tables) => {}
      SubstitutionSubtables::Contextual(_tables) => {}
      SubstitutionSubtables::ChainContextual(_tables) => {}
      SubstitutionSubtables::Reverse(_tables) => {}
      SubstitutionSubtables::EmptyExtension => {}
    }

    Ok(Application::from(false))
  }
}

#[derive(Clone)]
enum ClusterShaperKind<'a> {
  Nominal,
  SingleFeature(Feature<'a>),
}

#[doc = " Captures glyphs from the GSUB table that aren't present in cmap."]
#[doc = ""]
#[doc = " FreeType does this in a few phases:"]
#[doc = " 1. Collect all lookups for a given set of scripts and features."]
#[doc = "    <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/afshaper.c#L174>"]
#[doc = " 2. For each lookup, collect all _output_ glyphs."]
#[doc = "    <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/afshaper.c#L201>"]
#[doc = " 3. If the style represents a specific feature, make sure at least one of"]
#[doc = "    the characters in the associated blue string would be substituted by"]
#[doc = "    those lookups. If none would be substituted, then we don't assign the"]
#[doc = "    style to any glyphs because we don't have any modified alignment"]
#[doc = "    zones."]
#[doc = "    <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/afshaper.c#L264>"]
#[doc = ""]
#[doc = " We roll these into one pass over the lookups below so that we don't have"]
#[doc = " to allocate a lookup set or iterate them twice. Note that since"]
#[doc = " substitutions are checked for individual characters, we ignore ligatures"]
#[doc = " and contextual lookups (and alternates since they aren't applicable)."]
struct GsubHandler<'a, 'b> {
  charmap: &'a Charmap<'a>,
  lookup_list: &'a SubstitutionLookupList<'a>,
  style: &'a StyleClass,
  glyph_styles: &'a mut [GlyphStyle],

  need_blue_substs: bool,

  min_gid: u64,
  max_gid: u64,
  lookup_depth: u64,
  visited_set: &'a mut VisitedLookupSet<'b>,
}

impl<'a, 'b> GsubHandler<'a, 'b> {
  fn new(
    charmap: &'a Charmap<'a>,
    lookup_list: &'a SubstitutionLookupList,
    style: &'a StyleClass,
    glyph_styles: &'a mut [GlyphStyle],
    visited_set: &'a mut VisitedLookupSet<'b>,
  ) -> core::result::Result<Self, Never> {
    let Ok(min_gid) = console_core_number_conversion::fixed_index(glyph_styles.len());

    let need_blue_substs = style.feature.is_some();

    Ok(Self {
      charmap,
      lookup_list,
      style,
      glyph_styles,
      need_blue_substs,
      min_gid,
      max_gid: 0,
      lookup_depth: 0,
      visited_set,
    })
  }

  #[cfg_attr(
    dylint_lib = "explicit049_no_recursion",
    expect(
      explicit049_no_recursion,
      reason = "Each nested lookup enters through this depth check and the counter is restored even on errors"
    )
  )]
  fn process_lookup(&mut self, lookup_index: u16) -> Result<(), ProcessLookupError> {
    match Equality::from(self.lookup_depth == u64::from(MAX_NESTING_DEPTH)) {
      Equality::Equal => {
        return Err(ProcessLookupError::ExceededMaxDepth);
      }
      Equality::Unequal => {}
    }

    let Ok(insert) = self.visited_set.insert(lookup_index);

    match insert {
      Insertion::Skipped => return Ok(()),
      Insertion::Inserted => {}
    }

    self.lookup_depth = self.lookup_depth.wrapping_add(1);

    let result = self.process_lookup_inner(lookup_index);

    self.lookup_depth = self.lookup_depth.wrapping_sub(1);
    result
  }

  #[inline(always)]
  #[cfg_attr(
    dylint_lib = "explicit049_no_recursion",
    expect(
      explicit049_no_recursion,
      reason = "Nested contextual lookups enter process_lookup which rejects MAX_NESTING_DEPTH before dispatch"
    )
  )]
  fn process_lookup_inner(&mut self, lookup_index: u16) -> Result<(), ProcessLookupError> {
    let Ok(lookups) = self.lookup_list.lookups();
    let subtables = match lookups
      .get({
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(lookup_index);
        migrated_value
      })
      .and_then(|lookup| lookup.subtables())
    {
      Ok(subtables) => subtables,
      Err(_invalid_lookup) => return Ok(()),
    };

    match subtables {
      SubstitutionSubtables::Single(tables) => {
        let Ok(()) = self.process_single(tables.iter());
      }
      SubstitutionSubtables::Multiple(tables) => {
        let Ok(()) = self.process_multiple(tables.iter());
      }
      SubstitutionSubtables::Ligature(tables) => {
        let Ok(()) = self.process_ligature(tables.iter());
      }
      SubstitutionSubtables::Alternate(tables) => {
        let Ok(()) = self.process_alternate(tables.iter());
      }
      SubstitutionSubtables::Contextual(tables) => {
        self.process_context(tables.iter())?;
      }
      SubstitutionSubtables::ChainContextual(tables) => {
        self.process_chain_context(tables.iter())?;
      }
      SubstitutionSubtables::Reverse(tables) => {
        let Ok(()) = self.process_reverse(tables.iter());
      }
      SubstitutionSubtables::EmptyExtension => (),
    }

    Ok(())
  }

  #[doc = " Finishes processing for this set of GSUB lookups and"]
  #[doc = " returns the range of touched glyphs."]
  #[must_use]
  fn finish(self) -> core::result::Result<Option<Range<u64>>, Never> {
    let Ok(()) = self.visited_set.clear();

    match UpperBound::from(self.min_gid > self.max_gid) {
      UpperBound::Above => return Ok(None),
      UpperBound::NotAbove => {}
    }

    let range = self.min_gid..self.max_gid.wrapping_add(1);

    Ok(match Flag::from(self.need_blue_substs) {
      Flag::Set => {
        let Ok(indices) = console_core_number_conversion::indices(range);

        for glyph in match self.glyph_styles.get_mut(indices) {
          Some(element) => element,
          None => return Ok(None),
        } {
          let Ok(()) = glyph.clear_from_gsub();
        }

        None
      }
      Flag::Clear => Some(range),
    })
  }

  #[doc = " Checks the given coverage table for any characters in the blue"]
  #[doc = " strings associated with our current style."]
  fn check_blue_coverage(
    &mut self,
    coverage: Result<CoverageTable<'a>, ReadError>,
  ) -> core::result::Result<(), Never> {
    let coverage_3 = match coverage {
      Ok(coverage_2) => coverage_2,
      Err(_invalid_coverage) => return Ok(()),
    };

    for (blue_str, _) in self.style.script.blues {
      match Presence::from(
        blue_str
          .chars()
          .filter_map(|ch| {
            let Ok(explicit_value) = self.charmap.map(ch);
            explicit_value
          })
          .filter_map(|gid| coverage_3.get(gid))
          .next()
          .is_some(),
      ) {
        Presence::Present => {
          self.need_blue_substs = false;
          return Ok(());
        }
        Presence::Absent => {}
      }
    }

    Ok(())
  }

  fn capture_glyph(&mut self, gid: u32) -> core::result::Result<(), Never> {
    let Ok(gid_2) = console_core_number_conversion::wrapped::<_, u64>(gid);

    let style = match self.glyph_styles.font_record_mut(gid_2) {
      Ok(style) => style,
      Err(_out_of_bounds) => return Ok(()),
    };
    let Ok(()) = style.set_from_gsub_output();
    self.min_gid = gid_2.min(self.min_gid);
    self.max_gid = gid_2.max(self.max_gid);
    Ok(())
  }
}

pub(crate) struct VisitedLookupSet<'a>(&'a mut [u8]);

impl<'a> VisitedLookupSet<'a> {
  pub fn new(storage: &'a mut [u8]) -> core::result::Result<Self, Never> {
    Ok(Self(storage))
  }

  #[doc = " If the given lookup index is not already in the set, adds it and"]
  #[doc = " returns `true`. Returns `false` otherwise."]
  #[doc = ""]
  #[doc = " This follows the behavior of `HashSet::insert`."]
  fn insert(&mut self, lookup_index: u16) -> core::result::Result<Insertion, Never> {
    let match_value = {
      let byte_ix = ({
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(lookup_index);
        migrated_value
      })
      .wrapping_div(8);
      let bit_mask = u8::wrapping_shl(
        1,
        u32::from({
          let Ok(migrated_value) =
            console_core_number_conversion::wrapped::<_, u8>(u16::wrapping_rem(lookup_index, 8));
          migrated_value
        }),
      );

      match self.0.font_record_mut(byte_ix) {
        Ok(byte) => match Equality::from(*byte & bit_mask == 0) {
          Equality::Equal => {
            *byte |= bit_mask;
            true
          }
          Equality::Unequal => false,
        },
        Err(_out_of_bounds) => false,
      }
    };

    Ok(Insertion::from(match_value))
  }

  fn clear(&mut self) -> core::result::Result<(), Never> {
    self.0.fill(0);

    Ok(())
  }
}

#[derive(PartialEq, Debug)]
enum ProcessLookupError {
  ExceededMaxDepth,
}

impl GsubHandler<'_, '_> {
  fn process_features(
    &mut self,
    langsys: &console_core_font_reading::tables::layout::LangSys,
    feature_list: &console_core_font_reading::tables::layout::FeatureList,
  ) -> Result<(), Never> {
    let style = self.style;
    let Ok(feature_indices) = langsys.feature_indices();

    'over_feature_ix_3: for feature_ix in feature_indices {
      let Ok(feature_records) = feature_list.feature_records();
      let Ok(feature_number) = feature_ix.get();
      let Ok(feature_index) = console_core_number_conversion::index(u64::from(feature_number));
      let feature = match feature_records.get(feature_index).and_then(|rec| {
        let Ok(feature_tag) = rec.feature_tag();

        match crate::explicit_answers::Alternatives::from(
          style.feature == Some(feature_tag) || style.feature.is_none(),
        ) {
          crate::explicit_answers::Alternatives::Any => match rec.feature({
            let Ok(value) = feature_list.offset_data();
            value
          }) {
            ::core::result::Result::Ok(value_) => Some(value_),
            ::core::result::Result::Err(_unreadable_font_data) => None,
          },
          crate::explicit_answers::Alternatives::None => None,
        }
      }) {
        Some(feature) => feature,
        None => continue 'over_feature_ix_3,
      };

      let Ok(lookup_list_indices) = feature.lookup_list_indices();

      'over_index_4: for index in lookup_list_indices.iter() {
        let Ok(index_value) = index.get();

        match self.process_lookup(index_value) {
          Ok(()) => {}
          Err(ProcessLookupError::ExceededMaxDepth) => continue 'over_index_4,
        }
      }
    }

    Ok(())
  }
}

fn apply_single_substitution<'a>(
  glyph: &mut ShapedGlyph,
  tables: impl Iterator<Item = Result<SingleSubst<'a>, ReadError>>,
) -> Result<Application, Never> {
  for table in tables.filter_map(|table| match table {
    ::core::result::Result::Ok(value_) => Some(value_),
    ::core::result::Result::Err(_unreadable_font_data) => None,
  }) {
    match table {
      SingleSubst::Format1(table_2) => {
        let coverage = match table_2.coverage() {
          Ok(value) => value,
          Err(_invalid_coverage) => continue,
        };

        match Presence::from(coverage.get(glyph.id).is_some()) {
          Presence::Present => {}
          Presence::Absent => continue,
        }

        let delta = {
          let Ok(delta_glyph_id) = table_2.delta_glyph_id();
          let Ok(migrated_value) =
            console_core_number_conversion::wrapped::<_, i32>(delta_glyph_id);
          migrated_value
        };
        glyph.id = GlyphId::from({
          let Ok(migrated_value) =
            console_core_number_conversion::wrapped::<_, u16>(i32::wrapping_add(
              {
                let Ok(id_u32) = glyph.id.to_u32();
                let Ok(migrated_value) =
                  console_core_number_conversion::wrapped::<_, i32>(id_u32);
                migrated_value
              },
              delta,
            ));
          migrated_value
        });
        return Ok(Application::from(true));
      }
      SingleSubst::Format2(table_3) => {
        let cov_ix = match match table_3.coverage() {
          Ok(value) => Some(value),
          Err(_invalid_coverage) => None,
        }
        .and_then(|cov| cov.get(glyph.id))
        {
          Some(cov_ix) => cov_ix,
          None => continue,
        };
        let Ok(substitute_glyph_ids) = table_3.substitute_glyph_ids();
        let subst = match substitute_glyph_ids.font_record(u64::from(cov_ix)) {
          Ok(subst) => subst,
          Err(_out_of_bounds) => continue,
        };
        let Ok(subst_value) = subst.get();
        glyph.id = <::console_core_font_reading::types::GlyphId as ::core::convert::From<
          ::console_core_font_reading::types::GlyphId16,
        >>::from(subst_value);
        return Ok(Application::from(true));
      }
    }
  }

  Ok(Application::Skipped)
}

impl<'a> GsubHandler<'a, '_> {
  fn process_single(
    &mut self,
    tables: impl Iterator<
      Item = Result<console_core_font_reading::tables::gsub::SingleSubst<'a>, ReadError>,
    >,
  ) -> Result<(), Never> {
    for table in tables.filter_map(|table| match table {
      ::core::result::Result::Ok(value_) => Some(value_),
      ::core::result::Result::Err(_unreadable_font_data) => None,
    }) {
      match table {
        SingleSubst::Format1(table_2) => {
          let coverage = match table_2.coverage() {
            Ok(coverage) => coverage,
            Err(_invalid_coverage) => continue,
          };
          let delta = {
            let Ok(delta_glyph_id) = table_2.delta_glyph_id();
            let Ok(migrated_value) =
              console_core_number_conversion::wrapped::<_, i32>(delta_glyph_id);
            migrated_value
          };

          for gid in coverage.iter() {
            let Ok(input) = gid.to_u32();
            let Ok(base) = console_core_number_conversion::wrapped::<_, i32>(input);
            let Ok(output) =
              console_core_number_conversion::wrapped::<_, u16>(base.wrapping_add(delta));
            let Ok(()) = self.capture_glyph(u32::from(output));
          }

          match Requirements::from(self.need_blue_substs && self.lookup_depth == 1) {
            Requirements::Met => {
              let Ok(()) = self.check_blue_coverage(Ok(coverage));
            }
            Requirements::Unmet => {}
          }
        }
        SingleSubst::Format2(table_3) => {
          let Ok(substitute_glyph_ids) = table_3.substitute_glyph_ids();

          for gid in substitute_glyph_ids {
            let Ok(glyph) = gid.get();
            let Ok(value) = glyph.to_u32();
            let Ok(()) = self.capture_glyph(value);
          }

          match Requirements::from(self.need_blue_substs && self.lookup_depth == 1) {
            Requirements::Met => {
              let Ok(()) = self.check_blue_coverage(table_3.coverage());
            }
            Requirements::Unmet => {}
          }
        }
      }
    }

    Ok(())
  }
}

impl<'a> GsubHandler<'a, '_> {
  fn process_multiple(
    &mut self,
    tables: impl Iterator<
      Item = Result<console_core_font_reading::tables::gsub::MultipleSubstFormat1<'a>, ReadError>,
    >,
  ) -> Result<(), Never> {
    for table in tables.filter_map(|table| match table {
      ::core::result::Result::Ok(value_) => Some(value_),
      ::core::result::Result::Err(_unreadable_font_data) => None,
    }) {
      for seq in ({
        let value = {
          let Ok(array) = table.sequences();
          let Ok(items) = array.iter();
          items
        };
        value
      })
      .filter_map(|seq| match seq {
        ::core::result::Result::Ok(value_) => Some(value_),
        ::core::result::Result::Err(_unreadable_font_data) => None,
      }) {
        let Ok(substitute_glyph_ids) = seq.substitute_glyph_ids();

        for gid in substitute_glyph_ids {
          let Ok(()) = self.capture_glyph({
            let Ok(gid_value) = gid.get();
            let Ok(value) = gid_value.to_u32();
            value
          });
        }
      }

      match Requirements::from(self.need_blue_substs && self.lookup_depth == 1) {
        Requirements::Met => {
          let Ok(()) = self.check_blue_coverage(table.coverage());
        }
        Requirements::Unmet => {}
      }
    }

    Ok(())
  }
}

impl GsubHandler<'_, '_> {
  fn process_ligature<'a>(
    &mut self,
    tables: impl Iterator<
      Item = Result<console_core_font_reading::tables::gsub::LigatureSubstFormat1<'a>, ReadError>,
    >,
  ) -> Result<(), Never> {
    for table in tables.filter_map(|table| match table {
      ::core::result::Result::Ok(value_) => Some(value_),
      ::core::result::Result::Err(_unreadable_font_data) => None,
    }) {
      for set in ({
        let value = {
          let Ok(array) = table.ligature_sets();
          let Ok(items) = array.iter();
          items
        };
        value
      })
      .filter_map(|set| match set {
        ::core::result::Result::Ok(value_) => Some(value_),
        ::core::result::Result::Err(_unreadable_font_data) => None,
      }) {
        for lig in ({
          let value = {
            let Ok(array) = set.ligatures();
            let Ok(items) = array.iter();
            items
          };
          value
        })
        .filter_map(|lig| match lig {
          ::core::result::Result::Ok(value_) => Some(value_),
          ::core::result::Result::Err(_unreadable_font_data) => None,
        }) {
          let Ok(()) = self.capture_glyph({
            let Ok(ligature_glyph) = lig.ligature_glyph();
            let Ok(value) = ligature_glyph.to_u32();
            value
          });
        }
      }
    }

    Ok(())
  }
}

impl GsubHandler<'_, '_> {
  fn process_alternate<'a>(
    &mut self,
    tables: impl Iterator<
      Item = Result<
        console_core_font_reading::tables::gsub::AlternateSubstFormat1<'a>,
        ReadError,
      >,
    >,
  ) -> Result<(), Never> {
    for table in tables.filter_map(|table| match table {
      ::core::result::Result::Ok(value_) => Some(value_),
      ::core::result::Result::Err(_unreadable_font_data) => None,
    }) {
      let Ok(sets) = table.alternate_sets();
      let Ok(set_items) = sets.iter();

      for set in set_items.filter_map(|set| match set {
        ::core::result::Result::Ok(value_) => Some(value_),
        ::core::result::Result::Err(_unreadable_font_data) => None,
      }) {
        let Ok(alternate_glyph_ids) = set.alternate_glyph_ids();

        for gid in alternate_glyph_ids {
          let Ok(glyph) = gid.get();
          let Ok(value) = glyph.to_u32();
          let Ok(()) = self.capture_glyph(value);
        }
      }
    }

    Ok(())
  }
}

impl GsubHandler<'_, '_> {
  #[cfg_attr(
    dylint_lib = "explicit049_no_recursion",
    expect(
      explicit049_no_recursion,
      reason = "Nested contextual lookups enter process_lookup which rejects MAX_NESTING_DEPTH before dispatch"
    )
  )]
  fn process_context<'a>(
    &mut self,
    tables: impl Iterator<
      Item = Result<console_core_font_reading::tables::gsub::SequenceContext<'a>, ReadError>,
    >,
  ) -> Result<(), ProcessLookupError> {
    for table in tables.filter_map(|table| match table {
      ::core::result::Result::Ok(value_) => Some(value_),
      ::core::result::Result::Err(_unreadable_font_data) => None,
    }) {
      match table {
        SequenceContext::Format1(table_4) => {
          let Ok(sets) = table_4.seq_rule_sets();
          let Ok(set_items) = sets.iter();

          for set in set_items.filter_map(|set| {
            match set {
              ::core::result::Result::Ok(value_) => Some(value_),
              ::core::result::Result::Err(_unreadable_font_data) => None,
            }
            .flatten()
          }) {
            let Ok(rules) = set.seq_rules();
            let Ok(rule_items) = rules.iter();

            for rule in rule_items.filter_map(|rule| match rule {
              ::core::result::Result::Ok(value_) => Some(value_),
              ::core::result::Result::Err(_unreadable_font_data) => None,
            }) {
              let Ok(seq_lookup_records) = rule.seq_lookup_records();

              self.process_records(seq_lookup_records)?;
            }
          }
        }
        SequenceContext::Format2(table_5) => {
          let Ok(sets) = table_5.class_seq_rule_sets();
          let Ok(set_items) = sets.iter();

          for set in set_items.filter_map(|set| {
            match set {
              ::core::result::Result::Ok(value_) => Some(value_),
              ::core::result::Result::Err(_unreadable_font_data) => None,
            }
            .flatten()
          }) {
            let Ok(rules) = set.class_seq_rules();
            let Ok(rule_items) = rules.iter();

            for rule in rule_items.filter_map(|rule| match rule {
              ::core::result::Result::Ok(value_) => Some(value_),
              ::core::result::Result::Err(_unreadable_font_data) => None,
            }) {
              let Ok(seq_lookup_records) = rule.seq_lookup_records();

              self.process_records(seq_lookup_records)?;
            }
          }
        }
        SequenceContext::Format3(table_6) => {
          let Ok(seq_lookup_records) = table_6.seq_lookup_records();

          self.process_records(seq_lookup_records)?;
        }
      }
    }

    Ok(())
  }
}

impl GsubHandler<'_, '_> {
  #[cfg_attr(
    dylint_lib = "explicit049_no_recursion",
    expect(
      explicit049_no_recursion,
      reason = "Nested contextual lookups enter process_lookup which rejects MAX_NESTING_DEPTH before dispatch"
    )
  )]
  fn process_chain_context<'a>(
    &mut self,
    tables: impl Iterator<
      Item = Result<
        console_core_font_reading::tables::gsub::ChainedSequenceContext<'a>,
        ReadError,
      >,
    >,
  ) -> Result<(), ProcessLookupError> {
    for table in tables.filter_map(|table| match table {
      ::core::result::Result::Ok(value_) => Some(value_),
      ::core::result::Result::Err(_unreadable_font_data) => None,
    }) {
      match table {
        ChainedSequenceContext::Format1(table_7) => {
          let Ok(sets) = table_7.chained_seq_rule_sets();
          let Ok(set_items) = sets.iter();

          for set in set_items.filter_map(|set| {
            match set {
              ::core::result::Result::Ok(value_) => Some(value_),
              ::core::result::Result::Err(_unreadable_font_data) => None,
            }
            .flatten()
          }) {
            let Ok(rules) = set.chained_seq_rules();
            let Ok(rule_items) = rules.iter();

            for rule in rule_items.filter_map(|rule| match rule {
              ::core::result::Result::Ok(value_) => Some(value_),
              ::core::result::Result::Err(_unreadable_font_data) => None,
            }) {
              let Ok(seq_lookup_records) = rule.seq_lookup_records();

              self.process_records(seq_lookup_records)?;
            }
          }
        }
        ChainedSequenceContext::Format2(table_8) => {
          let Ok(sets) = table_8.chained_class_seq_rule_sets();
          let Ok(set_items) = sets.iter();

          for set in set_items.filter_map(|set| {
            match set {
              ::core::result::Result::Ok(value_) => Some(value_),
              ::core::result::Result::Err(_unreadable_font_data) => None,
            }
            .flatten()
          }) {
            let Ok(rules) = set.chained_class_seq_rules();
            let Ok(rule_items) = rules.iter();

            for rule in rule_items.filter_map(|rule| match rule {
              ::core::result::Result::Ok(value_) => Some(value_),
              ::core::result::Result::Err(_unreadable_font_data) => None,
            }) {
              let Ok(seq_lookup_records) = rule.seq_lookup_records();

              self.process_records(seq_lookup_records)?;
            }
          }
        }
        ChainedSequenceContext::Format3(table_9) => {
          let Ok(seq_lookup_records) = table_9.seq_lookup_records();

          self.process_records(seq_lookup_records)?;
        }
      }
    }

    Ok(())
  }
}

impl GsubHandler<'_, '_> {
  fn process_reverse<'a>(
    &mut self,
    tables: impl Iterator<
      Item = Result<
        console_core_font_reading::tables::gsub::ReverseChainSingleSubstFormat1<'a>,
        ReadError,
      >,
    >,
  ) -> Result<(), Never> {
    for table in tables.filter_map(|table| match table {
      ::core::result::Result::Ok(value_) => Some(value_),
      ::core::result::Result::Err(_unreadable_font_data) => None,
    }) {
      let Ok(substitute_glyph_ids) = table.substitute_glyph_ids();

      for gid in substitute_glyph_ids {
        let Ok(()) = self.capture_glyph({
          let Ok(value) = ({
            let Ok(explicit_value) = { gid.get() };
            explicit_value
          })
          .to_u32();
          value
        });
      }
    }

    Ok(())
  }
}

fn coverage_tags(
  style: &StyleClass,
  coverage_kind: ShaperCoverageKind,
) -> Result<Option<[Option<Tag>; 3]>, Never> {
  let mut script_tags: [Option<Tag>; 3] = [None; 3];

  for (a, b) in script_tags
    .iter_mut()
    .zip(ScriptTags::from_unicode(style.script.tag).iter())
  {
    *a = Some(*b);
  }

  const DEFAULT_SCRIPT: Tag = {
    let Ok(tag) = Tag::new(b"DFLT");
    tag
  };

  match Equality::from(coverage_kind == ShaperCoverageKind::Default) {
    Equality::Equal => {
      let [first, second, third] = &mut script_tags;

      match (*first, *second) {
        (None, _) => *first = Some(DEFAULT_SCRIPT),
        (Some(_), None) => *second = Some(DEFAULT_SCRIPT),
        (Some(_), Some(tag)) => match Equality::from(tag == DEFAULT_SCRIPT) {
          Equality::Equal => {}
          Equality::Unequal => *third = Some(DEFAULT_SCRIPT),
        },
      }
    }
    Equality::Unequal => {
      const NON_STANDARD_TAGS: &[Option<Tag>] = &[
        Some({
          let Ok(tag) = Tag::new(b"Khms");
          tag
        }),
        Some({
          let Ok(value) = Tag::new(b"Latb");
          value
        }),
        Some({
          let Ok(value) = Tag::new(b"Latp");
          value
        }),
      ];
      match crate::explicit_answers::Membership::from(NON_STANDARD_TAGS.contains({
        let [_explicit_part, ..] = &script_tags;
        _explicit_part
      })) {
        crate::explicit_answers::Membership::Included => {
          return Ok(None);
        }
        crate::explicit_answers::Membership::Excluded => {}
      }
    }
  }

  Ok(Some(script_tags))
}

impl GsubHandler<'_, '_> {
  #[cfg_attr(
    dylint_lib = "explicit049_no_recursion",
    expect(
      explicit049_no_recursion,
      reason = "Each sequence record enters process_lookup which checks MAX_NESTING_DEPTH before dispatch"
    )
  )]
  fn process_records(
    &mut self,
    records: &[console_core_font_reading::tables::layout::SequenceLookupRecord],
  ) -> Result<(), ProcessLookupError> {
    for rec in records {
      let Ok(lookup_list_index) = rec.lookup_list_index();
      self.process_lookup(lookup_list_index)?;
    }

    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::{super::style, *};
  use console_core_font_fixtures::bebuffer::BeBuffer;
  use console_core_font_reading::{FontData, FontRead};

  #[test]
  fn small_caps_subst() -> ::core::result::Result<(), console_core_font_reading::ReadError> {
    let font = FontRef::new(console_core_font_fixtures::NOTOSERIF_AUTOHINT_SHAPING)?;
    let Ok(shaper) = Shaper::new(&font, ShaperMode::BestEffort);
    let style = style::StyleClass::LATN_C2SC;
    let Ok(mut cluster_shaper) = shaper.cluster_shaper(style);
    let mut cluster = ShapedCluster::new();
    let Ok(()) = cluster_shaper.shape("H", &mut cluster);
    let Ok(fixed_index) = console_core_number_conversion::fixed_index(cluster.len());
    assert_eq!(fixed_index, 1);

    let first = cluster
      .first()
      .ok_or(console_core_font_reading::ReadError::OutOfBounds)?;

    assert_eq!(
      first.id,
      ({
        let Ok(value) = GlyphId::new(8);
        value
      })
    );
    ::core::result::Result::Ok(())
  }

  #[test]
  fn small_caps_nominal() -> ::core::result::Result<(), console_core_font_reading::ReadError> {
    let font = FontRef::new(console_core_font_fixtures::NOTOSERIF_AUTOHINT_SHAPING)?;
    let Ok(shaper) = Shaper::new(&font, ShaperMode::Nominal);
    let style = style::StyleClass::LATN_C2SC;
    let Ok(mut cluster_shaper) = shaper.cluster_shaper(style);
    let mut cluster = ShapedCluster::new();
    let Ok(()) = cluster_shaper.shape("H", &mut cluster);
    let Ok(fixed_index) = console_core_number_conversion::fixed_index(cluster.len());
    assert_eq!(fixed_index, 1);

    let first = cluster
      .first()
      .ok_or(console_core_font_reading::ReadError::OutOfBounds)?;

    assert_eq!(
      first.id,
      ({
        let Ok(value) = GlyphId::new(1);
        value
      })
    );
    ::core::result::Result::Ok(())
  }

  #[test]
  fn exceed_max_depth() -> ::core::result::Result<(), console_core_font_reading::ReadError> {
    let font = FontRef::new(console_core_font_fixtures::NOTOSERIF_AUTOHINT_SHAPING)?;
    let Ok(shaper) = Shaper::new(&font, ShaperMode::BestEffort);
    let style = style::StyleClass::LATN;

    let mut bad_lookup_builder = BadLookupBuilder::default();

    for i in 0..MAX_NESTING_DEPTH {
      bad_lookup_builder.lookups.push(u16::wrapping_add(
        {
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u16>(i);
          migrated_value
        },
        1,
      ));
    }

    let Ok(lookup_list_buf) = bad_lookup_builder.build();
    let lookup_list = SubstitutionLookupList::read({
      let Ok(value) = FontData::new(&lookup_list_buf);
      value
    })?;
    let mut set_buf = [0u8; 8192];
    let mut visited_set = VisitedLookupSet(&mut set_buf);
    let Ok(mut gsub_handler) = GsubHandler::new(
      &shaper.charmap,
      &lookup_list,
      style,
      &mut [],
      &mut visited_set,
    );
    assert_eq!(
      gsub_handler.process_lookup(0),
      Err(ProcessLookupError::ExceededMaxDepth)
    );
    ::core::result::Result::Ok(())
  }

  #[test]
  fn dont_cycle_forever() -> ::core::result::Result<(), console_core_font_reading::ReadError> {
    let font = FontRef::new(console_core_font_fixtures::NOTOSERIF_AUTOHINT_SHAPING)?;
    let Ok(shaper) = Shaper::new(&font, ShaperMode::BestEffort);
    let style = style::StyleClass::LATN;

    let mut bad_lookup_builder = BadLookupBuilder::default();
    bad_lookup_builder.lookups.push(1);
    bad_lookup_builder.lookups.push(0);
    let Ok(lookup_list_buf) = bad_lookup_builder.build();
    let lookup_list = SubstitutionLookupList::read({
      let Ok(value) = FontData::new(&lookup_list_buf);
      value
    })?;
    let mut set_buf = [0u8; 8192];
    let mut visited_set = VisitedLookupSet(&mut set_buf);
    let Ok(mut gsub_handler) = GsubHandler::new(
      &shaper.charmap,
      &lookup_list,
      style,
      &mut [],
      &mut visited_set,
    );
    gsub_handler.process_lookup(0).map_err(|_too_deep| {
      console_core_font_reading::ReadError::MalformedData(
        "cyclic lookup exceeded the depth budget",
      )
    })?;
    ::core::result::Result::Ok(())
  }

  #[test]
  fn visited_set() -> ::core::result::Result<(), &'static str> {
    let count = 2341u16;
    let mut set_buf = [0u8; 2341_usize.div_ceil(8)];
    let Ok(mut set) = VisitedLookupSet::new(&mut set_buf);

    for i in 0..count {
      let Ok(insert) = set.insert(i);
      assert!(matches!(insert, Insertion::Inserted));
      let Ok(set_insert) = set.insert(i);
      assert!(!matches!(set_insert, Insertion::Inserted));
    }

    for byte in match set_buf.get({
      let Ok(position) = console_core_number_conversion::indices(
        0..{
          let Ok(length) = console_core_number_conversion::fixed_index(set_buf.len());
          length
        }
        .wrapping_sub(1),
      );
      position
    }) {
      Some(item) => item,
      None => return Err("visited set exceeds its backing storage"),
    } {
      assert_eq!(*byte, 0xFF);
    }

    assert_eq!(
      *match set_buf.last() {
        Some(read_value) => read_value,
        None =>
          return ::core::result::Result::Err(::core::concat!(
            ::core::file!(),
            ":",
            ::core::line!(),
            ": expected Some, found None"
          )),
      },
      0b00011111
    );
    ::core::result::Result::Ok(())
  }

  #[derive(Default)]
  struct BadLookupBuilder {
    #[doc = " Just a list of nested lookup indices for each generated lookup"]
    lookups: Vec<u16>,
  }

  impl BadLookupBuilder {
    #[must_use]
    fn build(&self) -> core::result::Result<Vec<u8>, Never> {
      const CONTEXT3_FULL_SIZE: u64 = 18;
      let mut buf = BeBuffer::default();

      buf.extend([({
        let Ok(fixed_index) = console_core_number_conversion::fixed_index(self.lookups.len());
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u16>(fixed_index);
        migrated_value
      })]);

      let Ok(fixed_index) = console_core_number_conversion::fixed_index(self.lookups.len());
      let base_offset = fixed_index.wrapping_mul(2).wrapping_add(2);

      let Ok(i_limit) = console_core_number_conversion::fixed_index(self.lookups.len());

      for i in 0..i_limit {
        buf.extend([({
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u16>(
            (::core::num::Wrapping(base_offset)
              + ::core::num::Wrapping(i.wrapping_mul(CONTEXT3_FULL_SIZE)))
            .0,
          );
          migrated_value
        })]);
      }

      for nested_ix in &self.lookups {
        buf.extend([5u16]);

        buf.extend([0u16]);

        buf.extend([1u16]);

        buf.extend([8u16]);

        buf.extend([3u16]);

        buf.extend([0u16]);

        buf.extend([1u16]);

        buf.extend([0u16, *nested_ix]);
      }

      Ok(buf.to_vec())
    }
  }
}
