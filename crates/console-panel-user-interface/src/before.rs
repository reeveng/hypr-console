//! What the machine said last time it was asked.
//!
//! `Page::meanwhile` is the tab as it can be drawn before the machine has
//! answered anything, and it works because most of a tab is known in advance:
//! the three power profiles are the same three whatever powerprofilesctl says,
//! and all the answer decides is which of them is marked.
//!
//! Some tabs are not like that. Sound is whatever is plugged in and whatever is
//! playing, Wi-Fi is whatever is in the air, Bluetooth is whatever has ever
//! been paired. There is nothing to draw in advance, so those tabs went up
//! empty and filled in, which is the whole card changing height a moment after
//! it appeared -- and it appeared under a thumb already moving down it.
//!
//! They are not unknowable, though. They were known last time, and last time is
//! a far better guess than nothing: the speakers are the speakers, and the
//! networks in this room are the networks that were in this room. So what a
//! command says is written down as it answers, and the tab's `meanwhile` builds
//! its rows out of what was written down.
//!
//! The same builder fed an older answer, never a second opinion about what the
//! tab looks like. A hand-written `meanwhile` is a second list someone has to
//! remember to change when the first one changes; this one cannot drift,
//! because there is only one list and the two readings go into it.
//!
//! Under the cache and not beside the [`notes`](crate::notes), deliberately.
//! A note is something the desktop remembers about itself and could not work
//! out again -- which tab it was left on, how much room it was granted. This is
//! the machine's own answer to a question anyone can ask again, so it belongs
//! where a thing that can be rebuilt belongs. Someone who clears the cache
//! gets a panel that opens the way it did before there was one, which is the
//! only thing any of this is allowed to cost.
//!
//! An answer that never came from a program is kept here too, as the bytes it
//! arrived in. Bluetooth asks bluez over the bus, and what it keeps is bluez's
//! reply as it came off the wire, which the tab reads back with the reading it
//! gave the live one -- the rule above, held for an answer that was never text.

use console_core_time::Duration;
use std::{io, path::PathBuf};

use console_operating_system_atomic_writes::{Effect, filesystem};
use console_device_external_programs::Program;
use console_core_never::Never;
use console_device_locations::Base;
use console_operating_system::program_runtime::commands::Linux;
use console_program_contract::{Command, ExitStatus};
use console_program_runtime::commands::{self, Platform, Streams};

use crate::notes::{LocalNotes, PanelStorage};

pub const QUERY_TIMEOUT: Duration = Duration::from_secs(3);

pub trait ObservationServices {
  type Storage: PanelStorage;
  type Commands: Platform;

  fn storage(&mut self) -> &mut Self::Storage;

  fn commands(&mut self) -> &mut Self::Commands;

  fn owner(&mut self) -> Result<String, Never>;
}

pub struct LocalObservations {
  storage: LocalNotes,
  commands: Linux,
}

impl LocalObservations {
  pub fn new() -> Result<Self, Never> {
    let Ok(storage) = LocalNotes::new();
    let Ok(commands) = Linux::for_queries(QUERY_TIMEOUT);
    Ok(Self { storage, commands })
  }

  pub fn run<Value, Error>(effect: impl Effect<Value, Error, Self>) -> Result<Value, Error> {
    effect.provide_with(Self::acquire()).run(&mut ())
  }

  #[must_use = "acquire the local provider when the program runs"]
  pub fn acquire<Error>() -> impl Effect<Self, Error, ()> {
    |_: &mut ()| {
      let Ok(observations) = Self::new();

      Ok(observations)
    }
  }
}

impl ObservationServices for LocalObservations {
  type Storage = LocalNotes;
  type Commands = Linux;

  fn storage(&mut self) -> &mut Self::Storage {
    &mut self.storage
  }

  fn commands(&mut self) -> &mut Self::Commands {
    &mut self.commands
  }

  fn owner(&mut self) -> Result<String, Never> {
    crate::whose::argv0()
  }
}

fn beside(
  note: &str,
  observations: &mut impl ObservationServices,
) -> Result<Option<PathBuf>, Never> {
  let Ok(ours) = Base::Cache.ours().run(observations.storage().places());
  let Ok(whose) = observations.owner();
  let Ok(filed) = filed(note);

  let name = format!("{whose}.{filed}");
  let Ok(file) = crate::notes::NoteFile::new(&name);

  Ok(
    ours
      .zip(file)
      .map(|(base, leaf)| base.join("asked").join(leaf)),
  )
}

fn filed(note: &str) -> Result<String, Never> {
  let filed: String = note
    .chars()
    .map(|letter| match letter {
      'a'..='z' | 'A'..='Z' | '0'..='9' => letter.to_ascii_lowercase(),
      _ => '-',
    })
    .collect();

  Ok(match filed.len() {
    0 => "asked".to_string(),
    1.. => filed,
  })
}

#[must_use = "this effect does nothing until it is run"]
pub fn kept<Dependency: ObservationServices>(
  note: &str,
) -> impl Effect<Vec<u8>, Never, Dependency> {
  move |observations: &mut Dependency| read_note(note, observations)
}

