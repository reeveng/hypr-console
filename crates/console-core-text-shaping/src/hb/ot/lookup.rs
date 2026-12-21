use crate::explicit_answers::{
  CacheEntry, CacheState, ExtensionLookupTypeClass, GlyphMatch, LookupKind, PatternMatch,
  PossibleMember, ReverseLookup,
};
use console_core_computer_concepts::Equality;
use console_core_font_reading::array::FontSlice;

use crate::hb::{
  GlyphInfo, Shaper,
  buffer::VariableAllocation,
  ot_layout::TableIndex,
  ot_layout_gsubgpos::{
    Apply, OT::hb_ot_apply_context_t, SubtableExternalCache, SubtableExternalCacheMode,
    WouldApply, WouldApplyContext,
  },
  set_digest::hb_set_digest_t,
};
use alloc::vec::Vec;
use console_core_font_reading::{
  FontData, FontRead, ReadError,
  tables::{
    gpos::{
      CursivePosFormat1, Gpos, MarkBasePosFormat1, MarkLigPosFormat1, MarkMarkPosFormat1,
      PairPos, PairPosFormat1, PairPosFormat2, SinglePos, SinglePosFormat1, SinglePosFormat2,
    },
    gsub::{
      AlternateSubstFormat1, ExtensionSubstFormat1, Gsub, LigatureSubstFormat1,
      MultipleSubstFormat1, ReverseChainSingleSubstFormat1, SingleSubst, SingleSubstFormat1,
      SingleSubstFormat2,
    },
    layout::{
      ChainedSequenceContext, ChainedSequenceContextFormat1, ChainedSequenceContextFormat2,
      ChainedSequenceContextFormat3, CoverageTable, Lookup, LookupFlag, SequenceContext,
      SequenceContextFormat1, SequenceContextFormat2, SequenceContextFormat3,
    },
  },
};

pub struct LookupData<'a> {
  #[doc = " Offset of the lookup from the base of the layout table."]
  offset: u64,
  #[doc = " True if the lookup comes from GSUB."]
  is_subst: bool,
  #[doc = " Data of the layout table."]
  table_data: FontData<'a>,
}

pub trait LookupHost<'a> {
  fn lookup_count(&self) -> u16;

  fn lookup_data(&self, index: u16) -> Result<LookupData<'a>, ReadError>;
}

impl<'a> LookupHost<'a> for Gsub<'a> {
  fn lookup_count(&self) -> u16 {
    let explicit_value = match self.lookup_list().map(|list| {
      let Ok(lookup_count) = list.lookup_count();

      lookup_count
    }) {
      Ok(value) => value,
      Err(_invalid_lookup) => Default::default(),
    };
    explicit_value
  }

  fn lookup_data(&self, index: u16) -> Result<LookupData<'a>, ReadError> {
    let list = self.lookup_list()?;
    let offset = ({
      let Ok(offset) = ({
        let Ok(lookup_offsets) = list.lookup_offsets();
        let checked_value = lookup_offsets
          .get({
            let Ok(position) = console_core_number_conversion::index({
              let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(index);
              migrated_value
            });
            position
          })
          .ok_or(ReadError::OutOfBounds)?;
        let Ok(value) = checked_value.get();
        value
      })
      .to_u32();
      let Ok(index_2) = console_core_number_conversion::fitted::<_, u64>(offset);
      index_2
    })
    .wrapping_add({
      let Ok(lookup_list_offset) = self.lookup_list_offset();
      let Ok(offset) = lookup_list_offset.to_u32();
      let Ok(index_3) = console_core_number_conversion::fitted::<_, u64>(offset);
      index_3
    });
    Ok(LookupData {
      offset,
      is_subst: true,
      table_data: ({
        let Ok(value) = self.offset_data();
        value
      }),
    })
  }
}

impl<'a> LookupHost<'a> for Gpos<'a> {
  fn lookup_count(&self) -> u16 {
    let explicit_value = match self.lookup_list().map(|list| {
      let Ok(lookup_count) = list.lookup_count();

      lookup_count
    }) {
      Ok(value) => value,
      Err(_invalid_lookup) => Default::default(),
    };
    explicit_value
  }

  fn lookup_data(&self, index: u16) -> Result<LookupData<'a>, ReadError> {
    let list = self.lookup_list()?;
    let offset = ({
      let Ok(offset) = ({
        let Ok(lookup_offsets) = list.lookup_offsets();
        let checked_value = lookup_offsets
          .get({
            let Ok(position) = console_core_number_conversion::index({
              let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(index);
              migrated_value
            });
            position
          })
          .ok_or(ReadError::OutOfBounds)?;
        let Ok(value) = checked_value.get();
        value
      })
      .to_u32();
      let Ok(index_2) = console_core_number_conversion::fitted::<_, u64>(offset);
      index_2
    })
    .wrapping_add({
      let Ok(lookup_list_offset) = self.lookup_list_offset();
      let Ok(offset) = lookup_list_offset.to_u32();
      let Ok(index_3) = console_core_number_conversion::fitted::<_, u64>(offset);
      index_3
    });
    Ok(LookupData {
      offset,
      is_subst: false,
      table_data: ({
        let Ok(value) = self.offset_data();
        value
      }),
    })
  }
}

#[cfg(feature = "std")]
mod cache {
  use super::{LookupHost, LookupInfo};
  use console_core_font_reading::array::FontSlice;
  use std::sync::OnceLock;

  #[derive(Default)]
  pub(crate) struct LookupCache {
    lookups: Vec<OnceLock<Option<Box<LookupInfo>>>>,
  }

