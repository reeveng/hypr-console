//! Apply one wallpaper with --now, or follow the sky using the shared runtime.
//! The --run-scene command runs a user-enrolled executable from wallpaper-scenes.

#[path = "console-wallpaper/host.rs"]
mod host;

use std::path::Path;
use std::process::ExitCode;

use console_core_arguments::{Presence, read};
use console_core_atomic_writes::Reader;
use console_core_external_programs::Effect;
use console_core_never::Never;
use console_core_time::monotonic_time;
use console_location::timezone::CachedLocation;
use console_operating_system_linux::program_runtime::{self, Clock, Interpreter};
use console_operating_system_linux::run_shared;
use console_operating_system_wall_clock::UnixTime;
use console_paper::{Motion, Request};
use console_program_contract::{Answer, Event, ExitStatus};
use console_repository::WorkingDirectory;
use console_wallpaper::choose::{Selection, Set, Wanted};
use console_wallpaper::keeping::{
  self, Chosen, Going, Input, Observation, PinnedFile, Rendered, SceneOutcome, Sun,
  WallpaperEffect, WallpaperEvent,
};
use console_wallpaper::place::WallpaperFiles;
use console_wallpaper::{covered, place, rules, scene};
use console_weather_client::conditions::{self, Weather};

use host::{Host, LocalHost};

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
  let mut host = LocalHost::default();

  match launch {
    Presence::Present => {
      let Ok(code) = run_scene().run(&mut host);

      return code;
    }
    Presence::Absent => {}
  }

  let Ok(now) = line.presence(keeping::NOW);
  let Ok(going) = Going::of(now);

  match run(going).run(&mut host) {
    Ok(code) => code,
    Err(fault) => {
      console_core_logging::warn!("{fault}");
      ExitCode::FAILURE
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
fn run_scene<Dependency: Host>() -> impl Effect<ExitCode, Never, Dependency> {
  |host: &mut Dependency| {
    let Ok(wanted) = Wanted::load().run(host.storage());
    let Ok(scene) = scene::selected(&wanted).run(host.storage());
    let path = match scene {
      Some(path) => path,
      None => return Ok(ExitCode::SUCCESS),
    };
    let Err(fault) = host.replace_with_scene(&path);

    console_core_logging::error!("could not run live wallpaper {}: {fault}", path.display());
    Ok(ExitCode::FAILURE)
  }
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

#[must_use = "this effect does nothing until it is run"]
fn run<Dependency: Host>(going: Going) -> impl Effect<ExitCode, Untabled, Dependency> {
  move |host: &mut Dependency| {
    let table = read_table(host.storage().files())?;
    let Ok(rule_directory) = rules::directory().run(host.storage().places());
    let input = Input {
      going,
      pictures: &table.pictures,
      rule_directory: rule_directory.as_deref(),
    };
    let Ok(mut desktop) = Desktop::new(host);
    let Ok(code) = program_runtime::run::<Sun, _>("console-wallpaper", &input).run(&mut desktop);

    Ok(code)
  }
}

struct Desktop<'host, Dependency> {
  host: &'host mut Dependency,
  location: CachedLocation,
  compositor: covered::Notified,
  forecast: conditions::Notified,
}

impl<Dependency: Host> Interpreter for Desktop<'_, Dependency> {
  type Event = WallpaperEvent;
  type Effect = WallpaperEffect;
  type Error = Never;

  fn connected(&mut self) -> Result<Option<WallpaperEvent>, Never> {
    Ok(Some(WallpaperEvent::Reconnected))
  }

  fn interpret(
    &mut self,
    acts: &WallpaperEffect,
    clock: &Clock,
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
        let Ok(found) = place::picture(name).run(self.host.storage());
        let chosen = match found {
          Some((moving, still)) => {
            let Ok(status) = place::file_status(&still).run(self.host.storage().files());

            Some(Chosen {
              still: (status == place::FileStatus::File).then_some(still),
              moving,
            })
          }
          None => None,
        };

        WallpaperEvent::Looked {
          elapsed: *elapsed,
          covered: *covered,
          chosen,
        }
      }
      WallpaperEffect::WeatherLocation => {
        let Ok(now) = run_shared(monotonic_time(), clock);
        let Ok(at) = self.host.coordinates(&mut self.location, now);

        WallpaperEvent::WeatherLocation(at)
      }
      WallpaperEffect::ReadWeather(answer) => {
        let Ok(said) = self.read_weather(answer);

        WallpaperEvent::Weather(said)
      }
      WallpaperEffect::PublishWeather(weather) => {
        match scene::publish_weather(*weather).run(self.host.storage()) {
          Ok(()) => {}
          Err(fault) => {
            console_core_logging::warn!("could not share weather with live wallpapers: {fault}");
          }
        }

        return Ok(Vec::new());
      }
      WallpaperEffect::Paint(picture) => {
        let Ok(event) = self.paint(picture, Motion::Play);
        event
      }
      WallpaperEffect::Freeze(picture) => {
        let Ok(event) = self.paint(picture, Motion::Freeze);
        event
      }
      WallpaperEffect::ChangeScene { id, action } => {
        let Ok(action_word) = action.argument();
        let outcome = match self.host.change_scene(*action) {
          Ok(()) => SceneOutcome::Applied,
          Err(fault) => {
            console_core_logging::warn!("could not {action_word} the live wallpaper: {fault}");
            SceneOutcome::Failed
          }
        };

        WallpaperEvent::SceneChanged { id: *id, outcome }
      }
    };

    Ok(vec![Event::Custom(event)])
  }
}

