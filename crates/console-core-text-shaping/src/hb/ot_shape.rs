use crate::explicit_answers::{
  Alternatives, DefaultHandling, Flow, MarkOffsets, Orientation, PatternMatch, Requirements,
  Scope,
};
use console_core_computer_concepts::Equality;
use console_core_font_reading::array::FontSlice;

use super::aat::map::*;
use super::buffer::*;
use super::face::Tracking;
use super::font_funcs::{AdvanceWidthBatch, FontFuncsDispatch};
use super::ot_layout::*;
use super::ot_layout_gpos_table::GPOS;
use super::ot_map::*;
use super::ot_shape_plan::ShapePlan;
use super::ot_shaper::*;
use super::unicode::CharExt;
use super::*;
use super::{Shaper, Tag};
use crate::BufferFlags;
use crate::hb::aat;
use crate::hb::algs::{rb_flag, rb_flag_unsafe};
use crate::hb::buffer::GlyphFlags;
use crate::hb::unicode::GeneralCategory;
use crate::hb::unicode::hb_gc::{
  HB_UNICODE_GENERAL_CATEGORY_LOWERCASE_LETTER, HB_UNICODE_GENERAL_CATEGORY_OTHER_LETTER,
  HB_UNICODE_GENERAL_CATEGORY_SPACE_SEPARATOR, HB_UNICODE_GENERAL_CATEGORY_TITLECASE_LETTER,
  HB_UNICODE_GENERAL_CATEGORY_UPPERCASE_LETTER,
};
use crate::{Direction, Feature, Language, Script};
use core::ptr;

#[cfg_attr(
  dylint_lib = "explicit048_no_unreal_state",
  expect(
    explicit048_no_unreal_state,
    reason = "Script and language are optional inputs independent of morx support, mark widths and fallback positioning"
  )
)]
pub struct hb_ot_shape_planner_t<'a> {
  pub face: &'a Shaper<'a>,
  pub direction: Direction,
  pub script: Option<Script>,
  pub language: Option<Language>,
  pub ot_map: hb_ot_map_builder_t<'a>,
  pub aat_map: AatMapBuilder,
  pub apply_morx: bool,
  pub script_zero_marks: bool,
  pub script_fallback_position: bool,
  pub shaper: &'static hb_ot_shaper_t,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Positioning {
  OpenType,
  OpenTypeWithLegacyKern,
  OpenTypeWithKerxTables,
  Kerx,
  LegacyKern,
  Fallback,
}

impl<'a> hb_ot_shape_planner_t<'a> {
  fn mark_policy(
    &self,
    positioning: Positioning,
  ) -> Result<
    (crate::explicit_answers::Flag, crate::explicit_answers::Flag),
    console_core_never::Never,
  > {
    use crate::explicit_answers::{Flag, Presence};
    let (preserve_widths, adjust) = match positioning {
      Positioning::Kerx | Positioning::OpenTypeWithKerxTables => (true, false),
      Positioning::OpenType => (false, false),
      Positioning::LegacyKern | Positioning::OpenTypeWithLegacyKern => {
        let Ok(machine) = hb_ot_layout_has_machine_kerning(self.face);
        let Ok(cross) = hb_ot_layout_has_cross_kerning(self.face);
        (
          matches!(machine, Presence::Present),
          matches!(
            (positioning, cross),
            (Positioning::LegacyKern, Presence::Absent)
          ),
        )
      }
      Positioning::Fallback => (false, true),
    };
    Ok((
      match Flag::from(self.script_zero_marks) {
        Flag::Set => Flag::from(!preserve_widths),
        Flag::Clear => Flag::Clear,
      },
      Flag::from(adjust),
    ))
  }

  fn positioning(
    &self,
    map: &hb_ot_map_t,
    kern_tag: Tag,
  ) -> Result<Positioning, console_core_never::Never> {
    let Ok(chosen) = map.chosen_script(TableIndex::Positioning);
    let supported = self.shaper.gpos_tag.is_none_or(|tag| Some(tag) == chosen);
    let has_gpos = matches!((supported, &self.face.ot_tables.gpos), (true, Some(_)));
    let has_gsub = matches!(
      (self.apply_morx, &self.face.ot_tables.gsub),
      (false, Some(_))
    );
    let has_kerx = self.face.aat_tables.kerx.is_some();

    match (has_kerx, has_gsub, has_gpos) {
      (true, false, _) | (true, true, false) => return Ok(Positioning::Kerx),
      _ => {}
    }

    let Ok(index) = map.get_feature_index(TableIndex::Positioning, kern_tag);

    match (has_gpos, index, has_kerx) {
      (true, Some(_), _) => return Ok(Positioning::OpenType),
      (true, None, true) => return Ok(Positioning::OpenTypeWithKerxTables),
      (true, None, false) | (false, _, _) => {}
    }

    let Ok(legacy) = hb_ot_layout_has_kerning(self.face);
    let use_kern = matches!(
      (self.script_fallback_position, legacy),
      (true, crate::explicit_answers::Presence::Present)
    );
    Ok(match (has_gpos, use_kern) {
      (true, true) => Positioning::OpenTypeWithLegacyKern,
      (true, false) => Positioning::OpenType,
      (false, true) => Positioning::LegacyKern,
      (false, false) => Positioning::Fallback,
    })
  }

  #[must_use]
  pub fn new(
    face: &'a Shaper<'a>,
    direction: Direction,
    script: Option<Script>,
    language: Option<&Language>,
  ) -> Result<Self, console_core_never::Never> {
    let Ok(ot_map) = hb_ot_map_builder_t::new(face, script, language);
    let aat_map = AatMapBuilder::default();

    let mut shaper = match script {
      Some(script_2) => {
        let Ok(explicit_value) = hb_ot_shape_complex_categorize(script_2, direction, {
          let Ok(explicit_value) = ot_map.chosen_script(TableIndex::Substitution);
          explicit_value
        });
        explicit_value
      }
      None => &DEFAULT_SHAPER,
    };

    let script_zero_marks = shaper.zero_width_marks != HB_OT_SHAPE_ZERO_WIDTH_MARKS_NONE;
    let script_fallback_position = shaper.fallback_position;

    let Ok(orientation) = direction.is_horizontal();
    let apply_morx = matches!(
      (&face.aat_tables.morx, orientation, &face.ot_tables.gsub),
      (Some(_), Orientation::Horizontal, _) | (Some(_), Orientation::Vertical, None)
    );

    let apply_morx_requirements = match Requirements::from(apply_morx) {
      Requirements::Met => Requirements::from(!ptr::eq(
        ptr::from_ref(shaper),
        ptr::from_ref(&DEFAULT_SHAPER),
      )),
      Requirements::Unmet => Requirements::Unmet,
    };

    match apply_morx_requirements {
      Requirements::Met => {
        shaper = &DUMBER_SHAPER;
      }
      Requirements::Unmet => {}
    }

    Ok(hb_ot_shape_planner_t {
      face,
      direction,
      script,
      language: language.cloned(),
      ot_map,
      aat_map,
      apply_morx,
      script_zero_marks,
      script_fallback_position,
      shaper,
    })
  }

