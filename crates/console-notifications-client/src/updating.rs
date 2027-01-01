//! How far the long thing has got, written where the bar can read it.
//!
//! `console apply` runs as root and the bar runs as whoever the desktop
//! belongs to, so the two cannot share anything but a file. This is that file
//! and both ends of it: the engine writes, `console-bar` reads, and the
//! format is in one place rather than agreed twice.
//!
//! The number is in thousandths rather than per cent. The strip is as wide as
//! the screen, so a hundredth of it is ten points of this glass and rather
//! more of anyone else's: a fill that moves in jumps that size reads as a
//! thing that is stuck and then lurches, which is the opposite of what it is
//! for. A thousandth is about a point, which is as fine as the drawing can be,
//! and it costs one digit in a file nothing else reads.
//!
//! An apply is not the only long thing. A run of the checks against the device
//! is minutes of someone's handheld pressing its own buttons, and it is driven
//! from a laptop over ssh, so the person holding the device is the one party
//! with no idea how much longer. It writes the same file the same way, from the
//! other end of the ssh, and the strip does not care which of them is filling
//! it: what it says is that the machine is busy with something long, and how
//! much of it is left.
//!
//! Under `/run`, because it is about this apply and nothing else. A number
//! left behind by a machine that lost power is a bar stuck at 62% until
//! someone notices, and `/run` is emptied at boot.
//!
//! # Where it is when the desktop is a copy of itself
//!
//! The nested desktop reads this device's own files out of a staged tree, and
//! every path written inside one of those files is rewritten on the way in to
//! point back into the stage. This path cannot be: it is spelled in a program
//! rather than in a file, and `/run/console` on someone's laptop is a
//! directory the person running the checks is not allowed to make. So it is
//! asked rather than assumed, and `CONSOLE_UPDATING_PATH` is how a staged
//! session answers -- the same move the stage already makes for a home
//! directory and the four XDG directories, and the only way a check can look at
//! the strip filling rather than at the JSON behind it. The engine runs as root
//! outside anyone's session and is never told, so the machine's own answer is
//! the one below.
//!
//! # Why the bar hears it rather than asks
//!
//! Nothing polls this. The bar watches the folder this file is in, and the
//! kernel tells it when the file is moved into place or thrown away, so an
//! idle desktop -- which is almost all of them, almost all the time -- does no
//! work at all for a bar that has nothing to say. A read every fifth of a
//! second for the life of a session is a wake-up a battery pays for, on a
//! machine that spends most of its life in someone's hands doing something
//! else.
//!
//! The engine used to signal the bar after every write: a real-time signal to
//! the pid the bar had written down, checked against its name first. That is
//! three things to go wrong -- a pid file left behind, a name cut at fifteen
//! bytes, a signal that arrives before the bar has said what it does with it,
//! whose default is to end the bar -- in order to say something the file
//! changing already says. A check that writes the file over ssh is heard the
//! same way, with nothing to send.

use console_core_iteration::reject::*;
use std::path::{Path, PathBuf};

use console_operating_system_atomic_writes::filesystem::{FileSystem, create_folders, read_text};
use console_core_never::Never;
use console_device_locations::Locations;

use crate::saying::{Effect, NotificationServices};

pub const WHERE: &str = "CONSOLE_UPDATING_PATH";

pub fn under(told: Option<&str>) -> Result<PathBuf, Never> {
  Ok(match told.map(str::trim).reject(|said| said.is_empty()) {
    Some(said) => PathBuf::from(said),
    None => Path::new("/run/console").join("updating"),
  })
}

