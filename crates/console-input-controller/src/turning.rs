//! The loop, said as one turn of it.
//!
//! What is here is which device is read, when one that has gone is looked for
//! again, and in what order they are drained. None of that touches a device:
//! what a device is, is a trait, so the same loop runs against the machine and
//! against a world that exists only inside a test.
//!
//! A sort of device is one of them or all of them, and [`From::wants`] is
//! where that is said. Three of the four are one apiece -- there is one pad,
//! one keyboard InputPlumber makes, one touchpad -- and a keyboard someone
//! plugged in is every one of them, because two are as ordinary as one and a
//! press on the second has to count as much as a press on the first. That is
//! also why the hunt keeps looking after one is open: a second keyboard
//! arrives an hour later and nothing else would go and find it.
//!
//! How long to wait before the next turn is said here too, as a [`Wake`],
//! because it is a fact about what is held rather than about the machine. A
//! turn used to come fifty times a second forever, idle with the screen dark,
//! when almost everything this reads arrives as an event the kernel would wake
//! the loop for. What does not is a stick held over, a button repeating, a
//! finger on the pad and a device that is missing, so those are what ask for a
//! turn on a clock, and everything else waits for a press. The time a turn
//! hands the wheel and the repeat is the time since the last one only when one
//! of them was being looked at across it: a stick pushed after a minute of
//! nothing is a stick pushed now, not a minute of scrolling owed.
//!
//! A device there is one of that went away and was found again is said as an
//! [`crate::effect::InputNotice::Reconnected`] with how long it was gone, so a pad that drops
//! presses is a line somebody can count rather than a feeling. It is said even
//! on a turn that is otherwise deaf, because the turn after a resume is when
//! a pad is most likely to be coming back.

mod connections;

use core::cmp::Ordering;
use std::collections::BTreeMap;

use console_core_never::Never;
use console_input_event_devices::InputEvent;

use self::connections::{Change, Connections};
use crate::actions::Table;
use crate::clock::{Instant, Seconds};
use crate::effect::Effect;
use crate::finding::{self, DeviceInfo};
use crate::reading::{Arrived, Controller, From, Ranges, Wake, Wants};

const NEVER_LOOKED: Seconds = Seconds(f64::NEG_INFINITY);

pub struct Closed;

pub const READ: [From; 4] = [From::Pad, From::Keys, From::Touch, From::Typing];

pub const AWAY_SECONDS: f64 = 0.25;

pub const SETTLING_SECONDS: f64 = 0.5;

const DRY: u32 = 64;

pub const HUNT_SECONDS: f64 = 1.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Took {
  Acquired,
  Denied,
}

pub trait Plugged {
  fn every(&mut self) -> Vec<DeviceInfo>;

  fn open(&mut self, path: &str) -> Took;

  fn ranges(&self, path: &str) -> Ranges;

  fn drain(&mut self, path: &str) -> Result<Vec<InputEvent>, Closed>;
}

#[derive(Clone, Copy)]
enum Draining {
  AwaitingInput,
  Settling,
}

#[derive(Debug, Default)]
enum AfterResume {
  #[default]
  Waiting,
  Settling {
    until: Seconds,
  },
}

impl AfterResume {
  fn observe(&mut self, when: Instant, suspended: Seconds) -> Result<Draining, Never> {
    let now = when.since_boot;

    match suspended.0.partial_cmp(&AWAY_SECONDS) {
      Some(Ordering::Greater) => self.begin_settling(now),
      Some(Ordering::Less | Ordering::Equal) | None => self.still_settling(now),
    }
  }

  fn begin_settling(&mut self, now: Seconds) -> Result<Draining, Never> {
    *self = Self::Settling {
      until: Seconds(now.0 + SETTLING_SECONDS),
    };

    Ok(Draining::Settling)
  }

  fn still_settling(&mut self, now: Seconds) -> Result<Draining, Never> {
    match self {
      Self::Waiting => Ok(Draining::AwaitingInput),
      Self::Settling { until } => {
        let until_2 = *until;

        settled_or_not(now, until_2, self)
      }
    }
  }
}

