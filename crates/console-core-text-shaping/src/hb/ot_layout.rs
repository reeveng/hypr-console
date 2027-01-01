//! OpenType layout.

use crate::explicit_answers::{
  Application, Flag, GlyphChange, GlyphMatch, Ligation, MarkClass, PossibleMember, Requirements,
  UnicodeFormatClass, UnicodeSpaceClass,
};
use console_core_font_reading::array::FontSlice;
use console_core_never::Never;

use super::buffer::*;
use super::font_funcs::FontFuncsDispatch;
use super::ot::lookup::LookupInfo;
use super::ot_layout_gsubgpos::OT;
use super::ot_shape_plan::ShapePlan;
use super::unicode::hb_unicode_funcs_t;
use super::{GlyphInfo, Shaper};
use crate::hb::ot_layout_gsubgpos::OT::check_glyph_property;
use crate::hb::unicode::GeneralCategory;

impl GlyphInfo {
  pub(crate) const GLYPH_PROPS_VAR: super::buffer::GlyphStorage =
    super::buffer::GlyphStorage(0b0000_0011);
  pub(crate) const LIG_PROPS_VAR: super::buffer::GlyphStorage =
    super::buffer::GlyphStorage(0b0000_0100);
  pub(crate) const SYLLABLE_VAR: super::buffer::GlyphStorage =
    super::buffer::GlyphStorage(0b0000_1000);
  pub(crate) const UNICODE_PROPS_VAR: super::buffer::GlyphStorage =
    super::buffer::GlyphStorage(0b0011_0000);
}

impl hb_buffer_t {
  pub(crate) fn allocate_unicode_vars(&mut self) -> core::result::Result<(), Never> {
    let Ok(()) = self.allocate_var(GlyphInfo::UNICODE_PROPS_VAR);

    Ok(())
  }

  pub(crate) fn deallocate_unicode_vars(&mut self) -> core::result::Result<(), Never> {
    let Ok(()) = self.deallocate_var(GlyphInfo::UNICODE_PROPS_VAR);

    Ok(())
  }

  pub(crate) fn assert_unicode_vars(&mut self) -> core::result::Result<(), Never> {
    let Ok(()) = self.assert_var(GlyphInfo::UNICODE_PROPS_VAR);

    Ok(())
  }

  pub(crate) fn allocate_gsubgpos_vars(&mut self) -> core::result::Result<(), Never> {
    let Ok(()) = self.allocate_var(GlyphInfo::LIG_PROPS_VAR);
    let Ok(()) = self.allocate_var(GlyphInfo::GLYPH_PROPS_VAR);

    Ok(())
  }

  pub(crate) fn deallocate_gsubgpos_vars(&mut self) -> core::result::Result<(), Never> {
    let Ok(()) = self.deallocate_var(GlyphInfo::LIG_PROPS_VAR);
    let Ok(()) = self.deallocate_var(GlyphInfo::GLYPH_PROPS_VAR);

    Ok(())
  }

  pub(crate) fn assert_gsubgpos_vars(&mut self) -> core::result::Result<(), Never> {
    let Ok(()) = self.assert_var(GlyphInfo::LIG_PROPS_VAR);
    let Ok(()) = self.assert_var(GlyphInfo::GLYPH_PROPS_VAR);

    Ok(())
  }
}

pub const MAX_NESTING_LEVEL: u8 = 64;
pub const MAX_CONTEXT_LENGTH: u64 = 64;

#[must_use]
pub fn hb_ot_layout_has_kerning(
  face: &Shaper,
) -> core::result::Result<crate::explicit_answers::Presence, Never> {
  Ok(crate::explicit_answers::Presence::from(
    face.aat_tables.kern.is_some(),
  ))
}

fn kerning_presence(
  face: &Shaper,
  matches_kind: impl Fn(
    &console_core_font_reading::tables::kern::Subtable<'_>,
  ) -> Result<console_core_font_reading::Presence, Never>,
) -> Result<crate::explicit_answers::Presence, Never> {
  use crate::explicit_answers::Presence;
  let kern = match &face.aat_tables.kern {
    Some(table) => table,
    None => return Ok(Presence::Absent),
  };

  let Ok(parsed_subtables) = kern.0.subtables();

  for result in parsed_subtables {
    let subtable = match result {
      Ok(entry) => entry,
      Err(_malformed_subtable) => continue,
    };

    match matches_kind(&subtable) {
      Ok(console_core_font_reading::Presence::Present) => return Ok(Presence::Present),
      Ok(console_core_font_reading::Presence::Absent) => {}
    }
  }

  Ok(Presence::Absent)
}

#[must_use]
pub fn hb_ot_layout_has_machine_kerning(
  face: &Shaper,
) -> Result<crate::explicit_answers::Presence, Never> {
  kerning_presence(face, |subtable| subtable.state_machine_presence())
}

#[must_use]
pub fn hb_ot_layout_has_cross_kerning(
  face: &Shaper,
) -> Result<crate::explicit_answers::Presence, Never> {
  kerning_presence(face, |subtable| {
    use crate::explicit_answers::KerningAxis;
    Ok(match subtable.kerning_axis() {
      Ok(KerningAxis::Across) => console_core_font_reading::Presence::Present,
      Ok(KerningAxis::Along) => console_core_font_reading::Presence::Absent,
    })
  })
}

pub fn _hb_ot_layout_set_glyph_props(
  face: &Shaper,
  buffer: &mut hb_buffer_t,
) -> core::result::Result<(), Never> {
  let Ok(()) = buffer.assert_gsubgpos_vars();

  let len = buffer.len;

  for info in match buffer.info.get_mut(
    ..{
      let Ok(native_position) = ::console_core_number_conversion::index(len);
      native_position
    },
  ) {
    Some(element) => element,
    None => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
  } {
    info.layout.glyph_props = {
      let Ok(explicit_value) = face.ot_tables.glyph_props({
        let Ok(explicit_value) = info.as_glyph();
        explicit_value
      });
      explicit_value
    };
    info.layout.lig_props = 0;
  }

  Ok(())
}