#[must_use = "this effect does nothing until it is run"]
pub fn at<LocationService: Locations>() -> impl Effect<PathBuf, Never, LocationService> {
  |locations: &mut LocationService| {
    let Ok(told) = locations.variable_text(WHERE);

    under(told.as_deref())
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Progress {
  pub permille: u16,
  pub label: String,
}

pub const WHOLE: u16 = 1000;

pub fn serialize(progress: &Progress) -> Result<String, Never> {
  Ok(format!("{} {}\n", progress.permille, progress.label))
}

pub fn parse(held: &str) -> Result<Option<Progress>, Never> {
  let fields = held
    .lines()
    .next()
    .and_then(|line| line.trim().split_once(' '));
  let (number, label) = match fields {
    Some(pair) => pair,
    None => return Ok(None),
  };

  match number.parse::<u16>() {
    Ok(permille) => kept_progress(permille, label.trim()),
    Err(_not_a_number) => Ok(None),
  }
}

fn kept_progress(permille: u16, trimmed: &str) -> Result<Option<Progress>, Never> {
  let progress = matches!((permille, trimmed.len()), (..=WHOLE, 1..)).then(|| Progress {
    permille,
    label: trimmed.to_owned(),
  });

  Ok(progress)
}

#[must_use = "this effect does nothing until it is run"]
pub fn wrote<Dependency>(progress: &Progress) -> impl Effect<(), Never, Dependency>
where
  Dependency: NotificationServices,
  Dependency::Files: FileSystem,
{
  move |services: &mut Dependency| store_progress(progress, services)
}

fn store_progress<Dependency>(progress: &Progress, services: &mut Dependency) -> Result<(), Never>
where
  Dependency: NotificationServices,
  Dependency::Files: FileSystem,
{
  let Ok(at) = at().run(services.locations());

  let holding = match at.parent() {
    Some(holding) => holding,
    None => return Ok(()),
  };
  let Ok(ready) = ensure_holding(holding, services);

  match ready {
    Ready::No => Ok(()),
    Ready::Yes => write_counted(&at, progress, services),
  }
}

enum Ready {
  Yes,
  No,
}

fn ensure_holding<Dependency>(holding: &Path, services: &mut Dependency) -> Result<Ready, Never>
where
  Dependency: NotificationServices,
  Dependency::Files: FileSystem,
{
  match create_folders(holding).run(services.files()) {
    Ok(()) => Ok(Ready::Yes),
    Err(fault) => {
      console_core_logging::warn!(
        "{}: keeping how progress along an apply is: {fault}",
        holding.display()
      );

      Ok(Ready::No)
    }
  }
}

fn write_counted<Dependency>(
  at: &Path,
  progress: &Progress,
  services: &mut Dependency,
) -> Result<(), Never>
where
  Dependency: NotificationServices,
  Dependency::Files: FileSystem,
{
  let Ok(written) = serialize(progress);

  match console_operating_system_atomic_writes::whole(at, written.as_bytes()).run(services.files()) {
    Ok(()) => {}
    Err(fault) => console_core_logging::warn!(
      "{}: writing how progress along an apply is: {fault}",
      at.display()
    ),
  }

  Ok(())
}

#[must_use = "this effect does nothing until it is run"]
pub fn clear<Services: NotificationServices>() -> impl Effect<(), Never, Services> {
  |services: &mut Services| {
    let Ok(at) = at().run(services.locations());

    match console_operating_system_atomic_writes::gone(&at).run(services.files()) {
      Ok(()) => {}
      Err(fault) => console_core_logging::warn!("console: clearing update progress: {fault}"),
    }

    Ok(())
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn progress<Dependency>() -> impl Effect<Option<Progress>, Never, Dependency>
where
  Dependency: NotificationServices,
  Dependency::Files: FileSystem,
{
  |services: &mut Dependency| {
    let Ok(at) = at().run(services.locations());

    let said = match read_text(&at).run(services.files()) {
      Ok(said) => said,
      Err(_unreadable) => return Ok(None),
    };

    parse(&said)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn what_the_engine_writes_is_what_the_bar_reads() {
    for progress in [
      Progress {
        permille: 0,
        label: "reading packages".to_string(),
      },
      Progress {
        permille: 620,
        label: "building".to_string(),
      },
      Progress {
        permille: WHOLE,
        label: "done".to_string(),
      },
    ] {
      let Ok(written) = serialize(&progress);

      assert_eq!(parse(&written), Ok(Some(progress)));
    }
  }

  #[test]
  fn a_name_with_spaces_in_it_survives_the_round_trip() {
    let progress = Progress {
      permille: 8,
      label: "writing files".to_string(),
    };
    let Ok(written) = serialize(&progress);

    assert_eq!(parse(&written), Ok(Some(progress)));
  }

  #[test]
  fn nothing_is_read_out_of_something_we_did_not_write() {
    for held in [
      "",
      "\n",
      "building",
      "62",
      "62 ",
      "  ",
      "-1 building",
      "x building",
    ] {
      assert_eq!(parse(held), Ok(None), "{held:?} was read as a number");
    }
  }

  #[test]
  fn a_number_past_the_end_is_not_ours() {
    assert_eq!(parse("1001 building"), Ok(None));
    assert_eq!(parse("999999 building"), Ok(None));
  }

  #[test]
  fn it_is_under_run_when_nothing_says_otherwise() {
    assert_eq!(under(None), Ok(PathBuf::from("/run/console/updating")));
    assert_eq!(under(Some("")), Ok(PathBuf::from("/run/console/updating")));
    assert_eq!(
      under(Some("   ")),
      Ok(PathBuf::from("/run/console/updating"))
    );
  }

  #[test]
  fn a_staged_session_is_read_where_it_says_rather_than_under_run() {
    assert_eq!(
      under(Some("/somewhere/.stage/session-1/run/console/updating")),
      Ok(PathBuf::from(
        "/somewhere/.stage/session-1/run/console/updating"
      ))
    );
  }
}
