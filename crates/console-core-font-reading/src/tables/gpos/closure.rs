//! support closure for GPOS

use super::{
  CursivePosFormat1, ExtensionPosFormat1, ExtensionSubtable, Gpos, MarkBasePosFormat1,
  MarkLigPosFormat1, MarkMarkPosFormat1, PairPos, PairPosFormat1, PairPosFormat2, PairSet,
  PositionLookup, PositionLookupList, PositionSubtables, SinglePos, SinglePosFormat1,
  SinglePosFormat2,
};
use crate::{FontRead, GlyphId, ReadError, Tag, collections::IntSet};
use console_core_computer_concepts::Equality;
use console_core_integer_sets::Overlap;

#[cfg(feature = "std")]
use crate::tables::layout::{Intersect, LayoutLookupList, LookupClosure, LookupClosureCtx};

fn required_offsets(
  offsets: &[console_core_font_types::Offset16],
) -> Result<crate::Presence, console_core_never::Never> {
  for offset in offsets {
    match offset.nullness() {
      Ok(console_core_font_types::Nullness::Null) => return Ok(crate::Presence::Absent),
      Ok(console_core_font_types::Nullness::NonNull) => {}
    }
  }

  Ok(crate::Presence::Present)
}

impl Gpos<'_> {
  pub fn collect_features(
    &self,
    scripts: &IntSet<Tag>,
    languages: &IntSet<Tag>,
    features: &IntSet<Tag>,
  ) -> Result<IntSet<u16>, ReadError> {
    let Ok(feature_tables) = self.collect_features_feature_tables();

    match feature_tables {
      console_core_font_types::Nullness::Null => {
        let Ok(empty) = IntSet::empty();
        return Ok(empty);
      }
      console_core_font_types::Nullness::NonNull => {}
    }

    let feature_list = self.feature_list()?;
    let script_list = self.script_list()?;
    let Ok(value_4) = self.offset_data();

    let Ok(head_ptr) = value_4.base_address();
    script_list.collect_features(head_ptr, &feature_list, scripts, languages, features)
  }

  fn collect_features_feature_tables(
    &self,
  ) -> Result<console_core_font_types::Nullness, console_core_never::Never> {
    let Ok(script_list_offset) = self.script_list_offset();
    let Ok(script_list_nullness) = script_list_offset.nullness();
    Ok(match script_list_nullness {
      console_core_font_types::Nullness::Null => console_core_font_types::Nullness::Null,
      console_core_font_types::Nullness::NonNull => {
        let Ok(feature_list_offset) = self.feature_list_offset();
        let Ok(feature_list_nullness) = feature_list_offset.nullness();
        feature_list_nullness
      }
    })
  }

  pub fn collect_lookups(&self, feature_indices: &IntSet<u16>) -> Result<IntSet<u16>, ReadError> {
    let Ok(feature_list_offset) = self.feature_list_offset();
    let Ok(feature_list_nullness) = feature_list_offset.nullness();

    match feature_list_nullness {
      console_core_font_types::Nullness::Null => {
        let Ok(value_6) = IntSet::empty();

        return Ok(value_6);
      }
      console_core_font_types::Nullness::NonNull => {}
    }

    let feature_list = self.feature_list()?;
    let lookup_indices = self.collect_lookups_lookup_indices(feature_indices, &feature_list)?;

    Ok(lookup_indices)
  }

  fn collect_lookups_lookup_indices(
    &self,
    feature_indices: &IntSet<u16>,
    feature_list: &crate::tables::layout::FeatureList<'_>,
  ) -> Result<IntSet<u16>, ReadError> {
    let mut lookup_indices = feature_list.collect_lookups(feature_indices)?;

    let own_feature_variations = self.feature_variations()?;

    match own_feature_variations {
      Some(feature_variations) => {
        let subs_lookup_indices = feature_variations.collect_lookups(feature_indices)?;
        let Ok(()) = lookup_indices.union(&subs_lookup_indices);
      }
      None => {}
    }

    Ok(lookup_indices)
  }

  pub fn closure_lookups(
    &self,
    glyphs: &IntSet<GlyphId>,
    lookup_indices: &mut IntSet<u16>,
  ) -> Result<(), ReadError> {
    let Ok(lookup_list_offset) = self.lookup_list_offset();
    let Ok(lookup_list_nullness) = lookup_list_offset.nullness();

    match lookup_list_nullness {
      console_core_font_types::Nullness::Null => {
        return Ok(());
      }
      console_core_font_types::Nullness::NonNull => {}
    }

    let lookup_list = self.lookup_list()?;
    lookup_list.closure_lookups(glyphs, lookup_indices)
  }
}