  pub fn collect_features(
    &mut self,
    user_features: &[Feature],
  ) -> Result<(), console_core_never::Never> {
    let empty = F_NONE;
    self.ot_map.is_simple = true;

    let Ok(()) = self.ot_map.enable_tag(b"rvrn", empty);
    let Ok(()) = self.ot_map.add_gsub_pause(None);

    match self.direction {
      Direction::LeftToRight => {
        let Ok(()) = self.ot_map.enable_tag(b"ltra", empty);
        let Ok(()) = self.ot_map.enable_tag(b"ltrm", empty);
      }
      Direction::RightToLeft => {
        let Ok(()) = self.ot_map.enable_tag(b"rtla", empty);
        let Ok(()) = self.ot_map.add_tag(b"rtlm", empty);
      }
      Direction::Invalid | Direction::TopToBottom | Direction::BottomToTop => {}
    }

    let Ok(()) = self.ot_map.add_tag(b"frac", empty);
    let Ok(()) = self.ot_map.add_tag(b"numr", empty);
    let Ok(()) = self.ot_map.add_tag(b"dnom", empty);

    let Ok(random) = Tag::new(b"rand");
    let Ok(()) = self.ot_map.enable_feature(
      random,
      crate::arguments::FeatureOptions {
        flags: F_RANDOM,
        value: hb_ot_map_t::MAX_VALUE,
      },
    );

    let Ok(()) = self.ot_map.enable_tag(b"trak", F_HAS_FALLBACK);

    let Ok(()) = self.ot_map.enable_tag(b"Harf", empty);
    let Ok(()) = self.ot_map.enable_tag(b"HARF", empty);

    match self.shaper.collect_features {
      Some(func) => {
        self.ot_map.is_simple = false;
        func(self);
      }
      None => {}
    }

    let Ok(()) = self.ot_map.enable_tag(b"Buzz", empty);
    let Ok(()) = self.ot_map.enable_tag(b"BUZZ", empty);

    for &(tag, flags) in COMMON_FEATURES {
      let Ok(()) = self
        .ot_map
        .add_feature(tag, crate::arguments::FeatureOptions { flags, value: 1 });
    }

    let Ok(is_horizontal) = self.direction.is_horizontal();

    match is_horizontal {
      Orientation::Horizontal => {
        for &(tag, flags) in HORIZONTAL_FEATURES {
          let Ok(()) = self
            .ot_map
            .add_feature(tag, crate::arguments::FeatureOptions { flags, value: 1 });
        }
      }
      Orientation::Vertical => {
        let Ok(()) = self.ot_map.enable_tag(b"vert", F_GLOBAL_SEARCH);
      }
    }

    match user_features {
      [_, ..] => {
        self.ot_map.is_simple = false;
      }
      [] => {}
    }

    self.collect_features_feature(user_features, empty)
  }

  fn collect_features_feature(
    &mut self,
    user_features: &[Feature],
    empty: u32,
  ) -> Result<(), console_core_never::Never> {
    for feature in user_features {
      let Ok(is_global) = feature.is_global();
      let flags = match is_global {
        Scope::Global => F_GLOBAL,
        Scope::Local => empty,
      };
      let Ok(()) = self.ot_map.add_feature(
        feature.tag,
        crate::arguments::FeatureOptions {
          flags,
          value: feature.value,
        },
      );
    }

    match self.shaper.override_features {
      Some(func) => {
        func(self);
      }
      None => {}
    }

    Ok(())
  }

  #[must_use]
  pub fn compile(mut self, features: &[Feature]) -> Result<ShapePlan, console_core_never::Never> {
    let Ok(ot_map) = self.ot_map.compile();
    let mut aat_map = AatMap::default();

    match crate::explicit_answers::Flag::from(self.apply_morx) {
      crate::explicit_answers::Flag::Set => {
        let Ok(()) = self.aat_map.compile(self.face, &mut aat_map);
      }
      crate::explicit_answers::Flag::Clear => {}
    }

    let Ok(tag_value) = Tag::new(b"frac");
    let Ok(frac_mask) = ot_map.get_1_mask(tag_value);
    let Ok(tag_value_2) = Tag::new(b"numr");
    let Ok(numr_mask) = ot_map.get_1_mask(tag_value_2);
    let Ok(tag_value_3) = Tag::new(b"dnom");
    let Ok(dnom_mask) = ot_map.get_1_mask(tag_value_3);
    let has_frac = !matches!((frac_mask, numr_mask, dnom_mask), (0, 0, _) | (0, _, 0));

    let Ok(tag_value_4) = Tag::new(b"rtlm");
    let Ok(rtlm_mask) = ot_map.get_1_mask(tag_value_4);
    let has_vert = ({
      let Ok(tag_value_5) = Tag::new(b"vert");
      let Ok(explicit_value) = ot_map.get_1_mask(tag_value_5);
      explicit_value
    }) != 0;

    let Ok(orientation) = self.direction.is_horizontal();
    let Ok(kern_tag) = match orientation {
      Orientation::Horizontal => Tag::new(b"kern"),
      Orientation::Vertical => Tag::new(b"vkrn"),
    };
    let Ok(ot_map_get_mask) = ot_map.get_mask(kern_tag);
    let kern_mask = ot_map_get_mask.0;
    let requested_kerning = kern_mask != 0;

    let Ok(positioning) = self.positioning(&ot_map, kern_tag);
    let Ok(classes) = hb_ot_layout_has_glyph_classes(self.face);
    let fallback_glyph_classes = matches!(classes, crate::explicit_answers::Presence::Absent);
    let apply_morx = self.apply_morx;
    let Ok(mark) = Tag::new(b"mark");
    let Ok(mark_mask) = ot_map.get_1_mask(mark);
    let has_gpos_mark = mark_mask != 0;
    let Ok((zero, adjust)) = self.mark_policy(positioning);
    let zero_marks = matches!(zero, crate::explicit_answers::Flag::Set);
    let (fallback_mark_positioning, adjust_mark_positioning_when_zeroing) = match adjust {
      crate::explicit_answers::Flag::Set => (self.script_fallback_position, !apply_morx),
      crate::explicit_answers::Flag::Clear => (false, false),
    };

    let mut plan = ShapePlan {
      direction: self.direction,
      script: self.script,
      language: self.language,
      shaper: self.shaper,
      ot_map,
      aat_map,
      data: None,
      frac_mask,
      numr_mask,
      dnom_mask,
      rtlm_mask,
      kern_mask,
      requested_kerning,
      has_frac,
      has_vert,
      has_gpos_mark,
      zero_marks,
      fallback_glyph_classes,
      fallback_mark_positioning,
      adjust_mark_positioning_when_zeroing,
      positioning,
      apply_morx,
      tracking: self.face.tracking,
      user_features: <::std::vec::Vec<crate::hb::common::Feature> as ::core::convert::From<
        &[crate::hb::common::Feature],
      >>::from(features),
    };

    match self.shaper.create_data {
      Some(func) => {
        plan.data = Some(func(&plan));
      }
      None => {}
    }

    Ok(plan)
  }
}

pub(crate) struct OtShapeContext<'a, 'u> {
  pub plan: &'a ShapePlan,
  pub face: &'a Shaper<'a>,
  pub buffer: &'a mut hb_buffer_t,
  pub features: &'a [Feature],

  pub target_direction: Direction,
  pub point_size: Option<f32>,
  pub font_funcs: &'a mut FontFuncsDispatch<'a, 'u>,
}

