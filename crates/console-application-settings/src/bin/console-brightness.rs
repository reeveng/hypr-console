//! Screen brightness, in steps, within the range this panel can actually show.
//!
//!     console-brightness up | down | get | set PERCENT
//!     console-brightness dim | undim
//!     console-brightness follow | switched-on | follow-or-not
//!
//! `undim` also puts the panel back on, which is the machine's only way out of
//! a screen that has gone dark and stayed dark. See `panel_on`.
//!
//! `dim` and `undim` are the pair the idle daemon runs, and they are here
//! rather than in its configuration because putting a screen back where it was
//! means having remembered where that was. A `brightnessctl -s` in a config
//! file would remember it in a place nothing else on this machine can read,
//! and would restore over the top of someone who reached for the rocker while
//! it was dim.
//!
//! `get` is the same range read the other way round, in points of a hundred, so
//! the settings panel can draw a bar of it. Nothing else may work out what full
//! is: a second opinion about this screen is two numbers that part company the
//! day either of them moves. `console_application_settings::screen` is that one opinion,
//! and the panel reads it there rather than running this.
//!
//! `up` and `down` say where they got to, the way the volume rocker does. A
//! press under L2 happens with a game in front of it and the settings panel
//! shut, so without a notification the only report of it is the screen itself --
//! which is the one thing someone adjusting the screen cannot judge, because
//! it is what their eyes have just adapted to. `dim` and `undim` say nothing:
//! no one pressed them, and a machine that woke you to tell you it had dimmed
//! itself would be worse than one that did it quietly.
//!
//! `up` and `down` also teach. A press is a person saying how bright they want
//! the screen in the light they are sitting in, so the reading and the level
//! are kept as a sample and `follow` wears what was learned when the light
//! changes. `console_application_settings::learned` argues for the whole of that; what is
//! here is the two ends of it, because this is the program a press already
//! runs and the one that already knows what a level means on this panel.
//!
//! `switched-on` is the unit's own question, and it answers no on a machine with
//! no light sensor in it. Most machines have none, and a desktop that started
//! a daemon to read one anyway would be a unit failing in the journal of every
//! device that is not this one.

use std::cmp::Ordering;
use std::path::Path;
use std::process::{ExitCode, ExitStatus};

use console_application_settings::learned::{self, Band, Following, Standing};
use console_application_settings::light::{self, Lit};
use console_application_settings::screen::{
  self, BacklightControl, Moved, Panel, Was, Way, remembered,
};
use console_compositor::socket::Connection;
use console_core_arguments::{Operands, Subcommand};
use console_core_arithmetic::{InvalidPercent, Percent};
use console_core_iteration::Step;
use console_core_never::Never;
use console_core_time::Duration;
use console_core_words::Words;
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::Program;
use console_device_locations::{Base, LocalPlaces, Locations};
use console_device_preferences::{LocalDefaults, Store, brightness};
use console_notifications_client::saying::{
  Content, Notification, NotificationServices, StatePath, raise_kept,
};
use console_operating_system_atomic_writes::filesystem::{self, FileSystem};
use console_operating_system_atomic_writes::{Effect, LocalFiles, Reader, Writer};
use console_operating_system_waiting::Schedule;
use console_operating_system_waiting::clock::{Clock, LiveClock};

const UNIT: &str = "console-light.service";

const COMMAND: console_core_arguments::Command = console_core_arguments::Command {
  name: "console-brightness",
  about: "screen brightness, in steps, within the range this panel can actually show",
  flags: &[],
  operands: Operands::None,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
enum Manual {
  #[words(
    word = "up",
    about = "one step brighter, and learn it for the light this is"
  )]
  Up,
  #[words(
    word = "down",
    about = "one step dimmer, and learn it for the light this is"
  )]
  Down,
  #[words(word = "get", about = "how bright it is, in points of a hundred")]
  Get,
  #[words(word = "dim", about = "go dim, remembering where it was")]
  Dim,
  #[words(
    word = "undim",
    about = "go back to the level dim remembers, and put the panel back on"
  )]
  Undim,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
enum Adaptive {
  #[words(
    word = "follow",
    about = "wear what it learns for the light there is now"
  )]
  Follow,
  #[words(
    word = "switched-on",
    about = "nothing said; the exit code is whether to follow the light at all"
  )]
  SwitchedOn,
  #[words(word = "follow-or-not", about = "switch following the light on or off")]
  FollowOrNot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Brightness {
  Manual(Manual),
  Adaptive(Adaptive),
}

impl Subcommand for Brightness {
  fn variants() -> Result<impl Iterator<Item = Self>, Never> {
    Ok(
      Manual::VARIANTS
        .iter()
        .copied()
        .map(Self::Manual)
        .chain(Adaptive::VARIANTS.iter().copied().map(Self::Adaptive)),
    )
  }

  fn spelling(self) -> Result<&'static str, Never> {
    match self {
      Self::Manual(command) => command.word(),
      Self::Adaptive(command) => command.word(),
    }
  }

  fn about(self) -> Result<&'static str, Never> {
    match self {
      Self::Manual(command) => command.about(),
      Self::Adaptive(command) => command.about(),
    }
  }
}

const ROUND: Duration = Duration::from_secs(60);

const ASKING: Duration = Duration::from_secs(4);

struct SetWords<'a> {
  word: &'a str,
  percent: &'a str,
}

