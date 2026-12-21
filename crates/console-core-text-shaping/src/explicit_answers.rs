//! Named outcomes at the crate's interfaces.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `is_above_base_mark`."]
pub enum AboveBaseMarkClass {
  #[doc = "Above base mark."]
  AboveBaseMark,
  #[doc = "Other."]
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `accept`."]
pub enum Acceptance {
  #[doc = "Accepted."]
  Accepted,
  #[doc = "Rejected."]
  Rejected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `is_actionable`."]
pub enum ActionReadiness {
  #[doc = "Ready."]
  Ready,
  #[doc = "Blocked."]
  Blocked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `is_action_initiable`."]
pub enum ActionStart {
  #[doc = "Possible."]
  Possible,
  #[doc = "Blocked."]
  Blocked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `apply_backward`, `apply_forward`, `arabic_fallback_shape`."]
pub enum Application {
  #[doc = "Applied."]
  Applied,
  #[doc = "Skipped."]
  Skipped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `is_gdef_blocklisted`, `is_morx_blocklisted`."]
pub enum BlockList {
  #[doc = "Blocked."]
  Blocked,
  #[doc = "Permitted."]
  Permitted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `is_unsafe_to_break`, `unsafe_to_break`."]
pub enum BreakSafety {
  #[doc = "Unsafe."]
  Unsafe,
  #[doc = "Safe."]
  Safe,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `cache_enter`."]
pub enum CacheEntry {
  #[doc = "Entered."]
  Entered,
  #[doc = "Bypassed."]
  Bypassed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `_is_characters`."]
pub enum ClusterUnit {
  #[doc = "Characters."]
  Characters,
  #[doc = "Other."]
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `is_zero_width_char`."]
pub enum CodepointKind {
  #[doc = "Zero width."]
  ZeroWidth,
  #[doc = "Other."]
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `is_combining_l`."]
pub enum CombiningLClass {
  #[doc = "Combining l."]
  CombiningL,
  #[doc = "Other."]
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `compare_combining_class`."]
pub enum CombiningOrder {
  #[doc = "Precedes."]
  Precedes,
  #[doc = "Does not precede."]
  DoesNotPrecede,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `is_combining_t`."]
pub enum CombiningTClass {
  #[doc = "Combining t."]
  CombiningT,
  #[doc = "Other."]
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `is_combining_v`."]
pub enum CombiningVClass {
  #[doc = "Combining v."]
  CombiningV,
  #[doc = "Other."]
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `is_unsafe_to_concat`, `unsafe_to_concat`."]
pub enum ConcatSafety {
  #[doc = "Unsafe."]
  Unsafe,
  #[doc = "Safe."]
  Safe,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `is_consonant`."]
pub enum ConsonantClass {
  #[doc = "Consonant."]
  Consonant,
  #[doc = "Other."]
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `is_continuation`."]
pub enum ContinuationClass {
  #[doc = "Continuation."]
  Continuation,
  #[doc = "Other."]
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `covered`."]
pub enum Coverage {
  #[doc = "Covered."]
  Covered,
  #[doc = "Uncovered."]
  Uncovered,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `at_end`."]
pub enum CursorEnd {
  #[doc = "End."]
  End,
  #[doc = "Before end."]
  BeforeEnd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `is_default_ignorable`."]
pub enum DefaultHandling {
  #[doc = "Ignorable."]
  Ignorable,
  #[doc = "Retained."]
  Retained,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `is_empty`."]
pub enum Emptiness {
  #[doc = "Empty."]
  Empty,
  #[doc = "Non empty."]
  NonEmpty,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `is_extension_lookup_type`."]
pub enum ExtensionLookupTypeClass {
  #[doc = "Extension lookup type."]
  ExtensionLookupType,
  #[doc = "Other."]
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `features_equivalent`."]
pub enum FeatureComparison {
  #[doc = "Equivalent."]
  Equivalent,
  #[doc = "Different."]
  Different,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `feature_is_syriac`."]
pub enum FeatureScript {
  #[doc = "Syriac."]
  Syriac,
  #[doc = "Other."]
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `is_forward`, `is_backward`."]
pub enum Flow {
  #[doc = "Forward."]
  Forward,
  #[doc = "Backward."]
  Backward,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `setup_syllables`, `initial_reordering`, `final_reordering`."]
pub enum GlyphChange {
  #[doc = "Modified."]
  Modified,
  #[doc = "Unchanged."]
  Unchanged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `match_always`, `matches`, `match_glyph`."]
pub enum GlyphMatch {
  #[doc = "Matched."]
  Matched,
  #[doc = "Mismatched."]
  Mismatched,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `is_base_glyph`, `is_non_base`."]
pub enum GlyphRole {
  #[doc = "Base."]
  Base,
  #[doc = "Other."]
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `is_deleted_glyph`, `is_aat_deleted`."]
pub enum GlyphStatus {
  #[doc = "Deleted."]
  Deleted,
  #[doc = "Retained."]
  Retained,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `is_graphemes`."]
pub enum GraphemesClass {
  #[doc = "Graphemes."]
  Graphemes,
  #[doc = "Other."]
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `_cluster_group_func`, `_hb_grapheme_group_func`."]
pub enum GroupBoundary {
  #[doc = "Same group."]
  SameGroup,
  #[doc = "Separate."]
  Separate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `is_halant`, `is_halant_use`."]
pub enum HalantClass {
  #[doc = "Halant."]
  Halant,
  #[doc = "Other."]
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `not_ccs_default_ignorable`."]
pub enum Ignorability {
  #[doc = "Retained."]
  Retained,
  #[doc = "Ignorable."]
  Ignorable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `is_joiner`."]
pub enum JoinerClass {
  #[doc = "Joiner."]
  Joiner,
  #[doc = "Other."]
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `is_l`."]
pub enum LClass {
  #[doc = "L."]
  L,
  #[doc = "Other."]
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `is_letter`."]
pub enum LetterClass {
  #[doc = "Letter."]
  Letter,
  #[doc = "Other."]
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `ligated`, `ligated_internal`."]
pub enum Ligation {
  #[doc = "Ligated."]
  Ligated,
  #[doc = "Separate."]
  Separate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `is_ligature`."]
pub enum LigatureClass {
  #[doc = "Ligature."]
  Ligature,
  #[doc = "Other."]
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `ligated_and_didnt_multiply`."]
pub enum LigatureKind {
  #[doc = "Single."]
  Single,
  #[doc = "Other."]
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `is_mark`, `is_mark_glyph`, `is_mark_glyph_gdef`."]
pub enum MarkClass {
  #[doc = "Mark."]
  Mark,
  #[doc = "Other."]
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `contains`, `included`, `is_one_of`."]
pub enum Membership {
  #[doc = "Included."]
  Included,
  #[doc = "Excluded."]
  Excluded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `is_monotone`."]
pub enum MonotoneClass {
  #[doc = "Monotone."]
  Monotone,
  #[doc = "Other."]
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `next`, `prev`."]
pub enum Movement {
  #[doc = "Moved."]
  Moved,
  #[doc = "Stopped."]
  Stopped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `multiplied`."]
pub enum Multiplication {
  #[doc = "Multiplied."]
  Multiplied,
  #[doc = "Unchanged."]
  Unchanged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `is_horizontal`, `is_vertical`."]
pub enum Orientation {
  #[doc = "Horizontal."]
  Horizontal,
  #[doc = "Vertical."]
  Vertical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `intersects`, `buffer_intersects_machine`."]
pub enum Overlap {
  #[doc = "Overlapping."]
  Overlapping,
  #[doc = "Disjoint."]
  Disjoint,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `may_have`."]
pub enum PossibleMember {
  #[doc = "Possible."]
  Possible,
  #[doc = "Excluded."]
  Excluded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `may_intersect`."]
pub enum PossibleOverlap {
  #[doc = "Possible."]
  Possible,
  #[doc = "Disjoint."]
  Disjoint,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `has_map`, `has_variant_map`, `has_hinting`."]
pub enum Presence {
  #[doc = "Present."]
  Present,
  #[doc = "Absent."]
  Absent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `add_range`."]
pub enum RangeAddition {
  #[doc = "Added."]
  Added,
  #[doc = "Skipped."]
  Skipped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `is_reverse`."]
pub enum ReverseLookup {
  #[doc = "Reverse."]
  Reverse,
  #[doc = "Normal."]
  Normal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `is_sara_am`."]
pub enum SaraAmClass {
  #[doc = "Sara am."]
  SaraAm,
  #[doc = "Other."]
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `is_global`."]
pub enum Scope {
  #[doc = "Global."]
  Global,
  #[doc = "Local."]
  Local,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `is_stch`."]
pub enum StchClass {
  #[doc = "Stch."]
  Stch,
  #[doc = "Other."]
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `substituted`."]
pub enum Substitution {
  #[doc = "Substituted."]
  Substituted,
  #[doc = "Original."]
  Original,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `is_t`."]
pub enum TClass {
  #[doc = "T."]
  T,
  #[doc = "Other."]
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `subtag_matches`, `lang_matches`, `strncmp`."]
pub enum TagMatch {
  #[doc = "Matched."]
  Matched,
  #[doc = "Mismatched."]
  Mismatched,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `is_safe_to_insert_tatweel`, `safe_to_insert_tatweel`."]
pub enum TatweelSafety {
  #[doc = "Safe."]
  Safe,
  #[doc = "Unsafe."]
  Unsafe,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `is_unicode_format`."]
pub enum UnicodeFormatClass {
  #[doc = "Unicode format."]
  UnicodeFormat,
  #[doc = "Other."]
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `is_unicode_space`."]
pub enum UnicodeSpaceClass {
  #[doc = "Unicode space."]
  UnicodeSpace,
  #[doc = "Other."]
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `is_variation_selector`."]
pub enum VariationRole {
  #[doc = "Selector."]
  Selector,
  #[doc = "Other."]
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `is_hidden`."]
pub enum Visibility {
  #[doc = "Hidden."]
  Hidden,
  #[doc = "Visible."]
  Visible,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `is_word_category`."]
pub enum WordCategoryClass {
  #[doc = "Word category."]
  WordCategory,
  #[doc = "Other."]
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `is_zwj`."]
pub enum ZwjClass {
  #[doc = "Zwj."]
  Zwj,
  #[doc = "Other."]
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Outcome of `is_zwnj`."]
pub enum ZwnjClass {
  #[doc = "Zwnj."]
  Zwnj,
  #[doc = "Other."]
  Other,
}

impl From<bool> for AboveBaseMarkClass {
  fn from(value: bool) -> Self {
    match value {
      true => Self::AboveBaseMark,
      false => Self::Other,
    }
  }
}

impl From<bool> for Acceptance {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Accepted,
      false => Self::Rejected,
    }
  }
}

impl From<bool> for ActionReadiness {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Ready,
      false => Self::Blocked,
    }
  }
}

impl From<bool> for ActionStart {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Possible,
      false => Self::Blocked,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Alternatives {
  Any,
  None,
}

impl From<bool> for Alternatives {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Any,
      false => Self::None,
    }
  }
}

impl From<bool> for Application {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Applied,
      false => Self::Skipped,
    }
  }
}

impl From<bool> for BlockList {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Blocked,
      false => Self::Permitted,
    }
  }
}

impl From<bool> for BreakSafety {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Unsafe,
      false => Self::Safe,
    }
  }
}

impl From<bool> for CacheEntry {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Entered,
      false => Self::Bypassed,
    }
  }
}

impl From<bool> for ClusterUnit {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Characters,
      false => Self::Other,
    }
  }
}

impl From<bool> for CodepointKind {
  fn from(value: bool) -> Self {
    match value {
      true => Self::ZeroWidth,
      false => Self::Other,
    }
  }
}

impl From<bool> for CombiningLClass {
  fn from(value: bool) -> Self {
    match value {
      true => Self::CombiningL,
      false => Self::Other,
    }
  }
}

impl From<bool> for CombiningOrder {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Precedes,
      false => Self::DoesNotPrecede,
    }
  }
}

impl From<bool> for CombiningTClass {
  fn from(value: bool) -> Self {
    match value {
      true => Self::CombiningT,
      false => Self::Other,
    }
  }
}

impl From<bool> for CombiningVClass {
  fn from(value: bool) -> Self {
    match value {
      true => Self::CombiningV,
      false => Self::Other,
    }
  }
}

impl From<bool> for ConcatSafety {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Unsafe,
      false => Self::Safe,
    }
  }
}

impl From<bool> for ConsonantClass {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Consonant,
      false => Self::Other,
    }
  }
}

impl From<bool> for ContinuationClass {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Continuation,
      false => Self::Other,
    }
  }
}

impl From<bool> for Coverage {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Covered,
      false => Self::Uncovered,
    }
  }
}

impl From<bool> for CursorEnd {
  fn from(value: bool) -> Self {
    match value {
      true => Self::End,
      false => Self::BeforeEnd,
    }
  }
}

impl From<bool> for DefaultHandling {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Ignorable,
      false => Self::Retained,
    }
  }
}

impl From<bool> for Emptiness {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Empty,
      false => Self::NonEmpty,
    }
  }
}

impl From<bool> for ExtensionLookupTypeClass {
  fn from(value: bool) -> Self {
    match value {
      true => Self::ExtensionLookupType,
      false => Self::Other,
    }
  }
}

impl From<bool> for FeatureComparison {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Equivalent,
      false => Self::Different,
    }
  }
}

impl From<bool> for FeatureScript {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Syriac,
      false => Self::Other,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Flag {
  Set,
  Clear,
}

impl From<bool> for Flag {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Set,
      false => Self::Clear,
    }
  }
}

impl From<bool> for Flow {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Forward,
      false => Self::Backward,
    }
  }
}

impl From<bool> for GlyphChange {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Modified,
      false => Self::Unchanged,
    }
  }
}

impl From<bool> for GlyphMatch {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Matched,
      false => Self::Mismatched,
    }
  }
}

impl From<bool> for GlyphRole {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Base,
      false => Self::Other,
    }
  }
}

impl From<bool> for GlyphStatus {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Deleted,
      false => Self::Retained,
    }
  }
}

impl From<bool> for GraphemesClass {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Graphemes,
      false => Self::Other,
    }
  }
}

impl From<bool> for GroupBoundary {
  fn from(value: bool) -> Self {
    match value {
      true => Self::SameGroup,
      false => Self::Separate,
    }
  }
}

impl From<bool> for HalantClass {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Halant,
      false => Self::Other,
    }
  }
}

impl From<bool> for Ignorability {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Retained,
      false => Self::Ignorable,
    }
  }
}

impl From<bool> for JoinerClass {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Joiner,
      false => Self::Other,
    }
  }
}

impl From<bool> for LClass {
  fn from(value: bool) -> Self {
    match value {
      true => Self::L,
      false => Self::Other,
    }
  }
}

impl From<bool> for LetterClass {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Letter,
      false => Self::Other,
    }
  }
}

impl From<bool> for Ligation {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Ligated,
      false => Self::Separate,
    }
  }
}

impl From<bool> for LigatureClass {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Ligature,
      false => Self::Other,
    }
  }
}

impl From<bool> for LigatureKind {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Single,
      false => Self::Other,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LowerBound {
  Below,
  NotBelow,
}

impl From<bool> for LowerBound {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Below,
      false => Self::NotBelow,
    }
  }
}

impl From<bool> for MarkClass {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Mark,
      false => Self::Other,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Maximum {
  Within,
  Outside,
}

impl From<bool> for Maximum {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Within,
      false => Self::Outside,
    }
  }
}

impl From<bool> for Membership {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Included,
      false => Self::Excluded,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Minimum {
  Reached,
  NotReached,
}

impl From<bool> for Minimum {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Reached,
      false => Self::NotReached,
    }
  }
}

impl From<bool> for MonotoneClass {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Monotone,
      false => Self::Other,
    }
  }
}

impl From<bool> for Movement {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Moved,
      false => Self::Stopped,
    }
  }
}

impl From<bool> for Multiplication {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Multiplied,
      false => Self::Unchanged,
    }
  }
}