impl OtShapeContext<'_, '_> {
  fn glyph_h_advances(&mut self) -> Result<(), console_core_never::Never> {
    match Equality::from(self.buffer.len == 0) {
      Equality::Equal => return Ok(()),
      Equality::Unequal => {}
    }

    let batched_advances = match AdvanceWidthBatch::new(self.buffer) {
      Ok(batch) => batch,
      Err(limit) => return self.buffer.record_limit(limit),
    };
    let Ok(()) = self.font_funcs.populate_advance_widths(batched_advances);

    Ok(())
  }

  pub(crate) fn shape_internal(&mut self) -> Result<(), console_core_never::Never> {
    let Ok(()) = self.buffer.allocate_unicode_vars();

    let Ok(()) = self.initialize_masks();
    let Ok(()) = self.set_unicode_props();
    let Ok(()) = self.insert_dotted_circle();

    let Ok(()) = form_clusters(self.buffer);

    let Ok(()) = ensure_native_direction(self.buffer);

    match self.plan.shaper.preprocess_text {
      Some(func) => {
        func(self.plan, self.font_funcs, self.buffer);
      }
      None => {}
    }

    let Ok(()) = self.substitute_pre();
    let Ok(()) = self.position();
    let Ok(()) = self.substitute_post();

    let Ok(()) = propagate_flags(self.buffer);

    let Ok(()) = self.buffer.deallocate_unicode_vars();

    self.buffer.direction = self.target_direction;

    Ok(())
  }

  fn substitute_pre(&mut self) -> Result<(), console_core_never::Never> {
    let Ok(()) = self.substitute_default();

    let Ok(()) = self.buffer.allocate_gsubgpos_vars();

    let Ok(()) = self.substitute_plan();

    match (
      Requirements::from(self.plan.apply_morx),
      Requirements::from(matches!(
        self.plan.positioning,
        Positioning::OpenType
          | Positioning::OpenTypeWithLegacyKern
          | Positioning::OpenTypeWithKerxTables
      )),
    ) {
      (Requirements::Met, Requirements::Met) => {
        let Ok(()) = aat::layout::remove_deleted_glyphs(self.buffer);
      }
      (Requirements::Unmet, _) | (_, Requirements::Unmet) => {}
    }

    Ok(())
  }

  fn substitute_post(&mut self) -> Result<(), console_core_never::Never> {
    match (
      Requirements::from(self.plan.apply_morx),
      Requirements::from(!matches!(
        self.plan.positioning,
        Positioning::OpenType
          | Positioning::OpenTypeWithLegacyKern
          | Positioning::OpenTypeWithKerxTables
      )),
    ) {
      (Requirements::Met, Requirements::Met) => {
        let Ok(()) = aat::layout::remove_deleted_glyphs(self.buffer);
      }
      (Requirements::Unmet, _) | (_, Requirements::Unmet) => {}
    }

    let Ok(()) = deal_with_variation_selectors(self.buffer);
    let Ok(()) = hide_default_ignorables(self.buffer, self.font_funcs);

    match self.plan.shaper.postprocess_glyphs {
      Some(func) => {
        func(self.plan, self.font_funcs, self.buffer);
      }
      None => {}
    }

    Ok(())
  }

  fn substitute_default(&mut self) -> Result<(), console_core_never::Never> {
    let Ok(()) = self.rotate_chars();

    let Ok(()) = self
      .buffer
      .allocate_var(GlyphInfo::NORMALIZER_GLYPH_INDEX_VAR);

    let Ok(()) = ot_shape_normalize::_hb_ot_shape_normalize(
      self.plan,
      self.buffer,
      self.face,
      self.font_funcs,
    );

    let Ok(()) = self.setup_masks();

    match crate::explicit_answers::Flag::from(self.plan.fallback_mark_positioning) {
      crate::explicit_answers::Flag::Set => {
        let Ok(()) = ot_shape_fallback::_hb_ot_shape_fallback_mark_position_recategorize_marks(
          self.plan,
          self.face,
          self.buffer,
        );
      }
      crate::explicit_answers::Flag::Clear => {}
    }

    let Ok(()) = map_glyphs_fast(self.buffer);

    let Ok(()) = self
      .buffer
      .deallocate_var(GlyphInfo::NORMALIZER_GLYPH_INDEX_VAR);

    Ok(())
  }

  fn substitute_plan(&mut self) -> Result<(), console_core_never::Never> {
    let Ok(()) = hb_ot_layout_substitute_start(self.face, self.buffer);

    match crate::explicit_answers::Flag::from(self.plan.fallback_glyph_classes) {
      crate::explicit_answers::Flag::Set => {
        let Ok(()) = hb_synthesize_glyph_classes(self.buffer);
      }
      crate::explicit_answers::Flag::Clear => {}
    }

    match crate::explicit_answers::Flag::from(self.plan.apply_morx) {
      crate::explicit_answers::Flag::Set => {
        let Ok(()) = aat::layout::substitute(self.plan, self.face, self.buffer, self.features);
        let Ok(()) = self.buffer.update_digest();
      }
      crate::explicit_answers::Flag::Clear => {
        let Ok(()) = self.buffer.update_digest();
        let Ok(()) =
          ot_layout_gsub_table::substitute(self.plan, self.face, self.font_funcs, self.buffer);
      }
    }

    Ok(())
  }

  fn position(&mut self) -> Result<(), console_core_never::Never> {
    let Ok(()) = self.buffer.clear_positions();

    let Ok(()) = self.position_default();
    let Ok(()) = self.position_plan();

    let Ok(is_backward) = self.buffer.direction.is_backward();

    match is_backward {
      Flow::Backward => {
        let Ok(()) = self.buffer.reverse();
      }
      Flow::Forward => {}
    }

    let Ok(()) = self.buffer.deallocate_gsubgpos_vars();

    Ok(())
  }

  fn position_default(&mut self) -> Result<(), console_core_never::Never> {
    let len = self.buffer.len;

    let Ok(is_horizontal) = self.buffer.direction.is_horizontal();

    match is_horizontal {
      Orientation::Horizontal => {
        let Ok(()) = self.glyph_h_advances();
      }
      Orientation::Vertical => {
        let Ok(indices_to) = console_core_number_conversion::indices_to(..len);

        for (info, pos) in match self.buffer.info.get(indices_to) {
          Some(element) => element,
          None => return self.buffer.record_limit(crate::BufferLimit::GlyphIndex),
        }
        .iter()
        .zip(
          match self.buffer.pos.get_mut({
            let Ok(range) = console_core_number_conversion::indices_to(..len);
            range
          }) {
            Some(element) => element,
            None => return self.buffer.record_limit(crate::BufferLimit::GlyphIndex),
          },
        ) {
          let Ok(glyph) = info.as_glyph();
          pos.y_advance = {
            let Ok(explicit_value) = self.font_funcs.advance_height(glyph);
            explicit_value
          };
          let (x, y) = {
            let Ok(explicit_value) = self.font_funcs.vertical_origin(glyph);
            explicit_value
          };
          pos.x_offset = i32::wrapping_sub(pos.x_offset, x);
          pos.y_offset = i32::wrapping_sub(pos.y_offset, y);
        }
      }
    }

    self.position_default_scratch_flags()
  }

  fn position_default_scratch_flags(&mut self) -> Result<(), console_core_never::Never> {
    match Equality::from(
      self.buffer.scratch_flags & HB_BUFFER_SCRATCH_FLAG_HAS_SPACE_FALLBACK == 0,
    ) {
      Equality::Unequal => {
        let Ok(()) = ot_shape_fallback::_hb_ot_shape_fallback_spaces(
          self.plan,
          self.face,
          self.buffer,
          self.font_funcs,
        );
      }
      Equality::Equal => {}
    }

    Ok(())
  }

