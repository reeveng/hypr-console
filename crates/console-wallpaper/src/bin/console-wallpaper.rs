//! Apply one wallpaper with --now, or follow the sky using the shared runtime.
//! The --run-scene command runs a user-enrolled executable from wallpaper-scenes.

use console_core_atomic_writes::LocalFiles;
use console_core_time::UnixTime;
use console_operating_system_linux::calendar::LinuxClock;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{ExitCode, Stdio};
use std::time::Duration;

use console_core_arguments::{Presence, read};
use console_core_external_programs::{Effect, Program, replace_process};
use console_core_never::Never;
use console_core_time::monotonic_time;
use console_location::timezone::{CachedLocation, LocalTimezone};
use console_operating_system_linux::program_runtime::commands::{CaptureBudget, capture_command};
use console_operating_system_linux::program_runtime::{self, Clock, Interpreter};
use console_paper::{Motion, Request};
use console_program_contract::{Answer, Event, ExitStatus};
use console_wallpaper::choose::{Selection, Set, Wanted};
use console_wallpaper::keeping::{
  self, Chosen, Going, Input, Observation, PinnedFile, Rendered, Sun, WallpaperEffect,
  WallpaperEvent,
};
use console_wallpaper::{covered, place, rules, scene};
use console_weather_client::conditions::{self, Weather};

const SCENE_SERVICE_BUDGET: CaptureBudget = CaptureBudget {
  time: Duration::from_secs(30),
  stdout_bytes: 64 * 1024,
  stderr_bytes: 64 * 1024,
};

fn main() -> ExitCode {
  let words: Vec<String> = std::env::args().skip(1).collect();

  let line = match read(&keeping::COMMAND, &words) {
    Ok(line) => line,
    Err(refusal) => {
      let Ok(code) = refusal.print();

      return ExitCode::from(code);
    }
  };
  let Ok(launch) = line.presence(keeping::RUN_SCENE);

  match launch {
    Presence::Present => {
      let Ok(code) = run_scene();

      return code;
    }
    Presence::Absent => {}
  }

  let Ok(now) = line.presence(keeping::NOW);
  let Ok(going) = Going::of(now);

  match run(going) {
    Ok(code) => code,
    Err(fault) => {
      console_core_logging::warn!("{fault}");
      ExitCode::FAILURE
    }
  }
}

#[must_use]
fn run_scene() -> Result<ExitCode, Never> {
  let Ok(wanted) = place::LocalWallpaperFiles::run(Wanted::load());
  let Ok(scene) = place::LocalWallpaperFiles::run(scene::selected(&wanted));
  let path = match scene {
    Some(path) => path,
    None => return Ok(ExitCode::SUCCESS),
  };
  let mut command = std::process::Command::new(&path);
  command.env("CONSOLE_LIVE_WALLPAPER", "1");
  let Err(fault) = replace_process().run(&mut command);

  console_core_logging::error!("could not run live wallpaper {}: {fault}", path.display());
  Ok(ExitCode::FAILURE)
}

#[derive(Debug)]
enum Untabled {
  Read(std::path::PathBuf, std::io::Error),
  Unparsed(std::path::PathBuf, toml::de::Error),
}

impl std::fmt::Display for Untabled {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Untabled::Read(at, fault) => {
        write!(to, "{} could not be read: {fault}", at.display())
      }
      Untabled::Unparsed(at, fault) => {
        write!(to, "{} does not parse: {fault}", at.display())
      }
    }
  }
}

impl std::error::Error for Untabled {}

fn run(going: Going) -> Result<ExitCode, Untabled> {
  let table = read_table()?;
  let Ok(rule_directory) = place::LocalPlaces::run(rules::directory());
  let input = Input {
    going,
    pictures: &table.pictures,
    rule_directory: rule_directory.as_deref(),
  };
  let Ok(mut desktop) = Desktop::new(going);
  let Ok(code) = console_operating_system_linux::Effect::run(
    program_runtime::run::<Sun, _>("console-wallpaper", &input),
    &mut desktop,
  );

  Ok(code)
}

struct Desktop {
  going: Going,
  location: CachedLocation,
  compositor: covered::Notified,
  forecast: conditions::Notified,
  scene: Option<PathBuf>,
}

impl Interpreter for Desktop {
  type Event = WallpaperEvent;
  type Effect = WallpaperEffect;
  type Error = Never;

  fn connected(&mut self) -> Result<Option<WallpaperEvent>, Never> {
    Ok(Some(WallpaperEvent::Reconnected))
  }

  fn interpret(
    &mut self,
    acts: &WallpaperEffect,
    mut clock: &Clock,
  ) -> Result<Vec<Event<WallpaperEvent>>, Never> {
    let event = match acts {
      WallpaperEffect::Observe => {
        let Ok(observed) = self.observe(clock);

        WallpaperEvent::Observed(observed)
      }
      WallpaperEffect::Resolve {
        name,
        elapsed,
        covered,
      } => {
        let Ok(found) = place::LocalWallpaperFiles::run(place::picture(name));

        WallpaperEvent::Looked {
          elapsed: *elapsed,
          covered: *covered,
          chosen: found.map(|(moving, still)| Chosen {
            still: (place::LocalFiles::run(place::file_status(&still))
              == Ok(place::FileStatus::File))
            .then_some(still),
            moving,
          }),
        }
      }
      WallpaperEffect::WeatherLocation => {
        let Ok(now) = console_core_time::Effect::run(monotonic_time(), &mut clock);
        let Ok(at) = LocalTimezone::run(self.location.here(now));

        WallpaperEvent::WeatherLocation(at)
      }
      WallpaperEffect::ReadWeather(answer) => {
        let Ok(said) = self.read_weather(answer);

        WallpaperEvent::Weather(said)
      }
      WallpaperEffect::Paint(picture) => {
        let Ok(event) = paint(picture, Motion::Play);
        event
      }
      WallpaperEffect::Freeze(picture) => {
        let Ok(event) = paint(picture, Motion::Freeze);
        event
      }
    };

    Ok(vec![Event::Custom(event)])
  }
}