fn settled_or_not(
  now: Seconds,
  until: Seconds,
  after: &mut AfterResume,
) -> Result<Draining, Never> {
  match now.partial_cmp(&until) {
    Some(Ordering::Less) => Ok(Draining::Settling),
    Some(Ordering::Equal | Ordering::Greater) | None => {
      *after = AfterResume::Waiting;

      Ok(Draining::AwaitingInput)
    }
  }
}

fn gap_of(last: Option<Instant>, when: Instant) -> Result<(f64, f64), Never> {
  Ok(match last {
    Some(was) => (
      when.since_boot.0 - was.since_boot.0,
      when.suspended.0 - was.suspended.0,
    ),
    None => (0.0, 0.0),
  })
}

#[derive(Clone, Copy)]
struct Drain<'a> {
  which: From,
  path: &'a str,
  now: Seconds,
  draining: Draining,
}

enum DrainStep {
  Again,
  Done,
}

enum Opened {
  Skipped,
  Took(Option<Effect>),
}

enum Hunt {
  Again,
  Done,
}

fn keep_going(wants: Wants, opened: Opened, back: &mut Vec<Effect>) -> Result<Hunt, Never> {
  match opened {
    Opened::Skipped => Ok(Hunt::Again),
    Opened::Took(effect) => {
      back.extend(effect);

      Ok(match wants {
        Wants::One => Hunt::Done,
        Wants::Every => Hunt::Again,
      })
    }
  }
}

#[derive(Debug, Default)]
pub struct Turning {
  pub held: Controller,
  told: BTreeMap<From, String>,
  devices: Connections,
  hunted: BTreeMap<From, Seconds>,
  last: Option<Instant>,
  after_resume: AfterResume,
}

impl Turning {
  pub fn pointed_at(told: BTreeMap<From, String>) -> Result<Self, Never> {
    Ok(Turning {
      told,
      ..Turning::default()
    })
  }

  pub fn turn(
    &mut self,
    machine: &mut impl Plugged,
    when: Instant,
  ) -> Result<Vec<Effect>, Never> {
    let Ok(across) = self.held.wake();

    let Ok((gap, slept)) = gap_of(self.last, when);

    let since = match across {
      Wake::Within(_) => gap,
      Wake::OnInput => 0.0,
    };

    let now = when.since_boot;
    self.last = Some(when);
    let Ok(draining) = self.after_resume.observe(when, Seconds(slept));

    let Ok(mut found) = self.find(machine, now);
    let Ok(drained) = self.drain_open(machine, now, draining);

    match draining {
      Draining::Settling => Ok(found),
      Draining::AwaitingInput => {
        found.extend(drained);
        self.after_drain(found, Seconds(since))
      }
    }
  }

  fn drain_open(
    &mut self,
    machine: &mut impl Plugged,
    now: Seconds,
    draining: Draining,
  ) -> Result<Vec<Effect>, Never> {
    let mut effect = Vec::new();

    for which in READ {
      let Ok(drained) = self.drain_which(machine, which, now, draining);

      effect.extend(drained);
    }

    Ok(effect)
  }

  fn drain_which(
    &mut self,
    machine: &mut impl Plugged,
    which: From,
    now: Seconds,
    draining: Draining,
  ) -> Result<Vec<Effect>, Never> {
    let Ok(active) = self.devices.paths(which);
    let paths: Vec<String> = match active {
      Some(paths) => paths.iter().cloned().collect(),
      None => Vec::new(),
    };
    let mut effect = Vec::new();

    for path in paths {
      let Ok(drained) = self.drain_device(
        machine,
        Drain {
          which,
          path: &path,
          now,
          draining,
        },
      );

      effect.extend(drained);
    }

    Ok(effect)
  }

  fn after_drain(
    &mut self,
    mut effect: Vec<Effect>,
    since: Seconds,
  ) -> Result<Vec<Effect>, Never> {
    let Ok(carried) = self
      .held
      .finger
      .apply(crate::touch::TouchRequest::FlushMotion);
    let Ok(ticked) = self.held.tick(since);

    effect.extend(carried);
    effect.extend(ticked);

    Ok(effect)
  }

