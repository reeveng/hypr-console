//! Control Console's Night Light and run its session daemon.

use std::fmt;
use std::io;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use console_core_arguments::{Flag, Operands, Presence, Subcommand, Takes, read_with};
use console_core_color::temperature::{MAX_KELVIN, MIN_KELVIN};
use console_core_never::Never;
use console_core_schema::Codec;
use console_core_time::Effect;
use console_core_words::Words;
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::Program;
use console_device_locations::{LocalPlaces, Locations};
use console_device_preferences::{LocalDefaults, Store};
use console_night_light_client::{Field, NightShift, SCHEDULE, Standing, Switched, at};
use console_operating_system::systemd::readiness::{LocalServiceManager, ServiceManager};
use console_operating_system::timer::{LocalTimers, Timers};
use console_operating_system::wayland::{Connections, LocalWayland};
use console_operating_system_atomic_writes::filesystem::FileSystem;
use console_operating_system_atomic_writes::{LocalFiles, Reader, Unwritten, Writer};
use console_operating_system_wall_clock::WallClock;

mod clock;
mod display;
mod temperature;

use temperature::{Temperature, configuration};

use display::{GammaPercent, Look};

type RuntimeServices<Places, Files, Wayland, Readiness, Time, Settings, LocationFiles, Restart> =
  Services<
    Places,
    Files,
    display::Services<Wayland, Readiness, Time, Settings, LocationFiles>,
    Restart,
  >;

const UNIT: &str = "console-warm.service";

const SET: Flag = Flag {
  spelling: "--set",
  takes: Takes::Value("FIELD=VALUE"),
  about: "change day/night Kelvin, dusk/dawn/step minutes or fallback sunset/sunrise (UTC HH:MM)",
};
const TEMPERATURE: Flag = Flag {
  spelling: "--temperature",
  takes: Takes::Value("KELVIN"),
  about: "use a fixed temperature in the daemon",
};
const GAMMA: Flag = Flag {
  spelling: "--gamma",
  takes: Takes::Value("PERCENT"),
  about: "scale output brightness in the daemon, from 0 to 200",
};
const IDENTITY: Flag = Flag {
  spelling: "--identity",
  takes: Takes::None,
  about: "use neutral colors in the daemon",
};

const COMMAND: console_core_arguments::Command = console_core_arguments::Command {
  name: "console-warm",
  about: "set Night Light or toggle it when called without a command",
  flags: &[TEMPERATURE, GAMMA, IDENTITY, SET],
  operands: Operands::None,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
enum Report {
  #[words(word = "get", about = "which way the switch is standing")]
  Get,
  #[words(
    word = "switched-on",
    about = "nothing said; the exit code is the answer"
  )]
  SwitchedOn,
  #[words(word = "curve", about = "print the fallback UTC schedule")]
  Curve,
  #[words(word = "on", about = "keep the display warm")]
  On,
  #[words(word = "scheduled", about = "follow the night light schedule")]
  Scheduled,
  #[words(word = "off", about = "turn night light off")]
  Off,
  #[words(word = "daemon", about = "run the service's night light daemon")]
  Daemon,
  #[words(
    word = "reset-display",
    about = "restore neutral colors when the Console service stops"
  )]
  ResetDisplay,
}

impl Subcommand for Report {
  fn variants() -> Result<impl Iterator<Item = Self>, Never> {
    Ok(Report::VARIANTS.iter().copied())
  }

  fn spelling(self) -> Result<&'static str, Never> {
    self.word()
  }

  fn about(self) -> Result<&'static str, Never> {
    Report::about(self)
  }
}

fn curve(store: &mut impl Store) -> Result<ExitCode, Never> {
  let Ok(settings) = SCHEDULE.current().run(store);
  let Ok(configuration) = configuration(settings);

  print!("{configuration}");

  Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
  let words: Vec<String> = std::env::args().skip(1).collect();

  let line = match read_with::<Report, String>(&COMMAND, &words) {
    Ok(line) => line,
    Err(refusal) => {
      let Ok(code) = refusal.print();

      return ExitCode::from(code);
    }
  };

  let Ok(asked) = line.subcommand();
  let Ok(temperature) = line.value(TEMPERATURE);
  let Ok(gamma) = line.value(GAMMA);
  let Ok(identity) = line.presence(IDENTITY);

  match (asked, temperature, gamma, identity) {
    (Some(Report::Daemon), _, _, _) | (_, None, None, Presence::Absent) => {}
    _ => {
      eprintln!("console-warm: display flags require the daemon command");
      return ExitCode::FAILURE;
    }
  }

  let Ok(setting) = line.value(SET);
  let options = DisplayOptions {
    setting,
    temperature,
    gamma,
    identity,
  };
  let services = move |_: &mut ()| {
    Ok(Services {
      preferences: (LocalPlaces, LocalFiles),
      display: display::Services {
        wayland: LocalWayland,
        readiness: LocalServiceManager,
        timers: LocalTimers,
        location: (LocalDefaults, LocalFiles),
      },
      restart,
    })
  };
  let Ok(code) = run(asked, options).provide_with(services).run(&mut ());

  code
}

