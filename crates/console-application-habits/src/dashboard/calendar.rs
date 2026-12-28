//! Local calendar boundaries keep charts aligned on daylight-saving days.

use console_core_arithmetic::WithinLimits;
use console_core_arithmetic::WithinLimitsAdd;
use console_core_computer_concepts::Equality;
use console_operating_system::Effect;
use console_operating_system::calendar::{Local, format_dates};
use console_panel_user_interface::activity::Period;

use crate::Result;

const DAYS: u32 = 30;
pub const CURRENT_DAY: u32 = {
  let Ok(value) = WithinLimits(DAYS).subtract(1);
  value
};

pub struct Day {
  pub start: u64,
  pub end: u64,
  pub iso: String,
  pub weekday: String,
  pub month: String,
  pub number: String,
  pub title: String,
}

impl Day {
  pub fn ticks(&self, hours: impl IntoIterator<Item = u8>) -> Result<Vec<(u64, String)>> {
    let times = hours
      .into_iter()
      .map(|hour| format!("{} {hour:02}:00", self.iso));
    let output = format_dates(times, "%s|%H:%M").run(&mut Local)?;
    output
      .lines()
      .map(|line| {
        let (time, label) = line.split_once('|').ok_or("calendar tick unavailable")?;
        let checked_value = time.parse()?;
        Ok((checked_value, label.to_owned()))
      })
      .collect()
  }
}

pub fn local_days(at: u64) -> Result<Vec<Day>> {
  let today = format_dates([format!("@{at}")], "%F").run(&mut Local)?;
  let today_2 = today.trim();
  let mut days = local_days_format_dates(today_2)?;

  let sentinel = local_days_sentinel(&mut days)?;
  let mut end = sentinel.start;

  for day in days.iter_mut().rev() {
    day.end = end;
    end = day.start;
  }

  Ok(days)
}

fn local_days_format_dates(today_2: &str) -> Result<Vec<Day>> {
  let lines = (0..DAYS)
    .rev()
    .map(|offset| format!("{today} 00:00 {offset} days ago", today = today_2))
    .chain([format!("{today} 00:00 1 day", today = today_2)]);
  let output = format_dates(lines, "%s|%F|%a|%b|%-d|%A, %B %-d").run(&mut Local)?;
  let days = output
    .lines()
    .map(|line| {
      let fields: Vec<_> = line.split('|').collect();

      let [seconds, iso, weekday, month, number, title] = match <[&str; 6]>::try_from(fields) {
        Ok(fields_2) => fields_2,
        Err(_fields) => return Err(Box::from("calendar day unavailable")),
      };

      let start = seconds.parse()?;
      Ok(Day {
        start,
        end: 0,
        iso: String::from(iso),
        weekday: String::from(weekday),
        month: String::from(month),
        number: String::from(number),
        title: String::from(title),
      })
    })
    .collect::<Result<Vec<_>>>()?;
  Ok(days)
}

fn local_days_sentinel(days: &mut Vec<Day>) -> Result<Day> {
  let received = u32::try_from(days.len())?;

  match Equality::from(received == DAYS.within_limits_add(1)) {
    Equality::Equal => {}
    Equality::Unequal => return Err(Box::from("calendar has an incomplete date range")),
  }

  let sentinel = days.pop().ok_or("calendar end unavailable")?;
  Ok(sentinel)
}

pub fn time_range(Period { start, end }: Period) -> Result<String> {
  let output = format_dates([format!("@{start}"), format!("@{end}")], "%H:%M").run(&mut Local)?;
  Ok(output.lines().collect::<Vec<_>>().join("–"))
}