#[must_use]
pub fn hb_ot_layout_has_glyph_classes(
  face: &Shaper,
) -> core::result::Result<crate::explicit_answers::Presence, Never> {
  let Ok(has_glyph_classes) = face.ot_tables.has_glyph_classes();

  Ok(crate::explicit_answers::Presence::from(matches!(
    has_glyph_classes,
    crate::explicit_answers::Presence::Present
  )))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableIndex {
  Substitution,
  Positioning,
}

impl TableIndex {
  #[must_use = "iterators are lazy and must be consumed"]
  pub fn iter() -> core::result::Result<impl Iterator<Item = TableIndex>, Never> {
    Ok([Self::Substitution, Self::Positioning].iter().copied())
  }

  #[inline]
  pub fn select<T>(self, [substitution, positioning]: [T; 2]) -> Result<T, Never> {
    Ok(match self {
      Self::Substitution => substitution,
      Self::Positioning => positioning,
    })
  }
}

#[doc = " A lookup-based layout table (GSUB or GPOS)."]
pub trait LayoutTable {
  #[doc = " The index of this table."]
  const INDEX: TableIndex;

  #[doc = " Whether lookups in this table can be applied to the buffer in-place."]
  const IN_PLACE: bool;

  #[doc = " Get the lookup at the specified index."]
  fn get_lookup(&self, index: u16) -> Option<&LookupInfo>;
}

#[doc = " Called before substitution lookups are performed, to ensure that glyph"]
#[doc = " class and other properties are set on the glyphs in the buffer."]
pub fn hb_ot_layout_substitute_start(
  face: &Shaper,
  buffer: &mut hb_buffer_t,
) -> core::result::Result<(), Never> {
  let Ok(()) = _hb_ot_layout_set_glyph_props(face, buffer);

  Ok(())
}

#[doc = " Applies the lookups in the given GSUB or GPOS table."]
pub fn apply_layout_table<T: LayoutTable>(
  plan: &ShapePlan,
  face: &Shaper,
  font_funcs: &mut FontFuncsDispatch,
  buffer: &mut hb_buffer_t,
  table: Option<&T>,
) -> core::result::Result<(), Never> {
  let Ok(mut ctx) = OT::hb_ot_apply_context_t::new(
    T::INDEX,
    face,
    *({
      let Ok(explicit_value) = font_funcs.scale();
      explicit_value
    }),
    buffer,
  );

  let Ok(stages) = plan.ot_map.stages(T::INDEX);

  for (stage_index, stage) in (0_u64..).zip(stages) {
    match table {
      Some(table_2) => {
        let Ok(()) = apply_stage_lookups(plan, table_2, stage_index, &mut ctx);
      }
      None => {}
    }

    match stage.pause_func {
      Some(func) => {
        let Ok(change) = func(plan, font_funcs, ctx.buffer);

        match change {
          GlyphChange::Modified => {
            let Ok(()) = ctx.buffer.update_digest();
          }
          GlyphChange::Unchanged => {}
        }
      }
      None => {}
    }
  }

  Ok(())
}

fn apply_string<T: LayoutTable>(
  ctx: &mut OT::hb_ot_apply_context_t,
  lookup: &LookupInfo,
) -> core::result::Result<(), Never> {
  let Ok(is_empty) = ctx.buffer.is_empty();

  let alternatives = match crate::explicit_answers::Alternatives::from(matches!(
    is_empty,
    crate::explicit_answers::Emptiness::Empty
  )) {
    crate::explicit_answers::Alternatives::Any => crate::explicit_answers::Alternatives::Any,
    crate::explicit_answers::Alternatives::None => crate::explicit_answers::Alternatives::from(
      ({
        let Ok(explicit_value) = ctx.lookup_mask();
        explicit_value
      }) == 0,
    ),
  };

  match alternatives {
    crate::explicit_answers::Alternatives::Any => return Ok(()),
    crate::explicit_answers::Alternatives::None => {}
  }

  ctx.lookup_props = {
    let Ok(explicit_value) = lookup.props();
    explicit_value
  };
  let Ok(()) = ctx.update_matchers();

  let Ok(is_reverse) = lookup.is_reverse();

  match is_reverse {
    crate::explicit_answers::ReverseLookup::Normal => {
      match Flag::from(T::IN_PLACE) {
        Flag::Clear => {
          let Ok(()) = ctx.buffer.clear_output();
        }
        Flag::Set => {}
      }

      ctx.buffer.idx = 0;
      matches!(
        {
          let Ok(explicit_value) = apply_forward(ctx, lookup);
          explicit_value
        },
        Application::Applied
      );

      match Flag::from(T::IN_PLACE) {
        Flag::Clear => {
          let Ok(()) = ctx.buffer.sync();
        }
        Flag::Set => {}
      }
    }
    crate::explicit_answers::ReverseLookup::Reverse => {
      match Requirements::from(matches!(
        ctx.buffer.storage,
        super::buffer::BufferStorage::Input | super::buffer::BufferStorage::Positions
      )) {
        Requirements::Met => {}
        Requirements::Unmet => {
          return ctx.buffer.record_limit(crate::BufferLimit::StorageConflict);
        }
      }

      ctx.buffer.idx = ctx.buffer.len.wrapping_sub(1);
      matches!(
        {
          let Ok(explicit_value) = apply_backward(ctx, lookup);
          explicit_value
        },
        Application::Applied
      );
    }
  }

  Ok(())
}

fn lookup_candidate(
  ctx: &OT::hb_ot_apply_context_t,
  lookup: &LookupInfo,
  glyph: &GlyphInfo,
) -> Result<GlyphMatch, Never> {
  let Ok(member) = lookup.digest.may_have(glyph.glyph_id);
  let Ok(mask) = ctx.lookup_mask();

  match (member, glyph.mask & mask) {
    (PossibleMember::Excluded, _) | (_, 0) => Ok(GlyphMatch::Mismatched),
    (PossibleMember::Possible, _) => check_glyph_property(ctx.face, glyph, ctx.lookup_props),
  }
}

fn apply_forward(
  ctx: &mut OT::hb_ot_apply_context_t,
  lookup: &LookupInfo,
) -> core::result::Result<Application, Never> {
  let mut ret = false;
  let table_data = {
    let Ok(explicit_value) = ctx.face.ot_tables.table_data(ctx.table_index);

    match explicit_value {
      Some(table_data) => table_data,
      None => {
        return Ok(Application::from(false));
      }
    }
  };

  let Ok(cache_enter) = lookup.cache_enter(ctx);
  let use_hot_subtable_cache =
    matches!(cache_enter, crate::explicit_answers::CacheEntry::Entered);

  let mut finished = false;

  for _operation in 0..ctx.buffer.max_ops {
    let Ok(state) = ctx.buffer.state();

    match state {
      BufferState::Ready => {}
      BufferState::Failed(_limit) => {
        finished = true;
        break;
      }
    }

    let mut j = ctx.buffer.idx;

    let j_steps = j..ctx.buffer.len;

    'over__j_step_2: for _j_step in j_steps {
      let info = match ctx.buffer.info.font_record(j) {
        Ok(element) => element,
        Err(_out_of_bounds) => return Ok(Application::Skipped),
      };
      let Ok(candidate) = lookup_candidate(ctx, lookup, info);

      match candidate {
        GlyphMatch::Matched => break 'over__j_step_2,
        GlyphMatch::Mismatched => {}
      }

      j = j.wrapping_add(1);
    }

    let Ok(()) = apply_ctx(ctx, j);

    match crate::explicit_answers::Minimum::from(ctx.buffer.idx >= ctx.buffer.len) {
      crate::explicit_answers::Minimum::Reached => {
        finished = true;
        break;
      }
      crate::explicit_answers::Minimum::NotReached => {}
    }

    match crate::explicit_answers::Presence::from(
      ({
        let Ok(explicit_value) = lookup.apply(
          ctx,
          table_data,
          crate::explicit_answers::CachePolicy::from(use_hot_subtable_cache),
        );
        explicit_value
      })
      .is_some(),
    ) {
      crate::explicit_answers::Presence::Present => {
        ret = true;
      }
      crate::explicit_answers::Presence::Absent => {
        let Ok(()) = ctx.buffer.next_glyph();
      }
    }
  }

  match Flag::from(finished) {
    Flag::Clear => {
      let Ok(()) = ctx.buffer.record_limit(crate::BufferLimit::Operations);
    }
    Flag::Set => {}
  }

  match Flag::from(use_hot_subtable_cache) {
    Flag::Set => {
      let Ok(()) = lookup.cache_leave(ctx);
    }
    Flag::Clear => {}
  }

  Ok(Application::from(ret))
}