impl<'host, Dependency: Host> Desktop<'host, Dependency> {
  #[must_use]
  fn new(host: &'host mut Dependency) -> Result<Self, Never> {
    Ok(Self {
      host,
      location: CachedLocation::default(),
      compositor: covered::Notified::default(),
      forecast: conditions::Notified::default(),
    })
  }

  fn observe(&mut self, clock: &Clock) -> Result<Observation, Never> {
    let Ok(time) = run_shared(clock.sample(), self.host.calendar());
    let seconds = match time.wall {
      UnixTime::SinceEpoch(since) => since.as_secs_f64(),
      UnixTime::BeforeEpoch(before) => {
        console_core_logging::warn!(
          "console-wallpaper: the clock is before 1970 ({before:?}), using the epoch"
        );

        0.0
      }
    };
    let Ok(at) = self.host.coordinates(&mut self.location, time.monotonic);
    let Ok(wanted) = Wanted::load().run(self.host.storage());
    let Ok(selected_scene) = scene::selected(&wanted).run(self.host.storage());
    let (scene, covered) = match selected_scene {
      Some(path) => (Some(path), covered::Covered::Yes),
      None => {
        let Ok(covered) = covered::now(&mut self.compositor).run(self.host.compositor());

        (None, covered)
      }
    };
    let pinned_file = match wanted.selection {
      Selection::Following => PinnedFile::Absent,
      Selection::Still | Selection::Live(_) => {
        let Ok(found) = place::picture(&wanted.picture).run(self.host.storage());

        PinnedFile::from(found.is_some())
      }
    };
    let Ok(rules) = rules::installed().run(self.host.storage());

    Ok(Observation {
      seconds: console_wallpaper::units::UnixSeconds(seconds),
      elapsed: time.elapsed,
      at,
      wanted,
      pinned_file,
      rules,
      covered,
      scene,
    })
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

  fn paint(&mut self, picture: &Path, motion: Motion) -> Result<WallpaperEvent, Never> {
    let displayed = match self.host.absolute(picture) {
      Ok(path) => console_paper::ask(&Request::Show(path, motion)).run(self.host.renderer()),
      Err(fault) => Err(fault),
    };

    let went = match displayed {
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
}

fn read_table(files: &mut (impl WorkingDirectory + Reader)) -> Result<Set, Untabled> {
  let Ok(at) = place::table().run(files);

  let held = console_core_atomic_writes::read_text(&at)
    .run(files)
    .map_err(|fault| Untabled::Read(at.clone(), fault))?;

  toml::from_str(&held).map_err(|fault| Untabled::Unparsed(at, fault))
}
