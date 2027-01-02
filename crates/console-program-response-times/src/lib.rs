//! How long the machine kept someone waiting, written down where it adds up.
//! `console_manifest_engine::went` measures an apply, which is one program, on
//! demand, with the answer on stderr for whoever typed the variable. This is
//! the other half of the question and it is asked by no one: what a person
//! waits for on this device is a menu that takes a moment to appear, and no one
//! is standing at a terminal with a stopwatch when it does. So it is written
//! down as it happens, on the machine it happens on, and read afterwards.  One
//! line per thing waited for. Not one line per stamp with an id tying them
//! together: the id would exist only to put back what the writing took apart,
//! and every question anyone has -- how long does the menu take, is it worse
//! than last week, which stretch is the slow one -- would need the pieces
//! joined before it could be asked. A line is one opening, its stretches are
//! its fields, and they add up to what the line says was waited for.
//! ## What one looks like
//!
//! ```text
//! {"at":1756761123,"up":67932.4,"load":0.31,"who":"launcher","what":"opening",
//!  "waited":412.3,"press":11.4,"exec":3.1,"screen":21.0,"gtk":128.4,
//!  "built":9.2,"placed":96.1,"frame":143.1,
//!  "with":{"from":"pad","rows":73,"door":"menu"}}
//! ```
//!
//! `waited` is what a thumb waited, and the stretches after it are where that
//! went, in the order they happened. The wait and its phases are milliseconds.
//! The journal also records epoch seconds, uptime seconds, and the load average.
//! What the wait was *about* -- how many rows
//! were drawn, which door it came out of -- is under `with`, where it cannot be
//! mistaken for a stretch of the wait.
//!
//! ## `press`, and when there is none
//!
//! `press` is the stretch between a finger and this process existing, and it is
//! the only one nothing in this process can see. Whoever starts the program
//! stamps `CONSOLE_PRESSED` with the moment of the press and `CONSOLE_FROM`
//! with where it came from; `Waiting::on` reads them back.
//!
//! A stamp that is not there leaves the field out rather than writing a zero.
//! Zero is a measurement -- it says the machine answered instantly -- and a
//! field that says that on nine lines in ten is a field no one can believe on
//! the tenth. Absence says the honest thing, and `from` says why: an opening
//! from the bar has no `press` because waybar forks on the touch, so the fork
//! *is* the press and `exec` already holds the whole of that wait. An opening
//! from the pad has one, because the daemon holds the press for as long as a
//! turn of its loop takes before it starts anything.
//!
//! A stamp also goes stale. The environment is inherited, so a panel started by
//! a press carries that press to everything *it* ever starts, and a stamp read
//! back an hour later measured a wait that ended an hour ago. Anything past
//! `STALE` is not a press, and a program that starts something which is not a
//! press strips both marks with `not_a_press`.
//!
//! ## Where it goes, and why there
//!
//! `~/.local/state/console/waited.jsonl`, beside the tab a panel was left on
//! and not under `~/.cache`. A cache is the machine's own answer to a question
//! anyone can ask it again; this is the only record that the menu took four
//! hundred milliseconds at half past nine, and clearing it does not cost one
//! opening, it costs the week.
//!
//! Appended: every panel, the bar and the daemon write to the same file from
//! processes that know nothing about each other, and a single `write` of one
//! short line to a descriptor opened `O_APPEND` lands whole. So there is no
//! lock here, and nothing to hand over.
//!
//! The writing itself happens on a thread of the writing process's own, which
//! is `writing`. Nothing that is being timed opens a file, asks how long one is
//! or waits for a disk.
//!
//! The file is kept. It rotates at ten gigabytes, which on this device is a
//! stop against a program in a loop rather than a retention policy: the
//! question these lines exist to answer is whether the machine is getting
//! slower, and a store that keeps a week cannot be asked it.
//!
//! ## Always on
//!
//! Behind no variable. Timings that have to be asked for are timings no one has
//! when they want them: the openings worth reading about are the ones that
//! happened while someone was using the device, and by the time it is slow
//! enough to complain about, the run that was slow is over. It costs a handful
//! of `Instant`s and a line handed to a queue at the end of something that
//! already drew a window.

use console_core_arithmetic::WithinLimitsAdd;
use console_core_time::ElapsedTime;
pub mod frames;
pub mod interaction;
pub use interaction::InteractionBudget;
pub mod line;
pub mod measuring;
pub mod summary;
pub mod writing;

