//! How long each check took last time, and the order that makes.
//!
//! A device run is minutes of someone's handheld, and until now the only
//! thing that said how many was someone who had watched one. The strip under
//! the bar can say it while it happens -- `console_notifications::updating` is
//! the file, and an apply already fills it -- but a bar needs to know what
//! fraction of the run each check is, and nothing here knew.
//!
//! ## Measured, not declared
//!  `console_manifest_engine::going` gives each stage of an apply a weight
//! written down in its source, said to be an estimate, corrected by hand off a
//! run with `CONSOLE_TIMINGS=1`. A handful of stages can be kept honest that
//! way. The checks cannot: there are dozens of them, they arrive one or two at
//! a time, and a number no one updates is a bar that lies about a run someone
//! is watching -- which is worse than no bar, because it was asked to be
//! believed.  So nothing is declared. Every check is timed as it runs, and what
//! it took is kept, and the next run reads it back.
//!
//! ## And a second table behind it
//!
//! What that leaves is the first run on a machine, which knows nothing at all
//! -- and that is the run most likely to be watched, because it is the one on a
//! device someone has just put back together. It used to count checks, which
//! tells a person the two-second one and the three-minute one are the same
//! wait.
//!
//! So `baseline` carries a table in the source as well, and the two are not
//! rivals. This machine's own measurement is used wherever it exists and the
//! carried one is not consulted; the carried one answers only where this
//! machine has nothing to say. What makes that work is that the two tables
//! differ mostly by a single number: which check is the slow one is a fact
//! about the checks, and how fast the whole run goes is a fact about the
//! machine. `pace_of` measures that one number over the checks both tables
//! know, and `expecting` carries the rest across at it. A check in neither
//! table still gets the middle of what is known, which is not a claim about its
//! length but a claim that it is no more surprising than the rest.
//!
//! ## Only what a check that worked has to say
//!
//! A length is learned from a check that passed and from nothing else. A check
//! that fails does it at the first thing that is wrong, which is usually early,
//! and a run that goes red therefore teaches the table that the check is quick
//! -- so the bar on the next run is confidently wrong about the longest thing
//! in it, and it was a failure that made it so. A skipped one has not run at
//! all. Neither is a measurement of anything, and a table is worth more with a
//! gap in it than with a number no one should believe.
//!
//! ## And a third correction, while the run is happening
//!
//! Both tables are from before. `Ahead::pace` is the same ratio measured
//! against this run as it goes: what the finished checks were expected to take
//! against what they actually took. It starts at one and every check that ends
//! says how wrong the estimate was, so a machine that is busy, or cold, or
//! simply not the machine the table came from, is corrected within a check or
//! two rather than at the end. It is clamped, because one check that hung is
//! not evidence about the rest of the run.
//!
//! ## Leaning behind
//!
//! `leaning` bends the whole thing down a little: at the halfway mark of the
//! run the bar says forty per cent, and it catches up as it goes. That is
//! deliberate and it is not decoration. A bar that runs ahead of the work
//! arrives at ninety-eight and stops there, and the last two per cent taking a
//! third of the wait is the exact thing that makes someone stop believing a
//! bar -- once, and then for every bar after it. A bar that lags and then
//! gathers speed is never wrong in the direction that costs anything.
//! ## Kept on the device
//!
//! Beside `waited.jsonl` under `~/.local/state/console`, and not on the laptop
//! driving the run. What is being measured is that machine: the same check is a
//! different wait on a handheld with a full disk cache than on one that just
//! came up, and a laptop that has driven two devices would average them into a
//! number describing neither. It is also where the run would read it from if
//! the device ever asked for the checks itself, which is the direction this is
//! going.
//!
//! Not under `~/.cache`. A cache is an answer that can be worked out again;
//! this one costs a run of the tier to replace.
//!
//! ## Longest first
//!
//! The checks run in the order they grew everywhere else, and that order says
//! something -- it walks the desktop the way it was built. On the device it
//! says nothing anyone watching needs, and it makes the bar crawl and jump by
//! turns. Longest first front-loads the wait, so the strip slows early and runs
//! at the end, which is what `going` says an apply's weights do and for the
//! same reason: it is what the run actually does, rather than a trick played on
//! the reader.
//!
//! It costs the order they grew, so a check that leans on the one before it
//! would break. None does -- every check leaves the desktop as it found it,
//! because it has always had to survive being named on its own.
//!
//! ## Inside the one that is running
//!
//! Longest first has a cost of its own: the first check of the run is the
//! longest one there is, so the strip stood at nothing for the worst two
//! minutes of the run -- the two minutes a person is most likely to conclude it
//! has hung. A check that has been timed before carries its own estimate, so
//! the run can say how far into it is as it goes, and `crept` is that: it walks
//! the check's own share of the bar with the clock, and it keeps a tenth of it
//! back.
//!
//! The tenth is what makes it honest rather than a guess dressed as a fact. An
//! estimate off a previous run is right until the machine is busy, the disk
//! cache is cold or the check is waiting on something that will not come, and a
//! bar that ran to the end of a check's share and sat there would say the check
//! had finished when it had not. So the clock fills nine tenths of the share
//! and the last tenth is only ever approached, never reached: the check
//! arriving is the one thing that fills it. A check running long still moves --
//! slower and slower, which is the truth about it -- and a check that has hung
//! is a bar that has visibly stopped climbing rather than one that lied and
//! stopped.
//!
//! Past its estimate the line says so in words as well. A bar creeping through
//! its last tenth and a bar that has stopped look the same in a photograph, and
//! the thing a person actually wants to know at that moment is not a
//! percentage: it is that this check has been running longer than it usually
//! does, and how much longer. `over` is that question, and the answer goes on
//! the line beside the check's own name.

