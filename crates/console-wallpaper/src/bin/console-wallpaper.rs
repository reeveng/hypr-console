//! Apply one wallpaper with --now, or follow the sky using the shared runtime.
//! The --run-scene command runs a user-enrolled executable from wallpaper-scenes.

#[path = "console-wallpaper/host.rs"]
mod host;

use std::path::Path;
use std::process::ExitCode;

use console_core_arguments::{CommandLine, NoSubcommand, Presence, read};
use console_operating_system_atomic_writes::Reader;
use console_device_external_programs::Effect;
use console_core_never::Never;
use console_core_time::monotonic_time;
use console_device_geolocation::timezone::CachedLocation;
use console_operating_system::program_runtime::{self, Clock, Interpreter};
use console_operating_system::run_shared;
use console_operating_system_wall_clock::UnixTime;
use console_wallpaper_client::{Motion, Request};
use console_program_contract::{Answer, Elapsed, Event, ExitStatus, JobId};
use console_repository::WorkingDirectory;
use console_wallpaper::choose::{Selection, Set, Wanted};
use console_wallpaper::keeping::{
  self, Chosen, Going, Input, Observation, PictureTask, PinnedFile, Rendered, SceneAction,
  SceneOutcome, SceneTask, Sun, WallpaperEffect, WallpaperEvent, WallpaperTask, WeatherTask,
};
use console_wallpaper::place::WallpaperFiles;
use console_wallpaper::{covered, place, rules, scene};
use console_weather_client::conditions::{self, Weather};

use host::{Host, LocalHost};

fn main() -> ExitCode {
  let words: Vec<String> = std::env::args().skip(1).collect();
  let Ok(spoken) = spoken_command(&words);

  match spoken {
    Some(code) => code,
    None => {
      let Ok(returned) = follow_command(&words);

      returned
    }
  }
}

fn spoken_command(words: &[String]) -> Result<Option<ExitCode>, Never> {
  let word = match words.first() {
    Some(word) => word,
    None => return Ok(None),
  };
  let Ok(spoken) = console_wallpaper::command::spoken(word);

  match spoken {
    console_wallpaper::command::Spoken::Yes => {
      let Ok(code) = chosen(words);

      Ok(Some(code))
    }
    console_wallpaper::command::Spoken::No => Ok(None),
  }
}

fn follow_command(words: &[String]) -> Result<ExitCode, Never> {
  let line = match read(&keeping::COMMAND, words) {
    Ok(line) => line,
    Err(refusal) => {
      let Ok(code) = refusal.print();

      return Ok(ExitCode::from(code));
    }
  };

  launched(&line)
}

fn launched(line: &CommandLine<NoSubcommand>) -> Result<ExitCode, Never> {
  let Ok(launch) = line.presence(keeping::RUN_SCENE);

  match launch {
    Presence::Present => run_scene::<LocalHost>().provide_default().run(&mut ()),
    Presence::Absent => follow_sky(line),
  }
}