impl Desktop {
  #[must_use]
  fn new(going: Going) -> Result<Self, Never> {
    Ok(Self {
      going,
      location: CachedLocation::default(),
      compositor: covered::Notified::default(),
      forecast: conditions::Notified::default(),
      scene: None,
    })
  }

  fn observe(&mut self, clock: &Clock) -> Result<Observation, Never> {
    let Ok(time) = console_core_time::Effect::run(clock.sample(), &mut &LinuxClock);
    let seconds = match time.wall {
      UnixTime::SinceEpoch(since) => since.as_secs_f64(),
      UnixTime::BeforeEpoch(before) => {
        console_core_logging::warn!(
          "console-wallpaper: the clock is before 1970 ({before:?}), using the epoch"
        );

        0.0
      }
    };
    let Ok(at) = LocalTimezone::run(self.location.here(time.monotonic));
    let Ok(wanted) = place::LocalWallpaperFiles::run(Wanted::load());
    let Ok(scene) = place::LocalWallpaperFiles::run(scene::selected(&wanted));
    let covered = match scene {
      Some(installed) => {
        let Ok(()) = self.sync_scene(Some(installed));

        covered::Covered::Yes
      }
      None => {
        let Ok(covered) = covered::now(&mut self.compositor);
        let Ok(()) = self.sync_scene(None);
        covered
      }
    };
    let pinned_file = match wanted.selection {
      Selection::Following => PinnedFile::Missing,
      Selection::Still | Selection::Live(_) => {
        let Ok(found) = place::LocalWallpaperFiles::run(place::picture(&wanted.picture));

        PinnedFile::from(found.is_some())
      }
    };
    let Ok(rules) = place::LocalWallpaperFiles::run(rules::installed());

    Ok(Observation {
      seconds: console_wallpaper::units::UnixSeconds(seconds),
      elapsed: time.elapsed,
      at,
      wanted,
      pinned_file,
      rules,
      covered,
    })
  }

  fn sync_scene(&mut self, desired: Option<PathBuf>) -> Result<(), Never> {
    let action = match (self.going, self.scene.as_deref(), desired.as_deref()) {
      (Going::Once, _, _) | (Going::KeepGoing, None, None) => return Ok(()),
      (Going::KeepGoing, None, Some(_)) => "start",
      (Going::KeepGoing, Some(_), None) => "stop",
      (Going::KeepGoing, Some(previous), Some(next)) => match previous.cmp(next) {
        std::cmp::Ordering::Equal => return Ok(()),
        std::cmp::Ordering::Less | std::cmp::Ordering::Greater => "restart",
      },
    };

    match scene_service(action) {
      Ok(()) => self.scene = desired,
      Err(fault) => console_core_logging::warn!("could not {action} the live wallpaper: {fault}"),
    }

    Ok(())
  }

  fn read_weather(&mut self, answer: &Answer) -> Result<Option<Weather>, Never> {
    let said = match answer.status {
      ExitStatus::Success => conditions::read(&answer.output)?,
      ExitStatus::Failure(_) | ExitStatus::Interrupt => {
        match self.forecast {
          conditions::Notified::NotYet => {
            console_core_logging::warn!(
              "console-wallpaper: Open-Meteo request failed ({:?}) {}",
              answer.status,
              answer.error_output.trim()
            );
          }
          conditions::Notified::Already => {}
        }

        None
      }
    };

    match said {
      Some(weather) => {
        self.forecast = conditions::Notified::NotYet;

        Ok(Some(weather))
      }
      None => {
        self.forecast = conditions::Notified::Already;

        Ok(None)
      }
    }
  }
}

fn scene_service(action: &str) -> io::Result<()> {
  let Ok(mut systemctl) = Program::Systemctl.command();
  systemctl
    .args(["--user", action, "console-wallpaper-live.service"])
    .stdin(Stdio::null());
  let output = capture_command(SCENE_SERVICE_BUDGET).run(&mut systemctl)?;

  match output.status.code() {
    Some(0) => Ok(()),
    Some(_) | None => {
      let Ok(error) = console_wallpaper::diagnostic(&output.stderr);
      Err(io::Error::other(error))
    }
  }
}

fn read_table() -> Result<Set, Untabled> {
  let Ok(at) = place::LocalFiles::run(place::table());

  let held = LocalFiles::run(console_core_atomic_writes::read_text(&at))
    .map_err(|fault| Untabled::Read(at.clone(), fault))?;

  toml::from_str(&held).map_err(|fault| Untabled::Unparsed(at, fault))
}

#[must_use]
fn paint(picture: &Path, motion: Motion) -> Result<WallpaperEvent, Never> {
  let result = std::path::absolute(picture).and_then(|path| {
    console_paper::LocalWallpaper::run(console_paper::ask(&Request::Show(path, motion)))
  });

  let went = match result {
    Ok(_) => Rendered::Yes,
    Err(fault) => {
      console_core_logging::warn!(
        "the wallpaper would not take {}: {fault}",
        picture.display()
      );
      Rendered::No
    }
  };

  Ok(WallpaperEvent::Rendered {
    at: picture.to_path_buf(),
    went,
  })
}
