//! Definitions for specifying variations and typographic features.

use super::Tag;
use core::str::FromStr;

#[doc = " Setting defined by a selector tag and an associated value."]
#[doc = ""]
#[doc = " This type is a generic container for properties that can be activated"]
#[doc = " or defined by a `(Tag, T)` pair where the tag selects the target"]
#[doc = " setting and the generic value of type `T` specifies the value for that"]
#[doc = " setting."]
#[doc = ""]
#[doc = " ## Usage"]
#[doc = " Current usage is for specifying variation axis settings (similar to the"]
#[doc = " CSS property [font-variation-settings](https://developer.mozilla.org/en-US/docs/Web/CSS/font-variation-settings))."]
#[doc = " See [`VariationSetting`]."]
#[doc = ""]
#[doc = " In the future, this will likely also be used for specifying feature settings"]
#[doc = " (analogous to the CSS property [font-feature-settings](https://developer.mozilla.org/en-US/docs/Web/CSS/font-feature-settings))"]
#[doc = " for selecting OpenType [features](https://learn.microsoft.com/en-us/typography/opentype/spec/featuretags)."]
#[derive(Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Setting<T> {
  #[doc = " Tag that specifies the target setting."]
  pub selector: Tag,
  #[doc = " The desired value for the setting."]
  pub value: T,
}

impl<T> Setting<T> {
  #[doc = " Creates a new setting from the given selector tag and its associated"]
  #[doc = " value."]
  #[must_use]
  pub fn new(selector: Tag, value: T) -> core::result::Result<Self, console_core_never::Never> {
    Ok(Self { selector, value })
  }
}

impl<T: Copy> From<&'_ Setting<T>> for Setting<T> {
  fn from(value: &'_ Setting<T>) -> Self {
    *value
  }
}

impl<T> From<(Tag, T)> for Setting<T> {
  fn from(s: (Tag, T)) -> Self {
    Self {
      selector: s.0,
      value: s.1,
    }
  }
}

impl<T: Copy> From<&(Tag, T)> for Setting<T> {
  fn from(s: &(Tag, T)) -> Self {
    Self {
      selector: s.0,
      value: s.1,
    }
  }
}

impl<T> From<(&str, T)> for Setting<T> {
  fn from(s: (&str, T)) -> Self {
    Self {
      selector: match Tag::from_str(s.0) {
        Ok(value) => value,
        Err(_invalid_tag) => Default::default(),
      },
      value: s.1,
    }
  }
}

impl<T: Copy> From<&(&str, T)> for Setting<T> {
  fn from(s: &(&str, T)) -> Self {
    Self {
      selector: match Tag::from_str(s.0) {
        Ok(value) => value,
        Err(_invalid_tag) => Default::default(),
      },
      value: s.1,
    }
  }
}

#[doc = " Type for specifying a variation axis setting in user coordinates."]
#[doc = ""]
#[doc = " The `selector` field should contain a tag that corresponds to a"]
#[doc = " variation axis while the `value` field specifies the desired position"]
#[doc = " on the axis in user coordinates (i.e. within the range defined by"]
#[doc = " the minimum and maximum values of the axis)."]
#[doc = ""]
#[doc = " # Example"]
#[doc = " ```"]
#[doc = " use console_core_font_metrics::{Tag, setting::VariationSetting};"]
#[doc = ""]
#[doc = " // For convenience, a conversion from (&str, f32) is provided."]
#[doc = " let slightly_bolder: VariationSetting = (\"wght\", 720.0).into();"]
#[doc = ""]
#[doc = " let Ok(weight) = Tag::new(b\"wght\");"]
#[doc = " assert_eq!(Ok(slightly_bolder), VariationSetting::new(weight, 720.0));"]
#[doc = " ```"]
pub type VariationSetting = Setting<f32>;