impl PositionLookupList<'_> {
  pub fn closure_lookups(
    &self,
    glyph_set: &IntSet<GlyphId>,
    lookup_indices: &mut IntSet<u16>,
  ) -> Result<(), ReadError> {
    let Ok(lookup_count) = self.lookup_count();
    let Ok(()) = lookup_indices.remove_range(lookup_count..=u16::MAX);
    let Ok(value_8) = lookup_indices.is_empty();

    match value_8 {
      console_core_integer_sets::Emptiness::Empty => {
        return Ok(());
      }
      console_core_integer_sets::Emptiness::NonEmpty => {}
    }

    let lookup_list = LayoutLookupList::Gpos(self);
    let Ok(mut c) = LookupClosureCtx::new(glyph_set, &lookup_list);

    let Ok(lookups) = self.lookups();
    let Ok(value_23) = lookup_indices.iter();

    for idx in value_23 {
      let lookup = match lookups.get({
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(idx);
        migrated_value
      }) {
        Err(ReadError::NullOffset) => {
          let Ok(()) = c.set_lookup_inactive(idx);
          continue;
        }
        Ok(value) => Ok(value),
        Err(unreadable_layout_lookup) => Err(unreadable_layout_lookup),
      }?;
      lookup.closure_lookups(&mut c, idx)?;
    }

    let Ok(visited_lookups) = c.visited_lookups();
    let Ok(()) = lookup_indices.union(visited_lookups);
    let Ok(inactive_lookups) = c.inactive_lookups();
    let Ok(()) = lookup_indices.subtract(inactive_lookups);
    Ok(())
  }
}

impl LookupClosure for PositionLookup<'_> {
  fn closure_lookups(
    &self,
    c: &mut LookupClosureCtx,
    lookup_index: u16,
  ) -> Result<(), ReadError> {
    match c.visit_lookup(lookup_index) {
      Ok(crate::tables::layout::VisitDecision::Skip) => {
        return Ok(());
      }
      Ok(crate::tables::layout::VisitDecision::Visit) => {}
    }

    let Ok(glyphs) = c.glyphs();
    let overlap = self.intersects(glyphs).map(Overlap::from)?;

    match overlap {
      Overlap::Disjoint => {
        let Ok(()) = c.set_lookup_inactive(lookup_index);
        return Ok(());
      }
      Overlap::Intersecting => {}
    }

    let subtables = self.subtables()?;

    subtables.closure_lookups(c, lookup_index)
  }
}

impl LookupClosure for PositionSubtables<'_> {
  fn closure_lookups(&self, c: &mut LookupClosureCtx, arg: u16) -> Result<(), ReadError> {
    match self {
      PositionSubtables::Contextual(subtables) => subtables.closure_lookups(c, arg),
      PositionSubtables::ChainContextual(subtables) => subtables.closure_lookups(c, arg),
      PositionSubtables::Single(_)
      | PositionSubtables::Pair(_)
      | PositionSubtables::Cursive(_)
      | PositionSubtables::MarkToBase(_)
      | PositionSubtables::MarkToLig(_)
      | PositionSubtables::MarkToMark(_)
      | PositionSubtables::EmptyExtension => Ok(()),
    }
  }
}

