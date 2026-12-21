//! Screen brightness, in steps, within the range this panel can actually show.
//!
//!     console-brightness up | down | get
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
use console_core_arguments::{Operands, Subcommand, read_with};
use console_core_atomic_writes::filesystem::{self, FileSystem};
use console_core_atomic_writes::{Effect, LocalFiles, Reader, Writer};
use console_core_external_programs::Program;
use console_core_iteration::Step;
use console_core_never::Never;
use console_core_places::{LocalPlaces, Locations};
use console_core_time::Duration;
use console_core_words::Words;
use console_notifications::saying::{
  Content, Notification, NotificationServices, StatePath, raise_kept,
};
use console_waiting::Schedule;
use console_waiting::clock::{Clock, LiveClock};

const UNIT: &str = "console-light.service";

const COMMAND: console_core_arguments::Command = console_core_arguments::Command {
  name: "console-brightness",
  about: "screen brightness, in steps, within the range this panel can actually show",
  flags: &[],
  operands: Operands::None,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
enum Brightness {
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

impl Subcommand for Brightness {
  fn variants() -> Result<impl Iterator<Item = Self>, Never> {
    Ok(Brightness::VARIANTS.iter().copied())
  }

  fn spelling(self) -> Result<&'static str, Never> {
    self.word()
  }

  fn about(self) -> Result<&'static str, Never> {
    Brightness::about(self)
  }
}

const ROUND: Duration = Duration::from_secs(60);

const ASKING: Duration = Duration::from_secs(4);

fn main() -> ExitCode {
  let words: Vec<String> = std::env::args().skip(1).collect();
  let read =
    read_with::<Brightness, String>(&COMMAND, &words).and_then(|line| line.require_subcommand());

  let asked = match read {
    Ok(asked) => asked,
    Err(refusal) => {
      let Ok(code) = refusal.print();

      return ExitCode::from(code);
    }
  };

  let Ok(clock) = LiveClock::started();
  let Ok(code) = run(asked).run(&mut Services {
    places: LocalPlaces,
    files: LocalFiles,
    clock,
    compositor: console_compositor::LocalCompositor::default(),
    notices: console_notifications::LocalNotifications::default(),
    restart,
  });

  code
}

struct Services<Places, Files, Time, Compositor, Notices, Restart> {
  places: Places,
  files: Files,
  clock: Time,
  compositor: Compositor,
  notices: Notices,
  restart: Restart,
}

#[must_use = "this effect does nothing until it is run"]
fn run<
  Places: Locations,
  Files: FileSystem + Reader + Writer + BacklightControl,
  Time: Clock,
  Compositor: Connection,
  Notices: NotificationServices,
  Restart: FnMut() -> std::io::Result<ExitStatus>,
>(
  asked: Brightness,
) -> impl Effect<ExitCode, Never, Services<Places, Files, Time, Compositor, Notices, Restart>> {
  move |services: &mut Services<Places, Files, Time, Compositor, Notices, Restart>| {
    run_with(asked, services)
  }
}

fn run_with<
  Places: Locations,
  Files: FileSystem + Reader + Writer + BacklightControl,
  Time: Clock,
  Compositor: Connection,
  Notices: NotificationServices,
  Restart: FnMut() -> std::io::Result<ExitStatus>,