fn apply_ctx(ctx: &mut OT::hb_ot_apply_context_t, j: u64) -> Result<(), Never> {
  match crate::explicit_answers::UpperBound::from(j > ctx.buffer.idx) {
    crate::explicit_answers::UpperBound::Above => {
      let Ok(()) = ctx.buffer.next_glyphs(j.wrapping_sub(ctx.buffer.idx));
    }
    crate::explicit_answers::UpperBound::NotAbove => {}
  }

  Ok(())
}

fn apply_backward(
  ctx: &mut OT::hb_ot_apply_context_t,
  lookup: &LookupInfo,
) -> core::result::Result<Application, Never> {
  let mut ret = false;
  let table_data = {
    let Ok(explicit_value) = ctx.face.ot_tables.table_data(ctx.table_index);

    match explicit_value {
      Some(table_data) => table_data,
      None => {
        return Ok(Application::from(false));
      }
    }
  };

  let reverse_indices = 0..=ctx.buffer.idx;

  for _glyph in reverse_indices {
    let cur = match ctx.buffer.cur(0) {
      Ok(glyph) => glyph,
      Err(limit) => {
        let Ok(()) = ctx.buffer.record_limit(limit);
        return Ok(Application::Skipped);
      }
    };
    let Ok(candidate) = lookup_candidate(ctx, lookup, cur);

    match candidate {
      GlyphMatch::Matched => {
        let Ok(applied) = lookup.apply(
          ctx,
          table_data,
          crate::explicit_answers::CachePolicy::Bypass,
        );
        ret |= applied.is_some();
      }
      GlyphMatch::Mismatched => {}
    }

    match console_core_computer_concepts::Equality::from(ctx.buffer.idx == 0) {
      console_core_computer_concepts::Equality::Equal => break,
      console_core_computer_concepts::Equality::Unequal => {}
    }

    ctx.buffer.idx = ctx.buffer.idx.wrapping_sub(1);
  }

  Ok(Application::from(ret))
}

impl GlyphInfo {
  #[doc = " HB: _hb_glyph_info_set_general_category"]
  #[doc = ""]
  #[doc = " See <https://github.com/harfbuzz/harfbuzz/blob/368598b5bd9c37a15cb0fd5438b8e617e254609b/src/hb-ot-layout.hh#L260>"]
  #[doc(alias = "_hb_glyph_info_set_general_category")]
  #[inline]
  pub(crate) fn set_general_category(
    &mut self,
    gen_cat: GeneralCategory,
  ) -> core::result::Result<(), Never> {
    let Ok(gen_cat_2) = console_core_number_conversion::wrapped::<_, u32>(gen_cat.0);
    let n = ({
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u16>(gen_cat_2);
      migrated_value
    }) | (self.unicode_props & (0xFF & !UnicodeProps::GENERAL_CATEGORY.bits()));
    self.unicode_props = n;

    Ok(())
  }

  #[doc = " HB: _hb_glyph_info_get_general_category"]
  #[doc = ""]
  #[doc = " See <https://github.com/harfbuzz/harfbuzz/blob/368598b5bd9c37a15cb0fd5438b8e617e254609b/src/hb-ot-layout.hh#L268>"]
  #[doc(alias = "_hb_glyph_info_get_general_category")]
  #[inline]
  #[must_use]
  pub(crate) fn general_category(&self) -> core::result::Result<GeneralCategory, Never> {
    let n = self.unicode_props & UnicodeProps::GENERAL_CATEGORY.bits();

    Ok(GeneralCategory({
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u8>(n);
      migrated_value
    }))
  }

  #[doc = " HB: _hb_glyph_info_is_unicode_mark"]
  #[doc = ""]
  #[doc = " See <https://github.com/harfbuzz/harfbuzz/blob/368598b5bd9c37a15cb0fd5438b8e617e254609b/src/hb-ot-layout.hh#L274>"]
  #[doc(alias = "_hb_glyph_info_is_unicode_mark")]
  #[inline]
  #[must_use]
  pub(crate) fn is_unicode_mark(&self) -> core::result::Result<MarkClass, Never> {
    let Ok(is_mark) = ({
      let Ok(explicit_value) = self.general_category();
      explicit_value
    })
    .is_mark();

    Ok(MarkClass::from(matches!(is_mark, MarkClass::Mark)))
  }