use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::time::Duration;

use console_core_number_conversion::{fitted, toward_zero_u16};

use console_core_never::Never;
use console_terminal_progress::Progress;

use crate::checking::Check;
use crate::device::{Device, DryRun, shell_quote};

pub const NAMED: &str = "checked";

pub fn at(home: &str) -> Result<String, Never> {
  let Ok(ours) = console_core_places::Base::State.application_under(std::path::Path::new(home));

  Ok(ours.join(NAMED).display().to_string())
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Lengths {
  took: BTreeMap<String, Duration>,
}

impl Lengths {
  pub fn of(&self, name: &str) -> Result<Option<Duration>, Never> {
    Ok(self.took.get(name).copied())
  }

  pub fn learned(&mut self, name: &str, took: Duration) -> Result<(), Never> {
    let _ = self.took.insert(name.to_string(), took);

    Ok(())
  }

  pub fn known(&self) -> Result<u32, Never> {
    fitted(self.took.len())
  }

  pub fn names(&self) -> Result<Vec<String>, Never> {
    Ok(self.took.keys().cloned().collect())
  }

  pub fn middle(&self) -> Result<Duration, Never> {
    let mut every: Vec<Duration> = self.took.values().copied().collect();

    every.sort_unstable();

    let Ok(many) = fitted::<_, u32>(every.len());
    let Ok(at) = console_core_number_conversion::index(many / HALVED);

    Ok(match every.get(at).copied() {
      Some(took) => took,
      None => Duration::ZERO,
    })
  }

  pub fn longest_first<'a>(&self, checks: &[&'a Check]) -> Result<Vec<&'a Check>, Never> {
    let Ok(middle) = self.middle();
    let mut ordered = checks.to_vec();

    ordered.sort_by_key(|check| {
      let Ok(took) = self.of(check.name);

      Reverse(match took {
        Some(took_2) => took_2,
        None => middle,
      })
    });

    Ok(ordered)
  }
}