struct DisplayOptions<'arguments> {
  setting: Option<&'arguments str>,
  temperature: Option<&'arguments str>,
  gamma: Option<&'arguments str>,
  identity: Presence,
}

struct Services<Places, Files, Display, Restart> {
  preferences: (Places, Files),
  display: Display,
  restart: Restart,
}

#[must_use = "this effect does nothing until it is run"]
fn run<
  Places: Locations,
  Files: FileSystem + Reader + Writer,
  Wayland: Connections,
  Readiness: ServiceManager,
  Time: Timers + WallClock,
  Settings: Store,
  LocationFiles: FileSystem + Reader,
  Restart: FnMut() -> Result<(), RestartError>,
>(
  asked: Option<Report>,
  options: DisplayOptions<'_>,
) -> impl Effect<
  ExitCode,
  Never,
  RuntimeServices<Places, Files, Wayland, Readiness, Time, Settings, LocationFiles, Restart>,
> {
  move |services: &mut Services<Places, Files, _, Restart>| run_with(asked, &options, services)
}

fn restored(at: &Path) -> Result<ExitCode, Never> {
  Ok(
    match console_compositor::native::LocalDatagrams::run(
      console_compositor::native::set_color_gains(at, [1.0; 3]),
    ) {
      Ok(()) => ExitCode::SUCCESS,
      Err(fault) => {
        eprintln!("console-warm: restoring neutral colors: {fault}");

        ExitCode::FAILURE
      }
    },
  )
}

fn reset_display() -> Result<ExitCode, Never> {
  let Ok(native) = display::native_control();

  Ok(match native {
    None => ExitCode::SUCCESS,
    Some(at) => {
      let Ok(returned) = restored(&at);

      returned
    }
  })
}

fn early(asked: Option<Report>, store: &mut impl Store) -> Result<Option<ExitCode>, Never> {
  match asked {
    Some(Report::ResetDisplay) => reset_display().map(Some),
    Some(Report::Curve) => curve(store).map(Some),
    Some(
      Report::Get
      | Report::SwitchedOn
      | Report::On
      | Report::Scheduled
      | Report::Off
      | Report::Daemon,
    )
    | None => Ok(None),
  }
}

fn standing_of(home: &Path, held: Standing) -> Result<NightShift, Never> {
  Ok(match held {
    Standing::Loaded(warmth) => warmth,
    Standing::Invalid(fault) => {
      let Ok(at) = at(home);
      console_core_logging::warn!("{}: {fault}", at.display());

      NightShift::Scheduled
    }
  })
}

fn preference(
  preferences: &mut (impl Locations, impl FileSystem + Reader + Writer),
) -> Result<(PathBuf, NightShift), ExitCode> {
  let Ok(said) = console_night_light_client::load_for_user().run(preferences);

  match said {
    Some((home, held)) => {
      let Ok(standing) = standing_of(&home, held);

      Ok((home, standing))
    }
    None => {
      eprintln!("console-warm: no HOME, so there is no one to remember for");

      Err(ExitCode::FAILURE)
    }
  }
}

fn print_standing(standing: NightShift) -> Result<ExitCode, Never> {
  let Ok(written) = standing.written();

  println!("{}", written.trim());

  Ok(ExitCode::SUCCESS)
}

fn switched_code(standing: NightShift) -> Result<ExitCode, Never> {
  let Ok(switched) = standing.switched();

  Ok(match switched {
    Switched::On => ExitCode::SUCCESS,
    Switched::Off => ExitCode::FAILURE,
  })
}

fn shown_code(shown: Result<(), Box<dyn std::error::Error>>) -> Result<ExitCode, Never> {
  Ok(match shown {
    Ok(()) => ExitCode::SUCCESS,
    Err(fault) => {
      eprintln!("console-warm: {fault}");

      ExitCode::FAILURE
    }
  })
}