  fn position_plan(&mut self) -> Result<(), console_core_never::Never> {
    let Ok(flow) = self.buffer.direction.is_forward();
    let adjust_offsets_when_zeroing = matches!(
      (self.plan.adjust_mark_positioning_when_zeroing, flow),
      (true, Flow::Forward)
    );

    let Ok(()) = GPOS::position_start(self.face, self.buffer);

    match (
      Requirements::from(self.plan.zero_marks),
      Requirements::from(
        self.plan.shaper.zero_width_marks == HB_OT_SHAPE_ZERO_WIDTH_MARKS_BY_GDEF_EARLY,
      ),
    ) {
      (Requirements::Met, Requirements::Met) => {
        let Ok(()) =
          zero_mark_widths_by_gdef(self.buffer, MarkOffsets::from(adjust_offsets_when_zeroing));
      }
      (Requirements::Unmet, _) | (_, Requirements::Unmet) => {}
    }

    let Ok(()) = self.position_by_plan();

    match (
      Requirements::from(self.plan.zero_marks),
      Requirements::from(
        self.plan.shaper.zero_width_marks == HB_OT_SHAPE_ZERO_WIDTH_MARKS_BY_GDEF_LATE,
      ),
    ) {
      (Requirements::Met, Requirements::Met) => {
        let Ok(()) =
          zero_mark_widths_by_gdef(self.buffer, MarkOffsets::from(adjust_offsets_when_zeroing));
      }
      (Requirements::Unmet, _) | (_, Requirements::Unmet) => {}
    }

    let Ok(()) = GPOS::position_finish_advances(self.face, self.buffer);
    let Ok(()) = zero_width_default_ignorables(self.buffer);
    let Ok(()) = GPOS::position_finish_offsets(self.face, self.buffer);

    match crate::explicit_answers::Flag::from(self.plan.fallback_mark_positioning) {
      crate::explicit_answers::Flag::Set => {
        let Ok(()) = ot_shape_fallback::position_marks(
          self.plan,
          self.face,
          self.buffer,
          MarkOffsets::from(adjust_offsets_when_zeroing),
          self.font_funcs,
        );
      }
      crate::explicit_answers::Flag::Clear => {}
    }

    Ok(())
  }

  fn position_by_plan(&mut self) -> Result<(), console_core_never::Never> {
    let plan = self.plan;
    let face = self.face;
    let buffer = &mut *self.buffer;

    match plan.positioning {
      Positioning::OpenType
      | Positioning::OpenTypeWithLegacyKern
      | Positioning::OpenTypeWithKerxTables => {
        let Ok(()) = ot_layout_gpos_table::position(plan, face, self.font_funcs, buffer);
      }
      Positioning::Kerx => {
        let Ok(scale) = self.font_funcs.scale();
        let Ok(()) = aat::layout::position(plan, face, *scale, buffer);
      }
      Positioning::LegacyKern | Positioning::Fallback => {}
    }

    match plan.positioning {
      Positioning::LegacyKern | Positioning::OpenTypeWithLegacyKern => {
        let Ok(scale) = self.font_funcs.scale();
        let Ok(_application) = kerning::hb_ot_layout_kern(plan, face, *scale, buffer);
      }
      Positioning::Fallback => {
        let Ok(()) = ot_shape_fallback::_hb_ot_shape_fallback_kern(plan, face, buffer);
      }
      Positioning::OpenType | Positioning::OpenTypeWithKerxTables | Positioning::Kerx => {}
    }

    match plan.tracking {
      Tracking::Apply => {
        let Ok(()) = aat::layout::track(
          plan,
          face,
          *({
            let Ok(explicit_value) = self.font_funcs.scale();
            explicit_value
          }),
          self.point_size,
          buffer,
        );
      }
      Tracking::NoTrackingTable | Tracking::NoStyleAttributes => {}
    }

    Ok(())
  }

  fn initialize_masks(&mut self) -> Result<(), console_core_never::Never> {
    let Ok(global_mask) = self.plan.ot_map.get_global_mask();
    let Ok(()) = self.buffer.reset_masks(global_mask);

    Ok(())
  }

  fn setup_masks(&mut self) -> Result<(), console_core_never::Never> {
    let Ok(()) = self.setup_masks_fraction();

    match self.plan.shaper.setup_masks {
      Some(func) => {
        func(self.plan, self.font_funcs, self.buffer);
      }
      None => {}
    }

    for feature in self.features {
      let Ok(is_global) = feature.is_global();

      match is_global {
        Scope::Local => {
          let (mask, shift) = {
            let Ok(explicit_value) = self.plan.ot_map.get_mask(feature.tag);
            explicit_value
          };
          let Ok(()) = self.buffer.set_masks(
            crate::arguments::MaskUpdate {
              value: u32::wrapping_shl(feature.value, shift),
              mask,
            },
            feature.start..feature.end,
          );
        }
        Scope::Global => {}
      }
    }

    Ok(())
  }

  fn setup_masks_fraction(&mut self) -> Result<(), console_core_never::Never> {
    match self.setup_masks_fraction_checked() {
      Ok(()) => Ok(()),
      Err(limit) => self.buffer.record_limit(limit),
    }
  }

  fn setup_masks_fraction_checked(&mut self) -> Result<(), crate::BufferLimit> {
    let buffer = &mut *self.buffer;

    let alternatives = match Alternatives::from(
      buffer.scratch_flags & HB_BUFFER_SCRATCH_FLAG_HAS_FRACTION_SLASH == 0,
    ) {
      Alternatives::Any => Alternatives::Any,
      Alternatives::None => Alternatives::from(!self.plan.has_frac),
    };

    match alternatives {
      Alternatives::Any => return Ok(()),
      Alternatives::None => {}
    }

    let Ok(is_forward) = buffer.direction.is_forward();
    let (pre_mask, post_mask) = match is_forward {
      Flow::Forward => (
        self.plan.numr_mask | self.plan.frac_mask,
        self.plan.frac_mask | self.plan.dnom_mask,
      ),
      Flow::Backward => (
        self.plan.frac_mask | self.plan.dnom_mask,
        self.plan.numr_mask | self.plan.frac_mask,
      ),
    };

    let len = buffer.len;
    let mut i = 0;

    let i_steps = i..len;

    for _i_step in i_steps {
      match Requirements::from(i < len) {
        Requirements::Met => {}
        Requirements::Unmet => break,
      }

      let glyph_i = buffer.info.glyph_record(i)?;

      match Equality::from(glyph_i.glyph_id == 0x2044) {
        Equality::Equal => {
          let checked_value = mask_fraction(
            buffer,
            i,
            FractionMasks {
              before: pre_mask,
              after: post_mask,
              fraction: self.plan.frac_mask,
            },
          )?;
          i = checked_value;
        }
        Equality::Unequal => {
          i = u64::wrapping_add(i, 1);
        }
      }
    }

    Ok(())
  }

  fn set_unicode_props(&mut self) -> Result<(), console_core_never::Never> {
    match self.set_unicode_props_checked() {
      Ok(()) => Ok(()),
      Err(limit) => self.buffer.record_limit(limit),
    }
  }