impl From<bool> for Orientation {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Horizontal,
      false => Self::Vertical,
    }
  }
}

impl From<bool> for Overlap {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Overlapping,
      false => Self::Disjoint,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PatternMatch {
  Matched,
  Mismatched,
}

impl From<bool> for PatternMatch {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Matched,
      false => Self::Mismatched,
    }
  }
}

impl From<bool> for PossibleMember {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Possible,
      false => Self::Excluded,
    }
  }
}

impl From<bool> for PossibleOverlap {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Possible,
      false => Self::Disjoint,
    }
  }
}

impl From<bool> for Presence {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Present,
      false => Self::Absent,
    }
  }
}

impl From<bool> for RangeAddition {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Added,
      false => Self::Skipped,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Requirements {
  Met,
  Unmet,
}

impl From<bool> for Requirements {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Met,
      false => Self::Unmet,
    }
  }
}

impl From<bool> for ReverseLookup {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Reverse,
      false => Self::Normal,
    }
  }
}

impl From<bool> for SaraAmClass {
  fn from(value: bool) -> Self {
    match value {
      true => Self::SaraAm,
      false => Self::Other,
    }
  }
}

impl From<bool> for Scope {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Global,
      false => Self::Local,
    }
  }
}

impl From<bool> for StchClass {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Stch,
      false => Self::Other,
    }
  }
}