fn finished(changed: Result<(), ChangeError>) -> Result<ExitCode, Never> {
  Ok(match changed {
    Ok(()) => ExitCode::SUCCESS,
    Err(ChangeError::Save(fault)) => {
      eprintln!("console-warm: {fault}");

      ExitCode::FAILURE
    }
    Err(ChangeError::Restart(RestartError::Failed(fault))) => {
      eprintln!("console-warm: restarting {UNIT} failed: {fault}");

      ExitCode::FAILURE
    }
    Err(ChangeError::Restart(RestartError::Rejected)) => {
      eprintln!(
        "console-warm: {UNIT} would not restart, so the screen is still what it was. \
                 It is written down, and the next start of the desktop will wear it."
      );

      ExitCode::FAILURE
    }
  })
}

fn run_with(
  asked: Option<Report>,
  options: &DisplayOptions<'_>,
  services: &mut Services<
    impl Locations,
    impl FileSystem + Reader + Writer,
    display::Services<
      impl Connections,
      impl ServiceManager,
      impl Timers + WallClock,
      impl Store,
      impl FileSystem + Reader,
    >,
    impl FnMut() -> Result<(), RestartError>,
  >,
) -> Result<ExitCode, Never> {
  let Ok(decided) = request_without_mode(
    asked,
    options.setting,
    &mut services.display.location.0,
    &mut services.restart,
  );

  match decided {
    Some(code) => return Ok(code),
    None => {}
  }

  let (home, standing) = match preference(&mut services.preferences) {
    Ok(held) => held,
    Err(code) => return Ok(code),
  };

  act(asked, &home, standing, options, services)
}

#[derive(Debug)]
enum ChangeError {
  Save(Unwritten),
  Restart(RestartError),
}

#[derive(Debug)]
enum RestartError {
  Failed(io::Error),
  Rejected,
}

fn change(
  home: &Path,
  wanted: NightShift,
  files: &mut (impl FileSystem + Writer),
  restart: &mut impl FnMut() -> Result<(), RestartError>,
) -> Result<(), ChangeError> {
  console_night_light_client::save(home, wanted)
    .run(files)
    .map_err(ChangeError::Save)?;

  restart().map_err(ChangeError::Restart)
}

fn request_without_mode(
  asked: Option<Report>,
  edit: Option<&str>,
  store: &mut impl Store,
  restart: &mut impl FnMut() -> Result<(), RestartError>,
) -> Result<Option<ExitCode>, Never> {
  match edit {
    None => early(asked, store),
    Some(value) => match asked {
      None => configure(value, store, restart).map(Some),
      Some(command) => {
        let Ok(name) = command.word();
        eprintln!("console-warm: --set cannot be combined with {name}");
        Ok(Some(ExitCode::FAILURE))
      }
    },
  }
}

fn configure(
  edit: &str,
  store: &mut impl Store,
  restart: &mut impl FnMut() -> Result<(), RestartError>,
) -> Result<ExitCode, Never> {
  match save_schedule(edit, store) {
    Ok(()) => finished(restart().map_err(ChangeError::Restart)),
    Err(fault) => {
      eprintln!("console-warm: {fault}");
      Ok(ExitCode::FAILURE)
    }
  }
}

fn editable_schedule(store: &mut impl Store) -> io::Result<console_night_light_client::Schedule> {
  match SCHEDULE.load().run(store) {
    Ok(settings) => Ok(settings),
    Err(console_device_preferences::Failure::Invalid(_)) => Ok(SCHEDULE.fallback),
    Err(fault) => Err(io::Error::other(format!(
      "Could not read the schedule: {fault:?}"
    ))),
  }
}

fn save_schedule(edit: &str, store: &mut impl Store) -> Result<(), Box<dyn std::error::Error>> {
  let (key, input) = edit.split_once('=').ok_or("Expected FIELD=VALUE")?;
  let field = Field::SCHEMA
    .decode(key)
    .map_err(|_| "Unknown schedule field")?;
  let current = editable_schedule(store)?;
  let next = field.change(current, input)?;
  SCHEDULE
    .save(&next)
    .run(store)
    .map(drop)
    .map_err(|fault| io::Error::other(format!("Could not save the schedule: {fault:?}")))?;
  Ok(())
}

fn restart() -> Result<(), RestartError> {
  let Ok(mut asking) = Program::Systemctl.command();
  let status = console_program_lifetime::Effect::run(
    console_program_lifetime::wait_for_exit(),
    asking.args(["--user", "restart", UNIT]),
  )
  .map_err(RestartError::Failed)?;

  match status.code() {
    Some(0) => Ok(()),
    Some(_) | None => Err(RestartError::Rejected),
  }
}

fn fixed_temperature(value: &str) -> Result<Look, Box<dyn std::error::Error>> {
  let fixed = bounded_value(value, TEMPERATURE, MIN_KELVIN..=MAX_KELVIN)?;

  Ok(Look::Fixed(Temperature::Kelvin(fixed)))
}