pub fn serialize(lengths: &Lengths) -> Result<String, Never> {
  Ok(
    lengths
      .took
      .iter()
      .map(|(name, took)| format!("{name} {}\n", took.as_millis()))
      .collect(),
  )
}

pub fn reading(held: &str) -> Result<Lengths, Never> {
  let took = held
    .lines()
    .filter_map(|line| line.trim().split_once(' '))
    .filter(|(name, _)| !name.is_empty())
    .filter_map(|(name, said)| match said.trim().parse::<u64>() {
      Ok(milliseconds) => Some((name.to_string(), Duration::from_millis(milliseconds))),
      Err(_not_ours) => None,
    })
    .collect();

  Ok(Lengths { took })
}

pub fn pace_of(measured: &Lengths, carried: &Lengths) -> Result<f64, Never> {
  let both: Vec<(Duration, Duration)> = measured
    .took
    .iter()
    .filter_map(|(name, here)| {
      let Ok(there) = carried.of(name);

      there.map(|there_2| (*here, there_2))
    })
    .filter(|(_, there)| !there.is_zero())
    .collect();
  let here = both.iter().fold(Duration::ZERO, |so_far, (here, _)| {
    so_far.saturating_add(*here)
  });
  let there = both.iter().fold(Duration::ZERO, |so_far, (_, there)| {
    so_far.saturating_add(*there)
  });

  Ok(
    match ::core::primitive::bool::then_some(there.is_zero(), ()) {
      ::core::option::Option::Some(()) => 1.0,
      ::core::option::Option::None => {
        (here.as_secs_f64() / there.as_secs_f64()).clamp(QUICKEST, SLOWEST)
      }
    },
  )
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "the inner value is the ratio of measured to baseline run times"
  )
)]
pub struct Pace(pub f64);

pub fn expecting(
  measured: &Lengths,
  carried: &Lengths,
  Pace(pace): Pace,
  name: &str,
) -> Result<Duration, Never> {
  let Ok(here) = measured.of(name);

  match here {
    Some(here_2) => return Ok(here_2),
    None => {}
  }

  let Ok(there) = carried.of(name);

  match there {
    Some(there_2) => return Ok(there_2.mul_f64(pace)),
    None => {}
  }

  let Ok(middle) = measured.middle();

  match ::core::primitive::bool::then_some(middle.is_zero(), ()) {
    ::core::option::Option::None => Ok(middle),

    ::core::option::Option::Some(()) => {
      let Ok(middle_2) = carried.middle();

      Ok(middle_2.mul_f64(pace))
    }
  }
}

pub const SLOWEST: f64 = 8.0;

pub const QUICKEST: f64 = 0.125;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ahead {
  expecting: Vec<Duration>,
  passed: Duration,
  whole: Duration,
  took: Duration,
  done: u32,
  many: u32,
}

impl Ahead {
  pub fn of(lengths: &Lengths, running: &[&Check]) -> Result<Self, Never> {
    let Ok(carried) = crate::baseline::lengths();

    Ahead::from(lengths, &carried, running)
  }

  pub fn from(measured: &Lengths, carried: &Lengths, running: &[&Check]) -> Result<Self, Never> {
    let Ok(pace) = pace_of(measured, carried);
    let mut expecting: Vec<Duration> = running
      .iter()
      .map(|check| {
        let Ok(one) = expecting(measured, carried, Pace(pace), check.name);

        one
      })
      .collect();
    let whole = expecting
      .iter()
      .fold(Duration::ZERO, |so_far, one| so_far.saturating_add(*one));

    expecting.reverse();

    let Ok(many) = fitted(running.len());

    Ok(Ahead {
      expecting,
      passed: Duration::ZERO,
      whole,
      took: Duration::ZERO,
      done: 0,
      many,
    })
  }

