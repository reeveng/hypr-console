//! Portable shortcuts name built-in actions only. The destination supplies
//! defaults and any private workspace bindings when it checks an import.
//! Check the final table so an explicit disable or a swap can free a chord.
//! Existing ties between untouched jobs are local policy.

use crate::actions::{self, ButtonPress, Table, Task};
use crate::effect::Effect;
use console_core_never::Never;
use console_core_schema::{Codec, Equivalence, Schema};
use console_input_bindings::{
  Binding, Played, Shortcut, Tasks, Unbound,
  moved::{JOBS, TaskAssignments},
};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io;

pub use console_input_bindings::path_in;

pub type Assignments = BTreeMap<String, Vec<String>>;
pub struct DesktopShortcuts;

fn invalid(error: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> io::Error {
  io::Error::new(io::ErrorKind::InvalidData, error)
}

impl Schema for DesktopShortcuts {
  type Value = Tasks;
  type Encoded = Assignments;
  type Requirements = ();
  type Description = &'static [Task];
  type Error = io::Error;

  fn describe(&self) -> Result<Self::Description, Never> {
    Ok(&actions::JOBS)
  }

  fn read(&self, entries: &Assignments, context: &mut ()) -> io::Result<Tasks> {
    TaskAssignments.read(entries, context).map_err(invalid)
  }

  fn check(&self, tasks: &Tasks) -> io::Result<()> {
    TaskAssignments.check(tasks).map_err(invalid)?;
    let _claimed = claims(tasks)?;
    Ok(())
  }

  fn write(&self, tasks: &Tasks, context: &mut ()) -> io::Result<Assignments> {
    TaskAssignments.write(tasks, context).map_err(invalid)
  }

  fn equivalence_of_valid(&self, left: &Tasks, right: &Tasks) -> Result<Equivalence, Never> {
    TaskAssignments.equivalence_of_valid(left, right)
  }
}

impl DesktopShortcuts {
  pub fn capture(&self, local: &str) -> io::Result<Assignments> {
    let mut tasks = Tasks::read(local).map_err(invalid)?;
    tasks
      .moved
      .retain(|slug, _| matches!(actions::job(slug), Ok(Some(_))));
    self.encode(&tasks)
  }

  pub fn merge(&self, local: &str, assignments: &Assignments) -> io::Result<String> {
    let incoming = self.decode(assignments)?;
    let (text, merged) = JOBS
      .merge(local, &incoming)
      .map_err(Unbound::from)
      .map_err(invalid)?;
    let Ok(table) = Table::of(&merged);
    let Ok(every) = table.every();
    let claimed = claims(&incoming)?;

    for (job, bindings) in every {
      match incoming.moved.get(job.slug.as_ref()) {
        Some(_) => {}
        None => check_local(&claimed, &job.slug, bindings)?,
      }
    }

    Ok(text)
  }
}

#[derive(PartialEq, Eq, Hash)]
enum Press<'a> {
  Keyboard(u16, u64),
  Pad(&'a str, BTreeSet<&'a str>),
}

type Claims<'a> = HashMap<Press<'a>, &'static str>;

fn claims(tasks: &Tasks) -> io::Result<Claims<'_>> {
  let mut claimed = HashMap::new();

  for (name, bindings) in &tasks.moved {
    let Ok(found) = actions::job(name);
    let job = found.ok_or_else(|| invalid("unknown desktop action"))?;
    claim(&mut claimed, job, bindings)?;
  }

  Ok(claimed)
}

fn claim<'a>(claimed: &mut Claims<'a>, job: &Task, bindings: &'a [Binding]) -> io::Result<()> {
  for binding in bindings {
    match (binding.played(), bindings) {
      (Ok(Played::ByNothing), [_]) => return Ok(()),
      (Ok(Played::ByNothing), _) => return Err(invalid("a disabled shortcut must stand alone")),
      (Ok(Played::ByAPress), _) => {}
    }

    let press = physical(binding)?;
    check_input(job, &press)?;
    let previous = claimed.insert(press, job.slug);
    check_conflict(binding, job.slug, previous)?;
  }

  Ok(())
}