  #[doc = " HB: _hb_glyph_info_set_modified_combining_class"]
  #[doc = ""]
  #[doc = " See <https://github.com/harfbuzz/harfbuzz/blob/368598b5bd9c37a15cb0fd5438b8e617e254609b/src/hb-ot-layout.hh#L279>"]
  #[doc(alias = "_hb_glyph_info_set_modified_combining_class")]
  #[inline]
  pub(crate) fn set_modified_combining_class(
    &mut self,
    modified_class: u8,
  ) -> core::result::Result<(), Never> {
    let Ok(is_unicode_mark) = self.is_unicode_mark();

    match is_unicode_mark {
      MarkClass::Other => return Ok(()),
      MarkClass::Mark => {}
    }

    let n = u16::wrapping_shl(
      {
        let Ok(migrated_value) =
          console_core_number_conversion::wrapped::<_, u16>(modified_class);
        migrated_value
      },
      8_u32,
    ) | (self.unicode_props & 0xFF);
    self.unicode_props = n;

    Ok(())
  }

  #[doc = " HB: _hb_glyph_info_get_modified_combining_class"]
  #[doc = ""]
  #[doc = " See <https://github.com/harfbuzz/harfbuzz/blob/368598b5bd9c37a15cb0fd5438b8e617e254609b/src/hb-ot-layout.hh#L287>"]
  #[doc(alias = "_hb_glyph_info_get_modified_combining_class")]
  #[inline]
  #[must_use]
  pub(crate) fn modified_combining_class(&self) -> core::result::Result<u8, Never> {
    let Ok(is_unicode_mark) = self.is_unicode_mark();

    Ok(match is_unicode_mark {
      MarkClass::Mark => {
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u8>(
          u16::wrapping_shr(self.unicode_props, 8_u32),
        );
        migrated_value
      }
      MarkClass::Other => 0,
    })
  }

  #[doc = " HB: _hb_glyph_info_is_unicode_space"]
  #[doc = ""]
  #[doc = " See <https://github.com/harfbuzz/harfbuzz/blob/368598b5bd9c37a15cb0fd5438b8e617e254609b/src/hb-ot-layout.hh#L294>"]
  #[doc(alias = "_hb_glyph_info_is_unicode_space")]
  #[inline]
  #[must_use]
  pub(crate) fn is_unicode_space(&self) -> core::result::Result<UnicodeSpaceClass, Never> {
    Ok(UnicodeSpaceClass::from(
      ({
        let Ok(explicit_value) = self.general_category();
        explicit_value
      }) == GeneralCategory::SPACE_SEPARATOR,
    ))
  }

  #[doc = " HB: _hb_glyph_info_set_unicode_space_fallback_type"]
  #[doc = ""]
  #[doc = " See <https://github.com/harfbuzz/harfbuzz/blob/368598b5bd9c37a15cb0fd5438b8e617e254609b/src/hb-ot-layout.hh#L300>"]
  #[doc(alias = "_hb_glyph_info_set_unicode_space_fallback_type")]
  #[inline]
  pub(crate) fn set_unicode_space_fallback_type(
    &mut self,
    s: hb_unicode_funcs_t::space_t,
  ) -> core::result::Result<(), Never> {
    let Ok(is_unicode_space) = self.is_unicode_space();

    match is_unicode_space {
      UnicodeSpaceClass::Other => return Ok(()),
      UnicodeSpaceClass::UnicodeSpace => {}
    }

    let n = u16::wrapping_shl(
      {
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u16>(s);
        migrated_value
      },
      8_u32,
    ) | (self.unicode_props & 0xFF);
    self.unicode_props = n;

    Ok(())
  }

  #[doc = " HB: _hb_glyph_info_get_unicode_space_fallback_type"]
  #[doc = ""]
  #[doc = " See <https://github.com/harfbuzz/harfbuzz/blob/368598b5bd9c37a15cb0fd5438b8e617e254609b/src/hb-ot-layout.hh#L307>"]
  #[doc(alias = "_hb_glyph_info_get_unicode_space_fallback_type")]
  #[inline]
  #[must_use]
  pub(crate) fn unicode_space_fallback_type(
    &self,
  ) -> core::result::Result<hb_unicode_funcs_t::space_t, Never> {
    let Ok(is_unicode_space) = self.is_unicode_space();

    Ok(match is_unicode_space {
      UnicodeSpaceClass::UnicodeSpace => {
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u8>(
          u16::wrapping_shr(self.unicode_props, 8_u32),
        );
        migrated_value
      }
      UnicodeSpaceClass::Other => hb_unicode_funcs_t::NOT_SPACE,
    })
  }

  #[doc = " HB: _hb_glyph_info_is_variation_selector"]
  #[doc = ""]
  #[doc = " See <https://github.com/harfbuzz/harfbuzz/blob/368598b5bd9c37a15cb0fd5438b8e617e254609b/src/hb-ot-layout.hh#L314>"]
  #[doc(alias = "_hb_glyph_info_is_variation_selector")]
  #[inline]
  #[must_use]
  pub(crate) fn is_variation_selector(
    &self,
  ) -> core::result::Result<crate::explicit_answers::VariationRole, Never> {
    let a = ({
      let Ok(explicit_value) = self.general_category();
      explicit_value
    }) == GeneralCategory::FORMAT;
    let b = (self.unicode_props & UnicodeProps::CF_VS.bits()) != 0;

    Ok(match crate::explicit_answers::VariationRole::from(a) {
      crate::explicit_answers::VariationRole::Selector => {
        crate::explicit_answers::VariationRole::from(b)
      }
      crate::explicit_answers::VariationRole::Other => {
        crate::explicit_answers::VariationRole::Other
      }
    })
  }

  #[doc = " HB: _hb_glyph_info_set_variation_selector"]
  #[doc = ""]
  #[doc = " See <https://github.com/harfbuzz/harfbuzz/blob/368598b5bd9c37a15cb0fd5438b8e617e254609b/src/hb-ot-layout.hh#L321>"]
  #[doc(alias = "_hb_glyph_info_set_variation_selector")]
  #[inline]
  pub(crate) fn set_variation_selector(
    &mut self,
    variation_mapping: crate::explicit_answers::VariationMapping,
  ) -> core::result::Result<(), Never> {
    let customize = matches!(
      variation_mapping,
      crate::explicit_answers::VariationMapping::Custom
    );

    match Flag::from(customize) {
      Flag::Set => {
        let Ok(()) = self.set_general_category(GeneralCategory::FORMAT);
        self.unicode_props |= UnicodeProps::CF_VS.bits();
      }
      Flag::Clear => {
        let Ok(()) = self.set_general_category(GeneralCategory::NON_SPACING_MARK);
      }
    };

    Ok(())
  }