impl Intersect for PositionLookup<'_> {
  fn intersects(&self, glyph_set: &IntSet<GlyphId>) -> Result<bool, ReadError> {
    match self {
      PositionLookup::Single(inner) => {
        let Ok(subtables) = inner.subtables();

        subtables.intersects(glyph_set)
      }
      PositionLookup::Pair(inner) => {
        let Ok(subtables) = inner.subtables();

        subtables.intersects(glyph_set)
      }
      PositionLookup::Cursive(inner) => {
        let Ok(subtables) = inner.subtables();

        subtables.intersects(glyph_set)
      }
      PositionLookup::MarkToBase(inner) => {
        let Ok(subtables) = inner.subtables();

        subtables.intersects(glyph_set)
      }
      PositionLookup::MarkToLig(inner) => {
        let Ok(subtables) = inner.subtables();

        subtables.intersects(glyph_set)
      }
      PositionLookup::MarkToMark(inner) => {
        let Ok(subtables) = inner.subtables();

        subtables.intersects(glyph_set)
      }
      PositionLookup::Contextual(inner) => {
        let Ok(subtables) = inner.subtables();

        subtables.intersects(glyph_set)
      }
      PositionLookup::ChainContextual(inner) => {
        let Ok(subtables) = inner.subtables();

        subtables.intersects(glyph_set)
      }
      PositionLookup::Extension(inner) => {
        let Ok(subtables) = inner.subtables();

        subtables.intersects(glyph_set)
      }
    }
  }
}

impl Intersect for ExtensionSubtable<'_> {
  fn intersects(&self, glyph_set: &IntSet<GlyphId>) -> Result<bool, ReadError> {
    match self {
      ExtensionSubtable::Single(inner) => inner.intersects(glyph_set),
      ExtensionSubtable::Pair(inner) => inner.intersects(glyph_set),
      ExtensionSubtable::Cursive(inner) => inner.intersects(glyph_set),
      ExtensionSubtable::MarkToBase(inner) => inner.intersects(glyph_set),
      ExtensionSubtable::MarkToLig(inner) => inner.intersects(glyph_set),
      ExtensionSubtable::MarkToMark(inner) => inner.intersects(glyph_set),
      ExtensionSubtable::Contextual(inner) => inner.intersects(glyph_set),
      ExtensionSubtable::ChainContextual(inner) => inner.intersects(glyph_set),
    }
  }
}

impl<'a, T> Intersect for ExtensionPosFormat1<'a, T>
where
  T: Intersect + FontRead<'a>,
{
  fn intersects(&self, glyph_set: &IntSet<GlyphId>) -> Result<bool, ReadError> {
    let Ok(extension_offset) = self.extension_offset();
    let Ok(extension_nullness) = extension_offset.nullness();

    match extension_nullness {
      console_core_font_types::Nullness::Null => {
        return Ok(false);
      }
      console_core_font_types::Nullness::NonNull => {}
    }

    let extension = self.extension()?;

    extension.intersects(glyph_set)
  }
}

impl Intersect for SinglePos<'_> {
  fn intersects(&self, glyph_set: &IntSet<GlyphId>) -> Result<bool, ReadError> {
    match self {
      Self::Format1(item) => item.intersects(glyph_set),
      Self::Format2(item) => item.intersects(glyph_set),
    }
  }
}

impl Intersect for SinglePosFormat1<'_> {
  fn intersects(&self, glyph_set: &IntSet<GlyphId>) -> Result<bool, ReadError> {
    let Ok(coverage_offset) = self.coverage_offset();
    let Ok(coverage_nullness) = coverage_offset.nullness();

    match coverage_nullness {
      console_core_font_types::Nullness::Null => {
        return Ok(false);
      }
      console_core_font_types::Nullness::NonNull => {}
    }

    let coverage = self.coverage()?;

    Ok(coverage.intersects(glyph_set))
  }
}

impl Intersect for SinglePosFormat2<'_> {
  fn intersects(&self, glyph_set: &IntSet<GlyphId>) -> Result<bool, ReadError> {
    let Ok(coverage_offset) = self.coverage_offset();
    let Ok(coverage_nullness) = coverage_offset.nullness();

    match coverage_nullness {
      console_core_font_types::Nullness::Null => {
        return Ok(false);
      }
      console_core_font_types::Nullness::NonNull => {}
    }

    let coverage = self.coverage()?;

    Ok(coverage.intersects(glyph_set))
  }
}

