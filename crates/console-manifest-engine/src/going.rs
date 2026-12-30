//! How far along an apply is.
//!
//! An apply on the device is minutes, most of it silent: pacman says nothing
//! useful, `cargo build --release` says nothing at all until it is finished,
//! and what someone watching over ssh gets is a cursor. The question they are
//! actually asking is not "what is it doing" -- the lines already say that --
//! but "how much longer", and nothing here could answer it.
//!
//! # Two readers, two shapes
//!
//! The strip under the bar on the device wants one number for the whole apply,
//! because it is one row of pixels and there is nowhere to put a second. It is
//! counted in thousandths of the whole, which is the strip's own unit and about
//! a point of fill: the build is most of an apply and most of a screen, and a
//! stage that can only move the number a hundredth at a time leaves it still
//! for whole minutes of it. The
//! person at the terminal wants the opposite: what is happening right now, and
//! whether it is still happening. So the same walk feeds both, and they are
//! drawn differently.
//!
//! The terminal is drawn the way pacman draws, because pacman is the thing
//! everyone on this machine already reads while they wait, and it is the one
//! that never leaves you wondering. Its shape, off its own format strings --
//! `(%*zu/%*zu) %ls%-*s` then `[%s]` then ` %3d%%` -- is a line per item:
//! counters padded to the width of the total so nothing jitters as they climb,
//! the name left, the bar right, redrawn over itself with a carriage return
//! while it fills and ended with a newline at a hundred so the finished line
//! stays on the screen as history. A run is then a list of things that got
//! done, with one line at the bottom still moving, and the thing a person is
//! actually watching for -- movement -- is on the line their eye is already on.
//!
//! Fixed widths, where pacman measures the terminal. Pacman has to: a package
//! name plus a version can be most of a line and it has no idea in advance. The
//! stages here are named in this file and the longest of them is known, so a
//! column wide enough for all of them is arithmetic rather than an ioctl, and
//! the whole line fits eighty.
//!
//! # Why the strip's number speeds up
//!
//! The stages are not equal and are nowhere near equal. Compiling every
//! program on the machine is most of an apply; writing sixty files and
//! restarting a dozen services is the rest; and the tail -- swapping the
//! release in, packing the add-on, writing two profiles -- is renames and a
//! zip, which is under a second all together.
//!
//! So the strip is weighted rather than counted. A bar that moved a
//! fourteenth per stage would sit at 8% through the minutes of the build and
//! then jump to the end, which is a bar that lies twice. Weighted, it crawls at
//! the beginning, where the time actually is, and runs at the end, where there
//! is nothing left to wait for. That is not a trick played on the reader: it is
//! what an apply does.
//!
//! The order it happens in is not a choice. Packages have to be installed
//! before what needs them is built, what is built has to exist before it is
//! staged, and nothing is swapped in before all of it is. It happens that this
//! is also longest-first, which is why the weights come out front-loaded
//! without anything being arranged.
//!
//! # Inside a stage
//!
//! A stage that is a loop over things says which thing it is on, and the
//! line fills as it goes: `during` hands the work a `Moving`, which takes
//! either a count out of a total or a bare fraction for the one stage that
//! has no honest total to count toward. Everything a stage would have
//! printed goes through `Moving::say`, which wipes the line, prints, and draws
//! it again underneath -- so the log scrolls past above a bar that stays put,
//! which is the arrangement pacman gets by ending each line when it is full.
//!
//! # Where the numbers come from
//!
//! Estimates, and said to be. `CONSOLE_TIMINGS=1 console apply` prints what
//! each stage actually took on the machine in front of you, and
//! `the_weights_add_up` is the only thing that has to stay true when they are
//! corrected. `packages` is the one that cannot be estimated honestly: it is
//! nothing on almost every apply and minutes on the one after someone adds a
//! package, so it is given a small weight and the bar jumps when it is not. The
//! wallpapers are the same shape for the same reason -- nothing at all unless
//! the table has a picture this machine has not pressed, and then a fetch and
//! a minute of one core for each of them -- and are given a small weight on the
//! same argument.

mod apply;
use apply::{Apply, Event, Output};
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_core_state_machine::{MultiEffectMachine, Queue};
use console_core_time::Duration;
use console_terminal_progress::{Progress, Watched};

use console_notifications_client::updating;

use crate::confirmation::{self, LocalConfirmation};

pub const READING: &str = "reading packages";
pub const WANTED: &str = "reading wanted";
pub const PACKAGES: &str = "installing";
pub const KEEPING: &str = "keeping";
pub const SWEEPING: &str = "sweeping";
pub const BUILDING: &str = "building";
pub const FILES: &str = "writing files";
pub const SWAPPING: &str = "swapping in";
pub const ADD_ON: &str = "the add-on";
pub const BROWSERS: &str = "the browsers";
pub const PROFILES: &str = "the profiles";
pub const SCREEN: &str = "the screen";
pub const WALLPAPERS: &str = "the wallpapers";
pub const SERVICES: &str = "services";
pub const RELEASE: &str = "keeping the release";