fn main() -> ExitCode {
  let Ok(words) = console_application_settings::command::arguments(std::env::args());
  let Ok(code) = chosen(&words);

  code
}

fn chosen(words: &[String]) -> Result<ExitCode, Never> {
  let Ok(early) = percent_command(words);

  match early {
    Some(code) => Ok(code),
    None => console_application_settings::command::run_action(&COMMAND, words, apply_brightness),
  }
}

fn percent_command(words: &[String]) -> Result<Option<ExitCode>, Never> {
  match words {
    [word, percent] => set_command(SetWords {
      word: word.as_str(),
      percent: percent.as_str(),
    }),
    [] | [_] | [_, _, _, ..] => Ok(None),
  }
}

fn set_command(words: SetWords<'_>) -> Result<Option<ExitCode>, Never> {
  match words.word {
    "set" => {
      let Ok(code) = set_percent(words.percent);

      Ok(Some(code))
    }
    _other => Ok(None),
  }
}

fn apply_brightness(asked: Brightness) -> Result<ExitCode, Never> {
  let services = LiveClock::acquire()
    .zip(console_compositor::LocalCompositor::acquire())
    .zip(console_notifications_client::LocalNotifications::acquire())
    .map(move |((clock, compositor), notices)| Services {
      places: LocalPlaces,
      files: LocalFiles,
      clock,
      compositor,
      notices,
      restart,
      preferences: LocalDefaults,
    });

  run(asked).provide_with(services).run(&mut ())
}

struct Services<Places, Files, Time, Compositor, Notices, Restart, Preferences> {
  places: Places,
  files: Files,
  clock: Time,
  compositor: Compositor,
  notices: Notices,
  restart: Restart,
  preferences: Preferences,
}

#[must_use = "this effect does nothing until it is run"]
fn run<
  Places: Locations,
  Files: FileSystem + Reader + Writer + BacklightControl,
  Time: Clock,
  Compositor: Connection,
  Notices: NotificationServices,
  Restart: FnMut() -> std::io::Result<ExitStatus>,
  Preferences: Store,
>(
  asked: Brightness,
) -> impl Effect<
  ExitCode,
  Never,
  Services<Places, Files, Time, Compositor, Notices, Restart, Preferences>,
> {
  move |services: &mut Services<
    Places,
    Files,
    Time,
    Compositor,
    Notices,
    Restart,
    Preferences,
  >| { run_with(asked, services) }
}

enum PanelFound {
  Ready(Panel, i64),
  Done(ExitCode),
}

fn run_with<
  Places: Locations,
  Files: FileSystem + Reader + Writer + BacklightControl,
  Time: Clock,
  Compositor: Connection,
  Notices: NotificationServices,
  Restart: FnMut() -> std::io::Result<ExitStatus>,
  Preferences: Store,
>(
  asked: Brightness,
  services: &mut Services<Places, Files, Time, Compositor, Notices, Restart, Preferences>,
) -> Result<ExitCode, Never> {
  let Ok(()) = wake_if_undim(asked, services);
  let Ok(found) = screen::here().run(&mut services.files);
  let Ok(found_panel) = found_panel(asked, found, &mut services.files);
  let (panel, now) = match found_panel {
    PanelFound::Ready(panel, now) => (panel, now),
    PanelFound::Done(code) => return Ok(code),
  };
  let Ok(panel) = configured(panel, &mut services.places, &mut services.files);

  match asked {
    Brightness::Manual(command) => manual(command, &panel, now, services),
    Brightness::Adaptive(command) => adaptive(command, &panel, services),
  }
}

fn configured(
  panel: Panel,
  places: &mut impl Locations,
  files: &mut impl Reader,
) -> Result<Panel, Never> {
  let Ok(folder) = Base::Configuration.ours().run(places);
  match folder {
    Some(folder) => {
      let Ok(limits) = screen::Limits::load(&folder).run(files);
      panel.configured(limits)
    }
    None => Ok(panel),
  }
}

fn manual<
  Places: Locations,
  Files: FileSystem + Reader + Writer + BacklightControl,
  Time: Clock,
  Compositor: Connection,
  Notices: NotificationServices,
  Restart: FnMut() -> std::io::Result<ExitStatus>,
  Preferences: Store,
>(
  asked: Manual,
  panel: &Panel,
  now: i64,
  services: &mut Services<Places, Files, Time, Compositor, Notices, Restart, Preferences>,
) -> Result<ExitCode, Never> {
  match asked {
    Manual::Get => print_points(panel, now),
    Manual::Dim => dim(panel, now, &mut services.places, &mut services.files),
    Manual::Undim => undim(panel, now, &mut services.places, &mut services.files),
    Manual::Up => apply_step(panel, now, Way::Up, services),
    Manual::Down => apply_step(panel, now, Way::Down, services),
  }
}

fn adaptive<
  Places: Locations,
  Files: FileSystem + Reader + Writer + BacklightControl,
  Time: Clock,
  Compositor: Connection,
  Notices: NotificationServices,
  Restart: FnMut() -> std::io::Result<ExitStatus>,
  Preferences: Store,
