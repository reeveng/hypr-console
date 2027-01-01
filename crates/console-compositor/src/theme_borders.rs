//! Window border colors from Console's selected palette.

use console_core_color::palette::{PaletteError, WearingError};
use console_core_never::Never;
use console_operating_system_palette::LocalPalette;
use console_device_palette::spent;

use crate::{DispatchResult, Request};

pub struct Colors {
  active: String,
  inactive: String,
  behind: String,
}

impl Colors {
  pub fn current() -> Result<Self, WearingError> {
    let colors = LocalPalette::run(spent())?;
    let color = |role: &'static str| colors.get(role).cloned().ok_or(PaletteError::Absent(role));
    let active = color("pink")?;
    let inactive = color("edge")?;
    let behind = color("night")?;

    Ok(Self {
      active,
      inactive,
      behind,
    })
  }

  #[must_use]
  pub fn hex_pair(&self) -> Result<String, Never> {
    let Self {
      active,
      inactive,
      behind: _,
    } = self;

    Ok(format!("{active} {inactive}"))
  }

  pub fn apply(&self) -> Result<DispatchResult, Never> {
    let Self {
      active,
      inactive,
      behind,
    } = self;

    crate::LocalCompositor::run(crate::request(
      Request::Script,
      &format!(
        r#"hl.config({{ general = {{ ["col.active_border"] = "rgba({active}ff)", ["col.inactive_border"] = "rgba({inactive}ff)" }}, misc = {{ background_color = "rgba({behind}ff)" }} }})"#
      ),
    ))
  }
}