#[derive(Debug, Clone, Copy)]
pub struct Stage {
  pub label: &'static str,
  pub weight: u16,
}

pub const WHOLE: u16 = updating::WHOLE;

pub const STAGES: [Stage; 15] = [
  Stage {
    label: READING,
    weight: 10,
  },
  Stage {
    label: WANTED,
    weight: 10,
  },
  Stage {
    label: PACKAGES,
    weight: 60,
  },
  Stage {
    label: KEEPING,
    weight: 10,
  },
  Stage {
    label: SWEEPING,
    weight: 10,
  },
  Stage {
    label: BUILDING,
    weight: 590,
  },
  Stage {
    label: FILES,
    weight: 80,
  },
  Stage {
    label: SWAPPING,
    weight: 10,
  },
  Stage {
    label: ADD_ON,
    weight: 20,
  },
  Stage {
    label: BROWSERS,
    weight: 20,
  },
  Stage {
    label: PROFILES,
    weight: 30,
  },
  Stage {
    label: SCREEN,
    weight: 10,
  },
  Stage {
    label: WALLPAPERS,
    weight: 20,
  },
  Stage {
    label: SERVICES,
    weight: 100,
  },
  Stage {
    label: RELEASE,
    weight: 20,
  },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Audience {
  Bar,
  #[cfg(test)]
  NoOne,
}

fn tell(permille: u16, label: &str) -> Result<(), Never> {
  let Ok(()) =
    console_notifications_client::LocalNotifications::run(updating::wrote(&updating::Progress {
      permille,
      label: label.to_string(),
    }));

  Ok(())
}

#[derive(Debug)]
pub struct Going {
  apply: Apply,
  effects: Queue<Output>,
  told: Audience,
  took: Vec<(&'static str, Duration)>,
}

#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "the inner value is a dimensionless fraction of one apply stage"
  )
)]
pub struct StageFraction(pub f64);

pub struct Moving<'a> {
  going: &'a mut Going,
}

impl Moving<'_> {
  pub fn far(&mut self, far: StageFraction, now: &str) -> Result<(), Never> {
    self.going.dispatch(Event::Report(far, now.to_owned()))
  }

  pub fn at(&mut self, far: Progress, now: &str) -> Result<(), Never> {
    let Ok(part) = console_terminal_progress::fraction(far);
    let Ok(counted) = console_terminal_progress::format_count(far);

    self.far(StageFraction(part), &format!("{counted} {now}"))
  }

  pub fn say(&mut self, line: &str) -> Result<(), Never> {
    self.going.say(line)
  }
}

impl Going {
  pub fn starting() -> Result<Self, Never> {
    let Ok(watched) = console_terminal_progress::detect_terminal();
    Self::new(watched, Audience::Bar)
  }

  #[cfg(test)]
  pub fn quiet() -> Result<Self, Never> {
    Self::new(Watched::Not, Audience::NoOne)
  }

  fn new(watched: Watched, told: Audience) -> Result<Self, Never> {
    let Ok(many) = fitted::<_, u32>(STAGES.len());
    let Ok(mut effects) = Queue::with_capacity(2);
    let Ok(apply) = Apply::initialize(&(watched, many), None, &mut effects);
    let mut going = Self {
      apply,
      effects,
      told,
      took: Vec::new(),
    };
    let Ok(()) = going.flush();
    Ok(going)
  }

  pub fn through<T>(
    &mut self,
    label: &'static str,
    work: impl FnOnce() -> T,
  ) -> Result<T, Never> {
    self.through_handed(label, &mut (), |_nothing| work())
  }

  pub fn through_handed<M, T>(
    &mut self,
    label: &'static str,
    handed: &mut M,
    work: impl FnOnce(&mut M) -> T,
  ) -> Result<T, Never> {
    self.during_handed(label, handed, |item, _moving| work(item))
  }

  pub fn during<T>(
    &mut self,
    label: &'static str,
    work: impl FnOnce(&mut Moving) -> T,
  ) -> Result<T, Never> {
    self.during_handed(label, &mut (), |_nothing, moving| work(moving))
  }

  pub fn during_handed<M, T>(
    &mut self,
    label: &'static str,
    handed: &mut M,
    work: impl FnOnce(&mut M, &mut Moving) -> T,
  ) -> Result<T, Never> {
    let Ok(()) = self.dispatch(Event::Begin(label));
    let Ok(started) = LocalConfirmation::run(confirmation::started());
    let done = work(handed, &mut Moving { going: self });
    let Ok(took) = LocalConfirmation::run(confirmation::ended(label, started));
    self.took.push((label, took));
    let Ok(()) = self.dispatch(Event::Complete);
    Ok(done)
  }

