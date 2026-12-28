//! Choosing a wallpaper, listing what is available, and following the sky.
//!
//! `--now` still applies whatever is already chosen. These words are how that
//! choice is made.

use std::io;

use console_core_arguments::{Operands, Subcommand, ValidationError};
use console_core_internal_programs::{InternalProgram, LocalInternalPrograms};
use console_core_never::Never;
use console_core_words::Words;

use crate::choose::{Selection, Wanted};
use crate::keeping::NOW;
use crate::place::{self, LocalWallpaperFiles};
use crate::scene;

pub const COMMAND: console_core_arguments::Command = console_core_arguments::Command {
  name: "console-wallpaper",
  about: "the picture or scene behind the desktop",
  flags: &[],
  operands: Operands::Any("NAME"),
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
pub enum Asked {
  #[words(word = "list", about = "the pictures and scenes this machine has")]
  List,
  #[words(word = "choose", about = "keep NAME as the picture")]
  Choose,
  #[words(word = "scene", about = "keep NAME as the live scene")]
  Scene,
  #[words(word = "follow", about = "follow the sky")]
  Follow,
}

impl Subcommand for Asked {
  fn variants() -> Result<impl Iterator<Item = Self>, Never> {
    Ok(Asked::VARIANTS.iter().copied())
  }

  fn spelling(self) -> Result<&'static str, Never> {
    self.word()
  }

  fn about(self) -> Result<&'static str, Never> {
    Asked::about(self)
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
  List,
  Choose(String),
  Scene(String),
  Follow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Spoken {
  Yes,
  No,
}

impl From<bool> for Spoken {
  fn from(recognized: bool) -> Self {
    match recognized {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

pub fn spoken(word: &str) -> Result<Spoken, Never> {
  let Ok(found) = Asked::from_word(word);

  Ok(Spoken::from(found.is_some()))
}

pub fn request(words: &[String]) -> Result<Request, ValidationError> {
  console_core_arguments::parse_request(&COMMAND, words, REQUESTS)
}

const REQUESTS: &[console_core_arguments::RequestParser<Asked, Request>] = &[
  (Asked::List, |line| line.exactly([]).map(|[]| Request::List)),
  (Asked::Choose, |line| {
    line
      .exactly(["NAME"])
      .map(|[name]| Request::Choose(name.clone()))
  }),
  (Asked::Scene, |line| {
    line
      .exactly(["NAME"])
      .map(|[name]| Request::Scene(name.clone()))
  }),
  (Asked::Follow, |line| {
    line.exactly([]).map(|[]| Request::Follow)
  }),
];

#[test]
fn each_command_has_one_parser() {
  assert_eq!(REQUESTS.len(), Asked::VARIANTS.len());

  for asked in Asked::VARIANTS.iter() {
    assert!(
      REQUESTS
        .iter()
        .any(|(candidate, _parse)| candidate == asked)
    );
  }
}

pub fn carry(request: &Request) -> io::Result<Vec<String>> {
  match request {
    Request::List => list(),
    Request::Choose(name) => choose_picture(name),
    Request::Scene(name) => choose_scene(name),
    Request::Follow => follow(),
  }
}

#[derive(Clone, Copy)]
enum Listed {
  Yes,
  No,
}

impl From<bool> for Listed {
  fn from(found: bool) -> Self {
    match found {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Clone, Copy)]
enum Place {
  Current,
  Scene,
}

impl From<bool> for Place {
  fn from(current: bool) -> Self {
    match current {
      true => Self::Current,
      false => Self::Scene,
    }
  }
}

impl Place {
  fn word(self) -> Result<&'static str, Never> {
    Ok(match self {
      Self::Current => "current",
      Self::Scene => "scene",
    })
  }
}

fn list() -> io::Result<Vec<String>> {
  let Ok(pictures) = LocalWallpaperFiles::run(place::every());
  let Ok(scenes) = LocalWallpaperFiles::run(scene::every());
  let Ok(wanted) = LocalWallpaperFiles::run(Wanted::load());
  let mut lines = Vec::new();
  let Ok(()) = picture_lines(&pictures, &wanted, &mut lines);
  let Ok(()) = scene_lines(&scenes, &wanted, &mut lines);
  let Ok(()) = follow_line(&wanted, &mut lines);

  Ok(lines)
}

fn picture_mark(wanted: &Wanted, name: &str) -> Result<&'static str, Never> {
  Ok(match (&wanted.selection, wanted.picture == name) {
    (Selection::Still, true) => "current",
    (Selection::Following | Selection::Still | Selection::Live(_), _) => "picture",
  })
}

fn picture_lines(
  pictures: &[String],
  wanted: &Wanted,
  lines: &mut Vec<String>,
) -> Result<(), Never> {
  for name in pictures {
    let Ok(mark) = picture_mark(wanted, name);

    lines.push(format!("{name}\t{mark}"));
  }

  Ok(())
}

fn scene_mark(selection: &Selection, name: &str) -> Result<&'static str, Never> {
  Ok(match selection {
    Selection::Live(current) => {
      let Ok(mark) = Place::from(current == name).word();

      mark
    }
    Selection::Following | Selection::Still => "scene",
  })
}

fn scene_lines(scenes: &[String], wanted: &Wanted, lines: &mut Vec<String>) -> Result<(), Never> {
  for name in scenes {
    let Ok(mark) = scene_mark(&wanted.selection, name);

    lines.push(format!("{name}\t{mark}"));
  }

  Ok(())
}

fn follow_line(wanted: &Wanted, lines: &mut Vec<String>) -> Result<(), Never> {
  match wanted.selection {
    Selection::Following => lines.push("follow\tcurrent".to_string()),
    Selection::Still | Selection::Live(_) => lines.push("follow".to_string()),
  }

  Ok(())
}

fn choose_picture(name: &str) -> io::Result<Vec<String>> {
  let Ok(pictures) = LocalWallpaperFiles::run(place::every());

  match Listed::from(pictures.iter().any(|picture| picture == name)) {
    Listed::Yes => {}
    Listed::No => return Err(io::Error::other(format!("no picture called {name}"))),
  }

  save(Wanted {
    selection: Selection::Still,
    picture: name.to_string(),
  })?;

  Ok(vec![name.to_string()])
}

fn choose_scene(name: &str) -> io::Result<Vec<String>> {
  let Ok(scenes) = LocalWallpaperFiles::run(scene::every());

  match Listed::from(scenes.iter().any(|scene| scene == name)) {
    Listed::Yes => {}
    Listed::No => return Err(io::Error::other(format!("no scene called {name}"))),
  }

  let Ok(wanted) = LocalWallpaperFiles::run(Wanted::load());
  save(Wanted {
    selection: Selection::Live(name.to_string()),
    picture: wanted.picture,
  })?;

  Ok(vec![name.to_string()])
}

fn follow() -> io::Result<Vec<String>> {
  let Ok(wanted) = LocalWallpaperFiles::run(Wanted::load());
  save(Wanted {
    selection: Selection::Following,
    picture: wanted.picture,
  })?;

  Ok(vec!["follow".to_string()])
}

fn save(wanted: Wanted) -> io::Result<()> {
  LocalWallpaperFiles::run(wanted.save()).map_err(io::Error::other)?;
  apply()
}

fn apply() -> io::Result<()> {
  let Ok(mut command) = LocalInternalPrograms::run(InternalProgram::Wallpaper.command());
  command.arg(NOW.spelling);
  let status = console_core_atomic_writes::Effect::run(
    console_program_lifetime::wait_for_exit(),
    &mut command,
  )?;

  match status.code() {
    Some(0) => Ok(()),
    Some(_) | None => Err(io::Error::other(format!(
      "console-wallpaper --now said {status}"
    ))),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn choose_takes_a_name_and_follow_takes_none() -> Result<(), ValidationError> {
    let listed = request(&["list".to_string()])?;
    let chosen = request(&["choose".to_string(), "dusk".to_string()])?;
    let followed = request(&["follow".to_string()])?;

    assert_eq!(listed, Request::List);
    assert_eq!(chosen, Request::Choose("dusk".to_string()));
    assert_eq!(followed, Request::Follow);
    assert_eq!(spoken("list"), Ok(Spoken::Yes));
    assert_eq!(spoken("--now"), Ok(Spoken::No));

    Ok(())
  }
}
