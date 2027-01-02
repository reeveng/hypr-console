//! What the store says, added up.
//!
//! Not averages. A mean is what a handheld is like on a good day with fifty
//! quick openings hiding the three that made someone put the device down, and
//! the three are the whole question. So: the middle one, the slow tenth, and
//! the worst there has ever been.
//!
//! Withhold each tail percentile until its sample includes at least one
//! observation in the tail. Each named phase has its own sample count.

use console_core_arithmetic::{OutsideRange, WithinLimitsSubtract, checked_in};
use console_core_never::Never;
use console_core_number_conversion::{Float, fitted, index, toward_zero_u32};
use console_core_schema::{Effect, Identity, Schema};
use console_core_time::{Duration, DurationArithmetic};
use std::cmp::Reverse;
use std::collections::BTreeMap;

use crate::line::{Entry, LoadAverage, milliseconds};

pub const ENOUGH: u32 = 10;

#[derive(Debug, Clone, PartialEq)]
pub struct Spread {
  pub many: u32,
  pub total: Duration,
  pub middle: Duration,
  pub high: Option<Duration>,
  pub p95: Option<Duration>,
  pub p99: Option<Duration>,
  pub worst: Duration,
}

pub const BUSY: f64 = 1.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Quantile(pub f64);

#[derive(Debug, Clone, PartialEq)]
pub struct About {
  pub who: String,
  pub what: String,
  pub waited: Spread,
  pub worst_load: LoadAverage,
  pub marks: Vec<(String, Spread)>,
}

pub fn at_share(sorted: &[Duration], share: Quantile) -> Result<Duration, Never> {
  match sorted.len() {
    0 => return Ok(Duration::ZERO),
    1.. => {}
  }

  let Ok(many) = sorted.len().float();
  let Ok(rank) = toward_zero_u32((share.0 * many).ceil().max(1.0));
  let Ok(listed) = fitted::<_, u32>(sorted.len());
  let Ok(at) = index(rank.min(listed).within_limits_subtract(1));

  Ok(match sorted.get(at).copied() {
    Some(took) => took,
    None => Duration::ZERO,
  })
}

pub fn spread(mut took: Vec<Duration>) -> Result<Spread, Never> {
  took.sort_unstable();

  let Ok(middle) = at_share(&took, Quantile(0.5));
  let Ok(many) = fitted::<_, u32>(took.len());

  let tail = |minimum, share| match checked_in(many, minimum..) {
    Err(OutsideRange(_)) => None,
    Ok(_) => {
      let Ok(value) = at_share(&took, Quantile(share));
      Some(value)
    }
  };

  let worst = match took.last().copied() {
    Some(worst) => worst,
    None => Duration::ZERO,
  };

  Ok(Spread {
    many,
    total: took
      .iter()
      .copied()
      .fold(Duration::ZERO, Duration::within_limits_add),
    middle,
    high: tail(ENOUGH, 0.9),
    p95: tail(20, 0.95),
    p99: tail(100, 0.99),
    worst,
  })
}

pub fn about(entries: &[Entry]) -> Result<Vec<About>, Never> {
  grouped(entries.iter(), |spread| spread.middle)
}

fn grouped<'a>(
  entries: impl Iterator<Item = &'a Entry>,
  rank: fn(&Spread) -> Duration,
) -> Result<Vec<About>, Never> {
  let mut kinds: BTreeMap<(&str, &str), Vec<&Entry>> = BTreeMap::new();

  for entry in entries {
    kinds
      .entry((&entry.who, &entry.what))
      .or_default()
      .push(entry);
  }

  let mut gathered: Vec<About> = kinds
    .into_iter()
    .map(|((who, what), mine)| {
      let Ok(worst) = Identity::<Duration>::SCHEMA
        .maximum_by_key(&mine, |entry| entry.waited)
        .run(&mut ());

      let Ok(waited) = spread(mine.iter().map(|entry| entry.waited).collect());
      let Ok(marks) = stretches(&mine, rank);

      About {
        who: who.to_owned(),
        what: what.to_owned(),
        waited,
        worst_load: worst.map_or(LoadAverage(0.0), |entry| entry.load),
        marks,
      }
    })
    .collect();
  gathered.sort_by_key(|about| Reverse(rank(&about.waited)));

  Ok(gathered)
}