impl From<bool> for Substitution {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Substituted,
      false => Self::Original,
    }
  }
}

impl From<bool> for TClass {
  fn from(value: bool) -> Self {
    match value {
      true => Self::T,
      false => Self::Other,
    }
  }
}

impl From<bool> for TagMatch {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Matched,
      false => Self::Mismatched,
    }
  }
}

impl From<bool> for TatweelSafety {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Safe,
      false => Self::Unsafe,
    }
  }
}

impl From<bool> for UnicodeFormatClass {
  fn from(value: bool) -> Self {
    match value {
      true => Self::UnicodeFormat,
      false => Self::Other,
    }
  }
}

impl From<bool> for UnicodeSpaceClass {
  fn from(value: bool) -> Self {
    match value {
      true => Self::UnicodeSpace,
      false => Self::Other,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UpperBound {
  Above,
  NotAbove,
}

impl From<bool> for UpperBound {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Above,
      false => Self::NotAbove,
    }
  }
}

impl From<bool> for VariationRole {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Selector,
      false => Self::Other,
    }
  }
}

impl From<bool> for Visibility {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Hidden,
      false => Self::Visible,
    }
  }
}

impl From<bool> for WordCategoryClass {
  fn from(value: bool) -> Self {
    match value {
      true => Self::WordCategory,
      false => Self::Other,
    }
  }
}