  pub fn pace(&self) -> Result<f64, Never> {
    match ::core::primitive::bool::then_some(self.passed.is_zero(), ()) {
      ::core::option::Option::Some(()) => Ok(1.0),
      ::core::option::Option::None => {
        let pace = self.took.as_secs_f64() / self.passed.as_secs_f64();

        Ok(pace.clamp(QUICKEST, SLOWEST))
      }
    }
  }

  pub fn far(&self) -> Result<u16, Never> {
    match ::core::primitive::bool::then_some(self.whole.is_zero(), ()) {
      ::core::option::Option::Some(()) => counted(Progress {
        done: self.done,
        many: self.many,
      }),
      ::core::option::Option::None => {
        let Ok(leaning) = leaning(ProgressFraction(
          self.passed.as_secs_f64() / self.whole.as_secs_f64(),
        ));
        let Ok(along) = toward_zero_u16(leaning * f64::from(WHOLE));

        Ok(along.min(WHOLE))
      }
    }
  }

  pub fn along(&self, elapsed: Duration) -> Result<u16, Never> {
    match ::core::primitive::bool::then_some(self.whole.is_zero(), ()) {
      ::core::option::Option::Some(()) => counted(Progress {
        done: self.done,
        many: self.many,
      }),
      ::core::option::Option::None => {
        let Ok(inside) = self.inside(elapsed);
        let at = self.passed.saturating_add(inside);
        let Ok(leaning) = leaning(ProgressFraction(
          at.as_secs_f64() / self.whole.as_secs_f64(),
        ));
        let Ok(along) = toward_zero_u16(leaning * f64::from(WHOLE));

        Ok(along.min(WHOLE))
      }
    }
  }

  fn part(&self, elapsed: Duration) -> Result<f64, Never> {
    let Ok(pace) = self.pace();
    let Ok(one) = self.expecting();

    crept(elapsed.div_f64(pace), one)
  }

  fn inside(&self, elapsed: Duration) -> Result<Duration, Never> {
    let Ok(part) = self.part(elapsed);
    let Ok(one) = self.expecting();

    Ok(one.mul_f64(part))
  }

  pub fn remaining(&self, elapsed: Duration) -> Result<Option<Duration>, Never> {
    match ::core::primitive::bool::then_some(self.whole.is_zero(), ()) {
      ::core::option::Option::Some(()) => Ok(None),
      ::core::option::Option::None => {
        let Ok(pace) = self.pace();
        let Ok(inside) = self.inside(elapsed);
        let at = self.passed.saturating_add(inside);

        Ok(Some(self.whole.saturating_sub(at).mul_f64(pace)))
      }
    }
  }

  pub fn whole(&self) -> Result<Option<Duration>, Never> {
    Ok(
      match ::core::primitive::bool::then_some(self.whole.is_zero(), ()) {
        ::core::option::Option::Some(()) => None,
        ::core::option::Option::None => Some(self.whole),
      },
    )
  }

  pub fn expecting(&self) -> Result<Duration, Never> {
    Ok(match self.expecting.last().copied() {
      Some(expecting) => expecting,
      None => Duration::ZERO,
    })
  }

  pub fn span(&self) -> Result<u16, Never> {
    match ::core::primitive::bool::then_some(self.whole.is_zero(), ()) {
      ::core::option::Option::Some(()) => {
        let Ok(one) = counted(Progress {
          done: 1,
          many: self.many,
        });

        Ok(one)
      }

      ::core::option::Option::None => {
        let Ok(one) = self.expecting();
        let Ok(span) =
          toward_zero_u16(one.as_secs_f64() / self.whole.as_secs_f64() * f64::from(WHOLE));

        Ok(span.min(WHOLE))
      }
    }
  }

  pub fn finished(&mut self, took: Duration) -> Result<(), Never> {
    let one = match self.expecting.pop() {
      Some(one) => one,
      None => Duration::ZERO,
    };

    self.passed = self.passed.saturating_add(one);
    self.took = self.took.saturating_add(took);
    self.done = self.done.saturating_add(1);

    Ok(())
  }
}

