//! Group journal entries for the interaction report.
use crate::line::Entry;
use crate::observation::number;
use console_core_arithmetic::WithinLimitsAdd;
pub use console_core_interaction_measurements::{
  Change, Distribution, Goal, InteractionBudget, InteractionSnapshot,
};
use console_core_never::Never;
use console_core_time::Duration;
use std::collections::BTreeMap;

#[derive(Default)]
pub struct Report {
  stages: BTreeMap<(String, &'static str), InteractionSnapshot>,
  counts: BTreeMap<(String, &'static str), u64>,
}

const COUNTERS: &[&str] = &[
  "frames",
  "timed_frames",
  "frame_paint_us",
  "frame_commit_to_present_us",
  "late",
  "missed_refreshes",
  "longest_late_run",
  "discarded",
  "discarded_responses",
  "input_without_frame",
  "unresolved_frames",
  "invalid_presentations",
  "lost_frame_records",
  "unfinished_openings",
  "responses",
  "presentation_over_1_ms",
  "input_feedback_commits",
  "input_feedback_over_1_ms",
];

type Groups<'a> = BTreeMap<(&'a str, &'static str), Vec<(u64, u64)>>;

impl Report {
  fn counters(&mut self, entry: &Entry) -> Result<(), Never> {
    for &counter in COUNTERS {
      let Ok(value) = number(entry, counter);
      let count = match value {
        Some(count) => count,
        None => continue,
      };
      let current = self.counts.entry((entry.who.clone(), counter)).or_default();
      *current = match counter {
        "longest_late_run" => count.max(*current),
        _ => current.within_limits_add(count),
      };
    }

    Ok(())
  }
}

struct Sample<'a, 'report> {
  who: &'a str,
  grouped: &'report mut Groups<'a>,
}

impl Sample<'_, '_> {
  fn stage(
    &mut self,
    name: &'static str,
    start: Option<u64>,
    end: Option<u64>,
  ) -> Result<(), Never> {
    match start.zip(end) {
      Some(pair) => self.grouped.entry((self.who, name)).or_default().push(pair),
      None => {}
    }

    Ok(())
  }

  fn collect(&mut self, entry: &Entry) -> Result<(), Never> {
    let Ok(shown) = number(entry, "monotonic_ns");
    let Ok(press) = number(entry, "press_monotonic_ns");
    let Ok(commit) = number(entry, "commit_monotonic_ns");
    let Ok(paint) = number(entry, "painting_ns");

    match (entry.what.as_str(), paint) {
      ("interaction", Some(_)) => {
        let Ok(input) = number(entry, "input_monotonic_ns");
        let Ok(dispatch) = number(entry, "dispatch_monotonic_ns");
        let Ok(()) = self.stage("input-present", input, shown);
        let Ok(()) = self.stage("input-dispatch", input, dispatch);
        let Ok(()) = self.stage("dispatch-commit", dispatch, commit);
        let Ok(()) = self.stage("input-commit", input, commit);
        let Ok(()) = self.stage("input-paint", Some(0), paint);
        let Ok(()) = self.stage("commit-present", commit, shown);
      }
      (crate::frames::FIRST_PRESENTATION, Some(_) | None) => {
        let Ok(start) = number(entry, "surface_monotonic_ns");
        let Ok(accepted) = number(entry, "accepted_monotonic_ns");
        let Ok(()) = self.stage("surface-present", start, shown);
        let Ok(()) = self.stage("press-present", press, shown);
        let Ok(()) = self.stage("press-accepted", press, accepted);
        let Ok(()) = self.stage("accepted-commit", accepted, commit);
        let Ok(()) = self.stage("opening-paint", Some(0), paint);
        let Ok(()) = self.stage("opening-commit-present", commit, shown);
      }
      ("panel ready", Some(_) | None) => return self.stage("press-ready", press, shown),
      (_, Some(_) | None) => {}
    }

    Ok(())
  }
}

#[doc = "Historical builds recorded only selected interactions. Keep those out of percentiles."]
pub fn summarize(entries: &[Entry]) -> Result<Report, Never> {
  let mut report = Report::default();
  let mut grouped = Groups::new();

  for entry in entries {
    let Ok(()) = match entry.what.as_str() {
      "shown" => report.counters(entry),
      "interaction" | "panel ready" | crate::frames::FIRST_PRESENTATION => Sample {
        who: &entry.who,
        grouped: &mut grouped,
      }
      .collect(entry),
      _ => continue,
    };
  }

  for ((who, stage), samples) in grouped {
    let Ok(snapshot) = measure(samples);
    report.stages.insert((who.to_owned(), stage), snapshot);
  }

  Ok(report)
}

fn measure(samples: Vec<(u64, u64)>) -> Result<InteractionSnapshot, Never> {
  let Ok(count) = console_core_number_conversion::fitted::<_, u32>(samples.len());
  let Ok(mut budget) = InteractionBudget::new(count);

  for (start, end) in samples {
    let Ok(()) = budget.observe(Duration::from_nanos(start), Duration::from_nanos(end));
  }

  budget.snapshot()
}

impl Report {
  pub fn report(&self, before: Option<&Self>) -> Result<String, Never> {
    let mut table = String::from(
      "surface  stage  n  >1ms  invalid  p50_us  p95_us  p99_us  max_us  sample_goal\n",
    );

    match before {
      Some(baseline) => {
        table.push_str("baseline\n");
        let Ok(()) = baseline.rows(&mut table);
        table.push_str("current\n");
        let Ok(()) = self.rows(&mut table);
        let Ok(()) = self.changes(baseline, &mut table);
      }
      None => {
        let Ok(()) = self.rows(&mut table);
      }
    }

    Ok(table)
  }

  fn changes(&self, before: &Self, table: &mut String) -> Result<(), Never> {
    table.push_str("change in ns (current minus baseline)  p50  p95  p99  max\n");

    for (key, snapshot) in &self.stages {
      let old = match before.stages.get(key) {
        Some(old) => old,
        None => continue,
      };
      let Ok(change) = snapshot.compare(old);
      let delta = match change {
        Some(delta) => delta,
        None => continue,
      };
      let count = snapshot.measured.min(old.measured);
      let Ok((p95, p99)) = tails(count, (delta.p95_ns.to_string(), delta.p99_ns.to_string()));
      table.push_str(&format!(
        "{}  {}  {}  {p95}  {p99}  {}\n",
        key.0, key.1, delta.median_ns, delta.worst_ns
      ));
    }

    Ok(())
  }

  fn rows(&self, table: &mut String) -> Result<(), Never> {
    match self.stages.len() {
      0 => table.push_str("No timed presentations in this window.\n"),
      1.. => {}
    }

    for ((who, stage), snapshot) in &self.stages {
      let Ok(goal) = snapshot.goal();
      let count = snapshot.measured;
      let times = match snapshot.latency {
        Some(d) => {
          let micros = |t: Duration| format!("{:.3}", t.as_secs_f64() * 1_000_000.0);
          let Ok((p95, p99)) = tails(count, (micros(d.p95), micros(d.p99)));
          format!("{}  {p95}  {p99}  {}", micros(d.p50), micros(d.worst))
        }
        None => "-  -  -  -".to_owned(),
      };
      table.push_str(&format!(
        "{who}  {stage}  {count}  {}  {}  {times}  {goal:?}\n",
        snapshot.over, snapshot.invalid
      ));
    }

    self.show_counters(table)
  }

  fn show_counters(&self, table: &mut String) -> Result<(), Never> {
    for ((who, counter), value) in &self.counts {
      match value {
        0 => {}
        1.. => table.push_str(&format!("{who}  {counter}={value}\n")),
      }
    }

    Ok(())
  }
}

fn tails(count: u64, (p95, p99): (String, String)) -> Result<(String, String), Never> {
  Ok(match count {
    0..=19 => ("-".to_owned(), "-".to_owned()),
    20..=99 => (p95, "-".to_owned()),
    100.. => (p95, p99),
  })
}