impl From<bool> for ZwjClass {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Zwj,
      false => Self::Other,
    }
  }
}

impl From<bool> for ZwnjClass {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Zwnj,
      false => Self::Other,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CachePolicy {
  UseCache,
  Bypass,
}

impl From<bool> for CachePolicy {
  fn from(enabled: bool) -> Self {
    match enabled {
      true => Self::UseCache,
      false => Self::Bypass,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CacheState {
  Cached,
  Uncached,
}

impl From<bool> for CacheState {
  fn from(enabled: bool) -> Self {
    match enabled {
      true => Self::Cached,
      false => Self::Uncached,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ClusterMerge {
  Merge,
  Preserve,
}

impl From<bool> for ClusterMerge {
  fn from(enabled: bool) -> Self {
    match enabled {
      true => Self::Merge,
      false => Self::Preserve,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ComponentStatus {
  Component,
  Independent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DecompositionPreference {
  Shortest,
  Full,
}

impl From<bool> for DecompositionPreference {
  fn from(enabled: bool) -> Self {
    match enabled {
      true => Self::Shortest,
      false => Self::Full,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GlyphInterval {
  Interior,
  Whole,
}

impl From<bool> for GlyphInterval {
  fn from(enabled: bool) -> Self {
    match enabled {
      true => Self::Interior,
      false => Self::Whole,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GlyphSource {
  Output,
  Input,
}

impl From<bool> for GlyphSource {
  fn from(enabled: bool) -> Self {
    match enabled {
      true => Self::Output,
      false => Self::Input,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IndicSpecification {
  Legacy,
  Modern,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KerningAxis {
  Across,
  Along,
}

impl From<bool> for KerningAxis {
  fn from(enabled: bool) -> Self {
    match enabled {
      true => Self::Across,
      false => Self::Along,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LigatureStatus {
  Ligature,
  Ordinary,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LookupKind {
  Substitution,
  Positioning,
}

impl From<bool> for LookupKind {
  fn from(enabled: bool) -> Self {
    match enabled {
      true => Self::Substitution,
      false => Self::Positioning,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MarkOffsets {
  Adjust,
  Preserve,
}

impl From<bool> for MarkOffsets {
  fn from(enabled: bool) -> Self {
    match enabled {
      true => Self::Adjust,
      false => Self::Preserve,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MatchScope {
  Context,
  Input,
}

impl From<bool> for MatchScope {
  fn from(enabled: bool) -> Self {
    match enabled {
      true => Self::Context,
      false => Self::Input,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SubstitutionContext {
  Empty,
  Surrounding,
}

impl From<bool> for SubstitutionContext {
  fn from(enabled: bool) -> Self {
    match enabled {
      true => Self::Empty,
      false => Self::Surrounding,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum VariationMapping {
  Custom,
  DefaultMapping,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AdvancePermission {
  Allowed,
  Denied,
}

impl From<bool> for AdvancePermission {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Allowed,
      false => Self::Denied,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UpdateMode {
  InPlace,
  Separate,
}

impl From<bool> for UpdateMode {
  fn from(value: bool) -> Self {
    match value {
      true => Self::InPlace,
      false => Self::Separate,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pictograph {
  Extended,
  Other,
}

impl From<bool> for Pictograph {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Extended,
      false => Self::Other,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NullTag {
  Null,
  Named,
}

impl From<bool> for NullTag {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Null,
      false => Self::Named,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HangulTone {
  Tone,
  Other,
}

impl From<bool> for HangulTone {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Tone,
      false => Self::Other,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HangulVowel {
  Vowel,
  Other,
}

impl From<bool> for HangulVowel {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Vowel,
      false => Self::Other,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HangulSyllable {
  Combined,
  Other,
}

impl From<bool> for HangulSyllable {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Combined,
      false => Self::Other,
    }
  }
}