pub const WHOLE: u16 = console_notifications::updating::WHOLE;

pub const LEANING: f64 = 1.3;

#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "the inner value is the completed share of the projected run"
  )
)]
pub struct ProgressFraction(pub f64);

pub fn leaning(ProgressFraction(part): ProgressFraction) -> Result<f64, Never> {
  Ok(part.clamp(0.0, 1.0).powf(LEANING))
}

pub const BY_THE_CLOCK: f64 = 0.9;

pub fn over(elapsed: Duration, expecting: Duration) -> Result<Option<Duration>, Never> {
  Ok(
    match ::core::primitive::bool::then_some(expecting.is_zero() || elapsed <= expecting, ()) {
      ::core::option::Option::Some(()) => None,
      ::core::option::Option::None => Some(elapsed),
    },
  )
}

pub fn crept(elapsed: Duration, expecting: Duration) -> Result<f64, Never> {
  match ::core::primitive::bool::then_some(expecting.is_zero(), ()) {
    ::core::option::Option::Some(()) => Ok(0.0),
    ::core::option::Option::None => {
      let along = elapsed.as_secs_f64() / expecting.as_secs_f64();

      Ok(match ::core::primitive::bool::then_some(along < 1.0, ()) {
        ::core::option::Option::Some(()) => along * BY_THE_CLOCK,
        ::core::option::Option::None => {
          let over = along - 1.0;

          BY_THE_CLOCK + (1.0 - BY_THE_CLOCK) * (over / (over + 1.0))
        }
      })
    }
  }
}

fn counted(far: Progress) -> Result<u16, Never> {
  let Progress { done, many } = far;

  Ok(match many {
    0 => 0,
    many_2 => {
      let Ok(along) = toward_zero_u16(f64::from(done) / f64::from(many_2) * f64::from(WHOLE));

      along.min(WHOLE)
    }
  })
}

const A_MINUTE: std::num::NonZeroU64 = match std::num::NonZeroU64::new(60) {
  Some(minute) => minute,
  None => std::num::NonZeroU64::MIN,
};

const HALVED: std::num::NonZeroU32 = match std::num::NonZeroU32::new(2) {
  Some(half) => half,
  None => std::num::NonZeroU32::MIN,
};

pub fn about(long: Duration) -> Result<String, Never> {
  let seconds = long.as_secs();
  let minutes = seconds / A_MINUTE;

  Ok(match minutes {
    0 => format!("{seconds} seconds"),
    1 => "a minute".to_string(),
    minutes_2 => format!("{minutes} minutes", minutes = minutes_2),
  })
}

pub fn read_from(device: &mut Device) -> Result<Lengths, Never> {
  let Ok(home) = device.home();
  let Ok(at) = at(&home);
  let Ok(quoted) = shell_quote(&at);
  let Ok(said) = device.user(&format!("cat {quoted} 2>/dev/null"));

  reading(&said)
}

