//! Where the time went, when anyone asks.
//!
//! Nothing on this desktop measures itself. Every `Instant` in the workspace
//! is a deadline or a backoff -- how long to wait before reaching again, how
//! long a subscription has to stand before it counts -- and not one of them is
//! a stopwatch. So "apply feels slower than it used to" has never been a
//! question anyone could answer without adding prints and taking them out
//! again, which is why no one has answered it.
//!
//! An apply is the one thing here long enough to be worth the question. It
//! installs packages, compiles every program on the device, writes sixty
//! files, makes two profiles and restarts a dozen services, on a handheld, and
//! which of those is the minute is not obvious from reading it.
//!
//! Printed only when asked: `CONSOLE_TIMINGS=1 console apply` puts each stage
//! on stderr as it ends. Kept whether asked or not: every apply's stages go
//! into `APPLIED` as one line in `console-response-times`' shape, so "is an
//! apply slower than it was, and which stage" is a question history answers
//! rather than one somebody has to be at the terminal for.
//! `console-response-times --file /var/lib/console/waited.jsonl` reads it.
//! It lives beside the generations rather than in the owner's home, because
//! the apply is root and a file it made there is one the owner's own programs
//! could no longer append to. What it does ask of the owner's home is the
//! `measuring` setting, which is the owner's to choose, and off means no line.
//!
//! `to` wraps the work in a closure and is what a caller with nothing to hand
//! in wants. `started` and `ended` are the same thing in two halves, for the
//! one caller that cannot use a closure: `Going::during` builds a `Moving` out
//! of a borrow of itself and hands it to the work, and a closure wrapped round
//! that would be a closure holding the permission to write it, which is what
//! EXPLICIT047 is about. The halves are three lines apart in one function body,
//! and what `ended` hands back is what `Going` keeps for the line.

use console_core_time::ElapsedTime;
use console_core_atomic_writes::{Effect, LocalFiles, Reader, filesystem};
use console_core_time::Duration;
use std::io::{self, Write};
use std::path::Path;
use std::time::Instant;

use console_core_never::Never;
use console_core_time::{MonotonicClock, monotonic_time};
use console_operating_system_wall_clock::wall_time;
use console_operating_system::wall_clock::SystemWallClock;
use console_response_times::LocalTiming;
use console_response_times::line::{self, Entry, LoadAverage, UptimeSeconds};
use console_response_times::measuring::{self, Measuring};

pub const ASKED: &str = "CONSOLE_TIMINGS";

pub const APPLIED: &str = "/var/lib/console/waited.jsonl";

const WHO: &str = "console";

const WHAT: &str = "apply";

const COLUMN: u32 = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confirmed {
  Yes,
  No,
}

