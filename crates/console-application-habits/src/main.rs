//! Foreground activity history and a native Wayland dashboard.

#![forbid(unsafe_code)]

use console_core_iteration::reject::*;

mod activity;
mod browser;
mod dashboard;
mod history;
mod idle;
mod report;
mod setup;
mod stored;

use std::env;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use console_operating_system_atomic_writes::LocalFiles;
use console_operating_system_atomic_writes::filesystem::{self, FileSystem};
use console_operating_system_atomic_writes::whole;
use console_core_finite_numbers::FiniteF64;
use console_core_number_conversion::{Float, whole_u64};
use console_device_locations::Base;
use console_device_locations::LocalPlaces;
use console_operating_system::Effect;
use console_operating_system_wall_clock::WallClock;

const APP_ID: &str = "console-habits";
const DEFAULT_INTERVAL: u64 = 60;
const DAY: u64 = 86_400;
const USAGE: &str = "Console Habits\n\n  console-application-habits [open]                 Open the dashboard\n  console-application-habits record                 Run the foreground recorder\n  console-application-habits interval [minutes]     Show or set the interval (0.25–10 minutes)\n  console-application-habits export [hours]         Write a Mermaid timeline to standard output\n  console-application-habits browser-setup BROWSER  Prepare the companion for brave, chromium, chrome, firefox, librewolf, or zen\n  console-application-habits install                Install the user launcher and start recording\n";

type Failure = Box<dyn std::error::Error>;
type Result<T> = std::result::Result<T, Failure>;

struct Paths {
  home: PathBuf,
  state: PathBuf,
  runtime: PathBuf,
}

impl Paths {
  fn new() -> Result<Self> {
    let Ok(user_home) = LocalPlaces::run(console_device_locations::home());
    let home = user_home.ok_or("HOME is required")?;
    let Ok(user_runtime) = LocalPlaces::run(console_device_locations::runtime());
    let runtime_base = user_runtime.ok_or("XDG_RUNTIME_DIR is required")?;
    let Ok(state_base) = xdg(Base::State, &home);
    let runtime = runtime_base.join("habits");
    let state = state_base.join("habits");
    Ok(Self {
      home,
      state,
      runtime,
    })
  }

  #[must_use = "this effect does nothing until it is run"]
  fn interval<Dependency: FileSystem>(&self) -> impl Effect<u64, Failure, Dependency> {
    move |files: &mut Dependency| match filesystem::read_text(self.state.join("interval-seconds"))
      .run(files)
    {
      Ok(text) => {
        let parse = text.trim().parse::<u64>()?;

        Ok(parse.clamp(15, 600))
      }
      Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
        ::core::cmp::Ordering::Equal => Ok(DEFAULT_INTERVAL),
        ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => Err(Failure::from(fault)),
      },
    }
  }
}

#[must_use]
fn xdg(base: Base, home: &Path) -> core::result::Result<PathBuf, console_core_never::Never> {
  let Ok(configured) = LocalPlaces::run(base.configured());

  match configured.reject(|path| !path.is_absolute()) {
    Some(path) => Ok(path),
    None => base.under(home),
  }
}

trait PrivateDirectories {
  fn create_private(&mut self, path: &Path) -> io::Result<()>;
}

#[must_use = "this effect does nothing until it is run"]
fn private_directory<Dependency: PrivateDirectories>(
  path: &Path,
) -> impl Effect<(), io::Error, Dependency> {
  move |directories: &mut Dependency| directories.create_private(path)
}

#[must_use = "this effect does nothing until it is run"]
fn now<'clock, Dependency: WallClock + ?Sized>()
-> impl Effect<u64, console_core_never::Never, &'clock Dependency> {
  |clock: &mut &'clock Dependency| {
    let Ok(unix_time) = console_operating_system_wall_clock::wall_time().run(clock);
    let Ok(elapsed) = unix_time.since_epoch_or_zero();
    Ok(elapsed.as_secs())
  }
}

fn seconds(minutes: &str) -> Result<u64> {
  let parsed = minutes.parse::<FiniteF64>()?;
  let interval = console_core_arithmetic::checked_in(f64::from(parsed), 0.25..=10.0)
    .map_err(|_| "choose an interval between 0.25 and 10 minutes")?;

  let Ok(seconds) = whole_u64(interval * 60.0);
  Ok(seconds)
}

#[test]
fn recording_intervals_are_finite_and_include_both_endpoints() -> Result<()> {
  let minimum = seconds("0.25")?;
  let maximum = seconds("10")?;
  assert_eq!(minimum, 15);
  assert_eq!(maximum, 600);

  for invalid in ["NaN", "inf", "1e999", "0.24", "10.1"] {
    assert!(matches!(seconds(invalid), Err(_)));
  }

  Ok(())
}

fn run(arguments: &[String]) -> Result<()> {
  let args: Vec<_> = arguments.iter().map(String::as_str).collect();

  match args.as_slice() {
    ["--help" | "-h"] => {
      print!("{USAGE}");
      return Ok(());
    }
    _command => {}
  }

  let paths = Paths::new()?;
  dispatch(&paths, &args)
}

fn dispatch(paths: &Paths, args: &[&str]) -> Result<()> {
  match args {
    [] | ["open"] => {
      setup::open(paths).run(&mut (setup::LocalLauncher, dashboard::LocalDashboard))
    }
    ["record"] => activity::record(paths).run(&mut activity::LocalRecorder),
    ["interval"] => show_interval(paths),
    ["interval", minutes] => run_minutes(paths, minutes),
    rest => configure_or_export(paths, rest),
  }
}

fn configure_or_export(paths: &Paths, args: &[&str]) -> Result<()> {
  match args {
    ["export", hours @ ..] => export_hours(paths, hours),
    ["browser-setup", name] => browser::setup(paths, name),
    ["install"] => setup::install(paths),
    ["native-messaging", ..] => console_operating_system::Effect::run(
      browser::host(paths),
      &mut (
        std::io::stdin(),
        console_operating_system::unix_datagram::LocalDatagrams,
      ),
    ),
    _ => Err(Box::from(format!("unknown arguments\n\n{USAGE}"))),
  }
}

fn export_hours(paths: &Paths, hours: &[&str]) -> Result<()> {
  match hours {
    [] => report::export(paths, 24),
    [written] => {
      let count = written.parse()?;
      report::export(paths, count)
    }
    _ => Err(Box::from(format!("unknown arguments\n\n{USAGE}"))),
  }
}

fn show_interval(paths: &Paths) -> Result<()> {
  let interval = LocalFiles::run(paths.interval())?;
  let Ok(seconds) = interval.float();
  println!("{} minute(s)", seconds / 60.0);
  Ok(())
}

fn run_minutes(paths: &Paths, minutes: &str) -> Result<()> {
  let interval = seconds(minutes)?;
  LocalFiles::run(filesystem::create_private_folders(&paths.state))?;
  LocalFiles::run(whole(
    &paths.state.join("interval-seconds"),
    interval.to_string().as_bytes(),
  ))?;
  println!("Sampling every {interval} seconds");
  Ok(())
}

fn main() -> ExitCode {
  let arguments: Vec<_> = env::args().skip(1).collect();

  match run(&arguments) {
    Ok(()) => ExitCode::SUCCESS,
    Err(fault) => {
      console_core_logging::warn!("{fault}");
      ExitCode::FAILURE
    }
  }
}
