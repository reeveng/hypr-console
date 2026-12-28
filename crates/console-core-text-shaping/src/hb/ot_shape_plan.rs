use alloc::boxed::Box;
use alloc::vec::Vec;
use core::any::Any;

use crate::ShaperInstance;
use crate::hb::common::HB_FEATURE_GLOBAL_END;
use crate::hb::common::HB_FEATURE_GLOBAL_START;

use super::aat::map::*;
use super::face::Tracking;
use super::ot_map::*;
use super::ot_shape::*;
use super::ot_shaper::*;
use super::{Direction, Feature, Language, Script, Shaper, hb_mask_t};

#[doc = " A reusable plan for shaping a text buffer."]
#[cfg_attr(
  dylint_lib = "explicit048_no_unreal_state",
  expect(
    explicit048_no_unreal_state,
    reason = "Script, language and shaper data are optional independently of feature masks, glyph classes, mark processing and substitution support"
  )
)]
pub struct ShapePlan {
  pub(crate) direction: Direction,
  pub(crate) script: Option<Script>,
  pub(crate) language: Option<Language>,
  pub(crate) shaper: &'static hb_ot_shaper_t,
  pub(crate) ot_map: hb_ot_map_t,
  pub(crate) aat_map: AatMap,
  pub(crate) data: Option<Box<dyn Any + Send + Sync>>,

  pub(crate) frac_mask: hb_mask_t,
  pub(crate) numr_mask: hb_mask_t,
  pub(crate) dnom_mask: hb_mask_t,
  pub(crate) rtlm_mask: hb_mask_t,
  pub(crate) kern_mask: hb_mask_t,

  pub(crate) requested_kerning: bool,
  pub(crate) has_frac: bool,
  pub(crate) has_vert: bool,
  pub(crate) has_gpos_mark: bool,
  pub(crate) zero_marks: bool,
  pub(crate) fallback_glyph_classes: bool,
  pub(crate) fallback_mark_positioning: bool,
  pub(crate) adjust_mark_positioning_when_zeroing: bool,

  pub(crate) positioning: Positioning,
  pub(crate) apply_morx: bool,
  pub(crate) tracking: Tracking,

  pub(crate) user_features: Vec<Feature>,
}

pub trait AnyFont {
  fn with_font<F, R>(&self, f: F) -> R
  where
    F: FnOnce(Option<&Shaper>) -> R;
}

impl AnyFont for Shaper<'_> {
  fn with_font<F, R>(&self, f: F) -> R
  where
    F: FnOnce(Option<&Shaper>) -> R,
  {
    f(Some(self))
  }
}

impl AnyFont for crate::font::FontInstance {
  fn with_font<F, R>(&self, f: F) -> R
  where
    F: FnOnce(Option<&Shaper>) -> R,
  {
    let Ok(hb_font) = Shaper::from_font(self);
    f(hb_font.as_ref())
  }
}

impl ShapePlan {
  #[doc = " Returns a plan that can be used for shaping any buffer with the"]
  #[doc = " provided properties."]
  pub fn new(
    font: &impl AnyFont,
    direction: Direction,
    script: Option<Script>,
    language: Option<&Language>,
    user_features: &[Feature],
  ) -> Result<Self, crate::BufferLimit> {
    match direction {
      Direction::Invalid => return Err(crate::BufferLimit::InvalidPlan),
      Direction::LeftToRight
      | Direction::RightToLeft
      | Direction::TopToBottom
      | Direction::BottomToTop => {}
    }

    font.with_font(|candidate| {
      let shaper = candidate.ok_or(crate::BufferLimit::InvalidPlan)?;
      let Ok(mut planner) = hb_ot_shape_planner_t::new(shaper, direction, script, language);
      let Ok(()) = planner.collect_features(user_features);
      let Ok(plan) = planner.compile(user_features);
      Ok(plan)
    })
  }

  pub(crate) fn data<T: 'static>(&self) -> Result<&T, crate::BufferLimit> {
    self
      .data
      .as_ref()
      .and_then(|value| value.downcast_ref())
      .ok_or(crate::BufferLimit::InvalidPlan)
  }

  #[doc = " The direction of the text."]
  #[must_use]
  pub fn direction(&self) -> core::result::Result<Direction, console_core_never::Never> {
    Ok(self.direction)
  }

  #[doc = " The script of the text."]
  #[must_use]
  pub fn script(&self) -> core::result::Result<Option<Script>, console_core_never::Never> {
    Ok(self.script)
  }

  #[doc = " The language of the text."]
  #[must_use]
  pub fn language(&self) -> core::result::Result<Option<&Language>, console_core_never::Never> {
    Ok(self.language.as_ref())
  }
}

