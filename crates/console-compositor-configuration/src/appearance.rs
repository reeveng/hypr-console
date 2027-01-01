//! Tiling margins and border colors resolved against the active theme.
use console_core_never::Never;

#[derive(Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TilingAppearance {
  pub inset: u8,
  pub border_width: u8,
  pub active_border: BorderColor,
  pub inactive_border: BorderColor,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BorderColor {
  Themed,
  Specified([u8; 3]),
}

impl<'de> serde::Deserialize<'de> for BorderColor {
  fn deserialize<D: serde::Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
    <[u8; 3] as serde::Deserialize>::deserialize(decoder).map(Self::Specified)
  }
}

impl BorderColor {
  pub fn resolve(self, themed: [u8; 3]) -> Result<[u8; 3], Never> {
    Ok(match self {
      Self::Specified(rgb) => rgb,
      Self::Themed => themed,
    })
  }
}

impl TilingAppearance {
  pub fn borderless() -> Result<Self, Never> {
    Ok(Self {
      inset: 0,
      border_width: 0,
      ..Self::default()
    })
  }
}

impl Default for TilingAppearance {
  fn default() -> Self {
    Self {
      inset: 3,
      border_width: 3,
      active_border: BorderColor::Themed,
      inactive_border: BorderColor::Themed,
    }
  }
}