  fn dispatch(&mut self, event: Event) -> Result<(), Never> {
    let Ok(next) = Apply::handle(std::mem::take(&mut self.apply), event, &mut self.effects);
    self.apply = next;
    self.flush()
  }

  fn flush(&mut self) -> Result<(), Never> {
    let Ok(effects) = self.effects.drain();

    for effect in effects {
      match effect {
        Output::Present(ending) => {
          let Ok(()) = self.apply.bar.present(Some(ending));
        }
        Output::Notify(permille) => match self.told {
          Audience::Bar => {
            let Ok(label) = self.apply.bar.caption();
            let Ok(()) = tell(permille, &label);
          }
          #[cfg(test)]
          Audience::NoOne => {}
        },
      }
    }

    Ok(())
  }

  pub fn say(&self, line: &str) -> Result<(), Never> {
    self.apply.bar.say(line)
  }

  #[cfg(test)]
  pub fn far(&self) -> Result<u16, Never> {
    self.apply.far()
  }

  pub fn finish(self) -> Result<Vec<(&'static str, Duration)>, Never> {
    let Ok(()) = self.apply.bar.wiped();

    match self.told {
      Audience::Bar => {
        let Ok(()) = console_notifications_client::LocalNotifications::run(updating::clear());
      }
      #[cfg(test)]
      Audience::NoOne => {}
    }

    Ok(self.took)
  }
}