>(
  asked: Adaptive,
  panel: &Panel,
  services: &mut Services<Places, Files, Time, Compositor, Notices, Restart, Preferences>,
) -> Result<ExitCode, Never> {
  match asked {
    Adaptive::Follow => follow(
      panel,
      &mut services.places,
      &mut services.files,
      &mut services.clock,
    ),
    Adaptive::SwitchedOn => switched_on(&mut services.places, &mut services.files),
    Adaptive::FollowOrNot => follow_or_not(
      &mut services.places,
      &mut services.files,
      &mut services.preferences,
      &mut services.restart,
    ),
  }
}

fn wake_if_undim<
  Places: Locations,
  Files: FileSystem + Reader + Writer + BacklightControl,
  Time: Clock,
  Compositor: Connection,
  Notices: NotificationServices,
  Restart: FnMut() -> std::io::Result<ExitStatus>,
  Preferences: Store,
>(
  asked: Brightness,
  services: &mut Services<Places, Files, Time, Compositor, Notices, Restart, Preferences>,
) -> Result<(), Never> {
  match asked {
    Brightness::Manual(Manual::Undim) => panel_on(&mut services.compositor),
    Brightness::Manual(Manual::Up | Manual::Down | Manual::Get | Manual::Dim)
    | Brightness::Adaptive(_) => Ok(()),
  }
}

fn found_panel(
  asked: Brightness,
  found: Option<Panel>,
  files: &mut impl FileSystem,
) -> Result<PanelFound, Never> {
  Ok(match (asked, found) {
    (_, Some(panel)) => {
      let Ok(reading) = panel.now().run(files);

      match reading {
        Some(now) => PanelFound::Ready(panel, now),
        None => {
          let Ok(code) = missing_reading(&panel);
          PanelFound::Done(code)
        }
      }
    }
    (Brightness::Manual(Manual::Undim), None) => PanelFound::Done(ExitCode::SUCCESS),
    (
      Brightness::Manual(Manual::Up | Manual::Down | Manual::Get | Manual::Dim)
      | Brightness::Adaptive(_),
      None,
    ) => {
      eprintln!("console-brightness: no backlight under {}", screen::UNDER);

      PanelFound::Done(ExitCode::FAILURE)
    }
  })
}

fn missing_reading(panel: &Panel) -> Result<ExitCode, Never> {
  eprintln!(
    "console-brightness: {} would not say how bright it is",
    panel.at.display()
  );

  Ok(ExitCode::FAILURE)
}

fn apply_step<
  Places: Locations,
  Files: FileSystem + Reader + Writer + BacklightControl,
  Time: Clock,
  Compositor: Connection,
  Notices: NotificationServices,
  Restart: FnMut() -> std::io::Result<ExitStatus>,
  Preferences: Store,
>(
  panel: &Panel,
  now: i64,
  way: Way,
  services: &mut Services<Places, Files, Time, Compositor, Notices, Restart, Preferences>,
) -> Result<ExitCode, Never> {
  let Ok(going) = panel.step_from(now, way);
  let Ok(moved) = panel.set(going).run(&mut services.files);

  match moved {
    Moved::No => {
      eprintln!("console-brightness: the screen would not take it");

      Ok(ExitCode::FAILURE)
    }
    Moved::Yes => {
      let Ok(()) = notify(panel, going, &mut services.places, &mut services.notices);
      let Ok(()) = learn(panel, going, &mut services.places, &mut services.files);

      Ok(ExitCode::SUCCESS)
    }
  }
}

fn print_points(panel: &Panel, now: i64) -> Result<ExitCode, Never> {
  let Ok(points) = panel.as_points(now);

  println!("{points}");

  Ok(ExitCode::SUCCESS)
}

fn set_percent(said: &str) -> Result<ExitCode, Never> {
  match said.parse::<Percent>() {
    Ok(points) => apply_percent(points),
    Err(InvalidPercent::InvalidInteger) => {
      eprintln!("console-brightness: {said} is not a brightness in points of a hundred");
      Ok(ExitCode::FAILURE)
    }
    Err(InvalidPercent::OutsideRange) => {
      eprintln!("console-brightness: enter a brightness from 0 to 100");
      Ok(ExitCode::FAILURE)
    }
  }
}

fn apply_percent(points: Percent) -> Result<ExitCode, Never> {
  let Ok(found) = screen::LocalFiles::run(screen::here());
  let panel = match found {
    Some(panel) => panel,
    None => {
      eprintln!("console-brightness: no backlight under {}", screen::UNDER);

      return Ok(ExitCode::FAILURE);
    }
  };

  let Ok(panel) = configured(panel, &mut LocalPlaces, &mut LocalFiles);
  apply_points(&panel, points)
}

fn apply_points(panel: &Panel, points: Percent) -> Result<ExitCode, Never> {
  let Ok(level) = panel.from_points(points);
  let Ok(moved) = screen::LocalFiles::run(panel.set(level));

  Ok(match moved {
    Moved::Yes => {
      println!("{points}");

      ExitCode::SUCCESS
    }
    Moved::No => {
      eprintln!("console-brightness: the screen would not take it");

      ExitCode::FAILURE
    }
  })
}

fn lit(files: &mut impl FileSystem) -> Result<Option<Lit>, Never> {
  let Ok(found) = light::here().run(files);

  match found {
    Some(sensor) => sensor.now().run(files),
    None => Ok(None),
  }
}