  fn set_unicode_props_checked(&mut self) -> Result<(), crate::BufferLimit> {
    let buffer = &mut *self.buffer;

    let len = buffer.len;

    let mut i = 0;

    let i_steps = i..len;

    for _i_step in i_steps {
      match Requirements::from(i < len) {
        Requirements::Met => {}
        Requirements::Unmet => break,
      }

      let info = buffer.info.glyph_record_mut(i)?;
      let Ok(()) = info.init_unicode_props(&mut buffer.scratch_flags);

      match crate::explicit_answers::LowerBound::from(info.glyph_id < 0x80) {
        crate::explicit_answers::LowerBound::Below => {
          i = u64::wrapping_add(i, 1);
          continue;
        }
        crate::explicit_answers::LowerBound::NotBelow => {}
      }

      let Ok(gen_cat) = info.general_category();

      match Equality::from(
        (({
          let Ok(explicit_value) = rb_flag_unsafe({
            let Ok(gen_cat_u8) = gen_cat.to_u8();
            let Ok(migrated_value) =
              console_core_number_conversion::wrapped::<_, u32>(gen_cat_u8);
            migrated_value
          });
          explicit_value
        }) & (({
          let Ok(explicit_value) = rb_flag(HB_UNICODE_GENERAL_CATEGORY_LOWERCASE_LETTER);
          explicit_value
        }) | ({
          let Ok(explicit_value) = rb_flag(HB_UNICODE_GENERAL_CATEGORY_UPPERCASE_LETTER);
          explicit_value
        }) | ({
          let Ok(explicit_value) = rb_flag(HB_UNICODE_GENERAL_CATEGORY_TITLECASE_LETTER);
          explicit_value
        }) | ({
          let Ok(explicit_value) = rb_flag(HB_UNICODE_GENERAL_CATEGORY_OTHER_LETTER);
          explicit_value
        }) | ({
          let Ok(explicit_value) = rb_flag(HB_UNICODE_GENERAL_CATEGORY_SPACE_SEPARATOR);
          explicit_value
        })))
          == 0,
      ) {
        Equality::Unequal => {
          i = u64::wrapping_add(i, 1);
          continue;
        }
        Equality::Equal => {}
      }

      let Ok(position) = console_core_number_conversion::index(i);
      let (prior, info_2) = match buffer.info.split_at_mut_checked(position) {
        Some((before, [current, ..])) => (before, current),
        None | Some((_, [])) => return Err(crate::BufferLimit::GlyphIndex),
      };

      let current = info_2.glyph_id;

      match Requirements::from(matches!(
        (gen_cat, current),
        (GeneralCategory::MODIFIER_SYMBOL, 0x1F3FB..=0x1F3FF)
      )) {
        Requirements::Met => {
          let Ok(()) = info_2.set_continuation(&mut buffer.scratch_flags);
          i = i.wrapping_add(1);
          continue;
        }
        Requirements::Unmet => {}
      }

      match Requirements::from(matches!((i, current), (1.., 0x1F1E6..=0x1F1FF))) {
        Requirements::Met => {
          let previous = prior.last().ok_or(crate::BufferLimit::GlyphIndex)?;
          let Ok(pair) = regional_pair(previous);

          match pair {
            Requirements::Met => {
              let Ok(()) = info_2.set_continuation(&mut buffer.scratch_flags);
            }
            Requirements::Unmet => {}
          }
        }
        Requirements::Unmet => {
          let checked_value = mark_continuation(buffer, i)?;
          i = checked_value;
        }
      }

      i = u64::wrapping_add(i, 1);
    }

    Ok(())
  }

  fn insert_dotted_circle(&mut self) -> Result<(), console_core_never::Never> {
    let buffer = &*self.buffer;
    let [preceding, ..] = buffer.context_len;

    match (
      buffer
        .flags
        .contains(BufferFlags::DO_NOT_INSERT_DOTTED_CIRCLE),
      buffer.flags.contains(BufferFlags::BEGINNING_OF_TEXT),
      preceding,
      buffer.info.first(),
    ) {
      (false, true, 0, Some(first)) => {
        let Ok(class) = first.is_unicode_mark();

        match class {
          crate::explicit_answers::MarkClass::Mark => {}
          crate::explicit_answers::MarkClass::Other => return Ok(()),
        }
      }
      _ => return Ok(()),
    }

    let Ok(circle) = self.font_funcs.nominal_glyph(0x25CC);
    let should_insert_requirements = Requirements::from(circle.is_some());

    match should_insert_requirements {
      Requirements::Met => {
        let mask = ({
          let explicit_value = match self.buffer.cur(0) {
            Ok(glyph) => glyph,
            Err(limit) => return self.buffer.record_limit(limit),
          };
          explicit_value
        })
        .mask;
        let cluster = ({
          let explicit_value = match self.buffer.cur(0) {
            Ok(glyph) => glyph,
            Err(limit) => return self.buffer.record_limit(limit),
          };
          explicit_value
        })
        .cluster;
        let mut info = GlyphInfo {
          glyph_id: 0x25CC,
          mask,
          cluster,
          ..GlyphInfo::default()
        };

        let Ok(()) = info.init_unicode_props(&mut self.buffer.scratch_flags);
        let Ok(()) = self.buffer.clear_output();
        let Ok(()) = self.buffer.output_info(info);
        let Ok(()) = self.buffer.sync();
      }
      Requirements::Unmet => {}
    }

    Ok(())
  }

  fn rotate_chars(&mut self) -> Result<(), console_core_never::Never> {
    match self.rotate_chars_checked() {
      Ok(()) => Ok(()),
      Err(limit) => self.buffer.record_limit(limit),
    }
  }

  fn rotate_chars_checked(&mut self) -> Result<(), crate::BufferLimit> {
    let len = self.buffer.len;

    let Ok(is_backward) = self.target_direction.is_backward();

    match is_backward {
      Flow::Backward => {
        let rtlm_mask = self.plan.rtlm_mask;

        let Ok(indices_to) = console_core_number_conversion::indices_to(..len);

        let glyphs = self
          .buffer
          .info
          .get_mut(indices_to)
          .ok_or(crate::BufferLimit::GlyphIndex)?;

        for info in glyphs {
          let Ok(codepoint) = info.as_codepoint();
          let mirrored = match codepoint.mirrored() {
            Some(value) => value,
            None => {
              info.mask |= rtlm_mask;
              continue;
            }
          };
          let Ok(available) = self.font_funcs.nominal_glyph(mirrored);

          match crate::explicit_answers::Presence::from(available.is_some()) {
            crate::explicit_answers::Presence::Present => info.glyph_id = mirrored,
            crate::explicit_answers::Presence::Absent => info.mask |= rtlm_mask,
          }
        }
      }
      Flow::Forward => {}
    }

    let Ok(is_vertical) = self.target_direction.is_vertical();

    match (
      Requirements::from(matches!(is_vertical, Orientation::Vertical)),
      Requirements::from(!self.plan.has_vert),
    ) {
      (Requirements::Met, Requirements::Met) => {
        let Ok(indices_to) = console_core_number_conversion::indices_to(..len);

        let glyphs_2 = self
          .buffer
          .info
          .get_mut(indices_to)
          .ok_or(crate::BufferLimit::GlyphIndex)?;

        for info in glyphs_2 {
          let Ok(info_as_codepoint_2) = info.as_codepoint();

          let vertical = match info_as_codepoint_2.vertical() {
            Some(code) => code,
            None => continue,
          };
          let Ok(available) = self.font_funcs.nominal_glyph(vertical);

          match crate::explicit_answers::Presence::from(available.is_some()) {
            crate::explicit_answers::Presence::Present => info.glyph_id = vertical,
            crate::explicit_answers::Presence::Absent => {}
          }
        }
      }
      (Requirements::Unmet, _) | (_, Requirements::Unmet) => {}
    }

    Ok(())
  }
}