  impl LookupCache {
    #[must_use]
    pub fn new<'a>(host: &impl LookupHost<'a>) -> Result<Self, console_core_never::Never> {
      let mut lookups = Vec::new();
      let Ok(lookup_count) = console_core_number_conversion::index({
        let Ok(migrated_value) =
          console_core_number_conversion::wrapped::<_, u64>(host.lookup_count());
        migrated_value
      });
      lookups.resize_with(lookup_count.min(65_535), Default::default);

      Ok(Self { lookups })
    }

    #[must_use]
    pub fn get<'a>(
      &self,
      host: &impl LookupHost<'a>,
      index: u16,
    ) -> Result<Option<&LookupInfo>, console_core_never::Never> {
      let checked_value = match self.lookups.font_record(u64::from(index)) {
        Ok(explicit_value) => explicit_value,
        Err(_out_of_bounds) => return Ok(None),
      };

      Ok(
        checked_value
          .get_or_init(|| {
            match host.lookup_data(index) {
              Ok(value_) => Some(value_),
              Err(_unreadable_font_data) => None,
            }
            .and_then(|data| {
              let Ok(explicit_value) = LookupInfo::new(&data);
              explicit_value
            })
            .map(Box::new)
          })
          .as_ref()
          .map(|v| &**v),
      )
    }
  }
}

#[cfg(not(feature = "std"))]
mod cache {
  use super::{LookupHost, LookupInfo, Vec};

  #[derive(Default)]
  pub(crate) struct LookupCache {
    lookups: Vec<Option<LookupInfo>>,
  }

  impl LookupCache {
    pub fn new<'a>(host: &impl LookupHost<'a>) -> Self {
      let count = host.lookup_count();
      let mut lookups = Vec::with_capacity(count as usize);
      for i in 0..count {
        lookups.push(
          match host.lookup_data(i) {
            Ok(value) => Some(value),
            Err(_invalid_lookup) => None,
          }
          .and_then(|data| LookupInfo::new(&data)),
        );
      }
      Self { lookups }
    }

    pub fn get<'a>(&self, _host: &impl LookupHost<'a>, index: u16) -> Option<&LookupInfo> {
      self.lookups.get(index as usize)?.as_ref()
    }
  }
}

pub(crate) use cache::LookupCache;

#[must_use]
fn is_extension_lookup_type(
  lookup_kind: LookupKind,
  lookup_type: u8,
) -> Result<ExtensionLookupTypeClass, console_core_never::Never> {
  let is_subst = matches!(lookup_kind, LookupKind::Substitution);

  Ok(ExtensionLookupTypeClass::from(
    (is_subst && lookup_type == 7) || (!is_subst && lookup_type == 9),
  ))
}

#[must_use]
fn is_reversed(
  table_data: FontData,
  lookup: &Lookup<()>,
  lookup_offset: u64,
) -> Result<Option<ReverseLookup>, console_core_never::Never> {
  let Ok(lookup_type) = lookup.lookup_type();

  Ok(match lookup_type {
    8 => Some(ReverseLookup::Reverse),

    7 => {
      let offset = lookup_offset.wrapping_add({
        let Ok(offset) = ({
          let Ok(subtable_offsets) = lookup.subtable_offsets();
          let checked_value = match subtable_offsets.first() {
            Some(explicit_value) => explicit_value,
            None => return Ok(None),
          };
          let Ok(value) = checked_value.get();
          value
        })
        .to_u32();
        let Ok(index) = console_core_number_conversion::fitted::<_, u64>(offset);
        index
      });
      let data = {
        let Ok(data) = table_data.split_off(offset);

        match data {
          Some(explicit_value) => explicit_value,
          None => return Ok(None),
        }
      };
      let ext = match match ExtensionSubstFormat1::<()>::read(data) {
        Ok(value_) => Some(value_),
        Err(_unreadable_font_data) => None,
      } {
        Some(explicit_value) => explicit_value,
        None => return Ok(None),
      };

      {
        let Ok(explicit_value) = is_extension_lookup_type(LookupKind::Substitution, {
          let Ok(extension_lookup_type) = ext.extension_lookup_type();
          let Ok(migrated_value) =
            console_core_number_conversion::wrapped::<_, u8>(extension_lookup_type);
          migrated_value
        });

        match explicit_value {
          ExtensionLookupTypeClass::ExtensionLookupType => {
            return Ok(None);
          }
          ExtensionLookupTypeClass::Other => {}
        }
      }

      let Ok(extension_lookup_type) = ext.extension_lookup_type();

      Some(ReverseLookup::from(extension_lookup_type == 8))
    }
    _ => Some(ReverseLookup::Normal),
  })
}

#[derive(Default, Clone, Copy)]
enum LookupOperation {
  #[default]
  Position,
  Substitute(ReverseLookup),
}

#[doc = " Cached information about a lookup."]
#[derive(Default)]
pub struct LookupInfo {
  pub props: u32,
  operation: LookupOperation,
  pub digest: hb_set_digest_t,
  pub subtable_cache_user_idx: Option<u64>,
  pub subtables: Vec<SubtableInfo>,
}