fn levels(home: &Path, files: &mut impl Reader) -> Result<Option<learned::Levels>, Never> {
  let Ok(standing) = learned::load(home).run(files);

  Ok(match standing {
    Standing::Loaded(levels) => Some(levels),
    Standing::Invalid(why) => {
      eprintln!("console-brightness: what this machine had learned would not read: {why}");

      None
    }
  })
}

fn learn(
  panel: &Panel,
  going: i64,
  places: &mut impl Locations,
  files: &mut (impl FileSystem + Reader + Writer),
) -> Result<(), Never> {
  let Ok(found_home) = console_device_locations::home().run(places);
  let home = match found_home {
    Some(path) => path,
    None => return Ok(()),
  };
  let Ok(found_light) = lit(files);
  let light = match found_light {
    Some(reading) => reading,
    None => return Ok(()),
  };

  teach(panel, going, &home, light, files)
}

fn teach(
  panel: &Panel,
  going: i64,
  home: &Path,
  now: Lit,
  files: &mut (impl FileSystem + Reader + Writer),
) -> Result<(), Never> {
  let Ok(found) = levels(home, files);
  let held = match found {
    Some(held) => held,
    None => return Ok(()),
  };
  let Ok(band) = learned::band(now);
  let Ok(parts) = panel.as_parts(going);
  let Ok(taught) = held.taught(band, parts);

  match learned::keep(home, &taught).run(files) {
    Ok(()) => {}
    Err(fault) => eprintln!("console-brightness: {fault}"),
  }

  Ok(())
}

fn switched_on(
  places: &mut impl Locations,
  files: &mut (impl FileSystem + Reader),
) -> Result<ExitCode, Never> {
  let Ok(found) = light::here().run(files);

  match found {
    Some(_a_machine_with_eyes) => following_home(places, files),
    None => Ok(ExitCode::FAILURE),
  }
}

fn following_home(
  places: &mut impl Locations,
  files: &mut (impl FileSystem + Reader),
) -> Result<ExitCode, Never> {
  let Ok(found_home) = console_device_locations::home().run(places);
  let home = match found_home {
    Some(path) => path,
    None => return Ok(ExitCode::FAILURE),
  };
  let Ok(Some(folder)) = Base::Configuration.ours().run(places) else {
    return Ok(ExitCode::FAILURE);
  };
  let Ok(asked) = learned::following(&home, &folder).run(files);

  Ok(match asked {
    Following::Yes => ExitCode::SUCCESS,
    Following::No => ExitCode::FAILURE,
  })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DimState {
  Yes,
  No,
}

fn follow_or_not(
  places: &mut impl Locations,
  files: &mut impl Reader,
  store: &mut impl Store,
  restart: &mut impl FnMut() -> std::io::Result<ExitStatus>,
) -> Result<ExitCode, Never> {
  let Ok(Some(home)) = console_device_locations::home().run(places) else {
    eprintln!("console-brightness: no home directory");
    return Ok(ExitCode::FAILURE);
  };
  let Ok(Some(folder)) = Base::Configuration.ours().run(places) else {
    return Ok(ExitCode::FAILURE);
  };
  let standing = match brightness::snapshot(&home, &folder, files) {
    Ok(value) => value,
    Err(fault) => {
      eprintln!("console-brightness: {fault}");
      return Ok(ExitCode::FAILURE);
    }
  };
  let Ok(next) = standing.other();
  match learned::FOLLOW.save(&next).run(store) {
    Ok(_) => restart_unit(restart),
    Err(fault) => {
      eprintln!("console-brightness: could not save automatic brightness: {fault:?}");
      Ok(ExitCode::FAILURE)
    }
  }
}

fn restart_unit(
  restart: &mut impl FnMut() -> std::io::Result<ExitStatus>,
) -> Result<ExitCode, Never> {
  let done = restart();

  Ok(match done.map(|status| status.code()) {
    Ok(Some(0)) => ExitCode::SUCCESS,
    Err(fault) => {
      eprintln!("console-brightness: restarting {UNIT} failed: {fault}");

      ExitCode::FAILURE
    }
    Ok(_) => {
      eprintln!(
        "console-brightness: {UNIT} would not restart, so the screen is still following \
                 what it was. It is written down, and the next start of the desktop will wear it."
      );

      ExitCode::FAILURE
    }
  })
}

fn restart() -> std::io::Result<ExitStatus> {
  let Ok(mut asking) = Program::Systemctl.command();

  console_program_lifetime::wait_for_exit().run(asking.args(["--user", "restart", UNIT]))
}

fn dimmed(places: &mut impl Locations, files: &mut impl FileSystem) -> Result<DimState, Never> {
  let Ok(remembered) = remembered().run(places);

  match remembered {
    Some(kept) => metadata_state(&kept, files),
    None => Ok(DimState::No),
  }
}

fn metadata_state(kept: &Path, files: &mut impl FileSystem) -> Result<DimState, Never> {
  match filesystem::metadata(kept).run(files) {
    Ok(_metadata) => Ok(DimState::Yes),
    Err(fault) => missing_marker(kept, fault),
  }
}

fn missing_marker(kept: &Path, fault: std::io::Error) -> Result<DimState, Never> {
  match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
    Ordering::Equal => Ok(DimState::No),
    Ordering::Less | Ordering::Greater => {
      eprintln!(
        "console-brightness: could not check {}: {fault}",
        kept.display()
      );

      Ok(DimState::No)
    }
  }
}

