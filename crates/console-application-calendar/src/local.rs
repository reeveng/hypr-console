//! Connect the panel to the platform's calendar.

use std::io;

use console_operating_system_calendar::run_shared;

use crate::month::{Day, Grid, Month, Source};

#[derive(Clone, Copy)]
pub(crate) struct LocalCalendar(pub console_operating_system_calendar_local::LocalCalendar);

impl Source for LocalCalendar {
  type Error = io::Error;

  fn today(&self) -> Result<Day, Self::Error> {
    run_shared(console_operating_system_calendar::today(), &self.0).map(Day::from)
  }

  fn grid(&self, at: Month) -> Result<Grid, Self::Error> {
    let month = console_operating_system_calendar::Month {
      year: at.year,
      number: at.month,
    };

    run_shared(console_operating_system_calendar::grid(month), &self.0)
  }
}
