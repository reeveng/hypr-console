//! Connects the calculator's settings to the installed Linux configuration service.

use console_core_never::Never;
use console_operating_system_linux::Effect;
use console_operating_system_linux::configuration::{RecordLocation, UserStore, for_user};
use console_panel_user_interface::card::Card;

use crate::configuration::{self, APPLICATION, Error, Format, RECORD, Request};

pub fn settings(request: Request) -> Result<Format, Error> {
  let mut file = for_user(RecordLocation {
    application: APPLICATION,
    record: RECORD,
  })
  .run(&mut UserStore)?;

  configuration::run(request).run(&mut file)
}

pub fn card(_asked: &[String]) -> Result<Card, Never> {
  let format = match settings(Request::Open) {
    Ok(format) => format,
    Err(fault) => {
      console_core_logging::warn!("Calculator could not load its number format: {fault}");
      Format::default()
    }
  };

  crate::card_with_format(format)
}
