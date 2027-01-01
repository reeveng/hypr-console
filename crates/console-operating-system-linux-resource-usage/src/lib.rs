//! What the machine spent while no one was watching, and what spent it.
//!
//! The device's own idle draw took a person sitting over an ssh session with
//! two sixty-second windows to find, and what it found -- an audio stack awake
//! on a machine with nothing playing -- was true for months before anyone
//! measured it. A measurement someone has to be present for is a measurement
//! of the moment they were present. So this is the same two readings taken
//! while no one is there: a line every few minutes, kept, and read afterwards.
//!
//! ## What one looks like
//!
//! ```text
//! {"at":1758240300,"up":67932.4,"slept":10423.0,"energy":41.230,"draw":9.12,
//!  "gpu":3.10,"percent":88,
//!  "busy":{"wireplumber":1234.5,"pipewire":701.2,"kew":688.0},
//!  "held":{"console-panels":212.4,"Hyprland":180.9,"kew":41.0}}
//! ```
//!
//! Every number on a line is a **counter, not a rate**: what is left in the
//! battery, seconds of CPU since a program started, seconds since the machine
//! came up.
//! A rate is a question about two moments and nothing here is entitled to
//! answer it -- a snapshot that wrote watts would be writing an average over a
//! window it chose, and the window someone wants is the one they ask about
//! afterwards. [`between`] is where two lines become watts. `draw` is the one
//! reading that is already a rate, because the battery answers that question
//! itself and nothing is gained by throwing the answer away.
//!
//! **The battery rather than RAPL.** `energy_uj` under `powercap` is the
//! obvious counter and a user service cannot read it: it is root-only on every
//! machine that carries the PLATYPUS mitigation, which is all of them. The
//! battery's own files are world-readable and answer a better question anyway
//! -- RAPL is the package, and what empties a handheld is the package plus the
//! screen plus the radios. The cost is that a machine on the cable says
//! nothing, which is honest: there is no drain to measure while it is filling.
//!
//! `up` counts suspended time and `slept` is how much of it was spent asleep,
//! so `up - slept` is what the machine was awake for and the only denominator
//! worth dividing by: a device that suspends for the night and is read in the
//! morning otherwise reports an idle draw of about a watt, which is a fact
//! about the night rather than about the desktop. A kernel with no
//! `total_hw_sleep` says nothing, and nothing is taken to mean it never slept.
//!
//! Which is why the watts come out of the windows that held no sleep at all,
//! and a reading with a suspend inside it is dropped from the rate the way a
//! reading on the cable is. One fall in the battery across a window that was
//! partly awake and partly asleep cannot be divided between the two: the
//! counters say how long each lasted and never which of them spent what.
//! Apportioning it at some assumed rate would be this crate writing down the
//! answer it was built to go and measure. A log that is nothing but straddling
//! windows says nothing, and says so.
//!
//! What a night asleep cost is a different question and the same windows
//! answer it the other way round. A window that was mostly asleep is one
//! sleep, near enough, because the timer does not fire while the machine is
//! down and fires within a few minutes of it waking; what the battery fell by
//! across it, over the hours asleep, is a rate that is *at most* what the
//! sleep drew, since the awake minutes either side are in it too. [`between`]
//! keeps the worst of them, because one sleep that kept the machine half awake
//! is the fault worth finding and an average over a week of good nights hides
//! it. A window that rose was on the cable and is not a sleep's cost.
//!
//! ## What spent it, by name rather than by number
//!
//! A pid is a number that means a different program next week, and a report
//! that names one is a report no one can read. So CPU time is summed by the
//! name in `/proc/pid/stat` -- every `wireplumber` on the machine is one line
//! -- and a restart shows up as a counter going backwards, which [`between`]
//! drops rather than counts as time spent. `NAMED` of them, which is the top
//! of the list by what each has spent since it started: a program that has
//! never used a second of CPU is not the one draining anything.
//!
//! What each name holds in memory is on the same line of `/proc/pid/stat`,
//! summed the same way and kept as `held`, in megabytes, `NAMED` of them by
//! size. A leak is the one thing a single reading cannot show and every pair
//! of them can, so [`between`] answers it as growth from the first reading to
//! the last, and only for the names that were there at both: a program that
//! started in between did not grow, it arrived.
//!
//! ## What died and came back
//!
//! A unit systemd restarts reads as up to every check that asks after it, and
//! a program that dumped core and was started again is running when anybody
//! looks. So a reading also keeps two counters: `restarts`, each unit's own
//! `NRestarts` from the system manager and the user's, and `crashes`, the
//! core dumps `systemd-coredump` is holding, by the name in the dump's file
//! name, which is the second of its dotted fields: a dot in the program's own
//! name is written `\x2e`, so that one never splits it. Only names above nothing are written, which is what keeps the line
//! short on a machine that is well. [`between`] adds up how far each rose
//! window by window, the way it adds up CPU time: a count that fell is a unit
//! stopped by hand or a dump vacuumed away, and neither is a crash.
//!
//! `TICK` is USER_HZ, which the kernel fixes at 100 for every architecture this
//! desktop is built for. `sysconf` would answer it at the cost of the one
//! unsafe call in this crate, and a wrong answer here scales every reading by
//! the same constant rather than changing which name is at the top. `PAGE` is
//! the same argument about the size of a page, which is four kilobytes on
//! every machine this desktop is built for.
//!
//! ## What it costs to ask
//!
//! A few hundred small reads out of `/proc` and a handful out of `/sys`, once every
//! few minutes, from a process that exits. Nothing stays resident, nothing
//! holds a device open, and the timer that runs it accepts a minute of slack so
//! the wake-up is shared with whatever else the machine was going to do.