fn check_input(job: &Task, press: &Press<'_>) -> io::Result<()> {
  match press {
    Press::Pad(..) => return Ok(()),
    Press::Keyboard(..) => {}
  }

  let Ok(effect) = job.action.does(ButtonPress::Down);

  match effect {
    Some(Effect::Run(_) | Effect::Dispatch(_)) => Ok(()),
    Some(Effect::Frame(_) | Effect::Tell(_) | Effect::Input(_)) | None => Err(invalid(format!(
      "{} cannot be bound to a keyboard",
      job.slug
    ))),
  }
}

fn check_local(claimed: &Claims<'_>, name: &str, bindings: &[Binding]) -> io::Result<()> {
  for binding in bindings {
    let press = physical(binding)?;
    check_conflict(binding, name, claimed.get(&press).copied())?;
  }

  Ok(())
}

fn check_conflict(binding: &Binding, job: &str, owner: Option<&str>) -> io::Result<()> {
  match owner {
    Some(other) => Err(invalid(format!(
      "shortcut {binding} is assigned to both {job} and {other}"
    ))),
    None => Ok(()),
  }
}

fn physical(binding: &Binding) -> io::Result<Press<'_>> {
  let mut held = BTreeSet::new();

  for word in &binding.held {
    match (held.insert(word.as_str()), word == &binding.pressed) {
      (true, false) => {}
      _ => return Err(invalid("a shortcut repeats a button or modifier")),
    }
  }

  let keyboard = Shortcut.keyboard(binding).map_err(invalid)?;

  match keyboard {
    Some(chord) => Ok(Press::Keyboard(chord.code.0, chord.held)),
    None => Ok(Press::Pad(&binding.pressed, held)),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn local_jobs_stay_local_and_an_empty_job_disables_its_defaults() -> io::Result<()> {
    let source = "[jobs]\nmenu=''\n'app.one.menu'='x'\nspecial-workspace-local='b'";
    let entries = DesktopShortcuts.capture(source)?;
    assert_eq!(
      entries,
      BTreeMap::from([("menu".to_owned(), vec![String::new()])])
    );
    let local = "[jobs]\nsettings = 'y'\n'app.other.job' = 'x'\n[local]\nvalue = 1";
    let merged = DesktopShortcuts.merge(local, &entries)?;
    assert!(merged.ends_with("settings = 'y'\n'app.other.job' = 'x'\n[local]\nvalue = 1"));
    assert_eq!(DesktopShortcuts.merge(&merged, &entries)?, merged);
    Ok(())
  }

  #[test]
  fn check_the_effective_destination_before_committing() -> io::Result<()> {
    for chord in ["keyboard: super + i", "legion-right"] {
      let incoming = DesktopShortcuts.capture(&format!("[jobs]\nmenu='{chord}'"))?;
      assert!(DesktopShortcuts.merge("", &incoming).is_err());
      let mut swap = incoming;
      swap.insert("settings".into(), vec!["keyboard: super + space".into()]);
      DesktopShortcuts.merge("", &swap)?;
    }
    for (a, b) in [
      ("keyboard: shift + ctrl + i", "keyboard: ctrl + shift + i"),
      ("r2 + l2 + a", "l2 + r2 + a"),
    ] {
      let incoming = DesktopShortcuts.capture(&format!("[jobs]\nmenu='{a}'"))?;
      let local = format!("[jobs]\nspecial-workspace-local='{b}'");
      assert!(DesktopShortcuts.merge(&local, &incoming).is_err());
      let mut duplicate = incoming;
      duplicate.insert("settings".into(), vec![b.into()]);
      assert!(DesktopShortcuts.decode(&duplicate).is_err());
    }
    for (action, chord) in [
      ("run-command", "x"),
      ("menu", "nose"),
      ("home-up", "keyboard: i"),
    ] {
      let entries = BTreeMap::from([(action.into(), vec![chord.into()])]);
      assert!(DesktopShortcuts.decode(&entries).is_err());
    }
    Ok(())
  }
}
