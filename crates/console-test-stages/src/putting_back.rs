//! What was true on the machine before a run, and putting it back after.
//!
//! A device run is minutes of someone's handheld doing things by itself, and
//! every one of those things is a change to a machine that was lent rather
//! than given. It moves between workspaces, it opens a window so there is
//! something to carry, it turns the screen up and the sound down. Until this
//! module the run left all of it wherever the last check happened to stop, and
//! the person who handed the device over got back a desktop on a workspace
//! they had not chosen, at a brightness they had not set, with a terminal open
//! that they never opened. Putting that right by hand is a chore the run made,
//! and a run that makes a chore is a run people stop asking for.
//!
//! It is read once, before anything is pressed, and put back once, after the
//! last check. Between the two the sound is at nothing: a run opens panels,
//! plays their sounds and walks the music player, and somebody sitting beside
//! the device heard all of it at their own level while only the two volume
//! checks turned it down, each for its own step. The level found is the one
//! handed back, as it always was. Not between checks: a check that turns the brightness up is
//! entitled to leave it up for the check after it, and `Device::fresh` is
//! already the tidy between two checks -- a pad let go of, a menu closed, the
//! router back on. This is the one at the end, and it is about the machine's
//! settings rather than about what is on the screen.
//!
//! The arithmetic is kept away from the machine on purpose. `wanted` is handed
//! what was found, what is true now, and what the run opened, and answers with
//! a list of effects; carrying them out is a walk over that list and decides
//! nothing. So what a run would put back can be asked twice and answered the
//! same way, and it is pressed in `cargo test` with no device anywhere near
//! it.
//!
//! Nothing is put back that the machine would not say. A brightness that could
//! not be read is not a brightness of zero, and a run that treated it as one
//! would hand back a black screen -- the `unwrap_or_default` fault wearing a
//! different hat, and the whole reason `Level` has a word for the machine
//! saying nothing. The same goes for a workspace or a profile with no name:
//! there is nothing to go back to, so nothing is done.
//!
//! The pad is the one of them said twice. InputPlumber names the profile that
//! is on the way the file declares it -- `Router`, `Game` -- and
//! `controller-profile` is asked for it in the word it takes, which is that
//! name in lower case; `worn_as` is where the two meet, so a profile put back
//! is loaded rather than silently refused as a word no one knows.
//!
//! What it cannot put back it does not pretend to. A window the run closed is
//! gone, which is why nothing here closes a window it did not open and why
//! `030` opens its own to close. A file someone's program wrote is theirs,
//! which is why the screenshot check takes away the picture it made rather
//! than this sweeping a folder it does not own.

use console_core_computer_concepts::Equality;
use console_core_never::Never;