fn weight_of(label: &str) -> Result<u16, Never> {
  for stage in STAGES {
    match stage.label.cmp(label) {
      std::cmp::Ordering::Equal => return Ok(stage.weight),
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {}
    }
  }

  Ok(0)
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::WithinLimitsAdd;
  use std::cell::Cell;
  use std::collections::BTreeSet;

  const HALF_THE_WORK: u16 = WHOLE / 2;

  #[test]
  fn a_stage_that_says_how_far_it_has_got_moves_the_bar_and_still_lands_where_it_should() {
    let Ok(mut going) = Going::quiet();
    let Ok(()) = going.through(READING, || ());
    let Ok(()) = going.through(WANTED, || ());
    let Ok(()) = going.through(PACKAGES, || ());
    let Ok(()) = going.through(KEEPING, || ());
    let Ok(()) = going.through(SWEEPING, || ());
    let Ok(before) = going.far();
    let Ok(seen) = going.during(BUILDING, |moving| {
      let mut seen = Vec::new();

      for far in [0.1, 0.5, 0.9] {
        let Ok(()) = moving.far(StageFraction(far), "a-crate");

        seen.push(far);
      }

      seen
    });
    let Ok(weight) = weight_of(BUILDING);

    assert_eq!(seen.len(), 3);
    assert_eq!(going.far(), Ok(before.within_limits_add(weight)));
  }

  #[test]
  fn what_a_stage_says_on_the_way_stays_inside_its_own_weight() {
    let Ok(mut going) = Going::quiet();
    let Ok(()) = going.through(READING, || ());
    let Ok(()) = going.during(PACKAGES, |moving| {
      let Ok(()) = moving.far(StageFraction(0.5), "fetching");
      assert_eq!(moving.going.far(), Ok(40));
      let Ok(()) = moving.far(StageFraction(2.0), "installed");
      assert_eq!(moving.going.far(), Ok(70));
    });
    assert_eq!(going.far(), Ok(70));
  }

  #[test]
  fn a_stage_that_says_it_has_gone_backwards_moves_nothing() {
    let Ok(mut going) = Going::quiet();
    let Ok(()) = going.through(READING, || ());
    let Ok(()) = going.during(PACKAGES, |moving| {
      for fraction in [0.5, 0.1, -1.0] {
        let Ok(()) = moving.far(StageFraction(fraction), "fetching");
        assert_eq!(moving.going.far(), Ok(40));
      }
    });
    assert_eq!(going.far(), Ok(70));
  }

  #[test]

  fn a_count_out_of_a_total_names_the_thing_and_says_how_many_are_left() {
    let Ok(mut going) = Going::quiet();
    let Ok(said) = going.during(FILES, |moving| {
      let Ok(()) = moving.at(Progress { done: 1, many: 4 }, "console/palette.css");
      let Ok(drawn) = moving.going.apply.bar.line();

      drawn
    });

    assert!(said.contains(" 25%"), "{said}");
    assert!(said.contains("(1/4) console/palette.css"), "{said}");
  }

  #[test]
  fn the_line_fills_as_the_count_climbs_and_never_runs_backwards() {
    let Ok(mut going) = Going::quiet();
    let Ok(seen) = going.during(BUILDING, |moving| {
      let mut seen: Vec<String> = Vec::new();

      for done in [0_u32, 1, 2, 1, 4] {
        let Ok(()) = moving.at(Progress { done, many: 4 }, "console-panel");
        let Ok(drawn) = moving.going.apply.bar.line();

        seen.push(drawn);
      }

      seen
    });
    let filled: Vec<u32> = seen
      .iter()
      .map(|line| {
        let Ok(filled) = fitted::<_, u32>(line.matches('#').count());

        filled
      })
      .collect();
    let mut sorted = filled.clone();

    sorted.sort_unstable();

    assert_eq!(filled, sorted, "the line went backwards: {filled:?}");
    assert!(
      matches!(filled.last(), Some(1..)),
      "the line never filled: {filled:?}"
    );
  }

  #[test]
  fn the_line_is_shaped_the_way_pacman_shapes_one() {
    let Ok(mut going) = Going::quiet();
    let Ok(()) = going.through(READING, || ());
    let Ok(said) = going.apply.bar.line();

    assert!(
      said.starts_with(&format!("( 1/{}) ", STAGES.len())),
      "{said}"
    );
    assert!(said.ends_with("] 100%"), "{said}");
  }

  #[test]
  fn the_weights_add_up() {
    let all: u16 = STAGES.iter().map(|stage| stage.weight).sum();

    assert_eq!(all, WHOLE, "the weights come to {all} rather than {WHOLE}");
  }

  #[test]
  fn no_stage_is_named_twice() {
    let mut seen = BTreeSet::new();
    let mut twice: Vec<&str> = Vec::new();

    for stage in STAGES {
      twice.extend((!seen.insert(stage.label)).then_some(stage.label));
    }

    assert!(twice.is_empty(), "{twice:?} is in the table more than once");
  }

  #[test]
  fn the_first_half_of_the_stages_is_most_of_the_work() {
    let front: u16 = STAGES
      .iter()
      .take(STAGES.len().div_euclid(2))
      .map(|stage| stage.weight)
      .sum();

    assert!(
      front > HALF_THE_WORK,
      "the first {} stages are only {front} of {WHOLE}, so the bar would run at \
             the start and crawl at the end",
      STAGES.len().div_euclid(2),
    );
  }

  #[test]
  fn walking_all_of_them_arrives() {
    let Ok(mut going) = Going::quiet();

    for stage in STAGES {
      let Ok(()) = going.through(stage.label, || ());
    }

    assert_eq!(going.far(), Ok(WHOLE));
  }

  #[test]
  fn every_stage_walked_is_counted_once() {
    let Ok(mut going) = Going::quiet();

    for stage in STAGES {
      let Ok(()) = going.through(stage.label, || ());
    }

    let Ok(said) = going.apply.bar.line();

    assert!(
      said.starts_with(&format!("({0}/{0})", STAGES.len())),
      "{said}"
    );
  }

  #[test]
  fn a_skipped_stage_still_ends_at_the_end() {
    let Ok(mut going) = Going::quiet();

    for stage in STAGES {
      match stage.label {
        PACKAGES => continue,
        _ => {}
      }

      let Ok(()) = going.through(stage.label, || ());
    }

    let Ok(far) = going.far();

    assert!(far < WHOLE, "nothing was skipped");

    let Ok(_) = going.finish();
  }

  #[test]
  fn a_stage_says_what_it_would_have_said_without_a_bar() {
    let Ok(mut going) = Going::quiet();
    let Ok(seven) = going.through(BUILDING, || 7);
    let Ok(said) = going.through(FILES, || Err::<(), String>("would not".to_string()));

    assert_eq!(seven, 7);
    assert_eq!(said, Err("would not".to_string()));

    let ran = Cell::new(0_u32);
    let Ok(()) = going.through(SERVICES, || ran.set(ran.get().within_limits_add(1)));

    assert_eq!(ran.get(), 1, "the work did not run exactly once");
  }

  #[test]
  fn a_stage_no_one_weighed_does_not_move_it() {
    let Ok(mut going) = Going::quiet();
    let Ok(()) = going.through(BUILDING, || ());
    let Ok(before) = going.far();
    let Ok(()) = going.through("something no one put in the table", || ());

    assert_eq!(going.far(), Ok(before));
  }

  #[test]
  fn it_does_not_go_past_the_end() {
    let Ok(mut going) = Going::quiet();

    for _ in 0..4 {
      for stage in STAGES {
        let Ok(()) = going.through(stage.label, || ());
      }
    }

    assert_eq!(going.far(), Ok(WHOLE));
  }
}