impl Intersect for PairPos<'_> {
  fn intersects(&self, glyph_set: &IntSet<GlyphId>) -> Result<bool, ReadError> {
    match self {
      Self::Format1(item) => item.intersects(glyph_set),
      Self::Format2(item) => item.intersects(glyph_set),
    }
  }
}

impl Intersect for PairPosFormat1<'_> {
  fn intersects(&self, glyph_set: &IntSet<GlyphId>) -> Result<bool, ReadError> {
    let Ok(coverage_offset) = self.coverage_offset();
    let Ok(coverage_nullness) = coverage_offset.nullness();

    match coverage_nullness {
      console_core_font_types::Nullness::Null => {
        return Ok(false);
      }
      console_core_font_types::Nullness::NonNull => {}
    }

    let coverage = self.coverage()?;
    let Ok(pair_sets) = self.pair_sets();

    let Ok(num_pair_sets) = self.pair_set_count();
    let num_bits = ::core::primitive::u32::wrapping_sub(16, num_pair_sets.leading_zeros());
    let Ok(value_13) = glyph_set.len();

    match ::core::cmp::Ord::cmp(
      &::core::convert::identity({
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(num_pair_sets);
        migrated_value
      }),
      &::core::convert::identity(::core::primitive::u64::wrapping_mul(value_13, {
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(num_bits);
        migrated_value
      })),
    ) {
      ::core::cmp::Ordering::Greater => {
        let Ok(value_34) = glyph_set.iter();

        for g in value_34 {
          let i = match coverage.get(g) {
            Ok(Some(i)) => i,
            Ok(None) => {
              continue;
            }
          };
          let pair_set = match pair_sets.get({
            let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(i);
            migrated_value
          }) {
            Err(ReadError::NullOffset) => continue,
            Ok(value) => Ok(value),
            Err(unreadable_layout_record) => Err(unreadable_layout_record),
          }?;

          let overlap = pair_set.intersects(glyph_set).map(Overlap::from)?;

          match overlap {
            Overlap::Intersecting => {
              return Ok(true);
            }
            Overlap::Disjoint => {}
          }
        }
      }
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal => {
        let Ok(value_35) = pair_sets.iter_as_nullable();

        let Ok(parsed_iter) = coverage.iter();

        for (g, pair_set) in parsed_iter.zip(value_35) {
          let Ok(value_14) = glyph_set.contains(GlyphId::from(g));

          match value_14 {
            console_core_integer_sets::Presence::Absent => {
              continue;
            }
            console_core_integer_sets::Presence::Present => {}
          }

          let maybe_pair_set = pair_set?;
          let pair_set_3 = match maybe_pair_set {
            Some(pair_set_2) => pair_set_2,
            None => {
              continue;
            }
          };

          let overlap = pair_set_3.intersects(glyph_set).map(Overlap::from)?;

          match overlap {
            Overlap::Intersecting => {
              return Ok(true);
            }
            Overlap::Disjoint => {}
          }
        }
      }
    }

    Ok(false)
  }
}

impl Intersect for PairSet<'_> {
  fn intersects(&self, glyph_set: &IntSet<GlyphId>) -> Result<bool, ReadError> {
    let Ok(pair_value_records) = self.pair_value_records();
    let Ok(value_36) = pair_value_records.iter();

    for record in value_36 {
      let pair_record = record?;
      let Ok(second_glyph) = pair_record.second_glyph();
      let Ok(value_15) = glyph_set.contains(GlyphId::from(second_glyph));

      match Equality::from(value_15 == console_core_integer_sets::Presence::Present) {
        Equality::Equal => {
          return Ok(true);
        }
        Equality::Unequal => {}
      }
    }

    Ok(false)
  }
}