fn form_clusters(buffer: &mut hb_buffer_t) -> Result<(), ::console_core_never::Never> {
  match Equality::from(buffer.scratch_flags & HB_BUFFER_SCRATCH_FLAG_HAS_CONTINUATIONS == 0) {
    Equality::Unequal => {
      let mut cursor = 0;

      for _group in 0..buffer.len {
        match buffer.take_grapheme(&mut cursor) {
          Ok(Some(range)) => {
            let Ok(()) = buffer.merge_grapheme_clusters(range);
          }
          Ok(None) => break,
        }
      }
    }
    Equality::Equal => {}
  };

  Ok(())
}

fn ensure_native_direction(buffer: &mut hb_buffer_t) -> Result<(), ::console_core_never::Never> {
  let dir = buffer.direction;
  let Ok(horizontal) = horizontal_direction(buffer);
  let Ok(orientation) = dir.is_horizontal();
  let reverse = match (orientation, horizontal) {
    (Orientation::Horizontal, Direction::Invalid) => Requirements::Unmet,
    (Orientation::Horizontal, _) => Requirements::from(dir != horizontal),
    (Orientation::Vertical, _) => Requirements::from(dir != Direction::TopToBottom),
  };

  match reverse {
    Requirements::Met => {
      let Ok(()) = _hb_ot_layout_reverse_graphemes(buffer);
      let Ok(direction) = buffer.direction.reverse();
      buffer.direction = direction;
    }
    Requirements::Unmet => {}
  }

  Ok(())
}

fn horizontal_direction(buffer: &hb_buffer_t) -> Result<Direction, console_core_never::Never> {
  let horizontal = match buffer.script {
    Some(script) => {
      let Ok(direction) = Direction::from_script(script);
      direction
    }
    None => None,
  };

  match (horizontal, buffer.direction) {
    (Some(Direction::RightToLeft), Direction::LeftToRight) => mixed_direction(&buffer.info),
    (Some(direction), _) => Ok(direction),
    (None, _) => Ok(Direction::default()),
  }
}

fn mixed_direction(glyphs: &[GlyphInfo]) -> Result<Direction, console_core_never::Never> {
  use crate::explicit_answers::LetterClass;
  let mut direction = Direction::RightToLeft;

  for glyph in glyphs {
    let Ok(category) = glyph.general_category();
    let Ok(letter) = category.is_letter();

    match (
      Equality::from(category == GeneralCategory::DECIMAL_NUMBER),
      letter,
      glyph.glyph_id,
    ) {
      (Equality::Equal, _, _) => direction = Direction::LeftToRight,
      (_, LetterClass::Letter, _) => return Ok(Direction::RightToLeft),
      (_, LetterClass::Other, 0x1F1E6..=0x1F1FF) => direction = Direction::LeftToRight,
      (_, LetterClass::Other, _) => {}
    }
  }

  Ok(direction)
}

fn map_glyphs_fast(buffer: &mut hb_buffer_t) -> Result<(), console_core_never::Never> {
  let len = buffer.len;

  let Ok(indices_to) = console_core_number_conversion::indices_to(..len);

  for info in match buffer.info.get_mut(indices_to) {
    Some(element) => element,
    None => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
  } {
    info.glyph_id = bytemuck::cast::<_, u32>(info.layout);
  }

  map_glyphs_fast_info(buffer, len)
}

fn map_glyphs_fast_info(
  buffer: &mut hb_buffer_t,
  len: u64,
) -> Result<(), console_core_never::Never> {
  for info in match ({
    let Ok(explicit_value) = buffer.out_info_mut();
    explicit_value
  })
  .get_mut({
    let Ok(range) = console_core_number_conversion::indices_to(..len);
    range
  }) {
    Some(element) => element,
    None => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
  } {
    info.glyph_id = bytemuck::cast::<_, u32>(info.layout);
  }

  Ok(())
}

fn hb_synthesize_glyph_classes(
  buffer: &mut hb_buffer_t,
) -> Result<(), console_core_never::Never> {
  let len = buffer.len;

  let Ok(indices_to) = console_core_number_conversion::indices_to(..len);

  for info in match buffer.info.get_mut(indices_to) {
    Some(element) => element,
    None => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
  } {
    let hb_synthesize_glyph_classes_alternatives = match Alternatives::from(
      ({
        let Ok(explicit_value) = info.general_category();
        explicit_value
      }) != GeneralCategory::NON_SPACING_MARK,
    ) {
      Alternatives::Any => Alternatives::Any,
      Alternatives::None => Alternatives::from(matches!(
        {
          let Ok(explicit_value) = info.is_default_ignorable();
          explicit_value
        },
        DefaultHandling::Ignorable
      )),
    };

    let class = match hb_synthesize_glyph_classes_alternatives {
      Alternatives::Any => GlyphPropsFlags::BASE_GLYPH,
      Alternatives::None => GlyphPropsFlags::MARK,
    };

    info.layout.glyph_props = class.bits();
  }

  Ok(())
}

fn zero_width_default_ignorables(
  buffer: &mut hb_buffer_t,
) -> Result<(), ::console_core_never::Never> {
  let requirements = match Requirements::from(
    buffer.scratch_flags & HB_BUFFER_SCRATCH_FLAG_HAS_DEFAULT_IGNORABLES != 0,
  ) {
    Requirements::Met => match Requirements::from(
      !buffer
        .flags
        .contains(BufferFlags::PRESERVE_DEFAULT_IGNORABLES),
    ) {
      Requirements::Met => Requirements::from(
        !buffer
          .flags
          .contains(BufferFlags::REMOVE_DEFAULT_IGNORABLES),
      ),
      Requirements::Unmet => Requirements::Unmet,
    },
    Requirements::Unmet => Requirements::Unmet,
  };

  match requirements {
    Requirements::Unmet => return Ok(()),
    Requirements::Met => {}
  }

  let len = buffer.len;

  let Ok(indices_to) = console_core_number_conversion::indices_to(..len);

  for (info, pos) in match buffer.info.get(indices_to) {
    Some(element) => element,
    None => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
  }
  .iter()
  .zip(
    match buffer.pos.get_mut({
      let Ok(range) = console_core_number_conversion::indices_to(..len);
      range
    }) {
      Some(element) => element,
      None => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
    },
  ) {
    let Ok(is_default_ignorable) = info.is_default_ignorable();

    match is_default_ignorable {
      DefaultHandling::Retained => continue,
      DefaultHandling::Ignorable => {}
    }

    pos.x_advance = 0;
    pos.y_advance = 0;

    let Ok(is_horizontal) = buffer.direction.is_horizontal();

    match is_horizontal {
      Orientation::Horizontal => {
        pos.x_offset = 0;
      }
      Orientation::Vertical => {
        pos.y_offset = 0;
      }
    }
  }

  Ok(())
}