#[path = "console-brightness/following.rs"]
#[doc = "Uses no services."]
mod following;
use console_core_state_machine::{SingleEffectMachine, SingleTransition};
use following::{FollowingLight, Request, State, Work};

fn moved_to(
  sensor: &light::Sensor,
  state: State,
  places: &mut impl Locations,
  files: &mut impl FileSystem,
) -> Result<Option<SingleTransition<State, Work>>, Never> {
  let Ok(dimmed) = dimmed(places, files);

  match dimmed {
    DimState::Yes => return Ok(None),
    DimState::No => {}
  }

  let Ok(now) = sensor.now().run(files);

  let now_3 = match now {
    Some(now_2) => now_2,
    None => return Ok(None),
  };

  let Ok(band) = learned::band(now_3);

  let Ok(turn) = FollowingLight::handle(state, Request::Observed(band));
  Ok(turn.effect.is_some().then_some(turn))
}

fn wear(
  panel: &Panel,
  home: &Path,
  band: Band,
  files: &mut (impl Reader + BacklightControl),
) -> Result<Option<Moved>, Never> {
  let Ok(found) = levels(home, files);
  let held = match found {
    Some(levels) => levels,
    None => return Ok(None),
  };
  let Ok(wanting) = held.level_for(band);
  let asked = match wanting {
    Some(level) => level,
    None => return Ok(None),
  };

  set_band(panel, asked, files)
}

fn set_band(
  panel: &Panel,
  asked: i64,
  files: &mut (impl Reader + BacklightControl),
) -> Result<Option<Moved>, Never> {
  let Ok(want) = panel.part(asked);
  let Ok(moved) = panel.set(want).run(files);

  match moved {
    Moved::Yes => {}
    Moved::No => eprintln!("console-brightness: the screen would not take it"),
  }

  Ok(Some(moved))
}

struct Watch<'a, Places, Files, Time> {
  places: &'a mut Places,
  files: &'a mut Files,
  clock: &'a mut Time,
}

fn follow(
  panel: &Panel,
  places: &mut impl Locations,
  files: &mut (impl FileSystem + Reader + BacklightControl),
  clock: &mut impl Clock,
) -> Result<ExitCode, Never> {
  let Ok(found_home) = console_device_locations::home().run(places);
  let home = match found_home {
    Some(path) => path,
    None => {
      eprintln!("console-brightness: no home, so nothing was ever learned");

      return Ok(ExitCode::FAILURE);
    }
  };
  let Ok(Some(folder)) = Base::Configuration.ours().run(places) else {
    return Ok(ExitCode::FAILURE);
  };
  let Ok(enabled) = learned::following(&home, &folder).run(files);
  match enabled {
    Following::No => return Ok(ExitCode::SUCCESS),
    Following::Yes => {}
  }
  let Ok(found) = light::here().run(files);
  let sensor = match found {
    Some(sensor) => sensor,
    None => {
      eprintln!("console-brightness: no light sensor under {}", light::UNDER);

      return Ok(ExitCode::FAILURE);
    }
  };

  watch(
    panel,
    &home,
    &folder,
    sensor,
    Watch {
      places,
      files,
      clock,
    },
  )
}

fn watch<Places: Locations, Files: FileSystem + Reader + BacklightControl, Time: Clock>(
  panel: &Panel,
  home: &Path,
  folder: &Path,
  sensor: light::Sensor,
  watching: Watch<'_, Places, Files, Time>,
) -> Result<ExitCode, Never> {
  let Ok(patience) = Schedule::asking_every(ROUND, ASKING);
  let follower = Follower {
    panel,
    home,
    folder,
    sensor,
    patience,
  };
  let watched = console_core_iteration::iterate(
    (None, watching.places, watching.files, watching.clock),
    |(acted, locations, storage, timer)| {
      let Ok(next) = follower.round(acted, locations, storage, timer);

      Ok(Step::Again((next, locations, storage, timer)))
    },
  );

  Ok(match watched {
    Ok(code) => code,
    Err(_endless) => ExitCode::FAILURE,
  })
}

struct Follower<'panel> {
  panel: &'panel Panel,
  home: &'panel Path,
  folder: &'panel Path,
  sensor: light::Sensor,
  patience: Schedule,
}

impl Follower<'_> {
  fn round(
    &self,
    acted: Option<Band>,
    places: &mut impl Locations,
    files: &mut (impl FileSystem + Reader + BacklightControl),
    clock: &mut impl Clock,
  ) -> Result<Option<Band>, Never> {
    let Ok(initial) = FollowingLight::initialize(&acted, None);
    let Ok(found) = console_operating_system_waiting::until_some_handed(
      self.patience,
      &mut (places, &mut *files),
      |(locations, sensor_files)| {
        moved_to(&self.sensor, initial.state, *locations, *sensor_files)
      },
    )
    .run(clock);
    let Ok(applied) = applied_band(found);

    match applied {
      Some((state, band)) => self.finish_round(state, band, files, clock),
      None => Ok(acted),
    }
  }

  fn finish_round(
    &self,
    state: State,
    band: Band,
    files: &mut (impl FileSystem + Reader + BacklightControl),
    clock: &mut impl Clock,
  ) -> Result<Option<Band>, Never> {
    // The service can outlive a settings edit. Recheck before each adaptive write.
    let Ok(enabled) = learned::following(self.home, self.folder).run(files);
    let result = match enabled {
      Following::No => None,
      Following::Yes => {
        let Ok(limits) = screen::Limits::load(self.folder).run(files);
        let Ok(panel) = self.panel.clone().configured(limits);
        let Ok(moved) = wear(&panel, self.home, band, files);
        moved
      }
    };
    let Ok(turn) = FollowingLight::handle(state, Request::Applied(result));

    match turn.effect {
      Some(Work::RetryAfter(gap)) => {
        let Ok(()) = clock.pause(gap);
      }
      None | Some(Work::Apply(_)) => {}
    }

    Ok(match turn.state {
      State::Current(level) => Some(level),
      State::Unknown | State::Invalidated(_) => None,
      State::Applying { previous, .. } => previous,
    })
  }
}