  #[doc = " HB: _hb_glyph_info_is_default_ignorable"]
  #[doc = ""]
  #[doc = " See <https://github.com/harfbuzz/harfbuzz/blob/368598b5bd9c37a15cb0fd5438b8e617e254609b/src/hb-ot-layout.hh#L338>"]
  #[doc(alias = "_hb_glyph_info_is_default_ignorable")]
  #[inline]
  #[must_use]
  pub(crate) fn is_default_ignorable(
    &self,
  ) -> core::result::Result<crate::explicit_answers::DefaultHandling, Never> {
    let n = self.unicode_props & UnicodeProps::IGNORABLE.bits();

    Ok(
      match crate::explicit_answers::DefaultHandling::from(n != 0) {
        crate::explicit_answers::DefaultHandling::Ignorable => {
          crate::explicit_answers::DefaultHandling::from(!matches!(
            {
              let Ok(explicit_value) = self.substituted();
              explicit_value
            },
            crate::explicit_answers::Substitution::Substituted
          ))
        }
        crate::explicit_answers::DefaultHandling::Retained => {
          crate::explicit_answers::DefaultHandling::Retained
        }
      },
    )
  }

  #[doc = " HB: _hb_glyph_info_set_default_ignorable"]
  #[doc = ""]
  #[doc = " See <https://github.com/harfbuzz/harfbuzz/blob/368598b5bd9c37a15cb0fd5438b8e617e254609b/src/hb-ot-layout.hh#L344>"]
  #[doc(alias = "_hb_glyph_info_set_default_ignorable")]
  #[inline]
  pub(crate) fn _set_default_ignorable(&mut self) -> core::result::Result<(), Never> {
    self.unicode_props |= UnicodeProps::IGNORABLE.bits();

    Ok(())
  }

  #[doc = " HB: _hb_glyph_info_clear_default_ignorable"]
  #[doc = ""]
  #[doc = " See <https://github.com/harfbuzz/harfbuzz/blob/368598b5bd9c37a15cb0fd5438b8e617e254609b/src/hb-ot-layout.hh#L349>"]
  #[doc(alias = "_hb_glyph_info_clear_default_ignorable")]
  #[inline]
  pub(crate) fn clear_default_ignorable(&mut self) -> core::result::Result<(), Never> {
    let mut n = self.unicode_props;
    n &= !UnicodeProps::IGNORABLE.bits();
    self.unicode_props = n;

    Ok(())
  }

  #[doc = " HB: _hb_glyph_info_is_hidden"]
  #[doc = ""]
  #[doc = " See <https://github.com/harfbuzz/harfbuzz/blob/368598b5bd9c37a15cb0fd5438b8e617e254609b/src/hb-ot-layout.hh#L354>"]
  #[doc(alias = "_hb_glyph_info_is_hidden")]
  #[inline]
  #[must_use]
  pub(crate) fn is_hidden(
    &self,
  ) -> core::result::Result<crate::explicit_answers::Visibility, Never> {
    Ok(crate::explicit_answers::Visibility::from(
      (self.unicode_props & UnicodeProps::HIDDEN.bits()) != 0,
    ))
  }

  #[doc = " HB: _hb_glyph_info_set_continuation"]
  #[doc = ""]
  #[doc = " See <https://github.com/harfbuzz/harfbuzz/blob/368598b5bd9c37a15cb0fd5438b8e617e254609b/src/hb-ot-layout.hh#L365>"]
  #[doc(alias = "_hb_glyph_info_set_continuation")]
  #[inline]
  pub(crate) fn set_continuation(
    &mut self,
    scratch_flags: &mut hb_buffer_scratch_flags_t,
  ) -> core::result::Result<(), Never> {
    *scratch_flags |= HB_BUFFER_SCRATCH_FLAG_HAS_CONTINUATIONS;
    let mut n = self.unicode_props;
    n |= UnicodeProps::CONTINUATION.bits();
    self.unicode_props = n;

    Ok(())
  }

  #[doc = " HB: _hb_glyph_info_clear_continuation"]
  #[doc = ""]
  #[doc = " See <https://github.com/harfbuzz/harfbuzz/blob/368598b5bd9c37a15cb0fd5438b8e617e254609b/src/hb-ot-layout.hh#L370>"]
  #[doc(alias = "_hb_glyph_info_clear_continuation")]
  #[inline]
  pub(crate) fn clear_continuation(&mut self) -> core::result::Result<(), Never> {
    let mut n = self.unicode_props;
    n &= !UnicodeProps::CONTINUATION.bits();
    self.unicode_props = n;

    Ok(())
  }

  #[doc = " HB: _hb_glyph_info_is_continuation"]
  #[doc = ""]
  #[doc = " See <https://github.com/harfbuzz/harfbuzz/blob/368598b5bd9c37a15cb0fd5438b8e617e254609b/src/hb-ot-layout.hh#L375>"]
  #[doc(alias = "_hb_glyph_info_is_continuation")]
  #[inline]
  #[must_use]
  pub(crate) fn is_continuation(
    &self,
  ) -> core::result::Result<crate::explicit_answers::ContinuationClass, Never> {
    Ok(crate::explicit_answers::ContinuationClass::from(
      self.unicode_props & UnicodeProps::CONTINUATION.bits() != 0,
    ))
  }
}

#[must_use]
pub(crate) fn _hb_grapheme_group_func(
  _: &GlyphInfo,
  b: &GlyphInfo,
) -> core::result::Result<crate::explicit_answers::GroupBoundary, Never> {
  let Ok(is_continuation) = b.is_continuation();

  Ok(crate::explicit_answers::GroupBoundary::from(matches!(
    is_continuation,
    crate::explicit_answers::ContinuationClass::Continuation
  )))
}

pub fn _hb_ot_layout_reverse_graphemes(
  buffer: &mut hb_buffer_t,
) -> core::result::Result<(), Never> {
  let Ok(()) = buffer.reverse_groups(
    |explicit_argument_0, explicit_argument_1| {
      matches!(
        {
          let Ok(explicit_value) =
            _hb_grapheme_group_func(explicit_argument_0, explicit_argument_1);
          explicit_value
        },
        crate::explicit_answers::GroupBoundary::SameGroup
      )
    },
    crate::explicit_answers::ClusterMerge::from(
      buffer.cluster_level == HB_BUFFER_CLUSTER_LEVEL_MONOTONE_CHARACTERS,
    ),
  );

  Ok(())
}