#[doc = " A key used for selecting a shape plan."]
pub struct ShapePlanKey<'a> {
  script: Option<Script>,
  direction: Direction,
  language: Option<&'a Language>,
  feature_variations: [Option<u32>; 2],
  features: &'a [Feature],
}

impl<'a> ShapePlanKey<'a> {
  #[doc = " Creates a new shape plan key with the given script and direction."]
  #[must_use]
  pub fn new(
    script: Option<Script>,
    direction: Direction,
  ) -> core::result::Result<Self, console_core_never::Never> {
    Ok(Self {
      script,
      direction,
      language: None,
      feature_variations: [None; 2],
      features: &[],
    })
  }

  #[doc = " Sets the language to use for this shape plan key."]
  #[must_use]
  pub fn language(
    mut self,
    language: Option<&'a Language>,
  ) -> core::result::Result<Self, console_core_never::Never> {
    self.language = language;

    Ok(self)
  }

  #[doc = " Sets the instance to use for this shape plan key."]
  #[must_use]
  pub fn instance(
    mut self,
    instance: Option<&ShaperInstance>,
  ) -> core::result::Result<Self, console_core_never::Never> {
    self.feature_variations = match instance.map(|instance_2| instance_2.feature_variations) {
      ::core::option::Option::Some(present) => present,
      ::core::option::Option::None => [::core::option::Option::None; 2],
    };

    Ok(self)
  }

  #[doc = " Sets the features to use for this shape plan key."]
  #[must_use]
  pub fn features(
    mut self,
    features: &'a [Feature],
  ) -> core::result::Result<Self, console_core_never::Never> {
    self.features = features;

    Ok(self)
  }

  #[doc = " Returns true if this key is a match for the given shape plan."]
  #[must_use]
  pub fn matches(
    &self,
    plan: &ShapePlan,
  ) -> core::result::Result<crate::explicit_answers::GlyphMatch, console_core_never::Never> {
    use crate::explicit_answers::{FeatureComparison, GlyphMatch};
    let Ok(variations) = plan.ot_map.feature_variations();
    let requested = (
      self.script,
      self.direction,
      self.language,
      &self.feature_variations,
    );
    let planned = (
      plan.script,
      plan.direction,
      plan.language.as_ref(),
      variations,
    );

    match console_core_computer_concepts::Equality::from(requested == planned) {
      console_core_computer_concepts::Equality::Unequal => Ok(GlyphMatch::Mismatched),
      console_core_computer_concepts::Equality::Equal => {
        let Ok(comparison) = features_equivalent(self.features, &plan.user_features);
        Ok(GlyphMatch::from(
          comparison == FeatureComparison::Equivalent,
        ))
      }
    }
  }
}

#[must_use]
fn features_equivalent(
  features_a: &[Feature],
  features_b: &[Feature],
) -> core::result::Result<crate::explicit_answers::FeatureComparison, console_core_never::Never> {
  let Ok(fixed_index) = console_core_number_conversion::fixed_index(features_a.len());

  match console_core_computer_concepts::Equality::from(
    fixed_index == {
      let Ok(length) = console_core_number_conversion::fixed_index(features_b.len());
      length
    },
  ) {
    console_core_computer_concepts::Equality::Unequal => {
      return Ok(crate::explicit_answers::FeatureComparison::from(false));
    }
    console_core_computer_concepts::Equality::Equal => {}
  }

  for (a, b) in features_a.iter().zip(features_b) {
    let alternatives =
      match crate::explicit_answers::Alternatives::from((&a.tag, &a.value) != (&b.tag, &b.value))
      {
        crate::explicit_answers::Alternatives::Any => crate::explicit_answers::Alternatives::Any,
        crate::explicit_answers::Alternatives::None => {
          crate::explicit_answers::Alternatives::from(
            (matches!(
              (a.start, a.end),
              (HB_FEATURE_GLOBAL_START, HB_FEATURE_GLOBAL_END)
            )) != (matches!(
              (b.start, b.end),
              (HB_FEATURE_GLOBAL_START, HB_FEATURE_GLOBAL_END)
            )),
          )
        }
      };

    match alternatives {
      crate::explicit_answers::Alternatives::Any => {
        return Ok(crate::explicit_answers::FeatureComparison::from(false));
      }
      crate::explicit_answers::Alternatives::None => {}
    }
  }

  Ok(crate::explicit_answers::FeatureComparison::from(true))
}

#[cfg(test)]
mod tests {
  use super::ShapePlan;

  #[test]
  fn test_shape_plan_is_send_and_sync() {
    fn ensure_send_and_sync<T: Send + Sync>(
      _: core::marker::PhantomData<T>,
    ) -> Result<(), console_core_never::Never> {
      Ok(())
    }

    let Ok(()) = ensure_send_and_sync(core::marker::PhantomData::<ShapePlan>);
  }
}
