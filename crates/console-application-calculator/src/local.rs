//! Open Calculator with the number format selected on this host.

use console_core_never::Never;
use console_panel_user_interface::card::Card;

use crate::configuration::{Format, Request};

pub use console_operating_system_calculator::settings;

pub fn card(_asked: &[String]) -> Result<Card, Never> {
  let Ok(format) = number_format();
  crate::card::recoverable(format)
}

pub fn number_format() -> Result<Format, Never> {
  Ok(match settings(Request::Open) {
    Ok(Some(format)) => format,
    Ok(None) => Format::default(),
    Err(fault) => {
      console_core_logging::warn!("Calculator could not load its number format: {fault}");
      Format::default()
    }
  })
}