impl GlyphInfo {
  #[doc = " HB: _hb_glyph_info_is_unicode_format"]
  #[doc = ""]
  #[doc = " See <https://github.com/harfbuzz/harfbuzz/blob/368598b5bd9c37a15cb0fd5438b8e617e254609b/src/hb-ot-layout.hh#L398>"]
  #[doc(alias = "_hb_glyph_info_is_unicode_format")]
  #[inline]
  #[must_use]
  pub(crate) fn is_unicode_format(&self) -> core::result::Result<UnicodeFormatClass, Never> {
    Ok(UnicodeFormatClass::from(
      ({
        let Ok(explicit_value) = self.general_category();
        explicit_value
      }) == GeneralCategory::FORMAT,
    ))
  }

  #[doc = " HB: _hb_glyph_info_is_zwnj"]
  #[doc = ""]
  #[doc = " See <https://github.com/harfbuzz/harfbuzz/blob/368598b5bd9c37a15cb0fd5438b8e617e254609b/src/hb-ot-layout.hh#L404>"]
  #[doc(alias = "_hb_glyph_info_is_zwnj")]
  #[inline]
  #[must_use]
  pub(crate) fn is_zwnj(
    &self,
  ) -> core::result::Result<crate::explicit_answers::ZwnjClass, Never> {
    let Ok(is_unicode_format) = self.is_unicode_format();

    Ok(
      match crate::explicit_answers::ZwnjClass::from(matches!(
        is_unicode_format,
        UnicodeFormatClass::UnicodeFormat
      )) {
        crate::explicit_answers::ZwnjClass::Zwnj => crate::explicit_answers::ZwnjClass::from(
          self.unicode_props & UnicodeProps::CF_ZWNJ.bits() != 0,
        ),
        crate::explicit_answers::ZwnjClass::Other => crate::explicit_answers::ZwnjClass::Other,
      },
    )
  }

  #[doc = " HB: _hb_glyph_info_is_zwj"]
  #[doc = ""]
  #[doc = " See <https://github.com/harfbuzz/harfbuzz/blob/368598b5bd9c37a15cb0fd5438b8e617e254609b/src/hb-ot-layout.hh#L409>"]
  #[doc(alias = "_hb_glyph_info_is_zwnj")]
  #[inline]
  #[must_use]
  pub(crate) fn is_zwj(&self) -> core::result::Result<crate::explicit_answers::ZwjClass, Never> {
    let Ok(is_unicode_format) = self.is_unicode_format();

    Ok(
      match crate::explicit_answers::ZwjClass::from(matches!(
        is_unicode_format,
        UnicodeFormatClass::UnicodeFormat
      )) {
        crate::explicit_answers::ZwjClass::Zwj => crate::explicit_answers::ZwjClass::from(
          self.unicode_props & UnicodeProps::CF_ZWJ.bits() != 0,
        ),
        crate::explicit_answers::ZwjClass::Other => crate::explicit_answers::ZwjClass::Other,
      },
    )
  }

  #[doc = " HB: _hb_glyph_info_is_aat_deleted"]
  #[doc = ""]
  #[doc = " See <https://github.com/harfbuzz/harfbuzz/blob/368598b5bd9c37a15cb0fd5438b8e617e254609b/src/hb-ot-layout.hh#L426>"]
  #[doc(alias = "_hb_glyph_info_is_aat_deleted")]
  #[inline]
  #[must_use]
  pub(crate) fn is_aat_deleted(
    &self,
  ) -> core::result::Result<crate::explicit_answers::GlyphStatus, Never> {
    let Ok(is_unicode_format) = self.is_unicode_format();

    Ok(
      match crate::explicit_answers::GlyphStatus::from(matches!(
        is_unicode_format,
        UnicodeFormatClass::UnicodeFormat
      )) {
        crate::explicit_answers::GlyphStatus::Deleted => {
          crate::explicit_answers::GlyphStatus::from(
            self.unicode_props & UnicodeProps::CF_AAT_DELETED.bits() != 0,
          )
        }
        crate::explicit_answers::GlyphStatus::Retained => {
          crate::explicit_answers::GlyphStatus::Retained
        }
      },
    )
  }

  #[doc = " HB: _hb_glyph_info_set_aat_deleted"]
  #[doc = ""]
  #[doc = " See <https://github.com/harfbuzz/harfbuzz/blob/368598b5bd9c37a15cb0fd5438b8e617e254609b/src/hb-ot-layout.hh#L431>"]
  #[doc(alias = "_hb_glyph_info_set_aat_deleted")]
  #[inline]
  pub(crate) fn set_aat_deleted(&mut self) -> core::result::Result<(), Never> {
    let Ok(()) = self.set_general_category(GeneralCategory::FORMAT);
    self.unicode_props =
      self.unicode_props | UnicodeProps::CF_AAT_DELETED.bits() | UnicodeProps::HIDDEN.bits();

    Ok(())
  }

  const IS_LIG_BASE: u8 = 0x10;

  #[doc = " HB: _hb_glyph_info_set_lig_props_for_ligature"]
  #[doc = ""]
  #[doc = " See <https://github.com/harfbuzz/harfbuzz/blob/368598b5bd9c37a15cb0fd5438b8e617e254609b/src/hb-ot-layout.hh#L472>"]
  #[doc(alias = "_hb_glyph_info_set_lig_props_for_ligature")]
  #[inline]
  pub(crate) fn set_lig_props_for_ligature(
    &mut self,
    crate::arguments::LigatureProperties {
      lig_id,
      lig_num_comps,
    }: crate::arguments::LigatureProperties,
  ) -> core::result::Result<(), Never> {
    self.layout.lig_props =
      u8::wrapping_shl(lig_id, 5_u32) | Self::IS_LIG_BASE | (lig_num_comps & 0x0F);

    Ok(())
  }

