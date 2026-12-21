//! Recorder status and Markdown reports understood by Console Notes.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::ops::Range;

use console_core_atomic_writes::LocalFiles;
use console_core_atomic_writes::filesystem::FileSystem;
use console_core_atomic_writes::whole;
use console_operating_system_linux::{Effect, run_shared};
use console_operating_system_wall_clock_local::SystemWallClock;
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
      .filter(|character| !character.is_control())
      .map(|character| match character {
        ':' | ',' | ';' | '%' | '`' | '<' | '>' | '#' => ' ',
        other => other,
      })
      .take(96)
      .collect(),
  )
}

fn mermaid(spans: &[Span], range: Range<u64>) -> Result<String> {
  let mut lanes = BTreeMap::<String, Vec<(u64, u64)>>::new();

  for span in spans {
    let start = span.start.max(range.start);
    let end = span.end.min(range.end);

    match ::core::cmp::PartialOrd::partial_cmp(&(start), &(end)) {
      Some(::core::cmp::Ordering::Greater | ::core::cmp::Ordering::Equal) => {
        continue;
      }
      Some(::core::cmp::Ordering::Less) | None => {}
    }

    'over_name_2: for name in [
      Some(span.activity.app.as_str()),
      span.activity.site.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
      let lane = lanes
        .entry({
          let Ok(explicit_value) = label(name);
          explicit_value
        })
        .or_default();

      match lane.last_mut().filter(|previous| previous.1 == start) {
        Some(previous) => {
          previous.1 = end;
          continue 'over_name_2;
        }
        None => {}
      }

      lane.push((start, end));
    }
  }

  let mut document =
    String::from("# Habits\n\nSampled foreground activity. Blank time is unmeasured.\n\n");

  match Emptiness::from(lanes.is_empty()) {
    Emptiness::Empty => {
      document.push_str("No foreground activity in this range.\n");
      return Ok(document);
    }
    Emptiness::Nonempty => {}
  }

  document.push_str("```mermaid\ngantt\n    title Foreground activity\n    dateFormat X\n    axisFormat %b %d %H:%M\n    todayMarker off\n");
  let mut id = 0;

  for (name, periods) in lanes {
    writeln!(document, "    section {name}")?;

    for (start, end) in periods {
      id = i32::wrapping_add(id, 1);
      writeln!(
        document,
        "    Focus :t{id}, {start}, {}s",
        u64::wrapping_sub(end, start)
      )?;
    }
  }

  document.push_str("```\n");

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

pub fn export(paths: &Paths, hours: u64) -> Result<()> {
  match RangeMembership::from((1..=u64::wrapping_mul(24, 30)).contains(&hours)) {
    RangeMembership::Outside => {
      return Err(Box::from("choose between 1 and 720 hours"));
    }
    RangeMembership::Within => {}
  }

  let Ok(to) = run_shared(now(), &SystemWallClock);
  let from = to.saturating_sub(u64::wrapping_mul(hours, 3600));
  let history = LocalFiles::run(read_history(paths, to))?;
  let document = mermaid(&history, from..to)?;
  print!("{document}");
  Ok(())
}

enum Emptiness {
  Empty,
  Nonempty,
}

impl ::core::convert::From<bool> for Emptiness {
  fn from(empty: bool) -> Self {
    match empty {
      true => Self::Empty,
      false => Self::Nonempty,
    }
  }
}

enum RangeMembership {
  Within,
  Outside,
}

impl ::core::convert::From<bool> for RangeMembership {
  fn from(within: bool) -> Self {
    match within {
      true => Self::Within,
      false => Self::Outside,
    }
  }
}
