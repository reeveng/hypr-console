//! Supplies the calendar's date and month grids from the installed Linux backend.

use std::io;

use console_operating_system_linux::{Effect, calendar};

use crate::month::{self, Day, Grid, Month, Source};

#[derive(Clone, Copy)]
pub(crate) struct LocalCalendar;

impl Source for LocalCalendar {
  type Error = io::Error;

  fn today(&self) -> Result<Day, Self::Error> {
    calendar::today().run(&mut calendar::Local).map(Day::from)
  }

  fn grid(&self, at: Month) -> Result<Grid, Self::Error> {
    let spoken = calendar::month(calendar::Month {
      year: at.year,
      number: at.month,
    })
    .run(&mut calendar::Local)?;
    let Ok(grid) = month::read(&spoken);

    match grid.said.as_str() {
      "" => Err(io::Error::new(
        io::ErrorKind::InvalidData,
        "the month has no title",
      )),
      _titled => Ok(grid),
    }
  }
}