fn scheduled_look(standing: NightShift) -> Result<Option<Look>, Never> {
  Ok(match standing {
    NightShift::On => Some(Look::Warm),
    NightShift::Scheduled => Some(Look::Scheduled),
    NightShift::Off => None,
  })
}

fn chosen_look(
  options: &DisplayOptions<'_>,
  standing: NightShift,
) -> Result<Option<Look>, Box<dyn std::error::Error>> {
  match (options.temperature, options.identity) {
    (Some(_), Presence::Present) => Err(Box::new(std::io::Error::new(
      std::io::ErrorKind::InvalidInput,
      "choose either --temperature or --identity",
    ))),
    (Some(value), Presence::Absent) => fixed_temperature(value).map(Some),
    (None, Presence::Present) => Ok(Some(Look::Fixed(Temperature::Neutral))),
    (None, Presence::Absent) => {
      let Ok(returned) = scheduled_look(standing);

      Ok(returned)
    }
  }
}

fn gamma_percent(gamma: Option<&str>) -> Result<u32, Box<dyn std::error::Error>> {
  match gamma {
    Some(value) => {
      let percent = bounded_value(value, GAMMA, 0..=200)?;

      Ok(percent)
    }
    None => Ok(100),
  }
}

fn display_configuration(
  standing: NightShift,
  options: &DisplayOptions<'_>,
) -> Result<Option<(Look, GammaPercent)>, Box<dyn std::error::Error>> {
  let chosen = chosen_look(options, standing)?;
  let look = match chosen {
    Some(look) => look,
    None => return Ok(None),
  };
  let percent = gamma_percent(options.gamma)?;

  Ok(Some((look, GammaPercent(percent))))
}

fn save_shift(
  home: &Path,
  wanted: NightShift,
  services: &mut Services<
    impl Locations,
    impl FileSystem + Reader + Writer,
    display::Services<
      impl Connections,
      impl ServiceManager,
      impl Timers + WallClock,
      impl Store,
      impl FileSystem + Reader,
    >,
    impl FnMut() -> Result<(), RestartError>,
  >,
) -> Result<ExitCode, Never> {
  let changed = change(
    home,
    wanted,
    &mut services.preferences.1,
    &mut services.restart,
  );

  finished(changed)
}

fn run_daemon(
  standing: NightShift,
  options: &DisplayOptions<'_>,
  services: &mut Services<
    impl Locations,
    impl FileSystem + Reader + Writer,
    display::Services<
      impl Connections,
      impl ServiceManager,
      impl Timers + WallClock,
      impl Store,
      impl FileSystem + Reader,
    >,
    impl FnMut() -> Result<(), RestartError>,
  >,
) -> Result<ExitCode, Never> {
  let shown = match display_configuration(standing, options) {
    Ok(Some((look, gamma))) => display::run(look, gamma).run(&mut services.display),
    Ok(None) => Ok(()),
    Err(fault) => Err(fault),
  };

  shown_code(shown)
}

fn requested_shift(
  asked: Option<Report>,
  standing: NightShift,
) -> Result<Option<NightShift>, Never> {
  match asked {
    Some(Report::On) => Ok(Some(NightShift::On)),
    Some(Report::Scheduled) => Ok(Some(NightShift::Scheduled)),
    Some(Report::Off) => Ok(Some(NightShift::Off)),
    None => standing.other().map(Some),
    Some(
      Report::Get | Report::SwitchedOn | Report::Curve | Report::ResetDisplay | Report::Daemon,
    ) => Ok(None),
  }
}

fn act(
  asked: Option<Report>,
  home: &Path,
  standing: NightShift,
  options: &DisplayOptions<'_>,
  services: &mut Services<
    impl Locations,
    impl FileSystem + Reader + Writer,
    display::Services<
      impl Connections,
      impl ServiceManager,
      impl Timers + WallClock,
      impl Store,
      impl FileSystem + Reader,
    >,
    impl FnMut() -> Result<(), RestartError>,
  >,
) -> Result<ExitCode, Never> {
  let Ok(change) = requested_shift(asked, standing);

  match (asked, change) {
    (_, Some(next)) => save_shift(home, next, services),
    (Some(Report::Get), None) => print_standing(standing),
    (Some(Report::SwitchedOn), None) => switched_code(standing),
    (Some(Report::Daemon), None) => run_daemon(standing, options, services),
    (
      Some(Report::ResetDisplay | Report::Curve | Report::On | Report::Off | Report::Scheduled)
      | None,
      None,
    ) => Ok(ExitCode::SUCCESS),
  }
}

