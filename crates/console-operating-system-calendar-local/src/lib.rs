//! Select a local calendar implementation for the Cargo target.

use std::io;

use console_core_never::Never;
pub use console_operating_system_calendar::{Calendar, Date, Grid, Month};

#[derive(Clone, Copy)]
pub struct LocalCalendar;

const PROVIDER: Option<&dyn Calendar<Error = io::Error>> = cfg_select! {
  target_os = "linux" => Some(&console_operating_system_linux_calendar::Local),
  _ => None,
};

pub fn local() -> Result<Option<LocalCalendar>, Never> {
  Ok(PROVIDER.map(|_| LocalCalendar))
}

impl Calendar for LocalCalendar {
  type Error = io::Error;

  fn today(&self) -> io::Result<Date> {
    let provider = PROVIDER.ok_or(io::ErrorKind::Unsupported)?;
    provider.today()
  }

  fn grid(&self, at: Month) -> io::Result<Grid> {
    let provider = PROVIDER.ok_or(io::ErrorKind::Unsupported)?;
    provider.grid(at)
  }
}