pub fn keep(device: &mut Device, lengths: &Lengths) -> Result<(), Never> {
  let Ok(dry_run) = device.dry_run();

  match dry_run {
    DryRun::Pretend => return Ok(()),
    DryRun::Really => {}
  }

  let Ok(home) = device.home();
  let Ok(at) = at(&home);

  let holding = match at.rsplit_once('/') {
    Some((above, _)) => above.to_string(),
    None => ".".to_string(),
  };

  let Ok(holding_2) = shell_quote(&holding);
  let Ok(written) = serialize(lengths);
  let Ok(written_2) = shell_quote(&written);
  let Ok(where_) = shell_quote(&at);
  let Ok(_) = device.user(&format!(
    "mkdir -p {holding} && printf %s {written} > {where_}",
    written = written_2,
    holding = holding_2
  ));

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::checking::{Body, CheckResult};

  #[test]
  fn the_bar_leans_behind_early_rather_than_stalling_late() {
    assert_eq!(leaning(ProgressFraction(0.0)), Ok(0.0));
    assert_eq!(leaning(ProgressFraction(1.0)), Ok(1.0));

    for part in [0.1, 0.25, 0.5, 0.75, 0.9] {
      let Ok(leaning) = leaning(ProgressFraction(part));

      assert!(leaning < part, "the bar ran ahead of the run at {part}");
      assert!(
        leaning > part * 0.5,
        "the bar fell so far behind it says nothing: {part}"
      );
    }
  }

  #[test]
  fn leaning_behind_still_only_ever_moves_forward() {
    let mut before = 0.0;

    for step in 0..=100 {
      let Ok(leaning) = leaning(ProgressFraction(f64::from(step) / 100.0));

      assert!(leaning >= before, "the bar went backwards at {step}");
      before = leaning;
    }
  }

  #[test]
  fn a_check_that_has_been_timed_fills_its_own_share_with_the_clock() {
    let one = Duration::from_secs(100);

    assert_eq!(crept(Duration::ZERO, one), Ok(0.0));
    assert_eq!(crept(Duration::from_secs(50), one), Ok(0.45));
    assert_eq!(crept(one, one), Ok(BY_THE_CLOCK));
  }

  #[test]
  fn a_check_running_long_still_moves_and_never_arrives_on_its_own() {
    let one = Duration::from_secs(100);
    let Ok(late) = crept(Duration::from_secs(200), one);
    let Ok(later) = crept(Duration::from_secs(400), one);
    let Ok(much_later) = crept(Duration::from_secs(100_000), one);

    assert!(
      late > BY_THE_CLOCK,
      "a check past its estimate stopped moving"
    );
    assert!(later > late, "it stopped moving after that");
    assert!(
      much_later < 1.0,
      "the bar said the check had finished when it had not"
    );
  }

  #[test]
  fn a_check_says_so_once_it_has_run_longer_than_it_usually_does() {
    let one = Duration::from_secs(100);

    assert_eq!(over(Duration::from_secs(50), one), Ok(None));
    assert_eq!(
      over(one, one),
      Ok(None),
      "a check bang on its estimate is not yet late"
    );
    assert_eq!(
      over(Duration::from_secs(101), one),
      Ok(Some(Duration::from_secs(101)))
    );
    assert_eq!(
      over(Duration::from_secs(101), Duration::ZERO),
      Ok(None),
      "a check nothing has ever timed cannot be late"
    );
  }

  #[test]
  fn a_check_no_one_has_ever_timed_is_not_pretended_to_be_measured() {
    assert_eq!(crept(Duration::from_secs(30), Duration::ZERO), Ok(0.0));
  }

  #[test]
  fn a_checks_share_of_the_bar_is_its_share_of_the_run() {
    let mut lengths = Lengths::default();
    let Ok(()) = lengths.learned(SLOW.name, Duration::from_secs(75));
    let Ok(()) = lengths.learned(QUICK.name, Duration::from_secs(25));
    let Ok(ahead) = Ahead::of(&lengths, &[&SLOW, &QUICK]);

    assert_eq!(ahead.span(), Ok(750));
  }

  #[test]
  fn a_run_nothing_has_ever_timed_gives_every_check_the_same_share() {
    let Ok(ahead) = Ahead::of(&Lengths::default(), &[&SLOW, &QUICK]);

    assert_eq!(ahead.span(), Ok(500));
  }

  fn pass(_device: &mut Device) -> CheckResult {
    Ok(())
  }

  const ANY: Check = Check {
    name: "",
    about: "A check.",
    feature: "nothing",
    since: "2026-09-05",
    bodies: &[Body::Device(pass)],
  };

  const SLOW: Check = Check {
    name: "040-slow",
    ..ANY
  };
  const QUICK: Check = Check {
    name: "050-quick",
    ..ANY
  };
  const ONE: Check = Check {
    name: "010-one",
    ..ANY
  };
  const TWO: Check = Check {
    name: "020-two",
    ..ANY
  };
  const THREE: Check = Check {
    name: "030-three",
    ..ANY
  };

  fn every() -> Result<Vec<&'static Check>, Never> {
    Ok(vec![&ONE, &TWO, &THREE])
  }

  fn check_names(checks: &[&Check]) -> Result<Vec<String>, Never> {
    Ok(checks.iter().map(|check| check.name.to_string()).collect())
  }

  fn timed(said: &[(&str, u64)]) -> Result<Lengths, Never> {
    let mut lengths = Lengths::default();

    for (name, seconds) in said {
      let Ok(()) = lengths.learned(name, Duration::from_secs(*seconds));
    }

    Ok(lengths)
  }

  fn finished(ahead: &mut Ahead) -> Result<(), Never> {
    let Ok(one) = ahead.expecting();

    ahead.finished(one)
  }

  #[test]
  fn what_a_run_writes_down_is_what_the_next_one_reads() {
    let Ok(lengths) = timed(&[("010-one", 4), ("020-two", 90)]);
    let Ok(said) = serialize(&lengths);

    assert_eq!(reading(&said), Ok(lengths));
  }

  #[test]
  fn a_line_nothing_here_wrote_is_not_read_as_a_length() {
    for held in ["", "\n", "010-one", "010-one later", " 12", "010-one 12s"] {
      let Ok(read) = reading(held);

      assert_eq!(read.known(), Ok(0), "{held:?} was read as a length");
    }
  }

  #[test]
  fn the_longest_goes_first() {
    let Ok(lengths) = timed(&[("010-one", 4), ("020-two", 90), ("030-three", 20)]);
    let Ok(every) = every();
    let Ok(ordered) = lengths.longest_first(&every);

    assert_eq!(
      check_names(&ordered),
      Ok(vec![
        "020-two".to_string(),
        "030-three".to_string(),
        "010-one".to_string()
      ])
    );
  }

  #[test]
  fn a_check_nothing_has_ever_timed_weighs_the_middle_and_keeps_its_place() {
    let Ok(lengths) = timed(&[("010-one", 4), ("030-three", 90)]);
    let Ok(every) = every();
    let Ok(ordered) = lengths.longest_first(&every);

    assert_eq!(lengths.middle(), Ok(Duration::from_secs(90)));
    assert_eq!(
      check_names(&ordered),
      Ok(vec![
        "020-two".to_string(),
        "030-three".to_string(),
        "010-one".to_string()
      ])
    );
  }

  #[test]
  fn a_machine_no_one_has_timed_is_given_the_table_that_travels() {
    let Ok(every) = every();
    let Ok(mut ahead) = Ahead::of(&Lengths::default(), &every);

    assert_eq!(ahead.far(), Ok(0));
    assert_ne!(
      ahead.whole(),
      Ok(None),
      "a fresh machine was promised nothing"
    );

    let Ok(()) = finished(&mut ahead);
    let Ok(far) = ahead.far();

    assert!(far > 0, "a check finished and the bar did not move");
  }

  #[test]
  fn a_machine_with_no_table_at_all_still_counts_checks() {
    let Ok(every) = every();
    let Ok(mut ahead) = Ahead::from(&Lengths::default(), &Lengths::default(), &every);

    assert_eq!(ahead.far(), Ok(0));
    assert_eq!(ahead.remaining(Duration::ZERO), Ok(None));
    assert_eq!(ahead.whole(), Ok(None));

    let Ok(()) = ahead.finished(Duration::ZERO);

    assert_eq!(ahead.far(), Ok(333));
  }

  #[test]
  fn what_this_machine_measured_is_never_overruled_by_what_travels() {
    let Ok(here) = timed(&[("010-one", 4)]);
    let Ok(there) = timed(&[("010-one", 400), ("020-two", 40)]);

    assert_eq!(
      expecting(&here, &there, Pace(1.0), "010-one"),
      Ok(Duration::from_secs(4))
    );
  }

  #[test]
  fn a_check_this_machine_has_not_timed_is_carried_over_at_this_machines_pace() {
    let Ok(here) = timed(&[("010-one", 4)]);
    let Ok(there) = timed(&[("010-one", 8), ("020-two", 40)]);
    let Ok(pace) = pace_of(&here, &there);

    assert_eq!(
      pace, 0.5,
      "this machine is twice the speed of the one that was carried"
    );
    assert_eq!(
      expecting(&here, &there, Pace(pace), "020-two"),
      Ok(Duration::from_secs(20))
    );
  }

  #[test]
  fn a_machine_with_nothing_in_common_with_the_carried_table_takes_it_as_it_stands() {
    let Ok(here) = timed(&[("040-slow", 4)]);
    let Ok(there) = timed(&[("010-one", 8)]);
    let Ok(pace) = pace_of(&here, &there);

    assert_eq!(pace, 1.0);
    assert_eq!(
      expecting(&here, &there, Pace(pace), "010-one"),
      Ok(Duration::from_secs(8))
    );
  }

  #[test]
  fn one_wild_check_cannot_send_the_whole_estimate_wild() {
    let Ok(here) = timed(&[("010-one", 100_000)]);
    let Ok(there) = timed(&[("010-one", 1)]);
    let Ok(pace) = pace_of(&here, &there);

    assert_eq!(pace, SLOWEST, "a single outlier was believed whole");
  }

  #[test]
  fn a_check_in_neither_table_is_no_more_surprising_than_the_rest() {
    let here = Lengths::default();
    let Ok(there) = timed(&[("010-one", 8), ("020-two", 40)]);
    let Ok(one) = expecting(&here, &there, Pace(1.0), "999-brand-new");

    assert!(!one.is_zero(), "a new check was given no length at all");
  }

  #[test]
  fn the_strip_moves_by_time_rather_than_by_check() {
    let Ok(lengths) = timed(&[("010-one", 10), ("020-two", 80), ("030-three", 10)]);
    let Ok(every) = every();
    let Ok(ordered) = lengths.longest_first(&every);
    let Ok(mut ahead) = Ahead::of(&lengths, &ordered);

    assert_eq!(ahead.whole(), Ok(Some(Duration::from_secs(100))));

    let Ok(()) = finished(&mut ahead);

    assert_eq!(
      ahead.far(),
      Ok(748),
      "the long one is most of the run and the strip says so, leaning behind"
    );
    assert_eq!(
      ahead.remaining(Duration::ZERO),
      Ok(Some(Duration::from_secs(20)))
    );
  }

  #[test]
  fn the_strip_ends_full_and_goes_no_further() {
    let Ok(lengths) = timed(&[("010-one", 10), ("020-two", 80), ("030-three", 10)]);
    let Ok(every) = every();
    let Ok(mut ahead) = Ahead::of(&lengths, &every);

    for _each in &every {
      let Ok(()) = finished(&mut ahead);
    }

    assert_eq!(ahead.far(), Ok(WHOLE));
    assert_eq!(ahead.remaining(Duration::ZERO), Ok(Some(Duration::ZERO)));

    let Ok(()) = finished(&mut ahead);

    assert_eq!(
      ahead.far(),
      Ok(WHOLE),
      "a check no one expected pushed the strip off the end"
    );
  }

  #[test]
  fn a_length_is_said_the_way_someone_waiting_would_say_it() {
    assert_eq!(about(Duration::from_secs(40)), Ok("40 seconds".to_string()));
    assert_eq!(about(Duration::from_secs(75)), Ok("a minute".to_string()));
    assert_eq!(about(Duration::from_secs(400)), Ok("6 minutes".to_string()));
  }
}