#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]

use console_core_arithmetic::{Percent, Portion, WithinLimitsAdd};
use console_device_locations::LocalPlaces;
use std::collections::BTreeMap;
use std::fmt;
use std::io::Write;
use std::path::{Path, PathBuf};

use console_operating_system_atomic_writes::{Effect, LocalFiles, filesystem, read};
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::Program;
use console_core_finite_numbers::FiniteF64;
use console_core_never::Never;
use console_core_number_conversion::{Float, fitted, index};
use console_operating_system_battery::{PowerSource, charge, power_source};
use console_operating_system_linux_battery::{LocalBattery, first_system_battery};
use console_program_response_times::{LocalTiming, TimingSources, measuring};

pub use console_core_resource_usage::Sample;
use console_device_resource_log::{EncodingError, MAX_RECORD_BYTES, serialize};
use console_core_resource_usage::{
  Moment, Power, Seconds, Supply, WattHours, largest,
};

mod hardware;
mod live;
mod log;

pub use live::LinuxUsage;
pub use log::recent_sleep;

const UPTIME: &str = "/proc/uptime";

const SLEPT: &str = "/sys/power/suspend_stats/total_hw_sleep";

const SENSORS: &str = "/sys/class/hwmon";

const AMDGPU: &str = "amdgpu";

const DRAWN: &str = "power1_average";

const RUNNING: &str = "/proc";

const COREDUMPS: &str = "/var/lib/systemd/coredump";

const DUMPED: &str = "core";

const ESCAPED_DOT: &str = "\\x2e";

const RESTARTS: &str = "NRestarts=";

const UNIT: &str = "Id=";

const STORE: &str = "used.jsonl";

const MILLION: f64 = 1_000_000.0;

const TICK: f64 = 100.0;
const NONE: f64 = 0.0;

const FIELDS_BEFORE_UTIME: u32 = 11;

const FIELDS_BETWEEN_STIME_AND_RSS: u32 = 8;

const PAGE: f64 = 4_096.0;

const MEGABYTE: f64 = 1_048_576.0;

struct Spent {
  named: String,
  seconds: Seconds,
  megabytes: Option<f64>,
}

console_core_failures::failure! {
  #[derive(Debug)]
  pub enum Unsaid {
    Nowhere => "nothing says where a reading would be written",
    Encoding(fault: EncodingError) => "encoding the resource reading: {fault}",
    Oversized { bytes: u64 } =>
      ("the {bytes}-byte reading exceeds the {}-byte log line limit", MAX_RECORD_BYTES),
    Making(at: PathBuf, fault: std::io::Error) =>
      ("{}: making the directory for it: {fault}", at.display()),
    Opening(at: PathBuf, fault: std::io::Error) => ("{}: opening it: {fault}", at.display()),
    Writing(at: PathBuf, fault: std::io::Error) =>
      ("{}: appending to it: {fault}", at.display()),
  }
}

impl std::error::Error for Unsaid {}

pub trait Service {
  fn log_path(&mut self) -> Result<Option<PathBuf>, Never>;