fn applied_band(
  found: Option<SingleTransition<State, Work>>,
) -> Result<Option<(State, Band)>, Never> {
  Ok(match found {
    Some(SingleTransition {
      state,
      effect: Some(Work::Apply(band)),
    }) => Some((state, band)),
    None
    | Some(SingleTransition {
      effect: None | Some(Work::RetryAfter(_)),
      ..
    }) => None,
  })
}

fn notify(
  panel: &Panel,
  going: i64,
  places: &mut impl Locations,
  notices: &mut impl NotificationServices,
) -> Result<(), Never> {
  let points = panel.as_points(going)?;
  let Ok((notification, kept)) = brightness_card(points, places);

  raise_kept(notification, &kept).run(notices)
}

fn brightness_card(
  points: Percent,
  places: &mut impl Locations,
) -> Result<(Notification, StatePath), Never> {
  let words = screen::brightness_label(points)?;
  let built = Notification::new(Content {
    summary: &words,
    body: "",
  })?;
  let lasting = built.lasting(1500)?;
  let Ok(value) = points.get();
  let valued = lasting.valued(i64::from(value))?;
  let kept = StatePath::new("brightness").run(places)?;

  Ok((valued, kept))
}

fn dim(
  panel: &Panel,
  now: i64,
  places: &mut impl Locations,
  files: &mut (impl Writer + BacklightControl),
) -> Result<ExitCode, Never> {
  let remembered = remembered().run(places)?;
  let kept = match remembered {
    Some(kept) => kept,
    None => {
      eprintln!("console-brightness: no XDG_RUNTIME_DIR, so nothing could be remembered");

      return Ok(ExitCode::FAILURE);
    }
  };
  let Ok(stopped) = remember_level(&kept, now, files);

  match stopped {
    Some(code) => Ok(code),
    None => dim_panel(panel, files),
  }
}

fn remember_level(
  kept: &Path,
  now: i64,
  files: &mut impl Writer,
) -> Result<Option<ExitCode>, Never> {
  match console_operating_system_atomic_writes::whole_without_overwriting(
    kept,
    format!("{now}\n").as_bytes(),
  )
  .run(files)
  {
    Ok(()) => Ok(None),
    Err(console_operating_system_atomic_writes::Unwritten::Moving(_, fault)) => {
      moving_fault(kept, fault)
    }
    Err(fault) => {
      eprintln!(
        "console-brightness: could not write {}: {fault}",
        kept.display()
      );

      Ok(Some(ExitCode::FAILURE))
    }
  }
}

fn moving_fault(kept: &Path, fault: std::io::Error) -> Result<Option<ExitCode>, Never> {
  match fault.kind().cmp(&std::io::ErrorKind::AlreadyExists) {
    Ordering::Equal => Ok(Some(ExitCode::SUCCESS)),
    Ordering::Less | Ordering::Greater => {
      eprintln!(
        "console-brightness: could not keep {}: {fault}",
        kept.display()
      );

      Ok(Some(ExitCode::FAILURE))
    }
  }
}

fn dim_panel(panel: &Panel, files: &mut impl BacklightControl) -> Result<ExitCode, Never> {
  let dimmed = panel.dimmed()?;
  let moved = panel.set(dimmed).run(files)?;

  Ok(match moved {
    Moved::Yes => ExitCode::SUCCESS,
    Moved::No => ExitCode::FAILURE,
  })
}

fn panel_on(compositor: &mut impl Connection) -> Result<(), Never> {
  let Ok(done) = console_compositor::DisplayPower::On.set().run(compositor);

  match done {
    console_compositor::DispatchResult::Success => {}
    console_compositor::DispatchResult::Failure(why) => {
      eprintln!("console-brightness: the panel would not come on: {why}");
    }
  }

  Ok(())
}

fn undim(
  panel: &Panel,
  now: i64,
  places: &mut impl Locations,
  files: &mut (impl FileSystem + Reader + BacklightControl),
) -> Result<ExitCode, Never> {
  let remembered = remembered().run(places)?;
  let kept = match remembered {
    Some(kept) => kept,
    None => return Ok(ExitCode::SUCCESS),
  };
  let was = console_operating_system_atomic_writes::number(&kept).run(files)?;
  let Ok(()) = forget_marker(&kept, files);

  restore_level(panel, now, was, files)
}

fn forget_marker(kept: &Path, files: &mut impl FileSystem) -> Result<(), Never> {
  match filesystem::remove_file(kept).run(files) {
    Ok(()) => Ok(()),
    Err(fault) => missing_or_warn(kept, fault),
  }
}