>(
  asked: Brightness,
  services: &mut Services<Places, Files, Time, Compositor, Notices, Restart>,
) -> Result<ExitCode, Never> {
  match asked {
    Brightness::Undim => {
      let Ok(()) = panel_on(&mut services.compositor);
    }
    Brightness::Up
    | Brightness::Down
    | Brightness::Get
    | Brightness::Dim
    | Brightness::Follow
    | Brightness::SwitchedOn
    | Brightness::FollowOrNot => {}
  }

  let Ok(found) = screen::here().run(&mut services.files);
  let panel = match (asked, found) {
    (_, Some(panel)) => panel,
    (Brightness::Undim, None) => return Ok(ExitCode::SUCCESS),
    (_, None) => {
      eprintln!("console-brightness: no backlight under {}", screen::UNDER);

      return Ok(ExitCode::FAILURE);
    }
  };

  let Ok(reading) = panel.now().run(&mut services.files);

  let now = match reading {
    Some(now) => now,
    None => {
      eprintln!(
        "console-brightness: {} would not say how bright it is",
        panel.at.display()
      );

      return Ok(ExitCode::FAILURE);
    }
  };

  let way = match asked {
    Brightness::Up => Way::Up,
    Brightness::Down => Way::Down,
    Brightness::Get => {
      let Ok(points) = panel.as_points(now);

      println!("{points}");

      return Ok(ExitCode::SUCCESS);
    }
    Brightness::Dim => return dim(&panel, now, &mut services.places, &mut services.files),
    Brightness::Undim => return undim(&panel, now, &mut services.places, &mut services.files),
    Brightness::Follow => {
      return follow(
        &panel,
        &mut services.places,
        &mut services.files,
        &mut services.clock,
      );
    }
    Brightness::SwitchedOn => return switched_on(&mut services.places, &mut services.files),
    Brightness::FollowOrNot => {
      return follow_or_not(
        &mut services.places,
        &mut services.files,
        &mut services.restart,
      );
    }
  };

  let Ok(going) = panel.step_from(now, way);

  let Ok(moved) = panel.set(going).run(&mut services.files);

  match moved {
    Moved::No => {
      eprintln!("console-brightness: the screen would not take it");
      return Ok(ExitCode::FAILURE);
    }
    Moved::Yes => {}
  }

  let Ok(()) = notify(&panel, going, &mut services.places, &mut services.notices);
  let Ok(()) = learn(&panel, going, &mut services.places, &mut services.files);

  Ok(ExitCode::SUCCESS)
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
  let Ok(home) = console_core_places::home().run(places);

  let home_3 = match home {
    Some(home_2) => home_2,
    None => return Ok(()),
  };

  let Ok(now) = lit(files);

  let now_3 = match now {
    Some(now_2) => now_2,
    None => return Ok(()),
  };

  let Ok(found) = levels(&home_3, files);

  let held = match found {
    Some(held) => held,
    None => return Ok(()),
  };

  let Ok(band) = learned::band(now_3);
  let Ok(parts) = panel.as_parts(going);
  let Ok(taught) = held.taught(band, parts);

  match learned::keep(&home_3, &taught).run(files) {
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
    Some(_a_machine_with_eyes) => {}
    None => return Ok(ExitCode::FAILURE),
  }

  let Ok(home) = console_core_places::home().run(places);

  let home_3 = match home {
    Some(home_2) => home_2,
    None => return Ok(ExitCode::FAILURE),
  };

  let Ok(asked) = learned::following(&home_3).run(files);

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
  files: &mut (impl FileSystem + Reader + Writer),
  restart: &mut impl FnMut() -> std::io::Result<ExitStatus>,
) -> Result<ExitCode, Never> {
  let Ok(home) = console_core_places::home().run(places);

  let home_3 = match home {
    Some(home_2) => home_2,
    None => {
      eprintln!("console-brightness: no HOME, so there is no one to remember for");

      return Ok(ExitCode::FAILURE);
    }
  };

  let Ok(at) = learned::asked_at(&home_3);
  let Ok(standing) = learned::following(&home_3).run(files);
  let Ok(other) = standing.other();
  let Ok(written) = other.as_str();

  match at.parent() {
    Some(directory) => match filesystem::create_folders(directory).run(files) {
      Ok(()) => {}
      Err(fault) => {
        eprintln!(
          "console-brightness: {}: {fault}, so nothing was changed",
          at.display()
        );

        return Ok(ExitCode::FAILURE);
      }
    },
    None => {}
  }

  match console_core_atomic_writes::whole(&at, format!("{written}\n").as_bytes()).run(files) {
    Ok(()) => {}
    Err(fault) => {
      eprintln!("console-brightness: {fault}, so nothing was changed");

      return Ok(ExitCode::FAILURE);
    }
  }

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

  let kept = match remembered {
    Some(kept) => kept,
    None => return Ok(DimState::No),
  };

  Ok(match filesystem::metadata(&kept).run(files) {
    Ok(_metadata) => DimState::Yes,
    Err(fault) => match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
      Ordering::Equal => DimState::No,
      Ordering::Less | Ordering::Greater => {
        eprintln!(
          "console-brightness: could not check {}: {fault}",
          kept.display()
        );
        DimState::No
      }
    },
  })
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
  let Ok(want) = panel.part(asked);
  let Ok(ceiling) = panel.ceiling();
  let Ok(floor) = panel.floor();
  let Ok(moved) = panel.set(want.clamp(floor, ceiling)).run(files);

  match moved {
    Moved::Yes => {}
    Moved::No => eprintln!("console-brightness: the screen would not take it"),
  }

  Ok(Some(moved))
}