  fn sample(&mut self, at: u64) -> Result<Moment, Never>;

  fn append(&mut self, at: &Path, moment: &Moment) -> Result<(), Unsaid>;

  fn read_log(&mut self, at: &Path) -> std::io::Result<Option<Vec<Moment>>>;
}

pub struct LocalResources;

impl LocalResources {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide(Self).run(&mut ())
  }
}

impl Service for LocalResources {
  fn log_path(&mut self) -> Result<Option<PathBuf>, Never> {
    let Ok(ours) = LocalPlaces::run(console_device_locations::Base::State.ours());

    Ok(ours.map(|ours_2| ours_2.join(STORE)))
  }

  fn sample(&mut self, at: u64) -> Result<Moment, Never> {
    measure(at)
  }

  fn append(&mut self, at: &Path, moment: &Moment) -> Result<(), Unsaid> {
    append_moment(at, moment)
  }

  fn read_log(&mut self, at: &Path) -> std::io::Result<Option<Vec<Moment>>> {
    LocalFiles::run(log::read_log(at))
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn where_<ServiceProvider: Service>() -> impl Effect<Option<PathBuf>, Never, ServiceProvider>
{
  ServiceProvider::log_path
}

#[must_use = "this effect does nothing until it is run"]
pub fn read_log<ServiceProvider: Service>(
  at: &Path,
) -> impl Effect<Option<Vec<Moment>>, std::io::Error, ServiceProvider> {
  move |service: &mut ServiceProvider| service.read_log(at)
}

fn parse_number(text: &str) -> Result<Option<f64>, Never> {
  Ok(match text.trim().parse::<FiniteF64>() {
    Ok(number) => Some(f64::from(number)),
    Err(_not_a_finite_number) => None,
  })
}

fn number(at: &Path) -> Result<Option<f64>, Never> {
  let Ok(held) = LocalFiles::run(read(at));
  let Ok(text) = held.text();

  match text {
    Some(text_2) => parse_number(&text_2),
    None => Ok(None),
  }
}

fn kernel_device(at: &Path) -> Result<Option<PathBuf>, Never> {
  let resolved = match LocalFiles::run(filesystem::canonicalize(at)) {
    Ok(path) => Some(path),
    Err(_unavailable) => None,
  };

  Ok(match resolved {
    Some(path) if path.starts_with("/sys/devices") => Some(path),
    Some(_) | None => None,
  })
}

fn kernel_word(at: &Path) -> Result<Option<String>, Never> {
  Ok(
    match LocalFiles::run(console_operating_system_atomic_writes::read_bounded_text(at, 128)) {
      Ok(word) => Some(word.trim().to_owned()),
      Err(_unavailable) => None,
    },
  )
}

fn kernel_count(at: &Path) -> Result<Option<u64>, Never> {
  let Ok(word) = kernel_word(at);

  Ok(match word.map(|text| text.parse::<u64>()) {
    Some(Ok(count)) => Some(count),
    Some(Err(_not_a_count)) => None,
    None => None,
  })
}

fn brightness() -> Result<Option<u32>, Never> {
  let devices = match LocalFiles::run(filesystem::read_directory("/sys/class/backlight")) {
    Ok(devices) => devices,
    Err(_unavailable) => return Ok(None),
  };

  Ok(devices.flatten().find_map(|device| {
    let Ok(resolved) = kernel_device(&device.path());
    let at = resolved?;
    let Ok(actual) = kernel_count(&at.join("actual_brightness"));
    let Ok(maximum) = kernel_count(&at.join("max_brightness"));
    let (used, total) = actual.zip(maximum)?;
    let Ok(reading) = Percent::ratio(Portion { used, total });
    let percent = reading?;
    let Ok(value) = percent.get();
    Some(u32::from(value))
  }))
}

fn up() -> Result<Option<f64>, Never> {
  let Ok(held) = LocalFiles::run(read(Path::new(UPTIME)));
  let Ok(text) = held.text();

  let first = text
    .as_deref()
    .map(str::split_whitespace)
    .and_then(|mut words| words.next());

  match first {
    Some(first_2) => parse_number(first_2),
    None => Ok(None),
  }
}

fn slept() -> Result<f64, Never> {
  let Ok(microseconds) = number(Path::new(SLEPT));

  Ok(match microseconds {
    Some(microseconds_2) => microseconds_2 / MILLION,
    None => NONE,
  })
}

fn gpu() -> Result<Option<f64>, Never> {
  let sensors = match console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_directory(SENSORS),
  ) {
    Ok(sensors) => sensors,
    Err(_nothing_to_ask) => return Ok(None),
  };

  let Ok(limit) = index(hardware::SENSOR_LIMIT);

  for sensor in sensors.take(limit).flatten().map(|sensor| sensor.path()) {
    let Ok(resolved) = kernel_device(&sensor);
    let device = match resolved {
      Some(device_path) => device_path,
      None => continue,
    };
    let Ok(held) = LocalFiles::run(read(&device.join("name")));
    let Ok(named) = held.text();

    match named.as_deref().map(str::trim) {
      Some(AMDGPU) => {}
      Some(_) | None => continue,
    }

    let Ok(power) = hardware::awake(&device);

    match power {
      hardware::Power::Available => {}
      hardware::Power::Unavailable => continue,
    }

    let Ok(microwatts) = number(&device.join(DRAWN));

    match microwatts {
      Some(microwatts_2) => return Ok(Some(microwatts_2 / MILLION)),
      None => continue,
    }
  }

  Ok(None)
}

fn parse_spent(text: &str) -> Result<Option<Spent>, Never> {
  let (through_name, rest) = match text.rsplit_once(')') {
    Some(split) => split,
    None => return Ok(None),
  };

  let named = match through_name.split_once('(') {
    Some((_, named)) => named.to_string(),
    None => return Ok(None),
  };

  process_usage(named, rest)
}

fn stat_count(field: Option<&str>) -> Result<Option<u64>, Never> {
  Ok(match field.map(str::parse::<u64>) {
    Some(Ok(count)) => Some(count),
    Some(Err(_not_a_number)) => None,
    None => None,
  })
}

fn process_usage(named: String, rest: &str) -> Result<Option<Spent>, Never> {
  let Ok(before) = index(FIELDS_BEFORE_UTIME);
  let mut fields = rest.split_whitespace().skip(before);
  let Ok(user) = stat_count(fields.next());
  let Ok(system) = stat_count(fields.next());
  let Ok(between) = index(FIELDS_BETWEEN_STIME_AND_RSS);
  let Ok(resident) = stat_count(fields.nth(between));

  let megabytes = resident.map(|pages| {
    let Ok(count) = pages.float();

    count * PAGE / MEGABYTE
  });

  Ok(user.zip(system).map(|(user_ticks, system_ticks)| {
    let Ok(ticks) = user_ticks.within_limits_add(system_ticks).float();

    Spent {
      named,
      seconds: Seconds(ticks / TICK),
      megabytes,
    }
  }))
}

#[derive(Debug, Clone, PartialEq)]
struct Running {
  busy: Vec<(String, f64)>,
  held: Vec<(String, f64)>,
}

fn running_processes() -> Result<Running, Never> {
  let running = match console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_directory(RUNNING),
  ) {
    Ok(running) => running,
    Err(_nothing_to_ask) => {
      return Ok(Running {
        busy: Vec::new(),
        held: Vec::new(),
      });
    }
  };
  let mut spent: BTreeMap<String, f64> = BTreeMap::new();
  let mut resident: BTreeMap<String, f64> = BTreeMap::new();

