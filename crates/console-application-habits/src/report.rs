//! Recorder status and Markdown reports understood by Console Notes.

use console_core_arithmetic::WithinLimitsSubtract;
use console_core_iteration::reject::*;
use std::collections::BTreeMap;
use std::fmt::Write;
use std::ops::Range;

use console_operating_system_atomic_writes::LocalFiles;
use console_operating_system_atomic_writes::filesystem::FileSystem;
use console_operating_system_atomic_writes::whole;
use console_operating_system::wall_clock::SystemWallClock;
use console_operating_system::{Effect, run_shared};
use serde::{Deserialize, Serialize};

use crate::activity::{Span, read_history};
use crate::{Failure, Paths, Result, now, stored};

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Recorder {
  pub updated: u64,
  pub interval: u64,
  pub status: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StatusRecord {
  updated: u64,
  interval: u64,
  status: stored::Text<1024>,
}

impl Recorder {
  #[must_use = "this effect does nothing until it is run"]
  pub fn read<Dependency: FileSystem>(
    paths: &Paths,
  ) -> impl Effect<Option<Self>, Failure, Dependency> {
    move |files: &mut Dependency| {
      let record =
        stored::read::<StatusRecord, _>(&paths.runtime.join("status.json"), 4096).run(files)?;
      Ok(record.map(|stored| Self {
        updated: stored.updated,
        interval: stored.interval,
        status: stored.status.0,
      }))
    }
  }
}

pub fn publish(paths: &Paths, recorder: &Recorder) -> Result<()> {
  let bytes = serde_json::to_vec(recorder)?;
  LocalFiles::run(whole(&paths.runtime.join("status.json"), &bytes))?;
  Ok(())
}

#[must_use]
fn label(text: &str) -> core::result::Result<String, console_core_never::Never> {
  Ok(
    text
      .chars()
      .reject(|character| character.is_control())
      .map(|character| match character {
        ':' | ',' | ';' | '%' | '`' | '<' | '>' | '#' => ' ',
        other => other,
      })
      .take(96)
      .collect(),
  )
}

type Lanes = BTreeMap<String, Vec<Range<u64>>>;

fn add_period(
  lanes: &mut Lanes,
  name: &str,
  period: Range<u64>,
) -> core::result::Result<(), console_core_never::Never> {
  let Ok(section) = label(name);
  let lane = lanes.entry(section).or_default();

  match lane
    .last_mut()
    .reject(|previous| previous.end != period.start)
  {
    Some(previous) => previous.end = period.end,
    None => lane.push(period),
  }

  Ok(())
}

fn clipped(
  spans: &[Span],
  range: Range<u64>,
) -> core::result::Result<Lanes, console_core_never::Never> {
  let mut lanes = Lanes::new();

  for span in spans {
    let start = span.start.max(range.start);
    let end = span.end.min(range.end);

    match start.cmp(&end) {
      std::cmp::Ordering::Greater | std::cmp::Ordering::Equal => continue,
      std::cmp::Ordering::Less => {}
    }

    let names = [
      Some(span.activity.app.as_str()),
      span.activity.site.as_deref(),
    ];

    for name in names.into_iter().flatten() {
      let Ok(()) = add_period(&mut lanes, name, start..end);
    }
  }

  Ok(lanes)
}

fn mermaid(spans: &[Span], range: Range<u64>) -> Result<String> {
  let Ok(lanes) = clipped(spans, range);
  let mut document =
    String::from("# Habits\n\nSampled foreground activity. Blank time is unmeasured.\n\n");

  match lanes.len() {
    0 => {
      document.push_str("No foreground activity in this range.\n");
      return Ok(document);
    }
    1.. => {}
  }

  write_lanes(document, lanes)
}

fn write_lanes(mut document: String, lanes: Lanes) -> Result<String> {
  document.push_str("```mermaid\ngantt\n    title Foreground activity\n    dateFormat X\n    axisFormat %b %d %H:%M\n    todayMarker off\n");
  let mut id = 0;

  for (name, periods) in lanes {
    writeln!(document, "    section {name}")?;

    for Range { start, end } in periods {
      id = i32::wrapping_add(id, 1);
      writeln!(
        document,
        "    Focus :t{id}, {start}, {}s",
        u64::wrapping_sub(end, start)
      )?;
    }
  }

  document.push_str("```\n");

  mermaid_with_document(document)
}

fn mermaid_with_document(document: String) -> Result<String> {
  match ::core::cmp::PartialOrd::partial_cmp(&(document.len()), &(45_000)) {
    Some(::core::cmp::Ordering::Greater) => {
      return Err(Box::from(
        "the diagram is too large for Notes. Export a shorter range",
      ));
    }
    Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) | None => {}
  }

  Ok(document)
}

pub fn export(paths: &Paths, requested: u64) -> Result<()> {
  let hours = console_core_arithmetic::checked_in(requested, 1..=720)
    .map_err(|_| "choose between 1 and 720 hours")?;

  let Ok(to) = run_shared(now(), &SystemWallClock);
  let from = to.within_limits_subtract(u64::wrapping_mul(hours, 3600));
  let history = LocalFiles::run(read_history(paths, to))?;
  let document = mermaid(&history, from..to)?;
  print!("{document}");
  Ok(())
}