use console_core_time::{Duration, DurationArithmetic};
use console_operating_system_waiting::clock::Instant;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use console_operating_system_atomic_writes::{LocalFiles, filesystem, run_shared};
pub use console_device_external_programs::Effect;
use console_core_finite_numbers::{FiniteF64, ParseError};
use console_core_never::Never;
use console_core_number_conversion::{fitted, index};
use console_device_locations::Locations;
use console_core_time::MonotonicClock;
use console_operating_system_wall_clock::wall_time;
use console_operating_system_wall_clock_local::SystemWallClock;
use console_operating_system_wall_clock_local::measurements;
use console_operating_system_waiting::clock::SystemMonotonicClock;

const NOT_SAID: f64 = 0.0;

const LOADAVG: &str = "/proc/loadavg";

pub use writing::{LocalJournal, flush};
pub mod observation;

pub const PRESSED: &str = "CONSOLE_PRESSED";

pub const FROM: &str = "CONSOLE_FROM";

pub const FELT: Duration = Duration::from_millis(16);

pub const STALE: Duration = Duration::from_secs(10);

fn env_var(name: &str) -> Result<Option<String>, Never> {
  match std::env::var(name) {
    Ok(said) => Ok(Some(said)),
    Err(std::env::VarError::NotPresent) => Ok(None),
    Err(fault) => {
      console_core_logging::warn!("console-response-times: {name}: {fault}");

      Ok(None)
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn where_<Dependency: Locations>() -> impl Effect<Option<PathBuf>, Never, Dependency> {
  |locations: &mut Dependency| {
    let Ok(ours) = console_device_locations::Base::State.ours().run(locations);

    Ok(ours.map(|path| path.join("waited.jsonl")))
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wait<'a> {
  pub who: &'a str,
  pub what: &'a str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Note<'a> {
  pub name: &'a str,
  pub said: &'a str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Launch {
  pressed: Duration,
  accepted: Duration,
}

impl Launch {
  fn elapsed(self) -> Result<Duration, Never> {
    Ok(self.accepted.within_limits_subtract(self.pressed))
  }

  pub(crate) fn annotate(self, notes: &mut Vec<(String, line::Value)>) -> Result<(), Never> {
    let Ok(press) = fitted::<_, u64>(self.pressed.as_nanos());
    let Ok(accepted) = fitted::<_, u64>(self.accepted.as_nanos());
    notes.extend([
      ("press_monotonic_ns".to_owned(), line::Value::Count(press)),
      (
        "accepted_monotonic_ns".to_owned(),
        line::Value::Count(accepted),
      ),
    ]);
    Ok(())
  }
}

pub struct Waiting {
  launch: Option<Launch>,
  who: String,
  what: String,
  started: Instant,
  last: Instant,
  marks: Vec<(String, Duration)>,
  notes: Vec<(String, line::Value)>,
  before: Duration,
}

impl Waiting {
  pub fn launch(&self) -> Result<Option<Launch>, Never> {
    Ok(self.launch)
  }

  fn opening_from(
    wait: Wait<'_>,
    now: Instant,
    exec: Duration,
    launch: Option<Launch>,
    from: Option<String>,
  ) -> Result<Self, Never> {
    let elapsed = launch.map(Launch::elapsed).transpose()?;
    let Ok(mut waiting) = Self::opening(wait, now, exec, elapsed, from);
    waiting.launch = launch;

    match launch {
      Some(stamp) => {
        let Ok(()) = stamp.annotate(&mut waiting.notes);
      }
      None => {}
    }

    Ok(waiting)
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn on<Dependency: TimingSources>(wait: Wait<'_>) -> impl Effect<Self, Never, Dependency> {
    move |services: &mut Dependency| Self::on_with(wait, services)
  }

  fn on_with(wait: Wait<'_>, services: &mut impl TimingSources) -> Result<Self, Never> {
    let Ok(now) = services.now();

    let Ok(since) = since_exec().run(services);
    let Ok(pressed) = services.environment(PRESSED);
    let Ok(stamped) = since_press(pressed.as_deref(), services);
    let Ok(from) = came_from(services);

    let exec = match since {
      Some(exec) => exec,
      None => Duration::ZERO,
    };

    Self::opening_from(wait, now, exec, stamped, from)
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn start<'timing, Dependency: TimingSources>(
    wait: Wait<'timing>,
    pressed: Option<&'timing str>,
    from: &'timing str,
    exec: Duration,
  ) -> impl Effect<Self, Never, Dependency> {
    move |services: &mut Dependency| Self::start_with(wait, pressed, from, exec, services)
  }

  fn start_with(
    wait: Wait<'_>,
    pressed: Option<&str>,
    from: &str,
    exec: Duration,
    services: &mut impl TimingSources,
  ) -> Result<Self, Never> {
    let Ok(now) = services.now();

    let Ok(stamped) = since_press(pressed, services);
    let from_2 = match from.len() {
      0 => None,
      1.. => Some(from.to_owned()),
    };

    Self::opening_from(wait, now, exec, stamped, from_2)
  }

  fn opening(
    wait: Wait<'_>,
    now: Instant,
    exec: Duration,
    stamped: Option<Duration>,
    from: Option<String>,
  ) -> Result<Self, Never> {
    let Ok(mut waiting) = Self::at(wait, now);

    waiting.before = match stamped {
      Some(elapsed) => {
        let press = elapsed.within_limits_subtract(exec);
        waiting.marks.push(("press".to_owned(), press));

        exec.within_limits_add(press)
      }
      None => exec,
    };

    waiting.marks.push(("exec".to_owned(), exec));

    match from {
      Some(origin) => waiting
        .notes
        .push(("from".to_owned(), line::Value::Word(origin))),
      None => {}
    }

    Ok(waiting)
  }

  #[doc = "Start at a caller-observed boundary. Use one monotonic clock for all marks."]
  pub fn at(wait: Wait<'_>, now: Instant) -> Result<Self, Never> {
    Ok(Self {
      who: wait.who.to_owned(),
      what: wait.what.to_owned(),
      launch: None,
      started: now,
      last: now,
      marks: Vec::new(),
      notes: Vec::new(),
      before: Duration::ZERO,
    })
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn here<Dependency: TimingSources>(wait: Wait<'_>) -> impl Effect<Self, Never, Dependency> {
    move |services: &mut Dependency| {
      let Ok(now) = services.now();

      Self::at(wait, now)
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn mark<'timing, Dependency: TimingSources>(
    &'timing mut self,
    doing: &'timing str,
  ) -> impl Effect<(), Never, Dependency> {
    move |services: &mut Dependency| {
      let Ok(now) = services.now();
      self.mark_at(doing, now)
    }
  }

  pub fn mark_at(&mut self, doing: &str, now: Instant) -> Result<(), Never> {
    self
      .marks
      .push((doing.to_string(), now.time_since_or_zero(self.last)));
    self.last = now;
    Ok(())
  }

  fn insertion(&mut self, took: Duration) -> Result<u64, Never> {
    Ok(
      match self
        .marks
        .iter_mut()
        .enumerate()
        .find_map(|(at, (name, elapsed))| match name.as_str() {
          "exec" => Some((at, elapsed)),
          _ => None,
        }) {
        Some((at, was)) => {
          *was = was.within_limits_subtract(took);
          let Ok(place) = fitted::<_, u64>(at);

          place.within_limits_add(1)
        }
        None => {
          self.before = self.before.within_limits_add(took);

          0
        }
      },
    )
  }

  pub fn taking(&mut self, doing: &str, took: Duration) -> Result<(), Never> {
    let Ok(insertion) = self.insertion(took);
    let Ok(at) = index(insertion);
    self.marks.push((doing.to_string(), took));

    match self.marks.get_mut(at..) {
      Some(tail @ [_, ..]) => tail.rotate_right(1),
      Some([]) | None => {}
    }

    Ok(())
  }

  pub fn counted(&mut self, name: &str, many: u64) -> Result<(), Never> {
    self
      .notes
      .push((name.to_string(), line::Value::Count(many)));

    Ok(())
  }

  pub fn observed(&mut self, context: observation::Context) -> Result<(), Never> {
    self.notes.extend(context.notes);

    Ok(())
  }

  pub fn add_note(&mut self, note: Note<'_>) -> Result<(), Never> {
    self.notes.push((
      note.name.to_string(),
      line::Value::Word(note.said.to_string()),
    ));

    Ok(())
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn so_far<Dependency: TimingSources>(&self) -> impl Effect<Duration, Never, Dependency> {
    move |services: &mut Dependency| {
      let Ok(now) = services.now();
      self.elapsed_at(now)
    }
  }

  fn elapsed_at(&self, now: Instant) -> Result<Duration, Never> {
    Ok(self.before.within_limits_add(now.time_since_or_zero(self.started)))
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn done_if_felt<Dependency: TimingSources + writing::Journal>(
    self,
  ) -> impl Effect<(), Never, Dependency> {
    move |services: &mut Dependency| {
      let Ok(so_far) = self.so_far().run(services);

      match ::core::cmp::PartialOrd::partial_cmp(&(so_far), &(FELT)) {
        Some(::core::cmp::Ordering::Greater | ::core::cmp::Ordering::Equal) => {
          self.finish().run(services)
        }
        Some(::core::cmp::Ordering::Less) | None => Ok(()),
      }
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn finish<Dependency: TimingSources + writing::Journal>(
    self,
  ) -> impl Effect<(), Never, Dependency> {
    move |services: &mut Dependency| {
      let Ok(now) = services.now();
      self.finish_at(now).run(services)
    }
  }

  #[doc = "Exclude work done after the measured operation, such as gathering context."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn finish_at<Dependency: TimingSources + writing::Journal>(
    self,
    end: Instant,
  ) -> impl Effect<(), Never, Dependency> {
    move |services: &mut Dependency| {
      let Ok(waited) = self.elapsed_at(end);
      written_down(Record {
        who: self.who,
        what: self.what,
        waited,
        marks: self.marks,
        notes: self.notes,
      })
      .run(services)
    }
  }
}

pub(crate) struct Record {
  pub who: String,
  pub what: String,
  pub waited: Duration,
  pub marks: Vec<(String, Duration)>,
  pub notes: Vec<(String, line::Value)>,
}

pub trait TimingSources: MonotonicClock<Instant = Instant> {
  fn read_text(&mut self, at: &Path) -> io::Result<String>;

  fn unix_seconds(&mut self) -> Result<u64, Never>;

  fn since_boot(&mut self) -> Result<Option<Duration>, Never>;

  fn ticks_per_second(&mut self) -> Result<u64, Never>;

  fn monotonic(&mut self) -> Result<Option<Duration>, Never>;

  fn environment(&mut self, name: &str) -> Result<Option<String>, Never>;
}

pub struct LocalTiming;

impl LocalTiming {
  pub fn run<Value, Error>(effect: impl Effect<Value, Error, Self>) -> Result<Value, Error> {
    effect.provide(Self).run(&mut ())
  }
}

impl MonotonicClock for LocalTiming {
  type Instant = Instant;

  fn now(&self) -> Result<Instant, Never> {
    SystemMonotonicClock.now()
  }
}

impl TimingSources for LocalTiming {
  fn read_text(&mut self, at: &Path) -> io::Result<String> {
    LocalFiles::run(filesystem::read_text(at))
  }

  fn unix_seconds(&mut self) -> Result<u64, Never> {
    let Ok(now) = run_shared(wall_time(), &SystemWallClock);
    let Ok(since_epoch) = now.since_epoch_or_zero();

    Ok(since_epoch.as_secs())
  }

  fn since_boot(&mut self) -> Result<Option<Duration>, Never> {
    since_boot()
  }

  fn ticks_per_second(&mut self) -> Result<u64, Never> {
    measurements::ticks_per_second()
  }

  fn monotonic(&mut self) -> Result<Option<Duration>, Never> {
    lasted(measurements::monotonic(), "monotonic")
  }

  fn environment(&mut self, name: &str) -> Result<Option<String>, Never> {
    env_var(name)
  }
}

impl writing::Journal for LocalTiming {
  fn frame(&mut self, frame: frames::FrameRecord) -> Result<writing::Delivery, Never> {
    writing::queue_frame(frame)
  }

  fn append(&mut self, said: &str) -> Result<(), Never> {
    LocalJournal::run(writing::line(said))
  }

  fn flush(&mut self) -> Result<(), Never> {
    LocalJournal::run(writing::flush())
  }
}

#[must_use = "this effect does nothing until it is run"]
pub(crate) fn written_down<Dependency: TimingSources + writing::Journal>(
  kept: Record,
) -> impl Effect<(), Never, Dependency> {
  move |services: &mut Dependency| record_with(kept, services)
}

fn record_with(
  kept: Record,
  services: &mut (impl TimingSources + writing::Journal),
) -> Result<(), Never> {
  let Ok(said) = serialize_record(kept, services);
  writing::line(&said).run(services)
}

fn serialize_record(kept: Record, services: &mut impl TimingSources) -> Result<String, Never> {
  let load = match load().run(services) {
    Ok(load) => load,
    Err(fault) => {
      console_core_logging::warn!("console-response-times: {fault}");
      0.0
    }
  };

  let Ok(at) = services.unix_seconds();
  let Ok(up) = uptime().run(services);

  let entry = line::Entry {
    at,
    up: line::UptimeSeconds(match up {
      Some(up_2) => up_2.as_secs_f64(),
      None => NOT_SAID,
    }),
    load: line::LoadAverage(load),
    who: kept.who,
    what: kept.what,
    waited: kept.waited,
    marks: kept.marks,
    notes: kept.notes,
  };

  line::serialize(&entry)
}

#[must_use = "this effect does nothing until it is run"]
pub fn uptime<Dependency: TimingSources>() -> impl Effect<Option<Duration>, Never, Dependency> {
  |services: &mut Dependency| uptime_with(services)
}

fn uptime_with(services: &mut impl TimingSources) -> Result<Option<Duration>, Never> {
  let said = match services.read_text(Path::new("/proc/uptime")) {
    Ok(said) => said,
    Err(_unreadable) => return Ok(None),
  };

  let first = match said.split_whitespace().next() {
    Some(first) => first,
    None => return Ok(None),
  };

  uptime_with_try_from_secs_f(first)
}

fn uptime_with_try_from_secs_f(first: &str) -> Result<Option<Duration>, Never> {
  let seconds = match first.parse::<FiniteF64>() {
    Ok(seconds) => f64::from(seconds),
    Err(_not_a_number) => return Ok(None),
  };

  Ok(match Duration::try_from_secs_f64(seconds) {
    Ok(uptime) => Some(uptime),
    Err(_invalid_uptime) => None,
  })
}

#[derive(Debug)]
pub enum Unloaded {
  Read(std::io::Error),
  Empty,
  NotANumber(String, ParseError),
}

impl fmt::Display for Unloaded {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Unloaded::Read(fault) => write!(to, "{LOADAVG}: {fault}"),
      Unloaded::Empty => write!(to, "{LOADAVG}: it said nothing at all"),
      Unloaded::NotANumber(first, fault) => write!(to, "{LOADAVG}: {first:?}: {fault}"),
    }
  }
}

impl std::error::Error for Unloaded {}

#[must_use = "this effect does nothing until it is run"]
pub fn load<Dependency: TimingSources>() -> impl Effect<f64, Unloaded, Dependency> {
  |services: &mut Dependency| load_with(services)
}

fn load_with(services: &mut impl TimingSources) -> Result<f64, Unloaded> {
  let said = services
    .read_text(Path::new(LOADAVG))
    .map_err(Unloaded::Read)?;

  let first = match said.split_whitespace().next() {
    Some(first) => first,
    None => return Err(Unloaded::Empty),
  };

  first
    .parse::<FiniteF64>()
    .map(f64::from)
    .map_err(|fault| Unloaded::NotANumber(first.to_string(), fault))
}

#[must_use = "this effect does nothing until it is run"]
pub fn since_exec<Dependency: TimingSources>() -> impl Effect<Option<Duration>, Never, Dependency>
{
  |services: &mut Dependency| since_exec_with(services)
}

fn since_exec_with(services: &mut impl TimingSources) -> Result<Option<Duration>, Never> {
  let said = match services.read_text(Path::new("/proc/self/stat")) {
    Ok(said) => said,
    Err(_unreadable) => return Ok(None),
  };

  let Ok(start) = process_start(&said, services);
  let began = match start {
    Some(time) => time,
    None => return Ok(None),
  };

  let Ok(boot) = services.since_boot();

  Ok(boot.and_then(|up| up.checked_sub(began)))
}

fn process_start(
  stat: &str,
  services: &mut impl TimingSources,
) -> Result<Option<Duration>, Never> {
  let Ok(start) = started_at(stat);
  let started = match start {
    Some(time) => time,
    None => return Ok(None),
  };
  let Ok(ticks) = services.ticks_per_second();
  let Ok(rate) = tick_rate(ticks);

  Ok(rate.and_then(
    |frequency| match Duration::try_from_secs_f64(started / frequency) {
      Ok(time) => Some(time),
      Err(_invalid_start_time) => None,
    },
  ))
}

fn tick_rate(ticks: u64) -> Result<Option<f64>, Never> {
  match ticks {
    0 => return Ok(None),
    _ => {}
  }

  let ticks_f = match i32::try_from(ticks) {
    Ok(ticks_2) => f64::from(ticks_2),
    Err(fault) => {
      console_core_logging::warn!(
        "console-response-times: the clock ticks {ticks} times a second: {fault}"
      );

      return Ok(None);
    }
  };

  Ok(Some(ticks_f))
}

fn since_boot() -> Result<Option<Duration>, Never> {
  match measurements::since_boot() {
    Ok(time) => Ok(time),
    Err(fault) => lasted(Err(fault), "boot"),
  }
}

fn lasted(when: std::io::Result<Duration>, clock: &str) -> Result<Option<Duration>, Never> {
  Ok(match when {
    Ok(time) => Some(time),
    Err(fault) => {
      console_core_logging::warn!("console-response-times: the {clock} clock reported {fault}");
      None
    }
  })
}

pub fn started_at(stat: &str) -> Result<Option<f64>, Never> {
  let start = stat
    .rsplit_once(')')
    .and_then(|(_, after)| after.split_whitespace().nth(19));
  let field = match start {
    Some(field) => field,
    None => return Ok(None),
  };

  match field.parse::<FiniteF64>() {
    Ok(started) => Ok(Some(f64::from(started))),
    Err(fault) => {
      console_core_logging::warn!(
        "console-response-times: /proc/self/stat: field 22 is {field:?}: {fault}"
      );

      Ok(None)
    }
  }
}

fn since_press(
  pressed: Option<&str>,
  services: &mut impl TimingSources,
) -> Result<Option<Launch>, Never> {
  match pressed {
    Some(raw) => valid_launch(raw, services),
    None => Ok(None),
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn press_said<Dependency: TimingSources>() -> impl Effect<Option<String>, Never, Dependency> {
  |services: &mut Dependency| {
    let Ok(said) = services.environment(PRESSED);

    Ok(match said.as_deref().map(str::trim) {
      Some("") | None => None,
      Some(_) => said,
    })
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn from_said<Dependency: TimingSources>() -> impl Effect<String, Never, Dependency> {
  |services: &mut Dependency| {
    let Ok(came) = came_from(services);

    Ok(match came {
      Some(origin) => origin,
      None => String::new(),
    })
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn waited_since<Dependency: TimingSources>(
  raw: &str,
) -> impl Effect<Option<Duration>, Never, Dependency> {
  move |services: &mut Dependency| {
    let Ok(stamp) = valid_launch(raw, services);
    stamp.map(Launch::elapsed).transpose()
  }
}

fn valid_launch(raw: &str, services: &mut impl TimingSources) -> Result<Option<Launch>, Never> {
  let stamped: u64 = match raw.trim().parse() {
    Ok(stamped) => stamped,
    Err(_not_a_number) => return Ok(None),
  };

  let Ok(clock) = services.monotonic();

  let pressed = Duration::from_nanos(stamped);
  let waited = match clock.and_then(|now| now.checked_sub(pressed)) {
    Some(waited) => waited,
    None => return Ok(None),
  };

  let Ok(recent) = fresh(waited);
  Ok(
    recent
      .and(clock)
      .map(|accepted| Launch { pressed, accepted }),
  )
}

pub fn fresh(waited: Duration) -> Result<Option<Duration>, Never> {
  Ok(
    match ::core::cmp::PartialOrd::partial_cmp(&(waited), &(STALE)) {
      Some(::core::cmp::Ordering::Greater) => None,
      Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) | None => Some(waited),
    },
  )
}

fn came_from(services: &mut impl TimingSources) -> Result<Option<String>, Never> {
  let Ok(said) = services.environment(FROM);

  Ok(match said.as_deref() {
    Some("") | None => None,
    Some(_) => said,
  })
}

#[must_use = "this effect does nothing until it is run"]
pub fn monotonic_now<Dependency: TimingSources>()
-> impl Effect<Option<Duration>, Never, Dependency> {
  |services: &mut Dependency| services.monotonic()
}

#[must_use = "this effect does nothing until it is run"]
pub fn press_stamp<Dependency: TimingSources>()
-> impl Effect<Option<(&'static str, String)>, Never, Dependency> {
  |services: &mut Dependency| {
    let Ok(clock) = services.monotonic();

    Ok(clock.map(|now| (PRESSED, now.as_nanos().to_string())))
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn pressed<'timing, Dependency: TimingSources>(
  starting: &'timing mut Command,
  from: &'timing str,
) -> impl Effect<(), Never, Dependency> {
  move |services: &mut Dependency| {
    let Ok(received) = services.monotonic();
    pressed_at(starting, from, received)
  }
}

pub fn pressed_at(
  starting: &mut Command,
  from: &str,
  received: Option<Duration>,
) -> Result<(), Never> {
  match from.len() {
    0 => {
      let _ = starting.env_remove(FROM);
    }
    1.. => {
      let _ = starting.env(FROM, from);
    }
  }

  match received {
    Some(stamp) => {
      let _ = starting.env(PRESSED, stamp.as_nanos().to_string());
    }
    None => {
      let _ = starting.env_remove(PRESSED);
    }
  }

  Ok(())
}

pub fn not_a_press(starting: &mut Command) -> Result<(), Never> {
  let _ = starting.env_remove(PRESSED);
  let _ = starting.env_remove(FROM);

  Ok(())
}

#[cfg(test)]
mod tests {
  use console_device_external_programs::{ExternalCommand as _, Program};

  use super::*;
  use std::error::Error;

  #[test]
  fn when_a_process_began_is_read_past_a_name_with_spaces_in_it() {
    let fields: Vec<String> = (3..=22).map(|field| field.to_string()).collect();
    let stat = format!("1234 (a (odd) name) {}", fields.join(" "));
    assert_eq!(started_at(&stat), Ok(Some(22.0)));
  }

  #[test]
  fn nonfinite_clock_fields_are_unavailable() {
    let fields: Vec<String> = (3..=21).map(|field| field.to_string()).collect();

    for value in ["inf", "NaN", "1e999"] {
      let stat = format!("1234 (app) {} {value}", fields.join(" "));
      assert_eq!(started_at(&stat), Ok(None));
      assert_eq!(uptime_with_try_from_secs_f(value), Ok(None));
    }
  }

  #[test]
  fn a_line_that_is_not_a_stat_says_nothing() {
    assert_eq!(started_at(""), Ok(None));
    assert_eq!(started_at("1234 (launcher) S 4 5"), Ok(None));
  }

  #[test]
  fn the_machine_says_how_long_it_has_been_up_and_how_old_this_is() -> Result<(), Box<dyn Error>>
  {
    let Ok(up) = LocalTiming::run(uptime());
    let Ok(exec) = LocalTiming::run(since_exec());
    let Ok(now) = LocalTiming::run(monotonic_now());

    let elapsed = up.ok_or("missing uptime")?;
    assert_ne!(elapsed, Duration::ZERO);
    let _since_exec = exec.ok_or("missing time since exec")?;
    let _monotonic = now.ok_or("missing monotonic time")?;
    Ok(())
  }

  #[test]
  fn a_stamp_older_than_any_opening_is_not_a_press_at_all() {
    assert_eq!(
      fresh(STALE.within_limits_add(Duration::from_secs(1))),
      Ok(None)
    );
    assert_eq!(
      fresh(Duration::from_millis(40)),
      Ok(Some(Duration::from_millis(40)))
    );
    assert_eq!(
      fresh(STALE),
      Ok(Some(STALE)),
      "the window itself is still inside it"
    );
  }

  #[test]
  fn an_opening_that_nothing_stamped_says_nothing_about_a_press() {
    match std::env::var(PRESSED) {
      Ok(_) => {}
      Err(_nobody_pressed) => {
        let Ok(waiting) = LocalTiming::run(Waiting::on(Wait {
          who: "a test",
          what: "opening",
        }));

        let named: Vec<&str> = waiting
          .marks
          .iter()
          .map(|(name, _)| name.as_str())
          .collect();
        assert_eq!(named, ["exec"]);
      }
    }
  }

  fn handed(
    starting: &Command,
  ) -> Result<std::collections::BTreeMap<String, Option<String>>, Never> {
    Ok(
      starting
        .get_envs()
        .flat_map(|(name, said)| {
          let key = name.to_str()?;
          let text = said.and_then(std::ffi::OsStr::to_str).map(str::to_string);

          Some((key.to_string(), text))
        })
        .collect(),
    )
  }

  #[test]
  fn a_start_that_is_a_press_hands_on_the_moment_and_where_it_came_from()
  -> Result<(), Box<dyn Error>> {
    let Ok(mut starting) = Program::True.command();
    let Ok(()) = LocalTiming::run(pressed(&mut starting, "pad"));
    let Ok(handed) = handed(&starting);
    let from = handed.get(FROM).and_then(Option::as_deref);
    let stamp = handed.get(PRESSED).and_then(Option::as_deref);
    let stamp_2 = stamp.ok_or("no stamp was handed on")?;
    let _nanoseconds: u64 = stamp_2.parse()?;

    assert_eq!(from, Some("pad"));
    Ok(())
  }

  #[test]
  fn a_start_that_is_not_a_press_takes_both_marks_off_whatever_it_starts() {
    let Ok(mut starting) = Program::True.command();
    let Ok(()) = LocalTiming::run(pressed(&mut starting, "pad"));
    let Ok(()) = not_a_press(&mut starting);
    let Ok(handed) = handed(&starting);

    for name in [PRESSED, FROM] {
      assert_eq!(
        handed.get(name),
        Some(&None),
        "{name} was carried on to something no one pressed"
      );
    }
  }

  #[test]
  fn a_press_stamp_reads_back_as_a_moment_that_has_already_gone() -> Result<(), Box<dyn Error>> {
    let Ok(stamp) = LocalTiming::run(press_stamp());
    let (word, stamped) = stamp.ok_or("this machine has no monotonic clock")?;

    assert_eq!(word, PRESSED);

    let then: u128 = stamped.parse()?;
    let Ok(reading) = LocalTiming::run(monotonic_now());
    let clock = reading.ok_or("this machine has no monotonic clock")?;
    let now = clock.as_nanos();

    let _elapsed = now
      .checked_sub(then)
      .ok_or("the clock went backwards between two reads")?;
    Ok(())
  }

  #[test]
  fn a_short_press_is_zero_and_an_absent_press_is_omitted() {
    let Ok(now) = SystemMonotonicClock.now();
    let wait = Wait {
      who: "a test",
      what: "opening",
    };
    let exec = Duration::from_millis(20);
    let Ok(short) = Waiting::opening(wait, now, exec, Some(Duration::from_millis(10)), None);
    assert_eq!(short.before, exec);
    assert_eq!(
      short.marks,
      [
        ("press".to_owned(), Duration::ZERO),
        ("exec".to_owned(), exec)
      ]
    );

    let Ok(absent) = LocalTiming::run(Waiting::start(wait, None, "", exec));
    assert_eq!(absent.before, exec);
    assert_eq!(absent.marks, [("exec".to_owned(), exec)]);
    assert_eq!(absent.notes, []);
  }

  #[test]
  fn a_stretch_that_was_already_inside_the_exec_is_moved_out_of_it() {
    let Ok(now) = SystemMonotonicClock.now();
    let Ok(mut waiting) = Waiting::opening(
      Wait {
        who: "a test",
        what: "opening",
      },
      now,
      Duration::from_millis(100),
      Some(Duration::from_millis(110)),
      Some("pad".to_owned()),
    );
    assert_eq!(waiting.before, Duration::from_millis(110));
    assert_eq!(
      waiting.notes,
      [("from".to_owned(), line::Value::Word("pad".to_owned()))]
    );
    let whole = waiting.before;

    let Ok(()) = waiting.taking("screen", Duration::from_millis(20));

    let named: Vec<&str> = waiting
      .marks
      .iter()
      .map(|(name, _)| name.as_str())
      .collect();
    assert_eq!(named, ["press", "exec", "screen"]);
    assert_eq!(waiting.before, whole, "the total changed");
    assert_eq!(
      waiting
        .marks
        .iter()
        .map(|(_, took)| *took)
        .sum::<Duration>(),
      whole,
      "the stretches stopped adding up to the total"
    );
  }

  #[test]
  fn a_stretch_before_a_waiting_that_counts_nothing_before_it_is_added() {
    let Ok(mut waiting) = LocalTiming::run(Waiting::here(Wait {
      who: "a test",
      what: "opening",
    }));

    let Ok(()) = waiting.taking("looking", Duration::from_millis(5));

    assert_eq!(waiting.before, Duration::from_millis(5));
  }

  #[test]
  fn a_waiting_that_is_dropped_writes_nothing() -> Result<(), Box<dyn Error>> {
    let Ok(store) = console_device_locations::LocalPlaces::run(where_());
    let store_2 = store.ok_or("no home to keep the times under")?;

    let before = match LocalFiles::run(filesystem::metadata(&store_2)) {
      Ok(about) => about.len(),
      Err(_nothing_written_yet) => 0,
    };

    {
      let Ok(mut waiting) = LocalTiming::run(Waiting::here(Wait {
        who: "a test",
        what: "nothing",
      }));

      let Ok(()) = LocalTiming::run(waiting.mark("thinking about it"));
    }

    let after = match LocalFiles::run(filesystem::metadata(&store_2)) {
      Ok(about) => about.len(),
      Err(_nothing_written_yet) => 0,
    };

    assert_eq!(before, after, "a dropped waiting wrote a line");
    Ok(())
  }
}