  for process in running.flatten().map(|process| process.path()) {
    let numbered = process
      .file_name()
      .and_then(|named| named.to_str())
      .map(|named| named.parse::<u32>());

    match numbered {
      Some(Ok(_a_process)) => {}
      None => continue,
      Some(Err(_not_a_number)) => continue,
    }

    let Ok(held) = LocalFiles::run(read(&process.join("stat")));
    let Ok(text) = held.text();

    let text_3 = match text {
      Some(text_2) => text_2,
      None => continue,
    };
    let Ok(spending) = parse_spent(&text_3);

    let Spent {
      named,
      seconds,
      megabytes,
    } = match spending {
      Some(spending_2) => spending_2,
      None => continue,
    };

    match megabytes {
      Some(megabytes_2) => *resident.entry(named.clone()).or_insert(NONE) += megabytes_2,
      None => {}
    }

    *spent.entry(named).or_insert(NONE) += seconds.0;
  }

  let Ok(busy) = largest(spent);
  let Ok(held) = largest(resident);

  Ok(Running { busy, held })
}

pub fn restarts_in(said: &str) -> Result<Vec<(String, f64)>, Never> {
  let mut counted = Vec::new();

  for block in said.split("\n\n") {
    let unit = block.lines().find_map(|line| line.strip_prefix(UNIT));
    let restarts = block
      .lines()
      .find_map(|line| line.strip_prefix(RESTARTS))
      .map(str::parse::<u32>);

    match (unit, restarts) {
      (Some(name), Some(Ok(count @ 1..))) => counted.push((name.to_string(), f64::from(count))),
      (Some(_), Some(Ok(0))) => {}
      (Some(_), Some(Err(_not_a_count))) => {}
      (None, _) | (_, None) => {}
    }
  }

  Ok(counted)
}