#[derive(Debug)]
struct InvalidValue {
  flag: Flag,
  allowed: RangeInclusive<u32>,
}

impl fmt::Display for InvalidValue {
  fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(
      out,
      "{} expects a whole number between {} and {}",
      self.flag.spelling,
      self.allowed.start(),
      self.allowed.end(),
    )
  }
}

impl std::error::Error for InvalidValue {}

fn bounded_value(
  text: &str,
  flag: Flag,
  allowed: RangeInclusive<u32>,
) -> Result<u32, InvalidValue> {
  let value = match text.parse::<u32>() {
    Ok(parsed) => parsed,
    Err(_not_an_unsigned_integer) => return Err(InvalidValue { flag, allowed }),
  };

  match allowed.contains(&value).then_some(value) {
    Some(valid) => Ok(valid),
    None => Err(InvalidValue { flag, allowed }),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  use console_core_arguments::{Reason, ValidationError};
  use console_operating_system_temporary_directories::LocalTemporaryDirectories;

  #[test]
  fn no_word_flips_the_switch_and_it_refuses_a_word_it_does_not_know()
  -> Result<(), ValidationError> {
    let switch = read_with::<Report, &str>(&COMMAND, &[])?;
    let curve = read_with::<Report, &str>(&COMMAND, &["curve"])?;
    let unknown = read_with::<Report, &str>(&COMMAND, &["warmer"]);

    assert_eq!(switch.subcommand(), Ok(None));
    assert_eq!(curve.subcommand(), Ok(Some(Report::Curve)));
    assert_eq!(
      unknown.map_err(|refusal| refusal.reason),
      Err(Reason::NoSuchSubcommand("warmer".to_string()))
    );

    Ok(())
  }

  #[test]
  fn schedule_edits_preserve_other_fields_and_restart_only_after_saving() {
    use console_device_preferences::{Setting, Unread};

    struct Settings(String);

    impl Store for Settings {
      fn path(&mut self) -> Result<Option<PathBuf>, Never> {
        Ok(Some(PathBuf::from("defaults")))
      }

      fn read(&mut self, _: &Path) -> Result<String, Unread> {
        Ok(self.0.clone())
      }

      fn set(&mut self, _: &Path, setting: Setting<'_>) -> Result<(), Never> {
        self.0 = format!("{}={}", setting.key, setting.value);
        Ok(())
      }

      fn try_set(&mut self, at: &Path, setting: Setting<'_>) -> io::Result<()> {
        match setting.value {
          "5500 2700 75 40 4 20:10 06:45" => {
            let Ok(()) = self.set(at, setting);
            Ok(())
          }
          _ => Err(io::Error::from(io::ErrorKind::PermissionDenied)),
        }
      }
    }

    let mut store = Settings("night-light-schedule=5500 2800 75 40 4 20:10 06:45".to_owned());
    let calls = std::cell::Cell::new(0_u32);
    let mut restart = || {
      use console_core_arithmetic::WithinLimitsAdd;
      calls.set(calls.get().within_limits_add(1));
      Ok(())
    };

    for edit in ["night=5500", "night=2600", "unknown=0", "sunrise=99:00"] {
      assert_eq!(
        configure(edit, &mut store, &mut restart),
        Ok(ExitCode::FAILURE)
      );
    }

    assert_eq!(
      configure("night=2700", &mut store, &mut restart),
      Ok(ExitCode::SUCCESS)
    );
    assert_eq!(
      store.0,
      "night-light-schedule=5500 2700 75 40 4 20:10 06:45"
    );
    assert_eq!(calls.get(), 1);
  }

  #[test]
  fn restarting_observes_the_saved_preference_and_is_skipped_when_saving_fails()
  -> Result<(), Box<dyn std::error::Error>> {
    let home = LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("night-light-change"),
    )?;

    let mut restart_after_save = || {
      let Ok(saved) = LocalFiles::run(console_night_light_client::load(&home));
      assert_eq!(saved, Standing::Loaded(NightShift::On));

      Ok(())
    };
    let changed = change(
      &home,
      NightShift::On,
      &mut LocalFiles,
      &mut restart_after_save,
    );
    assert!(matches!(changed, Ok(())), "{changed:?}");

    let Ok(preference_file) = at(&home);
    let mut unexpected_restart = || Err(RestartError::Rejected);
    let failed = change(
      &preference_file,
      NightShift::Off,
      &mut LocalFiles,
      &mut unexpected_restart,
    );
    assert!(matches!(failed, Err(ChangeError::Save(_))), "{failed:?}");

    Ok(())
  }
}