impl Intersect for PairPosFormat2<'_> {
  fn intersects(&self, glyph_set: &IntSet<GlyphId>) -> Result<bool, ReadError> {
    let Ok(coverage_offset) = self.coverage_offset();
    let Ok(class_def1_offset) = self.class_def1_offset();
    let Ok(class_def2_offset) = self.class_def2_offset();

    match required_offsets(&[coverage_offset, class_def1_offset, class_def2_offset]) {
      Ok(crate::Presence::Present) => {}
      Ok(crate::Presence::Absent) => return Ok(false),
    }

    let coverage = self.coverage()?;

    match Overlap::from(coverage.intersects(glyph_set)) {
      Overlap::Disjoint => return Ok(false),
      Overlap::Intersecting => {}
    }

    let class_def2 = self.class_def2()?;
    class_def2.intersects(glyph_set)
  }
}

impl Intersect for CursivePosFormat1<'_> {
  fn intersects(&self, glyph_set: &IntSet<GlyphId>) -> Result<bool, ReadError> {
    let Ok(coverage_offset) = self.coverage_offset();
    let Ok(coverage_nullness) = coverage_offset.nullness();

    match coverage_nullness {
      console_core_font_types::Nullness::Null => {
        return Ok(false);
      }
      console_core_font_types::Nullness::NonNull => {}
    }

    let coverage = self.coverage()?;

    Ok(coverage.intersects(glyph_set))
  }
}

impl Intersect for MarkBasePosFormat1<'_> {
  fn intersects(&self, glyph_set: &IntSet<GlyphId>) -> Result<bool, ReadError> {
    let Ok(mark_coverage_offset) = self.mark_coverage_offset();
    let Ok(base_coverage_offset) = self.base_coverage_offset();

    match required_offsets(&[mark_coverage_offset, base_coverage_offset]) {
      Ok(crate::Presence::Present) => {}
      Ok(crate::Presence::Absent) => return Ok(false),
    }

    let mark_coverage = self.mark_coverage()?;

    match Overlap::from(mark_coverage.intersects(glyph_set)) {
      Overlap::Disjoint => return Ok(false),
      Overlap::Intersecting => {}
    }

    let base_coverage = self.base_coverage()?;
    Ok(base_coverage.intersects(glyph_set))
  }
}

impl Intersect for MarkLigPosFormat1<'_> {
  fn intersects(&self, glyph_set: &IntSet<GlyphId>) -> Result<bool, ReadError> {
    let Ok(mark_coverage_offset) = self.mark_coverage_offset();
    let Ok(ligature_coverage_offset) = self.ligature_coverage_offset();

    match required_offsets(&[mark_coverage_offset, ligature_coverage_offset]) {
      Ok(crate::Presence::Present) => {}
      Ok(crate::Presence::Absent) => return Ok(false),
    }

    let mark_coverage = self.mark_coverage()?;

    match Overlap::from(mark_coverage.intersects(glyph_set)) {
      Overlap::Disjoint => return Ok(false),
      Overlap::Intersecting => {}
    }

    let ligature_coverage = self.ligature_coverage()?;
    Ok(ligature_coverage.intersects(glyph_set))
  }
}

impl Intersect for MarkMarkPosFormat1<'_> {
  fn intersects(&self, glyph_set: &IntSet<GlyphId>) -> Result<bool, ReadError> {
    let Ok(mark1_coverage_offset) = self.mark1_coverage_offset();
    let Ok(mark2_coverage_offset) = self.mark2_coverage_offset();

    match required_offsets(&[mark1_coverage_offset, mark2_coverage_offset]) {
      Ok(crate::Presence::Present) => {}
      Ok(crate::Presence::Absent) => return Ok(false),
    }

    let mark1_coverage = self.mark1_coverage()?;

    match Overlap::from(mark1_coverage.intersects(glyph_set)) {
      Overlap::Disjoint => return Ok(false),
      Overlap::Intersecting => {}
    }

    let mark2_coverage = self.mark2_coverage()?;
    Ok(mark2_coverage.intersects(glyph_set))
  }
}