  fn drain_device(
    &mut self,
    machine: &mut impl Plugged,
    drain: Drain<'_>,
  ) -> Result<Vec<Effect>, Never> {
    let tries = match drain.draining {
      Draining::AwaitingInput => 1,
      Draining::Settling => DRY,
    };
    let mut effects = Vec::new();

    for _ in 0..tries {
      let Ok(step) = self.drain_once(machine, drain, &mut effects);

      match step {
        DrainStep::Again => {}
        DrainStep::Done => break,
      }
    }

    Ok(effects)
  }

  fn drain_once(
    &mut self,
    machine: &mut impl Plugged,
    drain: Drain<'_>,
    effects: &mut Vec<Effect>,
  ) -> Result<DrainStep, Never> {
    let arrived = match machine.drain(drain.path) {
      Ok(arrived) => arrived,
      Err(Closed) => {
        let Ok(went) = self.remove_device(drain.which, drain.path, drain.now);
        effects.extend(went);

        return Ok(DrainStep::Done);
      }
    };

    match arrived.len() {
      0 => Ok(DrainStep::Done),
      1.. => self.take_events(arrived, drain, effects),
    }
  }

  fn take_events(
    &mut self,
    arrived: Vec<InputEvent>,
    drain: Drain<'_>,
    effects: &mut Vec<Effect>,
  ) -> Result<DrainStep, Never> {
    for event in arrived {
      let Ok(did) = self.held.saw(Arrived {
        from: drain.which,
        kind: event.kind,
        code: event.code,
        value: event.value,
        now: drain.now,
      });

      match drain.draining {
        Draining::AwaitingInput => effects.extend(did),
        Draining::Settling => {}
      }
    }

    Ok(DrainStep::Again)
  }

  pub fn bound_by(&mut self, table: Table) -> Result<(), Never> {
    self.held.table = table;

    Ok(())
  }

  pub fn wake(&self) -> Result<Wake, Never> {
    let Ok(held) = self.held.wake();

    let Ok(mut missing) = self.devices.missing();
    let discovery = missing.find_map(|which| match Wants::for_device(which) {
      Ok(Wants::One) => Some(Wake::Within(HUNT_SECONDS)),
      Ok(Wants::Every) => None,
    });

    let wake = match discovery {
      Some(deadline) => deadline,
      None => Wake::OnInput,
    };

    held.sooner(wake)
  }

  pub fn hunt_now(&mut self) -> Result<(), Never> {
    self.hunted.clear();

    Ok(())
  }

  pub fn missing_devices(&self) -> Result<Vec<From>, Never> {
    let Ok(missing) = self.devices.missing();
    Ok(missing.collect())
  }

  pub fn open_devices(&self) -> Result<Vec<(From, String)>, Never> {
    self.devices.open()
  }

  fn remove_device(
    &mut self,
    which: From,
    path: &str,
    now: Seconds,
  ) -> Result<Vec<Effect>, Never> {
    let Ok(_no_reconnect) = self.devices.apply(Change::Closed {
      which,
      path: path.to_owned(),
      now,
    });

    match which {
      From::Pad => self.held.pad_went(),
      From::Keys | From::Touch | From::Typing => Ok(Vec::new()),
    }
  }

  fn find(&mut self, machine: &mut impl Plugged, now: Seconds) -> Result<Vec<Effect>, Never> {
    let mut back = Vec::new();

    for which in READ {
      let Ok(found) = self.hunt_one(machine, which, now);

      back.extend(found);
    }

    Ok(back)
  }

  fn hunt_one(
    &mut self,
    machine: &mut impl Plugged,
    which: From,
    now: Seconds,
  ) -> Result<Vec<Effect>, Never> {
    let Ok(wants) = Wants::for_device(which);

    let Ok(active) = self.devices.paths(which);

    match (wants, active) {
      (Wants::One, Some(_)) => Ok(Vec::new()),
      (Wants::One, None) | (Wants::Every, _) => self.hunt_due(machine, which, now, wants),
    }
  }

  fn hunt_due(
    &mut self,
    machine: &mut impl Plugged,
    which: From,
    now: Seconds,
    wants: Wants,
  ) -> Result<Vec<Effect>, Never> {
    let looked = match self.hunted.get(&which).copied() {
      Some(looked) => looked,
      None => NEVER_LOOKED,
    };

    match ::core::cmp::PartialOrd::partial_cmp(&(now.0 - looked.0), &(HUNT_SECONDS)) {
      Some(::core::cmp::Ordering::Less) => Ok(Vec::new()),
      Some(::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater) | None => {
        self.hunted.insert(which, now);

        self.open_found(machine, which, now, wants)
      }
    }
  }