fn missing_or_warn(kept: &Path, fault: std::io::Error) -> Result<(), Never> {
  match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
    Ordering::Equal => Ok(()),
    Ordering::Less | Ordering::Greater => {
      eprintln!(
        "console-brightness: could not remove {}: {fault}",
        kept.display()
      );

      Ok(())
    }
  }
}

fn restore_level(
  panel: &Panel,
  now: i64,
  was: Option<i64>,
  files: &mut impl BacklightControl,
) -> Result<ExitCode, Never> {
  let back = match was {
    Some(was_2) => {
      let restored = panel.undimming(now, Was(was_2))?;

      restored
    }
    None => None,
  };

  apply_restore(panel, back, files)
}

fn apply_restore(
  panel: &Panel,
  back: Option<i64>,
  files: &mut impl BacklightControl,
) -> Result<ExitCode, Never> {
  match back {
    Some(level) => set_restored(panel, level, files),
    None => Ok(ExitCode::SUCCESS),
  }
}

fn set_restored(
  panel: &Panel,
  level: i64,
  files: &mut impl BacklightControl,
) -> Result<ExitCode, Never> {
  let moved = panel.set(level).run(files)?;

  Ok(match moved {
    Moved::Yes => ExitCode::SUCCESS,
    Moved::No => ExitCode::FAILURE,
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arguments::{Reason, ValidationError, read_with};
  use console_core_time::DurationArithmetic;
  use console_operating_system_atomic_writes::Stored;
  use console_operating_system_temporary_directories::{LocalTemporaryDirectories, private};
  use console_operating_system_waiting::clock::TestClock;
  use std::ffi::OsString;
  use std::path::PathBuf;

  struct Runtime(PathBuf);

  impl Locations for Runtime {
    fn variable(&mut self, _name: &str) -> Result<Option<OsString>, Never> {
      Ok(None)
    }

    fn variable_text(&mut self, name: &str) -> Result<Option<String>, Never> {
      Ok(match name {
        "XDG_RUNTIME_DIR" => self.0.to_str().map(str::to_owned),
        _ => None,
      })
    }

    fn user_id(&mut self) -> Result<u32, Never> {
      Ok(0)
    }

    fn user_directories(&mut self, _at: &Path) -> Result<Stored, Never> {
      Ok(Stored::Absent)
    }
  }

  struct Prepared {
    panel: Panel,
    sensor: light::Sensor,
    brightness: PathBuf,
    reading: PathBuf,
  }

  fn prepare(
    root: &Path,
    files: &mut LocalFiles,
  ) -> Result<Prepared, Box<dyn std::error::Error>> {
    let Ok(panel) = Panel::of(root.join("backlight"), screen::Top(1000));
    let sensor = light::Sensor {
      at: root.join("light"),
    };
    let Ok(brightness) = panel.brightness();
    let Ok(reading) = sensor.reading();
    let Ok(learned_at) = learned::at(root);
    let marker = root.join("console/dim");
    console_operating_system_atomic_writes::whole_with_folders(&brightness, b"49\n")
      .run(files)?;
    console_operating_system_atomic_writes::whole_with_folders(&reading, b"2\n").run(files)?;
    console_operating_system_atomic_writes::whole_with_folders(&learned_at, b"1 220\n2 430\n")
      .run(files)?;
    console_operating_system_atomic_writes::whole_with_folders(&marker, b"400\n").run(files)?;

    Ok(Prepared {
      panel,
      sensor,
      brightness,
      reading,
    })
  }

  struct Run<'a> {
    places: &'a mut Runtime,
    files: &'a mut LocalFiles,
    clock: &'a mut TestClock,
  }

  fn exercise(
    run: &mut Run<'_>,
    root: &Path,
    prepared: &Prepared,
  ) -> Result<(), Box<dyn std::error::Error>> {
    let Ok(patience) = Schedule::asking_every(ROUND, ASKING);
    let Ok(folder) = Base::Configuration.application_under(root);
    let follower = Follower {
      panel: &prepared.panel,
      home: root,
      folder: &folder,
      sensor: light::Sensor {
        at: prepared.sensor.at.clone(),
      },
      patience,
    };
    let Ok(dimmed) = follower.round(None, run.places, run.files, run.clock);
    assert_eq!(dimmed, None);
    assert_eq!(prepared.panel.now().run(&mut *run.files), Ok(Some(49)));
    assert_eq!(run.clock.elapsed(), Ok(ROUND));
    assert!(run.clock.paused.iter().all(|span| *span == ASKING));

    filesystem::remove_file(&root.join("console/dim")).run(&mut *run.files)?;
    let Ok(first) = follower.round(dimmed, run.places, run.files, run.clock);
    assert_eq!(first, Some(Band(1)));
    assert_eq!(prepared.panel.now().run(&mut *run.files), Ok(Some(220)));
    assert_eq!(run.clock.elapsed(), Ok(ROUND));

    console_operating_system_atomic_writes::whole(&prepared.brightness, b"360\n")
      .run(&mut *run.files)?;
    let Ok(steady) = follower.round(first, run.places, run.files, run.clock);
    assert_eq!(steady, first);
    assert_eq!(prepared.panel.now().run(&mut *run.files), Ok(Some(360)));
    assert_eq!(run.clock.elapsed(), Ok(ROUND.within_limits_add(ROUND)));

    changed_reading(&follower, run, prepared, steady)
  }

  fn changed_reading(
    follower: &Follower<'_>,
    run: &mut Run<'_>,
    prepared: &Prepared,
    steady: Option<Band>,
  ) -> Result<(), Box<dyn std::error::Error>> {
    console_operating_system_atomic_writes::whole(&prepared.reading, b"3\n")
      .run(&mut *run.files)?;
    filesystem::remove_file(&prepared.brightness).run(&mut *run.files)?;
    let Ok(rejected) = follower.round(steady, run.places, run.files, run.clock);
    assert_eq!(rejected, steady);
    assert_eq!(
      run.clock.elapsed(),
      Ok(ROUND.within_limits_add(ROUND).within_limits_add(ASKING))
    );

    console_operating_system_atomic_writes::whole(&prepared.brightness, b"360\n")
      .run(&mut *run.files)?;
    let Ok(changed) = follower.round(rejected, run.places, run.files, run.clock);
    assert_eq!(changed, Some(Band(2)));
    assert_eq!(prepared.panel.now().run(&mut *run.files), Ok(Some(430)));

    Ok(())
  }

  #[test]
  fn following_reloads_bounds_and_respects_disable_without_rewriting_calibration()
  -> Result<(), Box<dyn std::error::Error>> {
    use console_operating_system_atomic_writes::{whole, whole_with_folders};

    let root = LocalTemporaryDirectories::run(private("brightness-preferences"))?;
    let mut places = Runtime(root.clone());
    let mut files = LocalFiles;
    let mut clock = TestClock::default();
    let prepared = prepare(&root, &mut files)?;
    let folder = root.join("custom/console");
    let defaults = folder.join(console_device_preferences::NAMED);
    let Ok(curve) = learned::at(&root);
    whole(&curve, b"1 50\n2 900\n").run(&mut files)?;
    filesystem::remove_file(root.join("console/dim")).run(&mut files)?;
    let Ok(patience) = Schedule::asking_every(ROUND, ASKING);
    let follower = Follower {
      panel: &prepared.panel,
      home: &root,
      folder: &folder,
      sensor: prepared.sensor,
      patience,
    };
    whole_with_folders(&defaults, b"brightness-minimum=150\n").run(&mut files)?;
    let Ok(first) = follower.round(None, &mut places, &mut files, &mut clock);
    assert_eq!(first, Some(Band(1)));
    assert_eq!(prepared.panel.now().run(&mut files), Ok(Some(150)));
    whole(&prepared.reading, b"3\n").run(&mut files)?;
    whole(&defaults, b"follow-light=no\n").run(&mut files)?;
    assert_eq!(
      follower.round(first, &mut places, &mut files, &mut clock),
      Ok(first)
    );
    assert_eq!(prepared.panel.now().run(&mut files), Ok(Some(150)));
    whole(&defaults, b"follow-light=yes\nbrightness-maximum=700\n").run(&mut files)?;
    assert_eq!(
      follower.round(first, &mut places, &mut files, &mut clock),
      Ok(Some(Band(2)))
    );
    assert_eq!(prepared.panel.now().run(&mut files), Ok(Some(700)));
    assert_eq!(
      filesystem::read_text(&curve).run(&mut files)?,
      "1 50\n2 900\n"
    );
    filesystem::remove_folder_tree(&root).run(&mut files)?;
    Ok(())
  }

  #[test]
  fn following_waits_during_idle_dim_and_writes_each_changed_band_once()
  -> Result<(), Box<dyn std::error::Error>> {
    let root = LocalTemporaryDirectories::run(private("brightness-follower"))?;
    let mut places = Runtime(root.clone());
    let mut files = LocalFiles;
    let mut clock = TestClock::default();
    let prepared = prepare(&root, &mut files)?;
    let mut run = Run {
      places: &mut places,
      files: &mut files,
      clock: &mut clock,
    };
    exercise(&mut run, &root, &prepared)?;
    filesystem::remove_folder_tree(&root).run(&mut files)?;

    Ok(())
  }

  #[test]
  fn each_thing_it_does_is_its_own_word_and_no_other_spelling_of_it()
  -> Result<(), ValidationError> {
    let up = read_with::<Brightness, &str>(&COMMAND, &["up"])?;
    let asking = read_with::<Brightness, &str>(&COMMAND, &["follow-or-not"])?;
    let shouted = read_with::<Brightness, &str>(&COMMAND, &["Up"]);

    assert_eq!(up.require_subcommand(), Ok(Brightness::Manual(Manual::Up)));
    assert_eq!(
      asking.require_subcommand(),
      Ok(Brightness::Adaptive(Adaptive::FollowOrNot))
    );
    assert_eq!(
      read_with::<Brightness, &str>(&COMMAND, &["set"]).map_err(|refusal| refusal.reason),
      Err(Reason::NoSuchSubcommand("set".to_string()))
    );
    assert_eq!(
      shouted.map_err(|refusal| refusal.reason),
      Err(Reason::NoSuchSubcommand("Up".to_string()))
    );

    Ok(())
  }

  #[test]
  fn it_refuses_a_word_after_the_one_it_does_rather_than_ignoring_it() {
    let line = read_with::<Brightness, &str>(&COMMAND, &["up", "10"]);

    assert_eq!(
      line.map_err(|refusal| refusal.reason),
      Err(Reason::ExtraArgument("10".to_string()))
    );
  }
}