  #[doc = " HB: _hb_glyph_info_set_lig_props_for_mark"]
  #[doc = ""]
  #[doc = " See <https://github.com/harfbuzz/harfbuzz/blob/368598b5bd9c37a15cb0fd5438b8e617e254609b/src/hb-ot-layout.hh#L480>"]
  #[doc(alias = "_hb_glyph_info_set_lig_props_for_mark")]
  #[inline]
  pub(crate) fn set_lig_props_for_mark(
    &mut self,
    crate::arguments::MarkAttachment { lig_id, lig_comp }: crate::arguments::MarkAttachment,
  ) -> core::result::Result<(), Never> {
    self.layout.lig_props = u8::wrapping_shl(lig_id, 5_u32) | (lig_comp & 0x0F);

    Ok(())
  }

  #[doc = " HB: _hb_glyph_info_set_lig_props_for_component"]
  #[doc = ""]
  #[doc = " See <https://github.com/harfbuzz/harfbuzz/blob/368598b5bd9c37a15cb0fd5438b8e617e254609b/src/hb-ot-layout.hh#L488>"]
  #[doc(alias = "_hb_glyph_info_set_lig_props_for_component")]
  #[inline]
  pub(crate) fn set_lig_props_for_component(
    &mut self,
    comp: u8,
  ) -> core::result::Result<(), Never> {
    let Ok(()) = self.set_lig_props_for_mark(crate::arguments::MarkAttachment {
      lig_id: 0,
      lig_comp: comp,
    });

    Ok(())
  }

  #[doc = " HB: _hb_glyph_info_get_lig_id"]
  #[doc = ""]
  #[doc = " See <https://github.com/harfbuzz/harfbuzz/blob/368598b5bd9c37a15cb0fd5438b8e617e254609b/src/hb-ot-layout.hh#L494>"]
  #[doc(alias = "_hb_glyph_info_get_lig_id")]
  #[inline]
  #[must_use]
  pub(crate) fn lig_id(&self) -> core::result::Result<u8, Never> {
    Ok(u8::wrapping_shr(self.layout.lig_props, 5_u32))
  }

  #[doc = " HB: _hb_glyph_info_ligated_internal"]
  #[doc = ""]
  #[doc = " See <https://github.com/harfbuzz/harfbuzz/blob/368598b5bd9c37a15cb0fd5438b8e617e254609b/src/hb-ot-layout.hh#L500>"]
  #[doc(alias = "_hb_glyph_info_ligated_internal")]
  #[inline]
  #[must_use]
  pub(crate) fn ligated_internal(&self) -> core::result::Result<Ligation, Never> {
    Ok(Ligation::from(
      self.layout.lig_props & Self::IS_LIG_BASE != 0,
    ))
  }

  #[doc = " HB: _hb_glyph_info_get_lig_comp"]
  #[doc = ""]
  #[doc = " See <https://github.com/harfbuzz/harfbuzz/blob/368598b5bd9c37a15cb0fd5438b8e617e254609b/src/hb-ot-layout.hh#L506>"]
  #[doc(alias = "_hb_glyph_info_get_lig_comp")]
  #[inline]
  #[must_use]
  pub(crate) fn lig_comp(&self) -> core::result::Result<u8, Never> {
    let Ok(ligated_internal) = self.ligated_internal();

    Ok(match ligated_internal {
      Ligation::Ligated => 0,
      Ligation::Separate => self.layout.lig_props & 0x0F,
    })
  }

  #[doc = " HB: _hb_glyph_info_get_lig_num_comps"]
  #[doc = ""]
  #[doc = " See <https://github.com/harfbuzz/harfbuzz/blob/368598b5bd9c37a15cb0fd5438b8e617e254609b/src/hb-ot-layout.hh#L515>"]
  #[doc(alias = "_hb_glyph_info_get_lig_num_comps")]
  #[inline]
  #[must_use]
  pub(crate) fn lig_num_comps(&self) -> core::result::Result<u8, Never> {
    let requirements =
      match Requirements::from(self.layout.glyph_props & GlyphPropsFlags::LIGATURE.bits() != 0) {
        Requirements::Met => Requirements::from(matches!(
          {
            let Ok(explicit_value) = self.ligated_internal();
            explicit_value
          },
          Ligation::Ligated
        )),
        Requirements::Unmet => Requirements::Unmet,
      };

    Ok(match requirements {
      Requirements::Met => self.layout.lig_props & 0x0F,
      Requirements::Unmet => 1,
    })
  }

  #[doc = " HB: _hb_glyph_info_is_base_glyph"]
  #[doc = ""]
  #[doc = " See <https://github.com/harfbuzz/harfbuzz/blob/368598b5bd9c37a15cb0fd5438b8e617e254609b/src/hb-ot-layout.hh#L548>"]
  #[doc(alias = "_hb_glyph_info_is_base_glyph")]
  #[inline]
  #[must_use]
  pub(crate) fn is_base_glyph(
    &self,
  ) -> core::result::Result<crate::explicit_answers::GlyphRole, Never> {
    Ok(crate::explicit_answers::GlyphRole::from(
      self.layout.glyph_props & GlyphPropsFlags::BASE_GLYPH.bits() != 0,
    ))
  }

  #[doc = " HB: _hb_glyph_info_is_ligature"]
  #[doc = ""]
  #[doc = " See <https://github.com/harfbuzz/harfbuzz/blob/368598b5bd9c37a15cb0fd5438b8e617e254609b/src/hb-ot-layout.hh#L554>"]
  #[doc(alias = "_hb_glyph_info_is_ligature")]
  #[inline]
  #[must_use]
  pub(crate) fn is_ligature(
    &self,
  ) -> core::result::Result<crate::explicit_answers::LigatureClass, Never> {
    Ok(crate::explicit_answers::LigatureClass::from(
      self.layout.glyph_props & GlyphPropsFlags::LIGATURE.bits() != 0,
    ))
  }

  #[doc = " HB: _hb_glyph_info_is_mark"]
  #[doc = ""]
  #[doc = " See <https://github.com/harfbuzz/harfbuzz/blob/368598b5bd9c37a15cb0fd5438b8e617e254609b/src/hb-ot-layout.hh#L560>"]
  #[doc(alias = "_hb_glyph_info_is_mark")]
  #[inline]
  #[must_use]
  pub(crate) fn is_mark(&self) -> core::result::Result<MarkClass, Never> {
    Ok(MarkClass::from(
      self.layout.glyph_props & GlyphPropsFlags::MARK.bits() != 0,
    ))
  }