fn restarts() -> Result<Vec<(String, f64)>, Never> {
  let mut counted = Vec::new();

  for manager in [None, Some("--user")] {
    let Ok(mut asking) = Program::Systemctl.command();

    asking
      .args(manager)
      .args(["show", "--property=Id,NRestarts", "*"]);

    let said = match console_program_lifetime::Effect::run(
      console_program_lifetime::capture_output(),
      &mut asking,
    ) {
      Ok(said) => said,
      Err(fault) => {
        let Ok(()) = warn_restarts(format_args!(
          "systemctl would not say what restarted: {fault}"
        ));
        continue;
      }
    };

    match said.status.code() {
      Some(0) => {}
      Some(_) | None => {
        let Ok(()) = restarts_for_manager(&said);

        continue;
      }
    }

    let listed = match std::str::from_utf8(&said.stdout) {
      Ok(listed) => listed,
      Err(fault) => {
        let Ok(()) = warn_restarts(format_args!(
          "systemctl's restart list was not UTF-8: {fault}"
        ));
        continue;
      }
    };
    let Ok(these) = restarts_in(listed);

    counted.extend(these);
  }

  Ok(counted)
}

fn restarts_for_manager(said: &std::process::Output) -> Result<(), Never> {
  match std::str::from_utf8(&said.stderr) {
    Ok(message) => {
      let Ok(()) = warn_restarts(format_args!(
        "systemctl would not say what restarted: {}",
        message.trim()
      ));
    }
    Err(fault) => {
      let Ok(()) = warn_restarts(format_args!(
        "systemctl would not say what restarted ({}) and its diagnostic was not UTF-8: {fault}",
        said.status
      ));
    }
  }

  Ok(())
}

fn warn_restarts(message: fmt::Arguments<'_>) -> Result<(), Never> {
  use console_core_logging::{LocalLogging, Record, Severity, destination_for, emit, run_shared};

  let severity = Severity::Warning;
  let Ok(destination) = LocalLogging::run(destination_for(severity));

  match destination {
    Some(output) => run_shared(
      emit(Record {
        severity,
        module: env!("CARGO_PKG_NAME"),
        message,
      }),
      output,
    ),
    None => Ok(()),
  }
}

pub fn dump_program(file: &str) -> Result<Option<String>, Never> {
  let mut fields = file.split('.');

  match fields.next() {
    Some(DUMPED) => {}
    Some(_) | None => return Ok(None),
  }

  let named = fields.next();
  let (_whose, _boot, _process, time) =
    (fields.next(), fields.next(), fields.next(), fields.next());

  dump_program_with_time(named, time)
}

fn dump_program_with_time(
  named: Option<&str>,
  time: Option<&str>,
) -> Result<Option<String>, Never> {
  Ok(match (named, time) {
    (Some(named_2), Some(time_2)) => match (
      named_2.is_empty(),
      time_2.as_bytes().iter().all(u8::is_ascii_digit),
    ) {
      (false, true) => Some(named_2.replace(ESCAPED_DOT, ".")),
      (true, _) | (_, false) => None,
    },
    (None, _) | (_, None) => None,
  })
}

fn crashes() -> Result<Vec<(String, f64)>, Never> {
  let dumps = match console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_directory(COREDUMPS),
  ) {
    Ok(dumps) => dumps,
    Err(_nothing_to_ask) => return Ok(Vec::new()),
  };
  let mut counted: BTreeMap<String, f64> = BTreeMap::new();

  for dump in dumps.flatten() {
    let file = dump.file_name();
    let name = match file.to_str() {
      Some(name) => name,
      None => continue,
    };
    let Ok(named) = dump_program(name);

    match named {
      Some(named_2) => *counted.entry(named_2).or_insert(NONE) += 1.0,
      None => {}
    }
  }

  Ok(counted.into_iter().collect())
}