fn follow_sky(line: &CommandLine<NoSubcommand>) -> Result<ExitCode, Never> {
  let Ok(now) = line.presence(keeping::NOW);
  let Ok(going) = Going::of(now);

  Ok(
    match run::<LocalHost>(going).provide_default().run(&mut ()) {
      Ok(code) => code,
      Err(fault) => {
        console_core_logging::warn!("{fault}");
        ExitCode::FAILURE
      }
    },
  )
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
  published: Option<scene::Light>,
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
    match WallpaperTask::from(acts) {
      WallpaperTask::PictureTask(task) => self.picture_task(task, clock),
      WallpaperTask::WeatherTask(task) => self.weather_task(task, clock),
      WallpaperTask::SceneTask(SceneTask::CheckCoverage(previous)) => {
        let Ok(current) = covered::now(&mut self.compositor).run(self.host.compositor());
        match (current, *previous) {
          (covered::Covered::Yes, covered::Covered::Yes)
          | (covered::Covered::No, covered::Covered::No) => Ok(Vec::new()),
          _ => custom_event(WallpaperEvent::Reconnected),
        }
      }
      WallpaperTask::SceneTask(SceneTask::PublishLight(light)) => {
        match self.published {
          Some(previous) if previous == *light => {}
          Some(_) | None => match light.publish().run(self.host.storage()) {
            Ok(()) => self.published = Some(*light),
            Err(fault) => {
              self.published = None;
              console_core_logging::warn!("could not share the local sky: {fault}");
            }
          },
        }
        Ok(Vec::new())
      }
      WallpaperTask::SceneTask(SceneTask::ChangeScene { id, action }) => {
        changed_events(self, *id, *action)
      }
    }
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
      published: None,
    })
  }

  fn picture_task(
    &mut self,
    task: PictureTask<'_>,
    clock: &Clock,
  ) -> Result<Vec<Event<WallpaperEvent>>, Never> {
    let (picture, motion) = match task {
      PictureTask::Observe => return observed_events(self, clock),
      PictureTask::Resolve {
        name,
        elapsed,
        covered,
      } => return looked_events(self, name, *elapsed, *covered),
      PictureTask::Paint(picture) => (picture, Motion::Play),
      PictureTask::Freeze(picture) => (picture, Motion::Freeze),
    };
    let Ok(event) = self.paint(picture, motion);
    custom_event(event)
  }

  fn weather_task(
    &mut self,
    task: WeatherTask<'_>,
    clock: &Clock,
  ) -> Result<Vec<Event<WallpaperEvent>>, Never> {
    match task {
      WeatherTask::WeatherLocation => location_events(self, clock),
      WeatherTask::ReadWeather(answer) => weather_events(self, answer),
      WeatherTask::PublishWeather(weather) => published(self, *weather),
    }
  }

  fn observe(&mut self, clock: &Clock) -> Result<Observation, Never> {
    let Ok(time) = run_shared(clock.sample(), self.host.calendar());
    let Ok(seconds) = seconds_of(time.wall);
    let Ok(at) = self.host.coordinates(&mut self.location, time.monotonic);
    let Ok(wanted) = Wanted::load().run(self.host.storage());
    let Ok(scene) = scene::selected(&wanted).run(self.host.storage());
    let Ok(covered) = covered::now(&mut self.compositor).run(self.host.compositor());
    let Ok(pinned_file) = self.pinned(&wanted);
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

  fn pinned(&mut self, wanted: &Wanted) -> Result<PinnedFile, Never> {
    match wanted.selection {
      Selection::Following => Ok(PinnedFile::Absent),
      Selection::Still | Selection::Live(_) => {
        let Ok(found) = place::picture(&wanted.picture).run(self.host.storage());

        Ok(PinnedFile::from(found.is_some()))
      }
    }
  }

  fn read_weather(&mut self, answer: &Answer) -> Result<Option<Weather>, Never> {
    let said = match answer.status {
      ExitStatus::Success => conditions::read(&answer.output)?,
      ExitStatus::Failure(_) | ExitStatus::Interrupt => failed_forecast(self, answer)?,
    };

    remember_forecast(self, said)
  }

  fn paint(&mut self, picture: &Path, motion: Motion) -> Result<WallpaperEvent, Never> {
    let displayed = match self.host.absolute(picture) {
      Ok(path) => {
        console_wallpaper_client::ask(&Request::Show(path, motion)).run(self.host.renderer())
      }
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

fn seconds_of(wall: UnixTime) -> Result<f64, Never> {
  Ok(match wall {
    UnixTime::SinceEpoch(since) => since.as_secs_f64(),
    UnixTime::BeforeEpoch(before) => {
      console_core_logging::warn!(
        "console-wallpaper: the clock is before 1970 ({before:?}), using the epoch"
      );

      0.0
    }
  })
}

fn failed_forecast<Dependency: Host>(
  desktop: &Desktop<'_, Dependency>,
  answer: &Answer,
) -> Result<Option<Weather>, Never> {
  match desktop.forecast {
    conditions::Notified::NotYet => {
      console_core_logging::warn!(
        "console-wallpaper: Open-Meteo request failed ({:?}) {}",
        answer.status,
        answer.error_output.trim()
      );

      Ok(None)
    }
    conditions::Notified::Already => Ok(None),
  }
}

fn remember_forecast<Dependency: Host>(
  desktop: &mut Desktop<'_, Dependency>,
  said: Option<Weather>,
) -> Result<Option<Weather>, Never> {
  match said {
    Some(weather) => {
      desktop.forecast = conditions::Notified::NotYet;

      Ok(Some(weather))
    }
    None => {
      desktop.forecast = conditions::Notified::Already;

      Ok(None)
    }
  }
}

fn observed_events<Dependency: Host>(
  desktop: &mut Desktop<'_, Dependency>,
  clock: &Clock,
) -> Result<Vec<Event<WallpaperEvent>>, Never> {
  let Ok(observed) = desktop.observe(clock);

  custom_event(WallpaperEvent::Observed(observed))
}

fn looked_events<Dependency: Host>(
  desktop: &mut Desktop<'_, Dependency>,
  name: &str,
  elapsed: Elapsed,
  covered: covered::Covered,
) -> Result<Vec<Event<WallpaperEvent>>, Never> {
  let Ok(found) = place::picture(name).run(desktop.host.storage());
  let Ok(chosen) = still_choice(desktop, found);

  custom_event(WallpaperEvent::Looked {
    elapsed,
    covered,
    chosen,
  })
}

fn still_choice<Dependency: Host>(
  desktop: &mut Desktop<'_, Dependency>,
  found: Option<(std::path::PathBuf, std::path::PathBuf)>,
) -> Result<Option<Chosen>, Never> {
  match found {
    Some((moving, still)) => {
      let Ok(status) = place::file_status(&still).run(desktop.host.storage().files());

      Ok(Some(Chosen {
        still: (status == place::FileStatus::File).then_some(still),
        moving,
      }))
    }
    None => Ok(None),
  }
}

fn location_events<Dependency: Host>(
  desktop: &mut Desktop<'_, Dependency>,
  clock: &Clock,
) -> Result<Vec<Event<WallpaperEvent>>, Never> {
  let Ok(now) = run_shared(monotonic_time(), clock);
  let Ok(at) = desktop.host.coordinates(&mut desktop.location, now);

  custom_event(WallpaperEvent::WeatherLocation(at))
}

fn weather_events<Dependency: Host>(
  desktop: &mut Desktop<'_, Dependency>,
  answer: &Answer,
) -> Result<Vec<Event<WallpaperEvent>>, Never> {
  let Ok(said) = desktop.read_weather(answer);

  custom_event(WallpaperEvent::Weather(said))
}

fn published<Dependency: Host>(
  desktop: &mut Desktop<'_, Dependency>,
  weather: Weather,
) -> Result<Vec<Event<WallpaperEvent>>, Never> {
  match scene::publish_weather(weather).run(desktop.host.storage()) {
    Ok(()) => Ok(Vec::new()),
    Err(fault) => {
      console_core_logging::warn!("could not share weather with live wallpapers: {fault}");

      Ok(Vec::new())
    }
  }
}

fn changed_events<Dependency: Host>(
  desktop: &mut Desktop<'_, Dependency>,
  id: JobId,
  action: SceneAction,
) -> Result<Vec<Event<WallpaperEvent>>, Never> {
  let Ok(action_word) = action.argument();
  let outcome = match desktop.host.change_scene(action) {
    Ok(()) => SceneOutcome::Applied,
    Err(fault) => {
      console_core_logging::warn!("could not {action_word} the live wallpaper: {fault}");

      SceneOutcome::Failed
    }
  };

  custom_event(WallpaperEvent::SceneChanged { id, outcome })
}

fn custom_event(event: WallpaperEvent) -> Result<Vec<Event<WallpaperEvent>>, Never> {
  Ok(vec![Event::Custom(event)])
}

fn chosen(words: &[String]) -> Result<ExitCode, Never> {
  match console_wallpaper::command::request(words) {
    Ok(request) => carried(&request),
    Err(refusal) => {
      let Ok(code) = refusal.print();

      Ok(ExitCode::from(code))
    }
  }
}

fn carried(request: &console_wallpaper::command::Request) -> Result<ExitCode, Never> {
  match console_wallpaper::command::carry(request) {
    Ok(lines) => {
      for line in lines {
        println!("{line}");
      }

      Ok(ExitCode::SUCCESS)
    }
    Err(fault) => {
      console_core_logging::warn!("{fault}");

      Ok(ExitCode::FAILURE)
    }
  }
}

fn read_table(files: &mut (impl WorkingDirectory + Reader)) -> Result<Set, Untabled> {
  let Ok(at) = place::table().run(files);

  let held = console_operating_system_atomic_writes::read_text(&at)
    .run(files)
    .map_err(|fault| Untabled::Read(at.clone(), fault))?;

  toml::from_str(&held).map_err(|fault| Untabled::Unparsed(at, fault))
}