  #[doc = " HB: _hb_glyph_info_substituted"]
  #[doc = ""]
  #[doc = " See <https://github.com/harfbuzz/harfbuzz/blob/368598b5bd9c37a15cb0fd5438b8e617e254609b/src/hb-ot-layout.hh#L566>"]
  #[doc(alias = "_hb_glyph_info_substituted")]
  #[inline]
  #[must_use]
  pub(crate) fn substituted(
    &self,
  ) -> core::result::Result<crate::explicit_answers::Substitution, Never> {
    Ok(crate::explicit_answers::Substitution::from(
      self.layout.glyph_props & GlyphPropsFlags::SUBSTITUTED.bits() != 0,
    ))
  }

  #[doc = " HB: _hb_glyph_info_ligated"]
  #[doc = ""]
  #[doc = " See <https://github.com/harfbuzz/harfbuzz/blob/368598b5bd9c37a15cb0fd5438b8e617e254609b/src/hb-ot-layout.hh#L572>"]
  #[doc(alias = "_hb_glyph_info_ligated")]
  #[inline]
  #[must_use]
  pub(crate) fn ligated(&self) -> core::result::Result<Ligation, Never> {
    Ok(Ligation::from(
      self.layout.glyph_props & GlyphPropsFlags::LIGATED.bits() != 0,
    ))
  }

  #[doc = " HB: _hb_glyph_info_multiplied"]
  #[doc = ""]
  #[doc = " See <https://github.com/harfbuzz/harfbuzz/blob/368598b5bd9c37a15cb0fd5438b8e617e254609b/src/hb-ot-layout.hh#L578>"]
  #[doc(alias = "_hb_glyph_info_multiplied")]
  #[inline]
  #[must_use]
  pub(crate) fn multiplied(
    &self,
  ) -> core::result::Result<crate::explicit_answers::Multiplication, Never> {
    Ok(crate::explicit_answers::Multiplication::from(
      self.layout.glyph_props & GlyphPropsFlags::MULTIPLIED.bits() != 0,
    ))
  }

  #[doc = " HB: _hb_glyph_info_ligated_and_didnt_multiply"]
  #[doc = ""]
  #[doc = " See <https://github.com/harfbuzz/harfbuzz/blob/368598b5bd9c37a15cb0fd5438b8e617e254609b/src/hb-ot-layout.hh#L584>"]
  #[doc(alias = "_hb_glyph_info_ligated_and_didnt_multiply")]
  #[inline]
  #[must_use]
  pub(crate) fn ligated_and_didnt_multiply(
    &self,
  ) -> core::result::Result<crate::explicit_answers::LigatureKind, Never> {
    let Ok(ligated) = self.ligated();

    Ok(
      match crate::explicit_answers::LigatureKind::from(matches!(ligated, Ligation::Ligated)) {
        crate::explicit_answers::LigatureKind::Single => {
          crate::explicit_answers::LigatureKind::from(!matches!(
            {
              let Ok(explicit_value) = self.multiplied();
              explicit_value
            },
            crate::explicit_answers::Multiplication::Multiplied
          ))
        }
        crate::explicit_answers::LigatureKind::Other => {
          crate::explicit_answers::LigatureKind::Other
        }
      },
    )
  }

  #[doc = " HB: _hb_glyph_info_clear_ligated_and_multiplied"]
  #[doc = ""]
  #[doc = " See <https://github.com/harfbuzz/harfbuzz/blob/368598b5bd9c37a15cb0fd5438b8e617e254609b/src/hb-ot-layout.hh#L590>"]
  #[doc(alias = "_hb_glyph_info_clear_ligated_and_multiplied")]
  #[inline]
  pub(crate) fn clear_ligated_and_multiplied(&mut self) -> core::result::Result<(), Never> {
    let mut n = self.layout.glyph_props;
    n &= !(GlyphPropsFlags::LIGATED | GlyphPropsFlags::MULTIPLIED).bits();
    self.layout.glyph_props = n;

    Ok(())
  }

  #[doc = " HB: _hb_glyph_info_clear_substituted"]
  #[doc = ""]
  #[doc = " See <https://github.com/harfbuzz/harfbuzz/blob/368598b5bd9c37a15cb0fd5438b8e617e254609b/src/hb-ot-layout.hh#L597>"]
  #[doc(alias = "_hb_glyph_info_clear_substituted")]
  #[inline]
  pub(crate) fn clear_substituted(&mut self) -> core::result::Result<(), Never> {
    let mut n = self.layout.glyph_props;
    n &= !GlyphPropsFlags::SUBSTITUTED.bits();
    self.layout.glyph_props = n;

    Ok(())
  }
}

pub fn _hb_clear_substitution_flags(
  _: &ShapePlan,
  _: &mut FontFuncsDispatch,
  buffer: &mut hb_buffer_t,
) -> core::result::Result<GlyphChange, Never> {
  let len = buffer.len;

  for info in match buffer.info.get_mut(
    ..{
      let Ok(native_position) = ::console_core_number_conversion::index(len);
      native_position
    },
  ) {
    Some(element) => element,
    None => return Ok(GlyphChange::Unchanged),
  } {
    let Ok(()) = info.clear_substituted();
  }

  Ok(GlyphChange::from(false))
}

fn apply_stage_lookups<T: LayoutTable>(
  plan: &ShapePlan,
  table: &T,
  stage_index: u64,
  ctx: &mut OT::hb_ot_apply_context_t,
) -> Result<(), Never> {
  let Ok(ot_map_stage_lookups) = plan.ot_map.stage_lookups(T::INDEX, stage_index);

  'over_lookup_map_2: for lookup_map in ot_map_stage_lookups {
    let lookup = match table.get_lookup(lookup_map.index) {
      Some(lookup) => lookup,
      None => continue 'over_lookup_map_2,
    };

    let Ok(lookup_digest) = lookup.digest();
    let Ok(may_intersect) = lookup_digest.may_intersect(&ctx.buffer.digest);

    match may_intersect {
      crate::explicit_answers::PossibleOverlap::Disjoint => continue 'over_lookup_map_2,
      crate::explicit_answers::PossibleOverlap::Possible => {}
    }

    ctx.lookup_index = lookup_map.index;
    let Ok(()) = ctx.set_lookup_mask(lookup_map.mask);
    ctx.auto_zwj = lookup_map.auto_zwj;
    ctx.auto_zwnj = lookup_map.auto_zwnj;

    ctx.random = lookup_map.random;
    ctx.per_syllable = lookup_map.per_syllable;

    let Ok(()) = apply_string::<T>(ctx, lookup);
  }

  Ok(())
}