#[must_use = "this effect does nothing until it is run"]
pub fn sample<ServiceProvider: Service>(at: u64) -> impl Effect<Moment, Never, ServiceProvider> {
  move |service: &mut ServiceProvider| service.sample(at)
}

#[must_use = "sample hardware without reading process names or writing the log"]
pub fn hardware_snapshot() -> impl Effect<Moment, Never, LocalResources> {
  |_: &mut LocalResources| {
    let Ok(at) = LocalTiming.unix_seconds();
    hardware_reading(at)
  }
}

fn hardware_reading(at: u64) -> Result<Moment, Never> {
  let Ok(mut moment) = power_reading(at, Sample::Periodic, None);
  let Ok(sensors) = hardware::observe();
  moment.hardware = Some(sensors);
  Ok(moment)
}

fn measure(at: u64) -> Result<Moment, Never> {
  let Ok(mut moment) = hardware_reading(at);
  let Ok(Running { busy, held }) = running_processes();
  let Ok(restarts) = restarts();
  let Ok(crashes) = crashes();
  moment.busy = busy;
  moment.held = held;
  moment.restarts = restarts;
  moment.crashes = crashes;

  Ok(moment)
}

#[must_use = "this effect does nothing until it is run"]
pub fn capture_power(
  kind: Sample,
  refresh_millihertz: Option<u32>,
) -> impl Effect<(), Unsaid, LocalResources> {
  move |resources: &mut LocalResources| {
    let Ok(setting) = measuring::LocalDefaults::run(measuring::current());

    match setting {
      measuring::Measuring::Off => return Ok(()),
      measuring::Measuring::On => {}
    }

    let Ok(at) = LocalTiming.unix_seconds();
    let Ok(log) = resources.log_path();
    let path = log.ok_or(Unsaid::Nowhere)?;
    let Ok(moment) = power_reading(at, kind, refresh_millihertz);

    append(&path, &moment).run(resources)
  }
}

fn power_reading(
  at: u64,
  sample: Sample,
  refresh_millihertz: Option<u32>,
) -> Result<Moment, Never> {
  let Ok(uptime) = up();
  let Ok((sleep, monotonic_ns)) = sleep_duration();
  let Ok(gpu) = gpu();
  let Ok(battery) = LocalBattery::run(first_system_battery());
  let Ok(at_device) = match battery {
    Some(device) => kernel_device(&device),
    None => Ok(None),
  };
  let (energy, draw, full, design) = match at_device {
    Some(device) => {
      let Ok(remaining) = number(&device.join("energy_now"));
      let Ok(power) = number(&device.join("power_now"));
      let Ok(capacity) = number(&device.join("energy_full"));
      let Ok(rated) = number(&device.join("energy_full_design"));

      (
        remaining.map(|value| WattHours(value / MILLION)),
        power.map(|value| value / MILLION),
        capacity.map(|value| WattHours(value / MILLION)),
        rated.map(|value| WattHours(value / MILLION)),
      )
    }
    None => (None, None, None, None),
  };
  let Ok(charged) = LocalBattery::run(charge());
  let Ok(supply) = supply_for(sample);
  let Ok(profile) = kernel_word(Path::new("/sys/firmware/acpi/platform_profile"));
  let Ok(boot) = kernel_word(Path::new("/proc/sys/kernel/random/boot_id"));
  let Ok(build) = LocalTiming::run(console_program_response_times::observation::build());
  let Ok(brightness_percent) = brightness();

  Ok(Moment {
    at,
    up: uptime.map(Seconds),
    slept: sleep,
    energy,
    draw,
    gpu,
    percent: charged.percent,
    hardware: None,
    power: Power {
      sample,
      supply: Some(supply),
      full,
      design,
      profile,
      brightness_percent,
      refresh_millihertz,
      boot,
      build,
      monotonic_ns,
    },
    busy: Vec::new(),
    held: Vec::new(),
    restarts: Vec::new(),
    crashes: Vec::new(),
  })
}