impl LookupInfo {
  #[must_use]
  pub fn new(data: &LookupData) -> Result<Option<Self>, console_core_never::Never> {
    let mut info = Self::default();
    let lookup_data = {
      let Ok(data_2) = data.table_data.split_off(data.offset);

      match data_2 {
        Some(explicit_value) => explicit_value,
        None => return Ok(None),
      }
    };
    let lookup: Lookup<()> = match match Lookup::read(lookup_data) {
      Ok(value_) => Some(value_),
      Err(_unreadable_font_data) => None,
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };
    let Ok(lookup_type) = lookup.lookup_type();
    let Ok(lookup_flag) = lookup.lookup_flag();
    let Ok(lookup_lookup_flag) = lookup.lookup_flag();
    let Ok(bits) = lookup_lookup_flag.to_bits();
    info.props = u32::from(bits);
    let Ok(lookup_flag_bits) = lookup_flag.to_bits();
    let Ok(use_mark_filtering_set_bits) = LookupFlag::USE_MARK_FILTERING_SET.to_bits();

    match Equality::from(lookup_flag_bits & use_mark_filtering_set_bits == 0) {
      Equality::Unequal => {
        info.props |= u32::wrapping_shl(
          {
            let Ok(mark_filtering_set) = lookup.mark_filtering_set();
            let Ok(migrated_value) =
              console_core_number_conversion::wrapped::<_, u32>(match mark_filtering_set {
                Some(option_value) => option_value,
                None => 0,
              });
            migrated_value
          },
          16_u32,
        );
      }
      Equality::Equal => {}
    }

    match crate::explicit_answers::Flag::from(data.is_subst) {
      crate::explicit_answers::Flag::Set => {
        let Ok(direction) = is_reversed(data.table_data, &lookup, data.offset);
        info.operation = LookupOperation::Substitute(match direction {
          Some(found) => found,
          None => ReverseLookup::Normal,
        });
      }
      crate::explicit_answers::Flag::Clear => {}
    }

    let mut subtable_cache_user_cost = 0;
    let Ok(subtable_count) = lookup.sub_table_count();
    let Ok(capacity) = console_core_number_conversion::index(subtable_count);
    info.subtables.reserve(capacity.min(65_535));
    let Ok(subtable_offsets) = lookup.subtable_offsets();

    for (idx, subtable_offset) in subtable_offsets.iter().enumerate() {
      let cache_mode = match crate::explicit_answers::LowerBound::from(idx < 8) {
        crate::explicit_answers::LowerBound::Below => SubtableExternalCacheMode::Full,
        crate::explicit_answers::LowerBound::NotBelow => SubtableExternalCacheMode::Small,
      };
      let subtable_offset_2 = ({
        let Ok(offset) = ({
          let Ok(explicit_value) = { subtable_offset.get() };
          explicit_value
        })
        .to_u32();
        let Ok(index) = console_core_number_conversion::fitted::<_, u64>(offset);
        index
      })
      .wrapping_add(data.offset);

      {
        let Ok(subtable_offset_2_u32) =
          console_core_number_conversion::wrapped::<_, u32>(subtable_offset_2);
        let Ok(lookup_type_u8) = console_core_number_conversion::wrapped::<_, u8>(lookup_type);
        let Ok(explicit_value) = SubtableInfo::new(
          data.table_data,
          subtable_offset_2_u32,
          LookupKind::from(data.is_subst),
          lookup_type_u8,
          cache_mode,
        );

        let (subtable_info, cache_cost) = match explicit_value {
          Some(pair) => pair,
          None => continue,
        };

        let Ok(()) = info.digest.union(&subtable_info.digest);

        match crate::explicit_answers::UpperBound::from(cache_cost > subtable_cache_user_cost) {
          crate::explicit_answers::UpperBound::Above => {
            let Ok(fixed_index) =
              console_core_number_conversion::fixed_index(info.subtables.len());
            info.subtable_cache_user_idx = Some(fixed_index);
            subtable_cache_user_cost = cache_cost;
          }
          crate::explicit_answers::UpperBound::NotAbove => {}
        }

        info.subtables.push(subtable_info);
      }
    }

    info.subtables.shrink_to_fit();

    Ok(Some(info))
  }

  #[must_use]
  pub fn props(&self) -> Result<u32, console_core_never::Never> {
    Ok(self.props)
  }

  #[must_use]
  pub fn is_reverse(&self) -> Result<ReverseLookup, console_core_never::Never> {
    Ok(match self.operation {
      LookupOperation::Position => ReverseLookup::Normal,
      LookupOperation::Substitute(direction) => direction,
    })
  }

  #[must_use]
  pub fn digest(&self) -> Result<&hb_set_digest_t, console_core_never::Never> {
    Ok(&self.digest)
  }
}

impl LookupInfo {
  #[inline]
  pub(crate) fn apply(
    &self,
    ctx: &mut hb_ot_apply_context_t,
    table_data: &[u8],
    cache_policy: crate::explicit_answers::CachePolicy,
  ) -> Result<Option<()>, console_core_never::Never> {
    let use_hot_subtable_cache =
      matches!(cache_policy, crate::explicit_answers::CachePolicy::UseCache);

    let glyph = ({
      let explicit_value = match ctx.buffer.cur(0) {
        Ok(glyph) => glyph,
        Err(limit) => {
          let Ok(()) = ctx.buffer.record_limit(limit);
          return Ok(None);
        }
      };
      explicit_value
    })
    .glyph_id;

    for (subtable_idx, subtable_info) in self.subtables.iter().enumerate() {
      let Ok(may_have) = subtable_info.digest.may_have(glyph);

      match may_have {
        PossibleMember::Excluded => continue,
        PossibleMember::Possible => {}
      }

      let is_cached = use_hot_subtable_cache
        && (self.subtable_cache_user_idx
          == Some({
            let Ok(converted) = console_core_number_conversion::fixed_index(subtable_idx);
            converted
          }));

      match crate::explicit_answers::Presence::from(
        ({
          let Ok(explicit_value) =
            subtable_info.apply(ctx, table_data, CacheState::from(is_cached));
          explicit_value
        })
        .is_some(),
      ) {
        crate::explicit_answers::Presence::Present => {
          return Ok(Some(()));
        }
        crate::explicit_answers::Presence::Absent => {}
      }
    }

    Ok(None)
  }