fn follow(
  panel: &Panel,
  places: &mut impl Locations,
  files: &mut (impl FileSystem + Reader + BacklightControl),
  clock: &mut impl Clock,
) -> Result<ExitCode, Never> {
  let Ok(home) = console_core_places::home().run(places);

  let home_3 = match home {
    Some(home_2) => home_2,
    None => {
      eprintln!("console-brightness: no home, so nothing was ever learned");

      return Ok(ExitCode::FAILURE);
    }
  };

  let Ok(found) = light::here().run(files);

  let sensor = match found {
    Some(sensor) => sensor,
    None => {
      eprintln!("console-brightness: no light sensor under {}", light::UNDER);

      return Ok(ExitCode::FAILURE);
    }
  };

  let Ok(patience) = Schedule::asking_every(ROUND, ASKING);

  let follower = Follower {
    panel,
    home: &home_3,
    sensor,
    patience,
  };
  let watched = console_core_iteration::iterate(
    (None, places, files, clock),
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
    let Ok(found) = console_waiting::until_some_handed(
      self.patience,
      &mut (places, &mut *files),
      |(locations, sensor_files)| {
        moved_to(&self.sensor, initial.state, *locations, *sensor_files)
      },
    )
    .run(clock);
    let (state, band) = match found {
      Some(SingleTransition {
        state,
        effect: Some(Work::Apply(band)),
      }) => (state, band),
      None
      | Some(SingleTransition {
        effect: None | Some(Work::RetryAfter(_)),
        ..
      }) => return Ok(acted),
    };
    let Ok(result) = wear(self.panel, self.home, band, files);
    let Ok(turn) = FollowingLight::handle(state, Request::Applied(result));

    match turn.effect {
      Some(Work::RetryAfter(gap)) => clock.pause(gap)?,
      None | Some(Work::Apply(_)) => {}
    }

    Ok(match turn.state {
      State::Watching(level) => level,
      State::Applying { previous, .. } => previous,
    })
  }
}

