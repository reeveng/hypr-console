//! Initial placement for a mapped window. Each optional constraint is an
//! exact match against the launch identity, before later title changes.

use crate::workspace::AbsoluteWorkspace;
use alloc::string::String;
use console_compositor_core::window::Identity;
use console_core_never::Never;
use core::fmt;
use serde::{Deserialize, Serialize};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
  pub app_id: Option<String>,
  pub title: Option<String>,
  pub apply: Placement,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct Placement {
  pub workspace: Option<AbsoluteWorkspace>,
  pub monitor: Option<String>,
  pub floating: Option<bool>,
  pub pinned: Option<bool>,
  pub fullscreen: Option<bool>,
  pub geometry: Option<Geometry>,
  pub tag: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Geometry {
  pub x: i32,
  pub y: i32,
  pub width: i32,
  pub height: i32,
}

#[derive(Debug)]
pub enum InvalidPlacement {
  MissingSelector,
  RequiresFloating,
  NonPositiveDimensions,
  EmptyTag,
}

impl fmt::Display for InvalidPlacement {
  fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::MissingSelector => out.write_str("a window rule must select an app_id or title"),
      Self::RequiresFloating => out.write_str("pinning and geometry require a floating window"),
      Self::NonPositiveDimensions => out.write_str("window dimensions must be positive"),
      Self::EmptyTag => out.write_str("window tag cannot be empty"),
    }
  }
}

impl core::error::Error for InvalidPlacement {}

impl Rule {
  pub fn validate(&self) -> Result<(), InvalidPlacement> {
    match (&self.app_id, &self.title) {
      (None, None) => return Err(InvalidPlacement::MissingSelector),
      (Some(_), _) | (_, Some(_)) => {}
    }

    self.apply.validate()
  }

  pub fn matching(&self, identity: &Identity) -> Result<Option<&Placement>, Never> {
    Ok(
      (matches!(
        (
          self
            .app_id
            .as_ref()
            .is_none_or(|app| app == &identity.app_id),
          self
            .title
            .as_ref()
            .is_none_or(|title| title == &identity.title)
        ),
        (true, true)
      ))
      .then_some(&self.apply),
    )
  }
}

impl Placement {
  pub fn validate(&self) -> Result<(), InvalidPlacement> {
    match (self.floating, self.pinned, self.geometry) {
      (Some(false), Some(true), _) | (Some(false), _, Some(_)) => {
        return Err(InvalidPlacement::RequiresFloating);
      }
      (_, _, Some(Geometry { width: ..=0, .. } | Geometry { height: ..=0, .. })) => {
        return Err(InvalidPlacement::NonPositiveDimensions);
      }
      _ => {}
    }

    match self.tag.as_deref() {
      Some("") => Err(InvalidPlacement::EmptyTag),
      Some(_) | None => Ok(()),
    }
  }
}