  pub(crate) fn cache_enter(
    &self,
    ctx: &mut hb_ot_apply_context_t,
  ) -> Result<CacheEntry, console_core_never::Never> {
    Ok(CacheEntry::from({
      let idx = match self.subtable_cache_user_idx {
        Some(idx) => idx,
        None => {
          return Ok(CacheEntry::from(false));
        }
      };
      let subtable_info = match self.subtables.font_record(idx) {
        Ok(subtable_info) => subtable_info,
        Err(_out_of_bounds) => {
          return Ok(CacheEntry::from(false));
        }
      };

      match PatternMatch::from(matches!(
        subtable_info.kind,
        SubtableKind::ContextFormat2 | SubtableKind::ChainedContextFormat2
      )) {
        PatternMatch::Matched => matches!(
          {
            let Ok(explicit_value) = cache_enter(ctx);
            explicit_value
          },
          CacheEntry::Entered
        ),
        PatternMatch::Mismatched => false,
      }
    }))
  }

  pub(crate) fn cache_leave(
    &self,
    ctx: &mut hb_ot_apply_context_t,
  ) -> Result<(), console_core_never::Never> {
    let idx = match self.subtable_cache_user_idx {
      Some(idx) => idx,
      None => return Ok(()),
    };
    let subtable_info = match self.subtables.font_record(idx) {
      Ok(subtable_info) => subtable_info,
      Err(_out_of_bounds) => return Ok(()),
    };

    match PatternMatch::from(matches!(
      subtable_info.kind,
      SubtableKind::ContextFormat2 | SubtableKind::ChainedContextFormat2
    )) {
      PatternMatch::Matched => {
        let Ok(()) = cache_leave(ctx);
      }
      PatternMatch::Mismatched => {}
    }

    Ok(())
  }
}

impl LookupInfo {
  #[must_use]
  pub fn would_apply(
    &self,
    face: &Shaper,
    ctx: &WouldApplyContext,
  ) -> Result<Option<GlyphMatch>, console_core_never::Never> {
    let glyph = *match ctx.glyphs.first() {
      Some(element) => element,
      None => return Ok(None),
    };

    let Ok(may_have) = self.digest.may_have(<u32 as ::core::convert::From<
      ::console_core_font_reading::types::GlyphId,
    >>::from(glyph));

    match may_have {
      PossibleMember::Excluded => {
        return Ok(Some(GlyphMatch::Mismatched));
      }
      PossibleMember::Possible => {}
    }

    let table_index = match self.operation {
      LookupOperation::Substitute(_) => TableIndex::Substitution,
      LookupOperation::Position => TableIndex::Positioning,
    };
    let table_data = {
      let Ok(explicit_value) = face.ot_tables.table_data(table_index);

      match explicit_value {
        Some(explicit_value_2) => explicit_value_2,
        None => return Ok(None),
      }
    };

    for subtable_info in &self.subtables {
      let Ok(subtable_info_may_have) =
        subtable_info.digest.may_have(<u32 as ::core::convert::From<
          ::console_core_font_reading::types::GlyphId,
        >>::from(glyph));

      match subtable_info_may_have {
        PossibleMember::Excluded => continue,
        PossibleMember::Possible => {}
      }

      let Ok(indices_from) = console_core_number_conversion::indices_from(
        ({
          let Ok(migrated_value) =
            console_core_number_conversion::wrapped::<_, u64>(subtable_info.offset);
          migrated_value
        })..,
      );
      let data = match table_data.get(indices_from) {
        Some(data) => data,
        None => continue,
      };
      let Ok(data_2) = FontData::new(data);
      let result = match subtable_info.kind {
        SubtableKind::SingleSubst1 => {
          SingleSubstFormat1::read(data_2).map(|t| t.would_apply(ctx))
        }
        SubtableKind::SingleSubst2 => {
          SingleSubstFormat2::read(data_2).map(|t| t.would_apply(ctx))
        }
        SubtableKind::MultipleSubst1 => {
          MultipleSubstFormat1::read(data_2).map(|t| t.would_apply(ctx))
        }
        SubtableKind::AlternateSubst1 => {
          AlternateSubstFormat1::read(data_2).map(|t| t.would_apply(ctx))
        }
        SubtableKind::LigatureSubst1 => {
          LigatureSubstFormat1::read(data_2).map(|t| t.would_apply(ctx))
        }
        SubtableKind::ReverseChainContext => {
          ReverseChainSingleSubstFormat1::read(data_2).map(|t| t.would_apply(ctx))
        }
        SubtableKind::ContextFormat1 => {
          SequenceContextFormat1::read(data_2).map(|t| t.would_apply(ctx))
        }
        SubtableKind::ContextFormat2 => {
          SequenceContextFormat2::read(data_2).map(|t| t.would_apply(ctx))
        }
        SubtableKind::ContextFormat3 => {
          SequenceContextFormat3::read(data_2).map(|t| t.would_apply(ctx))
        }
        SubtableKind::ChainedContextFormat1 => {
          ChainedSequenceContextFormat1::read(data_2).map(|t| t.would_apply(ctx))
        }
        SubtableKind::ChainedContextFormat2 => {
          ChainedSequenceContextFormat2::read(data_2).map(|t| t.would_apply(ctx))
        }
        SubtableKind::ChainedContextFormat3 => {
          ChainedSequenceContextFormat3::read(data_2).map(|t| t.would_apply(ctx))
        }
        SubtableKind::SinglePos1
        | SubtableKind::SinglePos2
        | SubtableKind::PairPos1
        | SubtableKind::PairPos2
        | SubtableKind::CursivePos1
        | SubtableKind::MarkBasePos1
        | SubtableKind::MarkMarkPos1
        | SubtableKind::MarkLigPos1 => continue,
      };

      match Equality::from(result == Ok(GlyphMatch::Matched)) {
        Equality::Equal => {
          return Ok(Some(GlyphMatch::Matched));
        }
        Equality::Unequal => {}
      }
    }

    Ok(None)
  }
}