fn notify(
  panel: &Panel,
  going: i64,
  places: &mut impl Locations,
  notices: &mut impl NotificationServices,
) -> Result<(), Never> {
  let points = panel.as_points(going)?;
  let words = screen::brightness_label(points)?;
  let notification = Notification::new(Content {
    summary: &words,
    body: "",
  })?;
  let notification_2 = notification.lasting(1500)?;
  let notification_3 = notification_2.valued(points)?;
  let kept = StatePath::new("brightness").run(places)?;

  raise_kept(notification_3, &kept).run(notices)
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

  match console_core_atomic_writes::whole_without_overwriting(
    &kept,
    format!("{now}\n").as_bytes(),
  )
  .run(files)
  {
    Ok(()) => {}
    Err(console_core_atomic_writes::Unwritten::Moving(_, fault)) => {
      match fault.kind().cmp(&std::io::ErrorKind::AlreadyExists) {
        Ordering::Equal => return Ok(ExitCode::SUCCESS),
        Ordering::Less | Ordering::Greater => {
          eprintln!(
            "console-brightness: could not keep {}: {fault}",
            kept.display()
          );
          return Ok(ExitCode::FAILURE);
        }
      }
    }
    Err(fault) => {
      eprintln!(
        "console-brightness: could not write {}: {fault}",
        kept.display()
      );

      return Ok(ExitCode::FAILURE);
    }
  }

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

  let was = console_core_atomic_writes::number(&kept).run(files)?;

  match filesystem::remove_file(&kept).run(files) {
    Ok(()) => {}
    Err(fault) => match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
      Ordering::Equal => {}
      Ordering::Less | Ordering::Greater => eprintln!(
        "console-brightness: could not remove {}: {fault}",
        kept.display()
      ),
    },
  }

  let back = match was {
    Some(was_2) => panel.undimming(now, Was(was_2))?,
    None => None,
  };

  match back {
    Some(back_2) => {
      let moved = panel.set(back_2).run(files)?;

      Ok(match moved {
        Moved::Yes => ExitCode::SUCCESS,
        Moved::No => ExitCode::FAILURE,
      })
    }
    None => Ok(ExitCode::SUCCESS),
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arguments::{Reason, ValidationError};
  use console_core_atomic_writes::Stored;
  use console_core_temporary_directories::{LocalTemporaryDirectories, private};
  use console_waiting::clock::TestClock;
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

  #[test]
  fn following_waits_during_idle_dim_and_writes_each_changed_band_once()
  -> Result<(), Box<dyn std::error::Error>> {
    let root = LocalTemporaryDirectories::run(private("brightness-follower"))?;
    let mut places = Runtime(root.clone());
    let mut files = LocalFiles;
    let mut clock = TestClock::default();
    let Ok(panel) = Panel::of(root.join("backlight"), screen::Top(1000));
    let sensor = light::Sensor {
      at: root.join("light"),
    };
    let Ok(brightness) = panel.brightness();
    let Ok(reading) = sensor.reading();
    let Ok(learned_at) = learned::at(&root);
    let marker = root.join("console/dim");
    console_core_atomic_writes::whole_with_folders(&brightness, b"49\n").run(&mut files)?;
    console_core_atomic_writes::whole_with_folders(&reading, b"2\n").run(&mut files)?;
    console_core_atomic_writes::whole_with_folders(&learned_at, b"1 220\n2 430\n")
      .run(&mut files)?;
    console_core_atomic_writes::whole_with_folders(&marker, b"400\n").run(&mut files)?;

    let Ok(patience) = Schedule::asking_every(ROUND, ASKING);
    let follower = Follower {
      panel: &panel,
      home: &root,
      sensor,
      patience,
    };
    let Ok(dimmed) = follower.round(None, &mut places, &mut files, &mut clock);
    assert_eq!(dimmed, None);
    assert_eq!(panel.now().run(&mut files), Ok(Some(49)));
    assert_eq!(clock.elapsed(), Ok(ROUND));
    assert!(clock.paused.iter().all(|span| *span == ASKING));

    filesystem::remove_file(&marker).run(&mut files)?;
    let Ok(first) = follower.round(dimmed, &mut places, &mut files, &mut clock);
    assert_eq!(first, Some(Band(1)));
    assert_eq!(panel.now().run(&mut files), Ok(Some(220)));
    assert_eq!(clock.elapsed(), Ok(ROUND));

    console_core_atomic_writes::whole(&brightness, b"360\n").run(&mut files)?;
    let Ok(steady) = follower.round(first, &mut places, &mut files, &mut clock);
    assert_eq!(steady, first);
    assert_eq!(panel.now().run(&mut files), Ok(Some(360)));
    assert_eq!(clock.elapsed(), Ok(ROUND.saturating_add(ROUND)));

    console_core_atomic_writes::whole(&reading, b"3\n").run(&mut files)?;
    filesystem::remove_file(&brightness).run(&mut files)?;
    let Ok(rejected) = follower.round(steady, &mut places, &mut files, &mut clock);
    assert_eq!(rejected, steady);
    assert_eq!(
      clock.elapsed(),
      Ok(ROUND.saturating_add(ROUND).saturating_add(ASKING))
    );

    console_core_atomic_writes::whole(&brightness, b"360\n").run(&mut files)?;
    let Ok(changed) = follower.round(rejected, &mut places, &mut files, &mut clock);
    assert_eq!(changed, Some(Band(2)));
    assert_eq!(panel.now().run(&mut files), Ok(Some(430)));

    filesystem::remove_folder_tree(&root).run(&mut files)?;
    Ok(())
  }

  #[test]
  fn each_thing_it_does_is_its_own_word_and_no_other_spelling_of_it()
  -> Result<(), ValidationError> {
    let up = read_with::<Brightness, &str>(&COMMAND, &["up"])?;
    let asking = read_with::<Brightness, &str>(&COMMAND, &["follow-or-not"])?;
    let shouted = read_with::<Brightness, &str>(&COMMAND, &["Up"]);

    assert_eq!(up.require_subcommand(), Ok(Brightness::Up));
    assert_eq!(asking.require_subcommand(), Ok(Brightness::FollowOrNot));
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