fn read_note(note: &str, observations: &mut impl ObservationServices) -> Result<Vec<u8>, Never> {
  let Ok(beside) = beside(note, observations);

  let path = match beside {
    Some(path) => path,
    None => return Ok(Vec::new()),
  };

  read_saved(&path, observations.storage().files())
}

fn read_saved(
  path: &std::path::Path,
  files: &mut impl filesystem::FileSystem,
) -> Result<Vec<u8>, Never> {
  let said = match filesystem::read(path).run(files) {
    Ok(said) => said,
    Err(_unreadable) => return Ok(Vec::new()),
  };

  Ok(said)
}

#[must_use = "this effect does nothing until it is run"]
pub fn last<Dependency: ObservationServices>(
  note: &str,
) -> impl Effect<String, Never, Dependency> {
  move |observations: &mut Dependency| {
    let Ok(kept) = kept(note).run(observations);

    Ok(match String::from_utf8(kept) {
      Ok(said) => said,
      Err(_not_text) => String::new(),
    })
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn query<Dependency: ObservationServices>(
  program: Program,
  rest: &[&str],
) -> impl Effect<String, io::Error, Dependency>
where
  Dependency::Commands: Platform<Error = io::Error>,
{
  move |observations: &mut Dependency| {
    let Ok(command) = Command::external(program, rest);
    let answer = commands::run(&command, Streams::COLLECT).run(observations.commands())?;

    match answer.status {
      ExitStatus::Success => Ok(answer.output.trim().to_owned()),
      ExitStatus::Failure(_) | ExitStatus::Interrupt => Err(io::Error::other(format!(
        "{program:?} failed ({:?})",
        answer.status
      ))),
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn run_and_note<'note, Dependency: ObservationServices>(
  note: &'note str,
  program: Program,
  rest: &'note [&'note str],
) -> impl Effect<String, Never, Dependency> + 'note
where
  Dependency::Commands: Platform<Error = io::Error>,
{
  move |observations: &mut Dependency| match query(program, rest).run(observations) {
    Ok(said) => {
      let Ok(()) = keep(note, said.as_bytes()).run(observations);
      Ok(said)
    }
    Err(_unavailable) => last(note).run(observations),
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn keep<'note, Dependency: ObservationServices>(
  note: &'note str,
  said: &'note [u8],
) -> impl Effect<(), Never, Dependency> + 'note {
  move |observations: &mut Dependency| write_note(note, said, observations)
}

fn write_note(
  note: &str,
  said: &[u8],
  observations: &mut impl ObservationServices,
) -> Result<(), Never> {
  let Ok(beside) = beside(note, observations);

  let path = match beside {
    Some(path) => path,
    None => return Ok(()),
  };

  let files = observations.storage().files();

  let Ok(previous) = read_saved(&path, files);

  match previous.as_slice().cmp(said) {
    std::cmp::Ordering::Equal => Ok(()),
    std::cmp::Ordering::Less | std::cmp::Ordering::Greater => save_note(&path, said, files),
  }
}

fn save_note(
  path: &std::path::Path,
  said: &[u8],
  files: &mut impl console_operating_system_atomic_writes::Writer,
) -> Result<(), Never> {
  match console_operating_system_atomic_writes::whole_with_folders(path, said).run(files) {
    Ok(()) => {}
    Err(fault) => console_core_logging::warn!(
      "console: {}: keeping what a tab last said: {fault}",
      path.display()
    ),
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_stalled_query_times_out_and_the_next_empty_answer_is_successful() -> io::Result<()> {
    let Ok(mut observations) = LocalObservations::new();
    let Ok(short) = Linux::for_queries(Duration::from_millis(100));
    observations.commands = short;
    let stalled = query(Program::Sleep, &["2"]).run(&mut observations);
    assert!(matches!(stalled, Err(fault) if fault.kind() == io::ErrorKind::TimedOut));

    let empty = query(Program::Cat, &[]).run(&mut observations)?;
    assert_eq!(empty, "");

    Ok(())
  }

  #[test]
  fn a_question_is_filed_under_a_name_any_filesystem_would_take() {
    assert_eq!(filed("sinks"), Ok("sinks".to_string()));
    assert_eq!(
      filed("bluetooth AA:BB:CC:DD:EE:FF"),
      Ok("bluetooth-aa-bb-cc-dd-ee-ff".to_string())
    );
    assert_eq!(
      filed("opens audio/x-opus+ogg"),
      Ok("opens-audio-x-opus-ogg".to_string())
    );
  }

  #[test]
  fn a_question_with_no_name_is_still_a_file() {
    assert_eq!(filed(""), Ok("asked".to_string()));
    assert_eq!(filed("///"), Ok("---".to_string()));
  }

  #[test]
  fn a_question_no_one_has_asked_says_nothing() {
    assert_eq!(
      LocalObservations::run(last("a question nothing on this machine has ever asked")),
      Ok(String::new())
    );
  }
}