#[doc = " Cached information about a subtable."]
pub struct SubtableInfo {
  #[doc = " The fully resolved type of the subtable."]
  pub kind: SubtableKind,
  #[doc = " Byte offset to the subtable from the base of the GSUB or GPOS"]
  #[doc = " table."]
  pub offset: u32,
  pub digest: hb_set_digest_t,
  pub apply_fns: [SubtableApplyFn; 2],
  pub external_cache: SubtableExternalCache,
}

pub type SubtableApplyFn = fn(
  &mut hb_ot_apply_context_t,
  &SubtableExternalCache,
  &[u8],
) -> Result<Option<()>, console_core_never::Never>;

impl SubtableInfo {
  #[inline]
  pub(crate) fn apply(
    &self,
    ctx: &mut hb_ot_apply_context_t,
    table_data: &[u8],
    cache_state: CacheState,
  ) -> Result<Option<()>, console_core_never::Never> {
    let Ok(indices_from) = console_core_number_conversion::indices_from(
      ({
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(self.offset);
        migrated_value
      })..,
    );
    let subtable_data = match table_data.get(indices_from) {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };

    let [ordinary, cached] = self.apply_fns;
    let apply = match cache_state {
      CacheState::Cached => cached,
      CacheState::Uncached => ordinary,
    };
    apply(ctx, &self.external_cache, subtable_data)
  }
}

#[cfg_attr(
  dylint_lib = "explicit080_macro_budget",
  expect(
    explicit080_macro_budget,
    reason = "Each of 20 OpenType formats needs two named function pointers for ordinary and cached dispatch"
  )
)]
macro_rules! apply_fns {
  ($apply:ident, $apply_cached:ident, $ty:ident) => {
    fn $apply(
      ctx: &mut hb_ot_apply_context_t,
      external_cache: &SubtableExternalCache,
      table_data: &[u8],
    ) -> Result<Option<()>, console_core_never::Never> {
      let Ok(data) = FontData::new(table_data);
      let table = match $ty::read(data) {
        Ok(value) => value,
        Err(_malformed_subtable) => return Ok(None),
      };
      table.apply_with_external_cache(ctx, external_cache)
    }

    fn $apply_cached(
      ctx: &mut hb_ot_apply_context_t,
      external_cache: &SubtableExternalCache,
      table_data: &[u8],
    ) -> Result<Option<()>, console_core_never::Never> {
      let Ok(data) = FontData::new(table_data);
      let table = match $ty::read(data) {
        Ok(value) => value,
        Err(_malformed_subtable) => return Ok(None),
      };
      table.apply_cached(ctx, external_cache)
    }
  };
}

apply_fns!(single_subst1, single_subst1_cached, SingleSubstFormat1);
apply_fns!(single_subst2, single_subst2_cached, SingleSubstFormat2);
apply_fns!(
  multiple_subst1,
  multiple_subst1_cached,
  MultipleSubstFormat1
);
apply_fns!(
  alternate_subst1,
  alternate_subst1_cached,
  AlternateSubstFormat1
);
apply_fns!(
  ligature_subst1,
  ligature_subst1_cached,
  LigatureSubstFormat1
);
apply_fns!(single_pos1, single_pos1_cached, SinglePosFormat1);
apply_fns!(single_pos2, single_pos2_cached, SinglePosFormat2);
apply_fns!(pair_pos1, pair_pos1_cached, PairPosFormat1);
apply_fns!(pair_pos2, pair_pos2_cached, PairPosFormat2);
apply_fns!(cursive_pos1, cursive_pos1_cached, CursivePosFormat1);
apply_fns!(mark_base_pos1, mark_base_pos1_cached, MarkBasePosFormat1);
apply_fns!(mark_mark_pos1, mark_mark_pos1_cached, MarkMarkPosFormat1);
apply_fns!(mark_lig_pos1, mark_lig_pos1_cached, MarkLigPosFormat1);
apply_fns!(context1, context1_cached, SequenceContextFormat1);
apply_fns!(context2, context2_cached, SequenceContextFormat2);
apply_fns!(context3, context3_cached, SequenceContextFormat3);
apply_fns!(
  chained_context1,
  chained_context1_cached,
  ChainedSequenceContextFormat1
);
apply_fns!(
  chained_context2,
  chained_context2_cached,
  ChainedSequenceContextFormat2
);
apply_fns!(
  chained_context3,
  chained_context3_cached,
  ChainedSequenceContextFormat3
);
apply_fns!(
  rev_chain_single_subst1,
  rev_chain_single_subst1_cached,
  ReverseChainSingleSubstFormat1
);

#[doc = " All possible subtables in a lookup."]
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum SubtableKind {
  SingleSubst1,
  SingleSubst2,
  MultipleSubst1,
  AlternateSubst1,
  LigatureSubst1,
  SinglePos1,
  SinglePos2,
  PairPos1,
  PairPos2,
  CursivePos1,
  MarkBasePos1,
  MarkMarkPos1,
  MarkLigPos1,
  ContextFormat1,
  ContextFormat2,
  ContextFormat3,
  ChainedContextFormat1,
  ChainedContextFormat2,
  ChainedContextFormat3,
  ReverseChainContext,
}

