//! Select a local calendar implementation for the Cargo target.

use std::io;

use console_core_never::Never;
pub use console_operating_system_calendar::{Calendar, Date, Grid, Month};

#[derive(Clone, Copy)]
pub struct LocalCalendar;

pub fn local() -> Result<Option<LocalCalendar>, Never> {
  cfg_select! {
    target_os = "linux" => Ok(Some(LocalCalendar)),
    _ => Ok(None),
  }
}

impl Calendar for LocalCalendar {
  type Error = io::Error;

  fn today(&self) -> io::Result<Date> {
    cfg_select! {
      target_os = "linux" => console_operating_system_calendar_linux::Local.today(),
      _ => Err(io::ErrorKind::Unsupported.into()),
    }
  }

  fn grid(&self, at: Month) -> io::Result<Grid> {
    cfg_select! {
      target_os = "linux" => console_operating_system_calendar_linux::Local.grid(at),
      _ => {
        let _ = at;
        Err(io::ErrorKind::Unsupported.into())
      }
    }
  }
}