use crate::device::{Device, Level, Outcome, PATIENCE, Ready};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
  pub workspace: String,
  pub brightness: Level,
  pub volume: Level,
  pub profile: String,
  pub keyboard: Ready,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Show {
  Up,
  Away,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Restore {
  Close(String),
  Keyboard(Show),
  Brightness(i64),
  Volume(i64),
  Profile(String),
  Workspace(String),
}

impl Restore {
  pub fn describe(&self) -> Result<String, Never> {
    Ok(match self {
      Restore::Close(which) => format!("the window it opened at {which}"),
      Restore::Keyboard(Show::Up) => "the keyboard (up)".to_string(),
      Restore::Keyboard(Show::Away) => "the keyboard (away)".to_string(),
      Restore::Brightness(level) => format!("the brightness ({level})"),
      Restore::Volume(level) => format!("the volume ({level}%)"),
      Restore::Profile(name) => format!("the pad ({name})"),
      Restore::Workspace(name) => format!("the workspace ({name})"),
    })
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Provided {
  pub back: Vec<Restore>,
  pub stuck: Vec<Restore>,
}

fn back_to(found: Level, now: Level) -> Result<Option<i64>, Never> {
  let (was, is) = match (found, now) {
    (Level::At(was), Level::At(is)) => (was, is),
    (Level::Unsaid, _) | (_, Level::Unsaid) => return Ok(None),
  };

  Ok(match Equality::from(was == is) {
    Equality::Equal => None,
    Equality::Unequal => Some(was),
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Then<'a> {
  found: &'a str,
  now: &'a str,
}

fn back_on(then: Then<'_>) -> Result<Option<String>, Never> {
  let Then { found, now } = then;
  Ok(
    match (
      found.trim().len(),
      now.trim().len(),
      Equality::from(found == now),
    ) {
      (1.., 1.., Equality::Unequal) => Some(found.to_string()),
      _ => None,
    },
  )
}

pub fn restores_needed(
  found: &Found,
  now: &Found,
  opened: &[String],
) -> Result<Vec<Restore>, Never> {
  let mut wanted: Vec<Restore> = opened
    .iter()
    .map(|which| Restore::Close(which.clone()))
    .collect();
  let Ok(()) = keyboard_restore(&mut wanted, found.keyboard, now.keyboard);
  let Ok(()) = level_restores(&mut wanted, found, now);
  let Ok(()) = named_restores(&mut wanted, found, now);

  Ok(wanted)
}

fn keyboard_restore(
  wanted: &mut Vec<Restore>,
  found: Ready,
  now: Ready,
) -> Result<(), Never> {
  match (found, now) {
    (Ready::NotYet, Ready::Yes) => wanted.push(Restore::Keyboard(Show::Away)),
    (Ready::Yes, Ready::NotYet) => wanted.push(Restore::Keyboard(Show::Up)),
    (Ready::Yes, Ready::Yes) | (Ready::NotYet, Ready::NotYet) => {}
  }

  Ok(())
}

fn level_restores(wanted: &mut Vec<Restore>, found: &Found, now: &Found) -> Result<(), Never> {
  let Ok(brightness) = back_to(found.brightness, now.brightness);

  match brightness {
    Some(was) => wanted.push(Restore::Brightness(was)),
    None => {}
  }

  let Ok(volume) = back_to(found.volume, now.volume);

  match volume {
    Some(was) => wanted.push(Restore::Volume(was)),
    None => {}
  }

  Ok(())
}

fn named_restores(wanted: &mut Vec<Restore>, found: &Found, now: &Found) -> Result<(), Never> {
  let Ok(profile) = back_on(Then {
    found: &found.profile,
    now: &now.profile,
  });

  match profile {
    Some(was) => wanted.push(Restore::Profile(was)),
    None => {}
  }

  let Ok(workspace) = back_on(Then {
    found: &found.workspace,
    now: &now.workspace,
  });

  match workspace {
    Some(was) => wanted.push(Restore::Workspace(was)),
    None => {}
  }

  Ok(())
}

pub fn summarize(handed: &Provided) -> Result<String, Never> {
  let mut lines: Vec<String> = Vec::new();
  let Ok(()) = note_line(&mut lines, &handed.back, "handed back");
  let Ok(()) = note_line(&mut lines, &handed.stuck, "could not put back");

  match lines.len() {
    0 => lines.push("the device is as it was found".to_string()),
    1.. => {}
  }

  Ok(lines.join("\n"))
}

fn note_line(lines: &mut Vec<String>, every: &[Restore], label: &str) -> Result<(), Never> {
  match every.len() {
    0 => {}
    1.. => {
      let Ok(said) = sentence(every);

      lines.push(format!("{label}: {said}"));
    }
  }

  Ok(())
}

fn sentence(every: &[Restore]) -> Result<String, Never> {
  Ok(
    every
      .iter()
      .map(|putting| {
        let Ok(said) = putting.describe();

        said
      })
      .collect::<Vec<_>>()
      .join(", "),
  )
}

pub fn observe(stage: &mut Device) -> Result<Found, Never> {
  let Ok(workspace) = stage.workspace();
  let Ok(brightness) = stage.brightness();
  let Ok(volume) = stage.volume();
  let Ok(profile) = stage.profile();
  let Ok(keyboard) = stage.keyboard();

  Ok(Found {
    workspace,
    brightness,
    volume,
    profile,
    keyboard,
  })
}

fn worn_as(name: &str) -> Result<String, Never> {
  Ok(name.to_lowercase())
}

fn keyboard(stage: &mut Device, show: Show) -> Result<Outcome, Never> {
  let Ok(()) = stage.press("x");

  stage.until::<Never>(
    |seen| {
      let Ok(up) = seen.keyboard();

      Ok(match (show, up) {
        (Show::Up, Ready::Yes) | (Show::Away, Ready::NotYet) => Ready::Yes,
        (Show::Up, Ready::NotYet) | (Show::Away, Ready::Yes) => Ready::NotYet,
      })
    },
    PATIENCE,
  )
}

fn set_level<'watch>(
  stage: &mut Device<'watch>,
  reading: fn(&mut Device<'watch>) -> Result<Level, Never>,
  to: i64,
) -> Result<Outcome, Never> {
  stage.until::<Never>(
    |seen| {
      let Ok(now) = reading(seen);

      Ok(match Equality::from(now == Level::At(to)) {
        Equality::Equal => Ready::Yes,
        Equality::Unequal => Ready::NotYet,
      })
    },
    PATIENCE,
  )
}

fn restore(stage: &mut Device, putting: &Restore) -> Result<Outcome, Never> {
  match putting {
    Restore::Close(which) => stage.close_window(which),
    Restore::Keyboard(show) => keyboard(stage, *show),
    Restore::Brightness(level) => brightness_restore(stage, *level),
    Restore::Volume(level) => volume_restore(stage, *level),
    Restore::Profile(name) => profile_restore(stage, name),
    Restore::Workspace(name) => stage.go_to(name),
  }
}

fn brightness_restore(stage: &mut Device, level: i64) -> Result<Outcome, Never> {
  let Ok(()) = stage.brightness_to(level);

  set_level(stage, Device::brightness, level)
}

fn volume_restore(stage: &mut Device, level: i64) -> Result<Outcome, Never> {
  let Ok(()) = stage.volume_to(level);

  set_level(stage, Device::volume, level)
}

fn profile_restore(stage: &mut Device, name: &str) -> Result<Outcome, Never> {
  let Ok(word) = worn_as(name);
  let Ok(()) = stage.load_profile(&word);
  let wanted = name.to_string();

  stage.until::<Never>(|seen| profile_ready(seen, &wanted), PATIENCE)
}

fn profile_ready(seen: &mut Device, wanted: &str) -> Result<Ready, Never> {
  let Ok(now) = seen.profile();

  Ok(match Equality::from(now == wanted) {
    Equality::Equal => Ready::Yes,
    Equality::Unequal => Ready::NotYet,
  })
}

const SILENT: i64 = 0;

pub fn silence(stage: &mut Device) -> Result<Outcome, Never> {
  let Ok(()) = stage.volume_to(SILENT);

  set_level(stage, Device::volume, SILENT)
}

pub fn back(stage: &mut Device, was: &Found) -> Result<Provided, Never> {
  let Ok(opened) = stage.opened();
  let Ok(now) = observe(stage);
  let Ok(wanted) = restores_needed(was, &now, &opened);
  let mut handed = Provided {
    back: Vec::new(),
    stuck: Vec::new(),
  };

  for putting in wanted {
    let Ok(went) = restore(stage, &putting);

    match went {
      Outcome::Happened => handed.back.push(putting),
      Outcome::RanOut => handed.stuck.push(putting),
    }
  }

  Ok(handed)
}

#[cfg(test)]
mod tests {
  use super::*;

  fn sample_found() -> Result<Found, Never> {
    Ok(Found {
      workspace: "3".to_string(),
      brightness: Level::At(24000),
      volume: Level::At(40),
      profile: "Router".to_string(),
      keyboard: Ready::NotYet,
    })
  }

  #[test]
  fn a_run_that_changed_nothing_puts_nothing_back() {
    let Ok(found) = sample_found();

    assert_eq!(restores_needed(&found, &found, &[]), Ok(Vec::new()));
  }

  #[test]
  fn what_the_run_moved_is_moved_back_to_what_it_was() {
    let Ok(found) = sample_found();

    let now = Found {
      workspace: "5".to_string(),
      brightness: Level::At(30000),
      volume: Level::At(55),
      profile: "Gamepad".to_string(),
      keyboard: Ready::Yes,
    };

    assert_eq!(
      restores_needed(&found, &now, &[]),
      Ok(vec![
        Restore::Keyboard(Show::Away),
        Restore::Brightness(24000),
        Restore::Volume(40),
        Restore::Profile("Router".to_string()),
        Restore::Workspace("3".to_string()),
      ])
    );
  }

  #[test]
  fn a_level_the_machine_would_not_say_is_left_alone() {
    let Ok(found) = sample_found();

    let unsaid = Found {
      brightness: Level::Unsaid,
      ..found.clone()
    };
    let moved = Found {
      brightness: Level::At(30000),
      ..found.clone()
    };

    assert_eq!(restores_needed(&unsaid, &moved, &[]), Ok(Vec::new()));
    assert_eq!(restores_needed(&moved, &unsaid, &[]), Ok(Vec::new()));
  }

  #[test]
  fn a_name_the_machine_would_not_say_is_left_alone() {
    let Ok(found) = sample_found();

    let unsaid = Found {
      workspace: String::new(),
      profile: String::new(),
      ..found.clone()
    };
    let moved = Found {
      workspace: "5".to_string(),
      profile: "Gamepad".to_string(),
      ..found.clone()
    };

    assert_eq!(restores_needed(&unsaid, &moved, &[]), Ok(Vec::new()));
    assert_eq!(restores_needed(&moved, &unsaid, &[]), Ok(Vec::new()));
  }

  #[test]
  fn every_window_the_run_opened_is_closed_before_anything_else() {
    let Ok(found) = sample_found();

    let now = Found {
      workspace: "5".to_string(),
      ..found.clone()
    };
    let opened = ["0xa1".to_string(), "0xb2".to_string()];

    assert_eq!(
      restores_needed(&found, &now, &opened),
      Ok(vec![
        Restore::Close("0xa1".to_string()),
        Restore::Close("0xb2".to_string()),
        Restore::Workspace("3".to_string()),
      ])
    );
  }

  #[test]
  fn a_keyboard_that_was_up_before_the_run_is_put_back_up() {
    let Ok(found) = sample_found();

    let was_up = Found {
      keyboard: Ready::Yes,
      ..found.clone()
    };

    assert_eq!(
      restores_needed(&was_up, &found, &[]),
      Ok(vec![Restore::Keyboard(Show::Up)])
    );
  }

  #[test]
  fn the_profile_is_put_back_by_the_word_that_loads_it() {
    let Ok(router) = worn_as("Router");
    let Ok(game) = worn_as("Game");

    assert_eq!(router, "router");
    assert_eq!(game, "game");
  }

  #[test]
  fn what_was_handed_back_is_said_and_so_is_what_would_not_go() {
    let handed = Provided {
      back: vec![
        Restore::Brightness(24000),
        Restore::Workspace("3".to_string()),
      ],
      stuck: Vec::new(),
    };

    assert_eq!(
      summarize(&handed),
      Ok("handed back: the brightness (24000), the workspace (3)".to_string())
    );

    let stuck = Provided {
      back: Vec::new(),
      stuck: vec![Restore::Close("0xa1".to_string())],
    };

    assert_eq!(
      summarize(&stuck),
      Ok("could not put back: the window it opened at 0xa1".to_string())
    );

    let nothing = Provided {
      back: Vec::new(),
      stuck: Vec::new(),
    };

    assert_eq!(
      summarize(&nothing),
      Ok("the device is as it was found".to_string())
    );
  }
}