impl SubtableInfo {
  #[must_use]
  fn new(
    table_data: FontData,
    subtable_offset: u32,
    lookup_kind: LookupKind,
    lookup_type: u8,
    cache_mode: SubtableExternalCacheMode,
  ) -> Result<Option<(Self, u32)>, console_core_never::Never> {
    let is_subst = matches!(lookup_kind, LookupKind::Substitution);

    let Ok(initial) = table_data.split_off(u64::from(subtable_offset));
    let initial_data = match initial {
      Some(bytes) => bytes,
      None => return Ok(None),
    };
    let (data, subtable_offset_2, lookup_type_2) = match (is_subst, lookup_type) {
      (true, 7) | (false, 9) => {
        let ext = match ExtensionSubstFormat1::<'_, ()>::read(initial_data) {
          Ok(header) => header,
          Err(_invalid_header) => return Ok(None),
        };
        let Ok(extension_type) = ext.extension_lookup_type();
        let kind = match u8::try_from(extension_type) {
          Ok(kind) => kind,
          Err(_unsupported_extension) => return Ok(None),
        };
        let Ok(class) = is_extension_lookup_type(lookup_kind, kind);

        match class {
          ExtensionLookupTypeClass::ExtensionLookupType => {
            return Ok(None);
          }
          ExtensionLookupTypeClass::Other => {}
        }

        let Ok(extension) = ext.extension_offset();
        let Ok(relative) = extension.to_u32();
        let start = match subtable_offset.checked_add(relative) {
          Some(start) => start,
          None => return Ok(None),
        };
        let Ok(bytes) = table_data.split_off(u64::from(start));

        match bytes {
          Some(target) => (target, start, kind),
          None => return Ok(None),
        }
      }
      _ => (initial_data, subtable_offset, lookup_type),
    };
    let maybe_external_cache = |s: &dyn Apply| {
      let Ok(explicit_value) = s.external_cache_create(cache_mode);
      explicit_value
    };
    let (kind, (external_cache, cache_cost, coverage), apply_fns): (
      SubtableKind,
      (SubtableExternalCache, u32, CoverageTable),
      [SubtableApplyFn; 2],
    ) = match (is_subst, lookup_type_2) {
      (true, 1) => match match match SingleSubst::read(data) {
        Ok(value_) => Some(value_),
        Err(_unreadable_font_data) => None,
      } {
        Some(explicit_value) => explicit_value,
        None => return Ok(None),
      } {
        SingleSubst::Format1(s) => (
          SubtableKind::SingleSubst1,
          (
            maybe_external_cache(&s),
            ({
              let Ok(explicit_value) = s.cache_cost();
              explicit_value
            }),
            (match match s.coverage() {
              Ok(value_) => Some(value_),
              Err(_unreadable_font_data) => None,
            } {
              Some(explicit_value) => explicit_value,
              None => return Ok(None),
            }),
          ),
          [single_subst1, single_subst1_cached],
        ),
        SingleSubst::Format2(s) => (
          SubtableKind::SingleSubst2,
          (
            maybe_external_cache(&s),
            ({
              let Ok(explicit_value) = s.cache_cost();
              explicit_value
            }),
            (match match s.coverage() {
              Ok(value_) => Some(value_),
              Err(_unreadable_font_data) => None,
            } {
              Some(explicit_value) => explicit_value,
              None => return Ok(None),
            }),
          ),
          [single_subst2, single_subst2_cached],
        ),
      },
      (false, 1) => match match match SinglePos::read(data) {
        Ok(value_) => Some(value_),
        Err(_unreadable_font_data) => None,
      } {
        Some(explicit_value) => explicit_value,
        None => return Ok(None),
      } {
        SinglePos::Format1(s) => (
          SubtableKind::SinglePos1,
          (
            maybe_external_cache(&s),
            ({
              let Ok(explicit_value) = s.cache_cost();
              explicit_value
            }),
            (match match s.coverage() {
              Ok(value_) => Some(value_),
              Err(_unreadable_font_data) => None,
            } {
              Some(explicit_value) => explicit_value,
              None => return Ok(None),
            }),
          ),
          [single_pos1, single_pos1_cached],
        ),
        SinglePos::Format2(s) => (
          SubtableKind::SinglePos2,
          (
            maybe_external_cache(&s),
            ({
              let Ok(explicit_value) = s.cache_cost();
              explicit_value
            }),
            (match match s.coverage() {
              Ok(value_) => Some(value_),
              Err(_unreadable_font_data) => None,
            } {
              Some(explicit_value) => explicit_value,
              None => return Ok(None),
            }),
          ),
          [single_pos2, single_pos2_cached],
        ),
      },
      (true, 2) => (
        SubtableKind::MultipleSubst1,
        (match match MultipleSubstFormat1::read(data) {
          Ok(value_) => Some(value_),
          Err(_unreadable_font_data) => None,
        }
        .and_then(|t| {
          let cache = maybe_external_cache(&t);
          let Ok(cost) = t.cache_cost();
          let coverage = match t.coverage() {
            Ok(value) => value,
            Err(_invalid_coverage) => return None,
          };
          Some((cache, cost, coverage))
        }) {
          Some(explicit_value) => explicit_value,
          None => return Ok(None),
        }),
        [multiple_subst1, multiple_subst1_cached],
      ),
      (false, 2) => match match match PairPos::read(data) {
        Ok(value_) => Some(value_),
        Err(_unreadable_font_data) => None,
      } {
        Some(explicit_value) => explicit_value,
        None => return Ok(None),
      } {
        PairPos::Format1(s) => (
          SubtableKind::PairPos1,
          (
            maybe_external_cache(&s),
            ({
              let Ok(explicit_value) = s.cache_cost();
              explicit_value
            }),
            (match match s.coverage() {
              Ok(value_) => Some(value_),
              Err(_unreadable_font_data) => None,
            } {
              Some(explicit_value) => explicit_value,
              None => return Ok(None),
            }),
          ),
          [pair_pos1, pair_pos1_cached],
        ),
        PairPos::Format2(s) => (
          SubtableKind::PairPos2,
          (
            maybe_external_cache(&s),
            ({
              let Ok(explicit_value) = s.cache_cost();
              explicit_value
            }),
            (match match s.coverage() {
              Ok(value_) => Some(value_),
              Err(_unreadable_font_data) => None,
            } {
              Some(explicit_value) => explicit_value,
              None => return Ok(None),
            }),
          ),
          [pair_pos2, pair_pos2_cached],
        ),
      },
      (true, 3) => (
        SubtableKind::AlternateSubst1,
        (match match AlternateSubstFormat1::read(data) {
          Ok(value_) => Some(value_),
          Err(_unreadable_font_data) => None,
        }
        .and_then(|t| {
          let cache = maybe_external_cache(&t);
          let Ok(cost) = t.cache_cost();
          let coverage = match t.coverage() {
            Ok(value) => value,
            Err(_invalid_coverage) => return None,
          };
          Some((cache, cost, coverage))
        }) {
          Some(explicit_value) => explicit_value,
          None => return Ok(None),
        }),
        [alternate_subst1, alternate_subst1_cached],
      ),
      (false, 3) => (
        SubtableKind::CursivePos1,
        (match match CursivePosFormat1::read(data) {
          Ok(value_) => Some(value_),
          Err(_unreadable_font_data) => None,
        }
        .and_then(|t| {
          let cache = maybe_external_cache(&t);
          let Ok(cost) = t.cache_cost();
          let coverage = match t.coverage() {
            Ok(value) => value,
            Err(_invalid_coverage) => return None,
          };
          Some((cache, cost, coverage))
        }) {
          Some(explicit_value) => explicit_value,
          None => return Ok(None),
        }),
        [cursive_pos1, cursive_pos1_cached],
      ),
      (true, 4) => (
        SubtableKind::LigatureSubst1,
        (match match LigatureSubstFormat1::read(data) {
          Ok(value_) => Some(value_),
          Err(_unreadable_font_data) => None,
        }
        .and_then(|t| {
          let cache = maybe_external_cache(&t);
          let Ok(cost) = t.cache_cost();
          let coverage = match t.coverage() {
            Ok(value) => value,
            Err(_invalid_coverage) => return None,
          };
          Some((cache, cost, coverage))
        }) {
          Some(explicit_value) => explicit_value,
          None => return Ok(None),
        }),
        [ligature_subst1, ligature_subst1_cached],
      ),
      (false, 4) => (
        SubtableKind::MarkBasePos1,
        (match match MarkBasePosFormat1::read(data) {
          Ok(value_) => Some(value_),
          Err(_unreadable_font_data) => None,
        }
        .and_then(|t| {
          let cache = maybe_external_cache(&t);
          let Ok(cost) = t.cache_cost();
          let coverage = match t.mark_coverage() {
            Ok(value) => value,
            Err(_invalid_coverage) => return None,
          };
          Some((cache, cost, coverage))
        }) {
          Some(explicit_value) => explicit_value,
          None => return Ok(None),
        }),
        [mark_base_pos1, mark_base_pos1_cached],
      ),
      (true, 5) | (false, 7) => match match match SequenceContext::read(data) {
        Ok(value_) => Some(value_),
        Err(_unreadable_font_data) => None,
      } {
        Some(explicit_value) => explicit_value,
        None => return Ok(None),
      } {
        SequenceContext::Format1(s) => (
          SubtableKind::ContextFormat1,
          (
            maybe_external_cache(&s),
            ({
              let Ok(explicit_value) = s.cache_cost();
              explicit_value
            }),
            (match match s.coverage() {
              Ok(value_) => Some(value_),
              Err(_unreadable_font_data) => None,
            } {
              Some(explicit_value) => explicit_value,
              None => return Ok(None),
            }),
          ),
          [context1, context1_cached],
        ),
        SequenceContext::Format2(s) => (
          SubtableKind::ContextFormat2,
          (
            maybe_external_cache(&s),
            ({
              let Ok(explicit_value) = s.cache_cost();
              explicit_value
            }),
            (match match s.coverage() {
              Ok(value_) => Some(value_),
              Err(_unreadable_font_data) => None,
            } {
              Some(explicit_value) => explicit_value,
              None => return Ok(None),
            }),
          ),
          [context2, context2_cached],
        ),
        SequenceContext::Format3(s) => (
          SubtableKind::ContextFormat3,
          (
            maybe_external_cache(&s),
            ({
              let Ok(explicit_value) = s.cache_cost();
              explicit_value
            }),
            (match match ({
              let Ok(explicit_value) = s.coverages();
              explicit_value
            })
            .get(0)
            {
              Ok(value_) => Some(value_),
              Err(_unreadable_font_data) => None,
            } {
              Some(explicit_value) => explicit_value,
              None => return Ok(None),
            }),
          ),
          [context3, context3_cached],
        ),
      },
      (false, 5) => (
        SubtableKind::MarkLigPos1,
        (match match MarkLigPosFormat1::read(data) {
          Ok(value_) => Some(value_),
          Err(_unreadable_font_data) => None,
        }
        .and_then(|t| {
          let cache = maybe_external_cache(&t);
          let Ok(cost) = t.cache_cost();
          let coverage = match t.mark_coverage() {
            Ok(value) => value,
            Err(_invalid_coverage) => return None,
          };
          Some((cache, cost, coverage))
        }) {
          Some(explicit_value) => explicit_value,
          None => return Ok(None),
        }),
        [mark_lig_pos1, mark_lig_pos1_cached],
      ),
      (true, 6) | (false, 8) => match match match ChainedSequenceContext::read(data) {
        Ok(value_) => Some(value_),
        Err(_unreadable_font_data) => None,
      } {
        Some(explicit_value) => explicit_value,
        None => return Ok(None),
      } {
        ChainedSequenceContext::Format1(s) => (
          SubtableKind::ChainedContextFormat1,
          (
            maybe_external_cache(&s),
            ({
              let Ok(explicit_value) = s.cache_cost();
              explicit_value
            }),
            (match match s.coverage() {
              Ok(value_) => Some(value_),
              Err(_unreadable_font_data) => None,
            } {
              Some(explicit_value) => explicit_value,
              None => return Ok(None),
            }),
          ),
          [chained_context1, chained_context1_cached],
        ),
        ChainedSequenceContext::Format2(s) => (
          SubtableKind::ChainedContextFormat2,
          (
            maybe_external_cache(&s),
            ({
              let Ok(explicit_value) = s.cache_cost();
              explicit_value
            }),
            (match match s.coverage() {
              Ok(value_) => Some(value_),
              Err(_unreadable_font_data) => None,
            } {
              Some(explicit_value) => explicit_value,
              None => return Ok(None),
            }),
          ),
          [chained_context2, chained_context2_cached],
        ),
        ChainedSequenceContext::Format3(s) => (
          SubtableKind::ChainedContextFormat3,
          (
            maybe_external_cache(&s),
            ({
              let Ok(explicit_value) = s.cache_cost();
              explicit_value
            }),
            (match match ({
              let Ok(explicit_value) = s.input_coverages();
              explicit_value
            })
            .get(0)
            {
              Ok(value_) => Some(value_),
              Err(_unreadable_font_data) => None,
            } {
              Some(explicit_value) => explicit_value,
              None => return Ok(None),
            }),
          ),
          [chained_context3, chained_context3_cached],
        ),
      },
      (false, 6) => (
        SubtableKind::MarkMarkPos1,
        (match match MarkMarkPosFormat1::read(data) {
          Ok(value_) => Some(value_),
          Err(_unreadable_font_data) => None,
        }
        .and_then(|t| {
          let cache = maybe_external_cache(&t);
          let Ok(cost) = t.cache_cost();
          let coverage = match t.mark1_coverage() {
            Ok(value) => value,
            Err(_invalid_coverage) => return None,
          };
          Some((cache, cost, coverage))
        }) {
          Some(explicit_value) => explicit_value,
          None => return Ok(None),
        }),
        [mark_mark_pos1, mark_mark_pos1_cached],
      ),
      (true, 8) => (
        SubtableKind::ReverseChainContext,
        (match match ReverseChainSingleSubstFormat1::read(data) {
          Ok(value_) => Some(value_),
          Err(_unreadable_font_data) => None,
        }
        .and_then(|t| {
          let cache = maybe_external_cache(&t);
          let Ok(cost) = t.cache_cost();
          let coverage = match t.coverage() {
            Ok(value) => value,
            Err(_invalid_coverage) => return None,
          };
          Some((cache, cost, coverage))
        }) {
          Some(explicit_value) => explicit_value,
          None => return Ok(None),
        }),
        [rev_chain_single_subst1, rev_chain_single_subst1_cached],
      ),
      _ => return Ok(None),
    };
    let Ok(mut digest) = hb_set_digest_t::new();
    let Ok(()) = digest.add_coverage(&coverage);