fn stretches(
  entries: &[&Entry],
  rank: fn(&Spread) -> Duration,
) -> Result<Vec<(String, Spread)>, Never> {
  let mut named: BTreeMap<&str, Vec<Duration>> = BTreeMap::new();

  for entry in entries {
    for (name, took) in &entry.marks {
      named.entry(name).or_default().push(*took);
    }
  }

  let mut all: Vec<(String, Spread)> = named
    .into_iter()
    .map(|(name, took)| {
      let Ok(held) = spread(took);

      (name.to_owned(), held)
    })
    .collect();
  all.sort_by_key(|(_, spread)| Reverse(rank(spread)));

  Ok(all)
}

fn hotspot_sample(entry: &Entry) -> Result<Option<&Entry>, Never> {
  Ok(match entry.what.as_str() {
    "shown" => None,
    "interaction" => {
      let Ok(paint) = crate::observation::number(entry, "painting_ns");
      paint.map(|_| entry)
    }
    _ => Some(entry),
  })
}

#[doc = "Rank recorded waits and separately rank late frames, which can overlap input records."]
pub fn hotspots(entries: &[Entry]) -> Result<String, Never> {
  let samples = entries.iter().flat_map(|entry| {
    let Ok(sample) = hotspot_sample(entry);
    sample
  });
  let Ok(rows) = grouped(samples, |spread| spread.total);
  let mut tables = HotspotTables::default();

  for row in rows {
    let Ok(()) = match row.what.as_str() {
      "frame" => row.append_to(&mut tables.late, "Late frames only"),
      _ => row.append_to(&mut tables.waits, "Recorded waits"),
    };
  }

  tables.render()
}

#[derive(Default)]
struct HotspotTables {
  waits: String,
  late: String,
}

impl HotspotTables {
  fn render(mut self) -> Result<String, Never> {
    match (self.waits.len(), self.late.len()) {
      (0, 0) => Ok("No timed waits or late frames in this window.\n".to_owned()),
      (0, _) => Ok(self.late),
      (_, 0) => Ok(self.waits),
      _ => {
        self.waits.push('\n');
        self.waits.push_str(&self.late);
        Ok(self.waits)
      }
    }
  }
}

impl About {
  fn append_to(&self, table: &mut String, heading: &str) -> Result<(), Never> {
    match table.len() {
      0 => table.push_str(&format!(
        "{heading} by cumulative time (ms)\n       total        n        p50        p95        p99        max  operation / phase\n"
      )),
      1.. => {}
    }

    let Ok(values) = self.waited.columns();
    table.push_str(&format!("{values}  {:?} {:?}\n", self.who, self.what));

    for (phase, spread) in &self.marks {
      let Ok(times) = spread.columns();
      table.push_str(&format!("{times}      {phase:?}\n"));
    }

    Ok(())
  }
}

impl Spread {
  fn columns(&self) -> Result<String, Never> {
    let tail = |value| match value {
      Some(duration) => {
        let Ok(ms) = milliseconds(duration);
        format!("{ms:.3}")
      }
      None => "-".to_owned(),
    };
    let Ok(total) = milliseconds(self.total);
    let Ok(middle) = milliseconds(self.middle);
    let Ok(worst) = milliseconds(self.worst);
    Ok(format!(
      "{total:12.3} {:8} {middle:10.3} {:>10} {:>10} {worst:10.3}",
      self.many,
      tail(self.p95),
      tail(self.p99)
    ))
  }
}

pub fn summarize(about: &About) -> Result<String, Never> {
  let Ok(middle) = milliseconds(about.waited.middle);
  let Ok(worst) = milliseconds(about.waited.worst);
  let slow = match about.waited.high {
    Some(high) => {
      let Ok(high_2) = milliseconds(high);

      format!(", slow tenth {high:.0}ms", high = high_2)
    }
    None => String::new(),
  };

  let mut said = format!(
    "{} {} \u{2014} {} of them, middle {middle:.0}ms{slow}, worst {worst:.0}ms\n",
    about.who, about.what, about.waited.many,
  );

  match ::core::cmp::PartialOrd::partial_cmp(&(about.worst_load.0), &(BUSY)) {
    Some(::core::cmp::Ordering::Greater | ::core::cmp::Ordering::Equal) => {
      said.pop();
      said.push_str(&format!(", on a machine at {:.1}\n", about.worst_load.0));
    }
    Some(::core::cmp::Ordering::Less) | None => {}
  }

  for (name, spread) in &about.marks {
    let Ok(middle_2) = milliseconds(spread.middle);
    let Ok(over) = summarize_for_spread(spread);

    said.push_str(&format!(
      "    {name:16} {middle:>8.1}ms{over}\n",
      middle = middle_2
    ));
  }

  Ok(said)
}

