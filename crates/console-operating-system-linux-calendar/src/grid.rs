//! glibc numbers weekdays relative to the locale's week origin. Its names
//! are always listed starting with Sunday, independently of that origin.
use super::{Grid, LocalPlaces, Locations, Month, Program, output};
use std::io;

fn invalid() -> io::Error {
  io::Error::new(
    io::ErrorKind::InvalidData,
    "invalid calendar locale or month",
  )
}

fn first(origin: Option<&str>, number: Option<&str>) -> io::Result<u8> {
  let position = number.and_then(|word| word.parse::<u8>().ok());
  match (origin, position) {
    (Some("19971130"), Some(1)) => Ok(6),
    (Some("19971130"), Some(day @ 2..=7)) => day.checked_sub(2).ok_or_else(invalid),
    (Some("19971201"), Some(day @ 1..=7)) => day.checked_sub(1).ok_or_else(invalid),
    _ => Err(invalid()),
  }
}

type LocaleKey = [Option<std::ffi::OsString>; 5];

struct Labels {
  weekdays: [String; 7],
  months: [String; 12],
  first: u8,
}

thread_local! {
  static CURRENT: std::cell::Cell<Option<(LocaleKey, Labels)>> = const { std::cell::Cell::new(None) };
}

/// Only a successful locale read is cached. A change to the process locale
/// replaces this reader's single entry on the next request.
pub(super) fn local(at: Month) -> io::Result<Grid> {
  let key = ["LC_ALL", "LC_TIME", "LC_CTYPE", "LANG", "LOCPATH"].map(|variable| {
    let Ok(value) = LocalPlaces.variable(variable);
    value
  });
  let labels = match CURRENT.take() {
    Some((previous, labels)) if previous == key => labels,
    _ => {
      let text = output(
        Program::Locale,
        &["week-1stday", "first_weekday", "abday", "alt_mon"],
      )?;
      Labels::read(&text)?
    }
  };
  let result = labels.grid(at);
  CURRENT.set(Some((key, labels)));
  result
}

fn names<const N: usize>(text: Option<&str>) -> io::Result<[String; N]> {
  let mut fields = text.ok_or_else(invalid)?.split(';');
  let mut names = [const { String::new() }; N];
  for name in &mut names {
    *name = match fields.next() {
      Some("") | None => return Err(invalid()),
      Some(value) => value.to_owned(),
    };
  }
  match fields.next() {
    Some(_) => Err(invalid()),
    None => Ok(names),
  }
}

impl Labels {
  fn read(labels: &str) -> io::Result<Self> {
    let mut lines = labels.lines();
    let first = first(lines.next(), lines.next())?;
    let mut weekdays = names::<7>(lines.next())?;
    weekdays.rotate_left(1);
    let months = names(lines.next())?;
    match lines.next() {
      None => Ok(Self {
        weekdays,
        months,
        first,
      }),
      Some(_) => Err(invalid()),
    }
  }

  fn grid(&self, at: Month) -> io::Result<Grid> {
    let month = u8::try_from(at.number).map_err(|_| invalid())?;
    let offset = month.checked_sub(1).ok_or_else(invalid)?;
    let name = self.months.get(usize::from(offset)).ok_or_else(invalid)?;
    at.gregorian(
      format!("{name} {}", at.year),
      self.weekdays.clone(),
      self.first,
    )
    .map_err(|_| invalid())
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  const LABELS: &str =
    "Su;Mo;Tu;We;Th;Fr;Sa\nJan;Feb;Mar;Apr;May;Jun;Jul;Aug;Sep;October;Nov;Dec";
  const OCTOBER: Month = Month {
    year: 2026,
    number: 10,
  };

  #[test]
  fn labels_and_dates_move_together() -> io::Result<()> {
    for (origin, first, label, offset) in [
      (19971130, 1, "Su", 4),
      (19971130, 2, "Mo", 3),
      (19971201, 1, "Mo", 3),
      (19971130, 7, "Sa", 5),
    ] {
      let grid = Labels::read(&format!("{origin}\n{first}\n{LABELS}"))?.grid(OCTOBER)?;
      assert_eq!(grid.said, "October 2026");
      assert_eq!(grid.weekdays.first().map(String::as_str), Some(label));
      assert_eq!(
        grid
          .weeks
          .first()
          .and_then(|row| row.get(offset))
          .map(String::as_str),
        Some("1")
      );
      assert!(grid.weeks.iter().all(|row| row.len() == 7));
    }
    Ok(())
  }

  #[test]
  fn incomplete_or_unknown_conventions_are_refused() {
    for prefix in ["", "19971130\n8\n", "0\n1\n", "19971130\n1\nSun\n"] {
      assert!(Labels::read(&format!("{prefix}{LABELS}")).is_err());
    }
  }

  #[test]
  fn local_month_uses_the_installed_locale() -> io::Result<()> {
    use crate::{Calendar, Local};
    let grid = Local.grid(OCTOBER)?;
    assert_eq!(grid.weekdays.len(), 7);
    Ok(())
  }
}