    Ok(Some((
      SubtableInfo {
        kind,
        offset: subtable_offset_2,
        digest,
        apply_fns,
        external_cache,
      },
      cache_cost,
    )))
  }
}

fn cache_enter(ctx: &mut hb_ot_apply_context_t) -> Result<CacheEntry, console_core_never::Never> {
  {
    let Ok(explicit_value) = ctx.buffer.try_allocate_var(GlyphInfo::SYLLABLE_VAR);

    match explicit_value {
      VariableAllocation::Occupied => {
        return Ok(CacheEntry::from(false));
      }
      VariableAllocation::Allocated => {}
    }
  }

  for info in &mut ctx.buffer.info {
    info.layout.syllable = 255;
  }

  ctx.new_syllables = Some(255);

  Ok(CacheEntry::from(true))
}

fn cache_leave(ctx: &mut hb_ot_apply_context_t) -> Result<(), console_core_never::Never> {
  ctx.new_syllables = None;
  let Ok(()) = ctx.buffer.deallocate_var(GlyphInfo::SYLLABLE_VAR);

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[must_use]
  fn lookup_with_recursive_extension(
    lookup_type: u16,
  ) -> Result<[u8; 16], ::console_core_never::Never> {
    let [high, low] = lookup_type.to_be_bytes();

    Ok([high, low, 0, 0, 0, 1, 0, 8, 0, 1, high, low, 0, 0, 0, 0])
  }

  #[test]
  fn gsub_extension_lookup_cannot_target_extension_lookup() -> Result<(), &'static str> {
    let Ok(data) = lookup_with_recursive_extension(7);
    let lookup = LookupData {
      offset: 0,
      is_subst: true,
      table_data: ({
        let Ok(value) = FontData::new(&data);
        value
      }),
    };
    let info = match LookupInfo::new(&lookup) {
      Ok(Some(read_value)) => read_value,
      Ok(None) => {
        return Err(::core::concat!(
          ::core::file!(),
          ":",
          ::core::line!(),
          ": expected Some, found None"
        ));
      }
    };

    assert!(info.subtables.is_empty());
    Ok(())
  }

  #[test]
  fn gpos_extension_lookup_cannot_target_extension_lookup() -> Result<(), &'static str> {
    let Ok(data) = lookup_with_recursive_extension(9);
    let lookup = LookupData {
      offset: 0,
      is_subst: false,
      table_data: ({
        let Ok(value) = FontData::new(&data);
        value
      }),
    };
    let info = match LookupInfo::new(&lookup) {
      Ok(Some(read_value)) => read_value,
      Ok(None) => {
        return Err(::core::concat!(
          ::core::file!(),
          ":",
          ::core::line!(),
          ": expected Some, found None"
        ));
      }
    };

    assert!(info.subtables.is_empty());
    Ok(())
  }
}