fn summarize_for_spread(spread: &Spread) -> Result<String, Never> {
  Ok(match spread.worst.checked_sub(spread.middle) {
    Some(over) => {
      let Ok(over_2) = milliseconds(over);

      match ::core::cmp::PartialOrd::partial_cmp(&(over_2), &(1.0)) {
        Some(::core::cmp::Ordering::Greater | ::core::cmp::Ordering::Equal) => {
          let Ok(worst_2) = milliseconds(spread.worst);

          format!("   worst {worst:.0}ms", worst = worst_2)
        }
        Some(::core::cmp::Ordering::Less) | None => String::new(),
      }
    }
    None => String::new(),
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::line::UptimeSeconds;
  use std::error::Error;

  type Opening<'a> = (&'a str, u64, &'a [(&'a str, u64)]);

  fn waits(milliseconds: &[u64]) -> Result<Vec<Duration>, Never> {
    Ok(
      milliseconds
        .iter()
        .map(|each| Duration::from_millis(*each))
        .collect(),
    )
  }

  fn openings(rows: &[Opening<'_>]) -> Result<Vec<Entry>, Never> {
    Ok(
      rows
        .iter()
        .map(|(who, waited, marks)| Entry {
          at: 0,
          up: UptimeSeconds(0.0),
          load: LoadAverage(0.0),
          who: who.to_string(),
          what: "opening".to_string(),
          waited: Duration::from_millis(*waited),
          marks: marks
            .iter()
            .map(|(name, took)| ((*name).to_string(), Duration::from_millis(*took)))
            .collect(),
          notes: Vec::new(),
        })
        .collect(),
    )
  }

  #[test]
  fn hotspots_rank_repeated_costs_and_only_count_observed_phases() -> Result<(), Box<dyn Error>> {
    let Ok(mut entries) = openings(&[
      ("rare", 10, &[]),
      ("often", 7, &[("steady", 3), ("once", 4)]),
      ("often", 6, &[("steady", 3)]),
    ]);

    for said in [
      r#"{"at":1,"who":"test","what":"shown","waited":2000}"#,
      r#"{"at":1,"who":"test","what":"frame","waited":50}"#,
      r#"{"at":1,"who":"old","what":"interaction","waited":90}"#,
    ] {
      let Ok(entry) = crate::line::read(said);
      let sample = entry.ok_or("invalid test entry")?;
      entries.push(sample);
    }

    let Ok(table) = hotspots(&entries);
    let rows: Vec<_> = table
      .lines()
      .flat_map(|line| {
        let (values, name) = line.split_once('"')?;
        let mut columns = values.split_whitespace();
        let total = columns.next()?;
        let count = columns.next()?;
        Some((total, count, name))
      })
      .collect();
    assert_eq!(
      rows,
      [
        ("13.000", "2", "often\" \"opening\""),
        ("6.000", "2", "steady\""),
        ("4.000", "1", "once\""),
        ("10.000", "1", "rare\" \"opening\""),
        ("50.000", "1", "test\" \"frame\""),
      ]
    );
    Ok(())
  }

  #[test]
  fn hotspot_tails_require_enough_samples_and_use_nearest_rank() {
    for (count, p95, p99) in [
      (19, None, None),
      (20, Some(19), None),
      (99, Some(95), None),
      (100, Some(95), Some(99)),
    ] {
      let Ok(stats) = spread((1..=count).rev().map(Duration::from_millis).collect());
      assert_eq!(stats.p95, p95.map(Duration::from_millis));
      assert_eq!(stats.p99, p99.map(Duration::from_millis));
    }
  }

  #[test]
  fn the_share_is_one_of_the_waits_and_not_a_number_between_two() {
    let Ok(sorted) = waits(&[10, 20, 30, 40]);

    assert_eq!(
      at_share(&sorted, Quantile(0.5)),
      Ok(Duration::from_millis(20))
    );
    assert_eq!(
      at_share(&sorted, Quantile(0.9)),
      Ok(Duration::from_millis(40))
    );
    assert_eq!(
      at_share(&sorted, Quantile(0.0)),
      Ok(Duration::from_millis(10))
    );
  }

  #[test]
  fn nothing_waited_for_is_no_time_at_all() {
    assert_eq!(at_share(&[], Quantile(0.5)), Ok(Duration::ZERO));

    let Ok(nothing) = spread(Vec::new());

    assert_eq!(nothing.many, 0);
  }

  #[test]
  fn the_slow_tenth_is_withheld_until_there_are_ten_to_take_it_from() {
    let Ok(nine_waits) = waits(&[1, 2, 3, 4, 5, 6, 7, 8, 9]);
    let Ok(ten_waits) = waits(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 100]);
    let Ok(nine) = spread(nine_waits);
    let Ok(ten) = spread(ten_waits);

    assert_eq!(nine.high, None);
    assert_eq!(ten.high, Some(Duration::from_millis(9)));
    assert_eq!(ten.middle, Duration::from_millis(5));
    assert_eq!(ten.worst, Duration::from_millis(100));
  }

  #[test]
  fn the_surfaces_are_ordered_by_the_middle_and_not_by_the_worst() {
    let Ok(entries) = openings(&[
      ("launcher", 400, &[]),
      ("launcher", 420, &[]),
      ("notifications-panel", 90, &[]),
      ("notifications-panel", 3000, &[]),
    ]);
    let Ok(gathered) = about(&entries);
    let named: Vec<&str> = gathered
      .iter()
      .map(|surface| surface.who.as_str())
      .collect();

    assert_eq!(named, ["launcher", "notifications-panel"]);
  }

  #[test]
  fn the_stretches_are_ordered_by_which_of_them_is_the_slow_one() -> Result<(), Box<dyn Error>> {
    let Ok(entries) = openings(&[
      (
        "launcher",
        400,
        &[("press", 10), ("gtk", 130), ("placed", 240)],
      ),
      (
        "launcher",
        380,
        &[("press", 12), ("gtk", 120), ("placed", 230)],
      ),
    ]);
    let Ok(gathered) = about(&entries);
    let launcher = gathered.first().ok_or("nothing was gathered")?;
    let named: Vec<&str> = launcher
      .marks
      .iter()
      .map(|(name, _)| name.as_str())
      .collect();

    assert_eq!(named, ["placed", "gtk", "press"]);

    Ok(())
  }

  #[test]
  fn a_stretch_that_only_some_openings_had_is_counted_over_those() -> Result<(), Box<dyn Error>> {
    let Ok(entries) = openings(&[
      ("launcher", 400, &[("gtk", 100)]),
      ("launcher", 700, &[("gtk", 100), ("screen", 300)]),
    ]);
    let Ok(gathered) = about(&entries);
    let launcher = gathered.first().ok_or("nothing was gathered")?;
    let screen = launcher
      .marks
      .iter()
      .find_map(|(name, distribution)| match name.as_str() {
        "screen" => Some(distribution),
        _ => None,
      })
      .ok_or("no wait for the screen")?;

    assert_eq!(screen.many, 1);
    assert_eq!(screen.middle, Duration::from_millis(300));

    Ok(())
  }

  #[test]
  fn a_worst_that_happened_while_the_machine_was_busy_says_so() -> Result<(), Box<dyn Error>> {
    let Ok(mut entries) = openings(&[("launcher", 148, &[]), ("launcher", 1007, &[])]);

    let busy = entries.last_mut().ok_or("missing slow opening")?;
    busy.load = LoadAverage(5.2);

    let Ok(gathered) = about(&entries);
    let launcher = gathered.first().ok_or("nothing was gathered")?;
    let Ok(said) = summarize(launcher);

    let _parts = said
      .split_once("worst 1007ms, on a machine at 5.2")
      .ok_or_else(|| said.clone())?;

    Ok(())
  }

  #[test]
  fn a_worst_on_a_quiet_machine_is_told_without_a_word_about_the_machine()
  -> Result<(), Box<dyn Error>> {
    let Ok(entries) = openings(&[("launcher", 148, &[])]);
    let Ok(gathered) = about(&entries);
    let launcher = gathered.first().ok_or("nothing was gathered")?;
    let Ok(said) = summarize(launcher);

    assert_eq!(said.find("on a machine"), None, "{said}");

    Ok(())
  }

  #[test]
  fn who_waited_for_what_is_what_makes_two_lines_the_same_kind() -> Result<(), Box<dyn Error>> {
    let Ok(mut entries) = openings(&[("launcher", 400, &[]), ("launcher", 900, &[])]);

    let list = entries.last_mut().ok_or("missing second opening")?;
    list.what = "list".to_string();

    let Ok(gathered) = about(&entries);

    assert_eq!(gathered.len(), 2);
    Ok(())
  }
}