impl From<bool> for Confirmed {
  fn from(confirmed: bool) -> Self {
    match confirmed {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

pub trait ConfirmationServices: MonotonicClock<Instant = Instant> + Reader {
  fn requested(&mut self) -> Result<Confirmed, Never>;

  fn print_stage(&mut self, label: &str, took: Duration) -> Result<(), Never>;

  fn moment(&mut self) -> Result<Moment, Never>;

  fn append(&mut self, text: &str) -> io::Result<()>;
}

pub struct LocalConfirmation;

impl LocalConfirmation {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide_service(Self).run(&mut ())
  }
}

impl MonotonicClock for LocalConfirmation {
  type Instant = Instant;

  fn now(&self) -> Result<Instant, Never> {
    LocalTiming.now()
  }
}

impl Reader for LocalConfirmation {
  fn bytes_up_to(&mut self, at: &Path, limit: u64) -> io::Result<Vec<u8>> {
    LocalFiles.bytes_up_to(at, limit)
  }
}

impl ConfirmationServices for LocalConfirmation {
  fn requested(&mut self) -> Result<Confirmed, Never> {
    let Ok(value) = console_response_times::TimingSources::environment(&mut LocalTiming, ASKED);

    Ok(Confirmed::from(value.is_some()))
  }

  fn print_stage(&mut self, label: &str, took: Duration) -> Result<(), Never> {
    let Ok(column) = console_core_number_conversion::index(COLUMN);
    eprintln!("  {label:column$} {took:>10.1?}");

    Ok(())
  }

  fn moment(&mut self) -> Result<Moment, Never> {
    observed_moment()
  }

  fn append(&mut self, text: &str) -> io::Result<()> {
    let mut file = LocalFiles::run(filesystem::open_append(
      APPLIED,
      filesystem::AppendFile::CreateIfMissing,
    ))?;

    file.write_all(text.as_bytes())
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn to<Value, Dependency: ConfirmationServices>(
  doing: &str,
  work: impl FnOnce() -> Value,
) -> impl Effect<Value, Never, Dependency> {
  move |services: &mut Dependency| {
    let Ok(asked) = services.requested();

    timing(asked, doing, work).run(services)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn timing<Value, Dependency: ConfirmationServices>(
  asked: Confirmed,
  doing: &str,
  work: impl FnOnce() -> Value,
) -> impl Effect<Value, Never, Dependency> {
  move |services: &mut Dependency| {
    let Ok(began) = started().run(services);
    let done = work();
    let Ok(finished) = started().run(services);
    let Ok(()) = printed(
      asked,
      doing,
      finished.time_since_or_zero(began),
      services,
    );

    Ok(done)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn started<Dependency: MonotonicClock<Instant = Instant>>()
-> impl Effect<Instant, Never, Dependency> {
  |services: &mut Dependency| monotonic_time().run(&mut &*services)
}

#[must_use = "this effect does nothing until it is run"]
pub fn ended<Dependency: ConfirmationServices>(
  doing: &str,
  began: Instant,
) -> impl Effect<Duration, Never, Dependency> {
  move |services: &mut Dependency| {
    let Ok(finished) = started().run(services);
    let took = finished.time_since_or_zero(began);
    let Ok(asked) = services.requested();
    let Ok(()) = printed(asked, doing, took, services);

    Ok(took)
  }
}

fn printed(
  asked: Confirmed,
  doing: &str,
  took: Duration,
  services: &mut impl ConfirmationServices,
) -> Result<(), Never> {
  match asked {
    Confirmed::Yes => services.print_stage(doing, took),
    Confirmed::No => Ok(()),
  }
}

#[derive(Debug, Clone, Copy)]
pub struct Moment {
  pub at: u64,
  pub up: UptimeSeconds,
  pub load: LoadAverage,
}

pub fn entry(
  stages: &[(&'static str, Duration)],
  took: Duration,
  moment: Moment,
) -> Result<Entry, Never> {
  Ok(Entry {
    at: moment.at,
    up: moment.up,
    load: moment.load,
    who: WHO.to_string(),
    what: WHAT.to_string(),
    waited: took,
    marks: stages
      .iter()
      .map(|(label, took_2)| ((*label).to_string(), *took_2))
      .collect(),
    notes: Vec::new(),
  })
}

fn observed_moment() -> Result<Moment, Never> {
  let Ok(wall) = wall_time().run(&mut &SystemWallClock);
  let Ok(since_epoch) = wall.since_epoch_or_zero();
  let at = since_epoch.as_secs();
  let Ok(up) = console_response_times::LocalTiming::run(console_response_times::uptime());
  let up_3 = match up {
    Some(up_2) => up_2.as_secs_f64(),
    None => 0.0,
  };
  let load = match console_response_times::LocalTiming::run(console_response_times::load()) {
    Ok(load) => load,
    Err(fault) => {
      eprintln!("console: the apply's line says no load: {fault}");

      0.0
    }
  };

  Ok(Moment {
    at,
    up: UptimeSeconds(up_3),
    load: LoadAverage(load),
  })
}

#[must_use = "this effect does nothing until it is run"]
fn chosen_in<Dependency: Reader>(owner_home: &Path) -> impl Effect<Measuring, Never, Dependency> {
  move |files: &mut Dependency| chosen_in_with(owner_home, files)
}

fn chosen_in_with(owner_home: &Path, files: &mut impl Reader) -> Result<Measuring, Never> {
  let Ok(at) = console_defaults::under(owner_home);
  let Ok(held) = console_core_atomic_writes::read(&at).run(files);

  let said = match held {
    console_core_atomic_writes::Stored::Text(said) => said,
    console_core_atomic_writes::Stored::Absent => return measuring::read(None),
    console_core_atomic_writes::Stored::Failed(fault) => {
      eprintln!(
        "console: {} will not be read ({fault}), so the apply is measured as though nobody chose",
        at.display()
      );

      return measuring::read(None);
    }
  };
  let Ok(settings) = console_defaults::read(&said);
  let chosen = settings
    .iter()
    .find(|(key, _)| key == measuring::SETTING)
    .map(|(_, value)| value.as_str());

  measuring::read(chosen)
}

#[must_use = "this effect does nothing until it is run"]
pub fn record_timings<Dependency: ConfirmationServices>(
  owner_home: &Path,
  stages: &[(&'static str, Duration)],
  took: Duration,
) -> impl Effect<(), Never, Dependency> {
  move |services: &mut Dependency| record_with(owner_home, stages, took, services)
}

fn record_with(
  owner_home: &Path,
  stages: &[(&'static str, Duration)],
  took: Duration,
  services: &mut impl ConfirmationServices,
) -> Result<(), Never> {
  let Ok(chosen) = chosen_in(owner_home).run(services);

  match chosen {
    Measuring::On => {}
    Measuring::Off => return Ok(()),
  }

  let Ok(moment) = services.moment();
  let Ok(entry) = entry(stages, took, moment);
  let Ok(said) = line::serialize(&entry);

  match services.append(&format!("{said}\n")) {
    Ok(()) => {}
    Err(fault) => {
      eprintln!("console: {APPLIED}: where this apply's time went is not kept: {fault}")
    }
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use console_core_arithmetic::WithinLimitsAdd;
  use super::*;
  use std::cell::Cell;

  #[test]
  fn the_work_is_handed_back_whatever_it_says() {
    let Ok(number) = LocalConfirmation::run(to("nothing", || 7));
    let Ok(word) = LocalConfirmation::run(to("a word", || "written".to_string()));

    assert_eq!(number, 7);
    assert_eq!(word, "written");
  }

  #[test]
  fn a_failure_goes_through_it_whole() {
    let Ok(done) =
      LocalConfirmation::run(to("failing", || Err::<(), String>("would not".to_string())));

    assert_eq!(done, Err("would not".to_string()));
  }

  #[test]
  fn being_timed_does_not_change_what_the_work_says() {
    let Ok(number) = LocalConfirmation::run(timing(Confirmed::Yes, "nothing", || 7));
    let Ok(word) =
      LocalConfirmation::run(timing(Confirmed::Yes, "a word", || "written".to_string()));
    let Ok(done) = LocalConfirmation::run(timing(Confirmed::Yes, "failing", || {
      Err::<(), String>("would not".to_string())
    }));

    assert_eq!(number, 7);
    assert_eq!(word, "written");
    assert_eq!(done, Err("would not".to_string()));
  }

  #[test]
  fn an_apply_is_one_line_whose_stages_come_in_the_order_they_ran()
  -> Result<(), Box<dyn std::error::Error>> {
    let stages = [
      ("built", Duration::from_millis(61_000)),
      ("files", Duration::from_millis(1_500)),
    ];
    let Ok(entry) = entry(
      &stages,
      Duration::from_millis(70_000),
      Moment {
        at: 1_758_000_000,
        up: UptimeSeconds(3_600.0),
        load: LoadAverage(1.5),
      },
    );
    let Ok(said) = line::serialize(&entry);
    let Ok(back) = line::read(&said);
    let back_2 = back.ok_or("a line this module wrote did not read back")?;

    assert_eq!(
      (back_2.who.as_str(), back_2.what.as_str()),
      ("console", "apply")
    );
    assert_eq!(back_2.waited, Duration::from_millis(70_000));
    assert_eq!(
      back_2
        .marks
        .iter()
        .map(|(label, _)| label.as_str())
        .collect::<Vec<_>>(),
      vec!["built", "files"]
    );

    Ok(())
  }

  #[test]
  fn with_measuring_off_in_the_owners_home_nothing_is_kept()
  -> Result<(), Box<dyn std::error::Error>> {
    let home = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh("apply-measuring"),
    )?;
    let Ok(at) = console_defaults::under(&home);

    LocalFiles::run(console_core_atomic_writes::whole_with_folders(
      &at,
      b"measuring=off\n",
    ))?;

    assert_eq!(LocalFiles::run(chosen_in(&home)), Ok(Measuring::Off));

    LocalFiles::run(console_core_atomic_writes::whole(&at, b"search=ddg\n"))?;

    assert_eq!(LocalFiles::run(chosen_in(&home)), Ok(Measuring::On));

    LocalFiles::run(console_core_atomic_writes::filesystem::remove_folder_tree(
      &home,
    ))?;

    Ok(())
  }

  #[test]
  fn the_work_runs_once_either_way() {
    let ran = Cell::new(0_u32);
    let Ok(()) = LocalConfirmation::run(timing(Confirmed::No, "quiet", || {
      ran.set(ran.get().within_limits_add(1))
    }));

    assert_eq!(ran.get(), 1, "untimed work did not run exactly once");

    let ran_2 = Cell::new(0_u32);
    let Ok(()) = LocalConfirmation::run(timing(Confirmed::Yes, "loud", || {
      ran_2.set(ran_2.get().within_limits_add(1))
    }));

    assert_eq!(ran_2.get(), 1, "timed work did not run exactly once");
  }
}