  fn open_found(
    &mut self,
    machine: &mut impl Plugged,
    which: From,
    now: Seconds,
    wants: Wants,
  ) -> Result<Vec<Effect>, Never> {
    let Ok(found) = self.at(machine, which);
    let mut back = Vec::new();

    for path in found {
      let Ok(opened) = self.try_path(machine, which, &path, now);
      let Ok(stop) = keep_going(wants, opened, &mut back);

      match stop {
        Hunt::Again => {}
        Hunt::Done => break,
      }
    }

    Ok(back)
  }

  fn try_path(
    &mut self,
    machine: &mut impl Plugged,
    which: From,
    path: &str,
    now: Seconds,
  ) -> Result<Opened, Never> {
    let Ok(paths) = self.devices.paths(which);

    match paths.and_then(|open| open.get(path)) {
      Some(_already_open) => Ok(Opened::Skipped),
      None => self.acquire(machine, which, path, now),
    }
  }

  fn acquire(
    &mut self,
    machine: &mut impl Plugged,
    which: From,
    path: &str,
    now: Seconds,
  ) -> Result<Opened, Never> {
    match machine.open(path) {
      Took::Denied => Ok(Opened::Skipped),
      Took::Acquired => self.took(machine, which, path, now),
    }
  }

  fn took(
    &mut self,
    machine: &mut impl Plugged,
    which: From,
    path: &str,
    now: Seconds,
  ) -> Result<Opened, Never> {
    match which {
      From::Pad => {
        let Ok(()) = self.held.reading(machine.ranges(path));
      }
      From::Keys | From::Touch | From::Typing => {}
    }

    let Ok(back) = self.devices.apply(Change::Opened {
      which,
      path: path.to_owned(),
      now,
    });

    Ok(Opened::Took(back))
  }

  fn at(&self, machine: &mut impl Plugged, which: From) -> Result<Vec<String>, Never> {
    match self.told.get(&which) {
      Some(path) => Ok(vec![path.clone()]),
      None => found_here(machine, which),
    }
  }
}

fn found_here(machine: &mut impl Plugged, which: From) -> Result<Vec<String>, Never> {
  let said = machine.every();
  let Ok(every) = devices_of(which, &said);

  Ok(every.into_iter().map(|says| says.path.clone()).collect())
}

fn devices_of(which: From, said: &[DeviceInfo]) -> Result<Vec<&DeviceInfo>, Never> {
  match which {
    From::Typing => finding::keyboards(said),
    From::Pad | From::Keys | From::Touch => one_device(which, said),
  }
}