fn deal_with_variation_selectors(
  buffer: &mut hb_buffer_t,
) -> Result<(), console_core_never::Never> {
  match Equality::from(
    buffer.scratch_flags & HB_BUFFER_SCRATCH_FLAG_HAS_VARIATION_SELECTOR_FALLBACK == 0,
  ) {
    Equality::Equal => return Ok(()),
    Equality::Unequal => {}
  }

  let nf = match buffer.not_found_variation_selector {
    Some(nf) => nf,
    None => return Ok(()),
  };

  let count = buffer.len;
  let info = &mut buffer.info;
  let pos = &mut buffer.pos;

  for i in 0..count {
    let Ok(is_variation_selector) = (*match info.font_record(i) {
      Ok(element) => element,
      Err(_out_of_bounds) => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
    })
    .is_variation_selector();

    match is_variation_selector {
      crate::explicit_answers::VariationRole::Selector => {
        match info.font_record_mut(i) {
          Ok(element) => element,
          Err(_out_of_bounds) => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
        }
        .glyph_id = nf;
        match pos.font_record_mut(i) {
          Ok(element) => element,
          Err(_out_of_bounds) => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
        }
        .x_advance = 0;
        match pos.font_record_mut(i) {
          Ok(element) => element,
          Err(_out_of_bounds) => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
        }
        .y_advance = 0;
        match pos.font_record_mut(i) {
          Ok(element) => element,
          Err(_out_of_bounds) => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
        }
        .x_offset = 0;
        match pos.font_record_mut(i) {
          Ok(element) => element,
          Err(_out_of_bounds) => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
        }
        .y_offset = 0;
        let Ok(()) = (*match info.get_mut(0) {
          Some(element) => element,
          None => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
        })
        .set_variation_selector(crate::explicit_answers::VariationMapping::DefaultMapping);
      }
      crate::explicit_answers::VariationRole::Other => {}
    }
  }

  Ok(())
}

fn zero_mark_widths_by_gdef(
  buffer: &mut hb_buffer_t,
  mark_offsets: MarkOffsets,
) -> Result<(), console_core_never::Never> {
  let adjust_offsets = matches!(mark_offsets, MarkOffsets::Adjust);

  let len = buffer.len;

  let Ok(indices_to) = console_core_number_conversion::indices_to(..len);

  for (info, pos) in match buffer.info.get(indices_to) {
    Some(element) => element,
    None => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
  }
  .iter()
  .zip(
    match buffer.pos.get_mut({
      let Ok(range) = console_core_number_conversion::indices_to(..len);
      range
    }) {
      Some(element) => element,
      None => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
    },
  ) {
    let Ok(is_mark) = info.is_mark();

    match is_mark {
      crate::explicit_answers::MarkClass::Mark => {
        match crate::explicit_answers::Flag::from(adjust_offsets) {
          crate::explicit_answers::Flag::Set => {
            pos.x_offset = i32::wrapping_sub(pos.x_offset, pos.x_advance);
            pos.y_offset = i32::wrapping_sub(pos.y_offset, pos.y_advance);
          }
          crate::explicit_answers::Flag::Clear => {}
        }

        pos.x_advance = 0;
        pos.y_advance = 0;
      }
      crate::explicit_answers::MarkClass::Other => {}
    }
  }

  Ok(())
}

fn hide_default_ignorables(
  buffer: &mut hb_buffer_t,
  font_funcs: &mut FontFuncsDispatch<'_, '_>,
) -> Result<(), console_core_never::Never> {
  let hide_default_ignorables_requirements = match Requirements::from(
    buffer.scratch_flags & HB_BUFFER_SCRATCH_FLAG_HAS_DEFAULT_IGNORABLES != 0,
  ) {
    Requirements::Met => Requirements::from(
      !buffer
        .flags
        .contains(BufferFlags::PRESERVE_DEFAULT_IGNORABLES),
    ),
    Requirements::Unmet => Requirements::Unmet,
  };

  match hide_default_ignorables_requirements {
    Requirements::Unmet => return Ok(()),
    Requirements::Met => {}
  }

  match buffer
    .flags
    .includes(BufferFlags::REMOVE_DEFAULT_IGNORABLES)
  {
    Ok(crate::explicit_answers::Membership::Excluded) => {
      let replacement = match buffer.invisible {
        Some(glyph) => Some(glyph),
        None => {
          let Ok(space) = font_funcs.nominal_glyph(u32::from(' '));
          space
        }
      };

      match replacement {
        Some(invisible) => {
          return replace_ignorables(buffer, invisible);
        }
        None => {}
      }
    }
    Ok(crate::explicit_answers::Membership::Included) => {}
  }

  let Ok(()) = buffer.delete_glyphs_inplace(|explicit_argument_0| {
    let Ok(is_default_ignorable) = GlyphInfo::is_default_ignorable(explicit_argument_0);

    matches!(is_default_ignorable, DefaultHandling::Ignorable)
  });

  Ok(())
}

fn propagate_flags(buffer: &mut hb_buffer_t) -> Result<(), console_core_never::Never> {
  use crate::explicit_answers::Membership;

  let keep = match buffer.flags.includes(BufferFlags::PRODUCE_UNSAFE_TO_CONCAT) {
    Ok(Membership::Included) => GlyphFlags::DEFINED_BITS,
    Ok(Membership::Excluded) => GlyphFlags::DEFINED_BITS & !GlyphFlags::UNSAFE_TO_CONCAT.0,
  };
  let Ok(tatweel) = buffer
    .flags
    .includes(BufferFlags::PRODUCE_SAFE_TO_INSERT_TATWEEL);
  let glyphs = match buffer.info_slice_mut() {
    Ok(info) => info,
    Err(limit) => return buffer.record_limit(limit),
  };

  for cluster in glyphs.chunk_by_mut(|left, right| left.cluster == right.cluster) {
    let mut mask =
      cluster.iter().fold(0, |bits, glyph| bits | glyph.mask) & GlyphFlags::DEFINED_BITS;

    match (tatweel, &*cluster) {
      (Membership::Included, [_]) => continue,
      (Membership::Included, _) => {
        match (
          mask & GlyphFlags::UNSAFE_TO_BREAK.0,
          mask & GlyphFlags::SAFE_TO_INSERT_TATWEEL.0,
        ) {
          (0, 0) => {}
          (0, _) => mask |= GlyphFlags::UNSAFE_TO_BREAK.0 | GlyphFlags::UNSAFE_TO_CONCAT.0,
          _ => mask &= !GlyphFlags::SAFE_TO_INSERT_TATWEEL.0,
        }
      }
      (Membership::Excluded, _) => {}
    }

    for glyph in cluster {
      glyph.mask = mask & keep;
    }
  }

  Ok(())
}

static COMMON_FEATURES: &[(Tag, hb_ot_map_feature_flags_t)] = &[
  (
    {
      let Ok(value) = Tag::new(b"abvm");
      value
    },
    F_GLOBAL,
  ),
  (
    {
      let Ok(value) = Tag::new(b"blwm");
      value
    },
    F_GLOBAL,
  ),
  (
    {
      let Ok(value) = Tag::new(b"ccmp");
      value
    },
    F_GLOBAL,
  ),
  (
    {
      let Ok(value) = Tag::new(b"locl");
      value
    },
    F_GLOBAL,
  ),
  (
    {
      let Ok(value) = Tag::new(b"mark");
      value
    },
    F_GLOBAL_MANUAL_JOINERS,
  ),
  (
    {
      let Ok(value) = Tag::new(b"mkmk");
      value
    },
    F_GLOBAL_MANUAL_JOINERS,
  ),
  (
    {
      let Ok(value) = Tag::new(b"rlig");
      value
    },
    F_GLOBAL,
  ),
];