fn sleep_duration() -> Result<(Seconds, Option<u64>), Never> {
  let Ok(awake) = LocalTiming.monotonic();
  let Ok(boot_elapsed) = LocalTiming.since_boot();
  let Ok(sleep) = match (awake, boot_elapsed) {
    (Some(monotonic), Some(boottime)) => Ok(match boottime.checked_sub(monotonic) {
      Some(elapsed) => elapsed.as_secs_f64(),
      None => 0.0,
    }),
    _ => slept(),
  };
  let monotonic_ns = awake.map(|time| {
    let Ok(nanoseconds) = fitted::<_, u64>(time.as_nanos());

    nanoseconds
  });

  Ok((Seconds(sleep), monotonic_ns))
}

fn supply_for(sample: Sample) -> Result<Supply, Never> {
  let Ok(source) = LocalBattery::run(power_source());
  let supply = match (sample, source) {
    (Sample::Unplugged, _) => Supply::Battery,
    (Sample::PluggedIn, _) => Supply::Mains,
    (_, PowerSource::PluggedIn) => Supply::Mains,
    (_, PowerSource::WithoutBattery) => Supply::WithoutBattery,
    (_, PowerSource::OnBattery) => Supply::Battery,
  };
  Ok(supply)
}

#[must_use = "sample and append with one resource service"]
pub fn record<P: Service>(at: &Path, now: u64) -> impl Effect<(), Unsaid, P> {
  move |resources: &mut P| {
    let Ok(moment) = sample(now).run(resources);
    append(at, &moment).run(resources)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn append<ServiceProvider: Service>(
  at: &Path,
  moment: &Moment,
) -> impl Effect<(), Unsaid, ServiceProvider> {
  move |service: &mut ServiceProvider| service.append(at, moment)
}

fn append_moment(at: &Path, moment: &Moment) -> Result<(), Unsaid> {
  let text = append_text(moment)?;

  match at.parent() {
    Some(holding) => console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::create_folders(holding),
    )
    .map_err(|fault| Unsaid::Making(holding.to_path_buf(), fault))?,
    None => {}
  }

  let mut file = LocalFiles::run(filesystem::open_append(
    at,
    filesystem::AppendFile::CreateIfMissing,
  ))
  .map_err(|fault| Unsaid::Opening(at.to_path_buf(), fault))?;

  file
    .write_all(format!("{text}\n").as_bytes())
    .map_err(|fault| Unsaid::Writing(at.to_path_buf(), fault))
}

fn append_text(moment: &Moment) -> Result<String, Unsaid> {
  let text = serialize(moment).map_err(Unsaid::Encoding)?;
  let Ok(bytes) = fitted::<_, u64>(text.len());

  match bytes.cmp(&MAX_RECORD_BYTES) {
    std::cmp::Ordering::Greater => return Err(Unsaid::Oversized { bytes }),
    std::cmp::Ordering::Equal | std::cmp::Ordering::Less => {}
  }

  Ok(text)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_line_of_stat_says_the_time_spent_and_the_pages_held() {
    let said = "1212026 (a (b) c) R 1212024 1212024 1212024 0 -1 4194304 134 0 0 0 250 50 0 0 20 0 1 0 \
                    2147753 6438912 512 18446744073709551615 94194824380416";
    let Ok(spent) = parse_spent(said);
    let spent_2 = spent.map(
      |Spent {
         named,
         seconds,
         megabytes,
       }| (named, seconds, megabytes),
    );

    assert_eq!(
      spent_2,
      Some(("a (b) c".to_string(), Seconds(3.0), Some(2.0)))
    );
  }

  #[test]
  fn a_dump_is_named_for_the_program_even_with_a_dot_in_its_name() {
    let dump =
      "core.beam\\x2esmp.1000.0f4b9cfa000e476db9e4e1bd6226413b.739458.1789841676000000.zst";

    assert_eq!(dump_program(dump), Ok(Some("beam.smp".to_string())));
    assert_eq!(
      dump_program("core.kew.1000.0f4b.12.1789841676000000"),
      Ok(Some("kew".to_string()))
    );
    assert_eq!(
      dump_program("core.1000.0f4b.12.1789841676000000.zst"),
      Ok(None)
    );
    assert_eq!(dump_program("notes.txt"), Ok(None));
  }

  #[test]
  fn only_the_units_that_restarted_are_counted() {
    let said = "Id=seascape.service\nNRestarts=0\n\nId=default.target\n\nId=console-panels.service\nNRestarts=4\n";

    assert_eq!(
      restarts_in(said),
      Ok(vec![("console-panels.service".to_string(), 4.0)])
    );
  }
}