fn one_device(which: From, said: &[DeviceInfo]) -> Result<Vec<&DeviceInfo>, Never> {
  let Ok(one) = match which {
    From::Pad => finding::gamepad(said),
    From::Keys => finding::keyboard(said),
    From::Touch | From::Typing => finding::touchpad(said),
  };

  Ok(one.into_iter().collect())
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::effect::Reconnected;
  use std::collections::BTreeSet;

  #[derive(Default)]
  struct Machine {
    plugged: BTreeSet<String>,
  }

  impl Plugged for Machine {
    fn every(&mut self) -> Vec<DeviceInfo> {
      Vec::new()
    }

    fn open(&mut self, path: &str) -> Took {
      self
        .plugged
        .get(path)
        .map_or(Took::Denied, |_| Took::Acquired)
    }

    fn ranges(&self, _path: &str) -> Ranges {
      Ranges::default()
    }

    fn drain(&mut self, path: &str) -> Result<Vec<InputEvent>, Closed> {
      self.plugged.get(path).map(|_| Vec::new()).ok_or(Closed)
    }
  }

  const PAD: &str = "/dev/input/event1";

  fn sample_paths() -> Result<BTreeMap<From, String>, Never> {
    Ok(
      [
        (From::Pad, PAD),
        (From::Keys, "/dev/input/event2"),
        (From::Touch, "/dev/input/event3"),
      ]
      .into_iter()
      .map(|(which, at)| (which, at.to_string()))
      .collect(),
    )
  }

  fn at(since_boot: Seconds) -> Result<Instant, Never> {
    Ok(Instant {
      since_boot,
      suspended: Seconds(0.0),
    })
  }

  fn turned(
    turning: &mut Turning,
    machine: &mut Machine,
    since_boot: Seconds,
  ) -> Result<Vec<Effect>, Never> {
    let Ok(now) = at(since_boot);

    turning.turn(machine, now)
  }

  #[test]
  fn with_everything_found_and_nothing_held_it_waits_for_a_press() {
    let Ok(paths) = sample_paths();
    let mut machine = Machine {
      plugged: paths.values().cloned().collect(),
    };
    let Ok(mut turning) = Turning::pointed_at(paths);
    let Ok(_) = turned(&mut turning, &mut machine, Seconds(1000.0));

    assert_eq!(turning.wake(), Ok(Wake::OnInput));
  }

  #[test]
  fn a_pad_that_is_missing_is_looked_for_on_a_clock() {
    let Ok(paths) = sample_paths();
    let mut machine = Machine {
      plugged: paths.values().cloned().collect(),
    };
    machine.plugged.remove(PAD);
    let Ok(mut turning) = Turning::pointed_at(paths);
    let Ok(_) = turned(&mut turning, &mut machine, Seconds(1000.0));

    assert_eq!(turning.wake(), Ok(Wake::Within(HUNT_SECONDS)));
  }

  #[test]
  fn something_plugged_in_is_looked_for_at_once_rather_than_after_the_hunt() {
    let Ok(paths) = sample_paths();
    let mut machine = Machine {
      plugged: paths.values().cloned().collect(),
    };
    machine.plugged.remove(PAD);
    let Ok(mut turning) = Turning::pointed_at(paths);
    let Ok(_) = turned(&mut turning, &mut machine, Seconds(1000.0));

    machine.plugged.insert(PAD.to_string());

    let Ok(_) = turned(&mut turning, &mut machine, Seconds(1000.1));

    assert_eq!(
      turning.missing_devices(),
      Ok(vec![From::Pad, From::Typing]),
      "not yet: the hunt was a moment ago"
    );

    let Ok(()) = turning.hunt_now();
    let Ok(_) = turned(&mut turning, &mut machine, Seconds(1000.2));

    assert_eq!(turning.missing_devices(), Ok(vec![From::Typing]));
  }

  fn reconnections(effects: &[Effect]) -> Result<Vec<Reconnected>, Never> {
    Ok(
      effects
        .iter()
        .flat_map(|effect| match effect {
          Effect::Input(crate::effect::InputNotice::Reconnected(back)) => Some(*back),
          Effect::Run(_)
          | Effect::Dispatch(_)
          | Effect::Frame(_)
          | Effect::Tell(_)
          | Effect::Input(crate::effect::InputNotice::Using(_)) => None,
        })
        .collect(),
    )
  }

  #[test]
  fn a_pad_that_went_and_came_back_says_how_long_it_was_gone() {
    let Ok(paths) = sample_paths();
    let mut machine = Machine {
      plugged: paths.values().cloned().collect(),
    };
    let Ok(mut turning) = Turning::pointed_at(paths);
    let Ok(first) = turned(&mut turning, &mut machine, Seconds(1000.0));

    assert_eq!(
      reconnections(&first),
      Ok(Vec::new()),
      "finding it the first time is not coming back"
    );

    machine.plugged.remove(PAD);

    let Ok(_) = turned(&mut turning, &mut machine, Seconds(1001.0));

    machine.plugged.insert(PAD.to_string());

    let Ok(back) = turned(&mut turning, &mut machine, Seconds(1004.0));

    assert_eq!(
      reconnections(&back),
      Ok(vec![Reconnected {
        device: From::Pad,
        gone: console_core_time::Duration::from_secs(3)
      }])
    );

    let Ok(after) = turned(&mut turning, &mut machine, Seconds(1006.0));

    assert_eq!(reconnections(&after), Ok(Vec::new()), "it came back once");
  }
}