static HORIZONTAL_FEATURES: &[(Tag, hb_ot_map_feature_flags_t)] = &[
  (
    {
      let Ok(value) = Tag::new(b"calt");
      value
    },
    F_GLOBAL,
  ),
  (
    {
      let Ok(value) = Tag::new(b"clig");
      value
    },
    F_GLOBAL,
  ),
  (
    {
      let Ok(value) = Tag::new(b"curs");
      value
    },
    F_GLOBAL,
  ),
  (
    {
      let Ok(value) = Tag::new(b"dist");
      value
    },
    F_GLOBAL,
  ),
  (
    {
      let Ok(value) = Tag::new(b"kern");
      value
    },
    F_GLOBAL_HAS_FALLBACK,
  ),
  (
    {
      let Ok(value) = Tag::new(b"liga");
      value
    },
    F_GLOBAL,
  ),
  (
    {
      let Ok(value) = Tag::new(b"rclt");
      value
    },
    F_GLOBAL,
  ),
];

struct FractionMasks {
  before: u32,
  after: u32,
  fraction: u32,
}

fn mask_fraction(
  buffer: &mut hb_buffer_t,
  i: u64,
  masks: FractionMasks,
) -> Result<u64, crate::BufferLimit> {
  let len = buffer.len;

  let mut start = i;

  let start_steps = 0..start;

  'over__start_step_2: for _start_step in start_steps {
    match Requirements::from(
      ({
        let glyph = buffer.info.glyph_record(u64::wrapping_sub(start, 1))?;
        let Ok(explicit_value) = glyph.general_category();
        explicit_value
      }) == GeneralCategory::DECIMAL_NUMBER,
    ) {
      Requirements::Met => {}
      Requirements::Unmet => break 'over__start_step_2,
    }

    start = u64::wrapping_sub(start, 1);
  }

  let mut end = u64::wrapping_add(i, 1);

  let end_steps = end..len;

  'over__end_step_2: for _end_step in end_steps {
    match Requirements::from(
      ({
        let glyph_end = buffer.info.glyph_record(end)?;
        let Ok(explicit_value) = glyph_end.general_category();
        explicit_value
      }) == GeneralCategory::DECIMAL_NUMBER,
    ) {
      Requirements::Met => {}
      Requirements::Unmet => break 'over__end_step_2,
    }

    end = end.wrapping_add(1);
  }

  let start_alternatives = match Alternatives::from(start == i) {
    Alternatives::Any => Alternatives::Any,
    Alternatives::None => Alternatives::from(end == u64::wrapping_add(i, 1)),
  };

  match start_alternatives {
    Alternatives::Any => {
      match ::core::cmp::Ord::cmp(
        &::core::convert::identity(start),
        &::core::convert::identity(i),
      ) {
        ::core::cmp::Ordering::Equal => {
          let Ok(()) = buffer.unsafe_to_concat(Some(start), Some(u64::wrapping_add(start, 1)));
        }
        ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {}
      }

      match Equality::from(end == u64::wrapping_add(i, 1)) {
        Equality::Equal => {
          let Ok(()) = buffer.unsafe_to_concat(Some(end.wrapping_sub(1)), Some(end));
        }
        Equality::Unequal => {}
      }

      return Ok(i.wrapping_add(1));
    }
    Alternatives::None => {}
  }

  let Ok(()) = buffer.unsafe_to_break(Some(start), Some(end));

  let Ok(indices) = console_core_number_conversion::indices(start..i);

  let glyphs = buffer
    .info
    .get_mut(indices)
    .ok_or(crate::BufferLimit::GlyphIndex)?;

  for info in glyphs {
    info.mask |= masks.before;
  }

  let glyph_i_2 = buffer.info.glyph_record_mut(i)?;
  glyph_i_2.mask |= masks.fraction;

  let Ok(range_2) = console_core_number_conversion::indices(u64::wrapping_add(i, 1)..end);

  let glyphs_2 = buffer
    .info
    .get_mut(range_2)
    .ok_or(crate::BufferLimit::GlyphIndex)?;

  for info in glyphs_2 {
    info.mask |= masks.after;
  }

  Ok(end)
}

fn regional_pair(previous: &GlyphInfo) -> Result<Requirements, console_core_never::Never> {
  let Ok(kind) = previous.is_continuation();
  Ok(
    match Requirements::from(matches!(previous.glyph_id, 0x1F1E6..=0x1F1FF)) {
      Requirements::Met => Requirements::from(!matches!(
        kind,
        crate::explicit_answers::ContinuationClass::Continuation
      )),
      Requirements::Unmet => Requirements::Unmet,
    },
  )
}

fn join_pictograph(buffer: &mut hb_buffer_t, i: u64) -> Result<u64, crate::BufferLimit> {
  let index = i.wrapping_add(1);

  match Requirements::from(index < buffer.len) {
    Requirements::Unmet => return Ok(i),
    Requirements::Met => {}
  }

  let next = buffer.info.glyph_record_mut(index)?;
  let Ok(code) = next.as_codepoint();

  match crate::explicit_answers::Flag::from(
    code.is_emoji_extended_pictographic() == crate::explicit_answers::Pictograph::Extended,
  ) {
    crate::explicit_answers::Flag::Set => {
      let Ok(()) = next.init_unicode_props(&mut buffer.scratch_flags);
      let Ok(()) = next.set_continuation(&mut buffer.scratch_flags);
      Ok(index)
    }
    crate::explicit_answers::Flag::Clear => Ok(i),
  }
}

fn mark_continuation(buffer: &mut hb_buffer_t, i: u64) -> Result<u64, crate::BufferLimit> {
  let info_2 = buffer.info.glyph_record_mut(i)?;
  let Ok(is_zwj) = info_2.is_zwj();

  match is_zwj {
    crate::explicit_answers::ZwjClass::Zwj => {
      let Ok(()) = info_2.set_continuation(&mut buffer.scratch_flags);

      return join_pictograph(buffer, i);
    }
    crate::explicit_answers::ZwjClass::Other => {
      match PatternMatch::from(matches!(info_2.glyph_id, 0xFF9E..=0xFF9F | 0xE0020..=0xE007F)) {
        PatternMatch::Matched => {
          let Ok(()) = info_2.set_continuation(&mut buffer.scratch_flags);
        }
        PatternMatch::Mismatched => match info_2.glyph_id {
          0x2044 => {
            buffer.scratch_flags |= HB_BUFFER_SCRATCH_FLAG_HAS_FRACTION_SLASH;
          }
          _ => {}
        },
      }
    }
  }

  Ok(i)
}

fn replace_ignorables(
  buffer: &mut hb_buffer_t,
  invisible: console_core_font_reading::types::GlyphId,
) -> Result<(), console_core_never::Never> {
  let len = buffer.len;

  let Ok(indices_to) = console_core_number_conversion::indices_to(..len);

  for info in match buffer.info.get_mut(indices_to) {
    Some(element) => element,
    None => return buffer.record_limit(crate::BufferLimit::GlyphIndex),
  } {
    let Ok(is_default_ignorable) = info.is_default_ignorable();

    match is_default_ignorable {
      DefaultHandling::Retained => continue,
      DefaultHandling::Ignorable => {}
    }

    let Ok(invisible_u32) = invisible.to_u32();
    info.glyph_id = invisible_u32;
  }

  Ok(())
}
