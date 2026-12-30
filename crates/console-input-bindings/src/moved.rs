//! The file in someone's home, holding only what they moved.
//!
//! A job that is not in here is a job where this desktop put it, so a machine
//! no one has touched has an empty file and the whole of its answer in
//! `console_input_controller::means`. It is not in the manifest and never
//! travels in this repository: it is the one file that is true of one person's
//! machine and wrong for every other.
//!
//! A job's answer is the whole of its answer, across every input. `menu =
//! ["keyboard: super + m"]` is the menu reached from a keyboard and from
//! nothing on the pad, and `menu = ""` is the menu with nothing on it
//! anywhere. That is why the list is not merged with the defaults a job at a
//! time: a person who took a job off the pad meant to.
//!
//! A job is on as many buttons and keys as someone gave it, so a press given to
//! it is added beside the ones it has rather than put in their place. It used
//! to replace whatever the job had on the same input, which made a second
//! button impossible to give and made the setup screen a place where every
//! answer undid the last. Taking one away is its own act, and a button is still
//! only ever one job's: given to a second, it leaves the first.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use console_core_never::Never;
use console_core_schema::{At, Codec, Equivalence, Identity, List, Map, Schema, Text};

use crate::Unbound;
use crate::bound::{Binding, Played, Shortcut};

pub const NAMED: &str = "buttons.toml";

pub fn path_in(home: &Path) -> Result<PathBuf, Never> {
  let Ok(ours) = console_core_places::Base::Configuration.application_under(home);

  Ok(ours.join(NAMED))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rebound {
  Some,
  None,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Moved {
  Already,
  Onto,
  TookFrom(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tasks {
  pub moved: BTreeMap<String, Vec<Binding>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Written {
  #[serde(default)]
  jobs: BTreeMap<String, OneOrMany>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum OneOrMany {
  One(String),
  Any(Vec<String>),
}

impl Written {
  fn entries(self) -> Result<BTreeMap<String, Vec<String>>, Never> {
    Ok(
      self
        .jobs
        .into_iter()
        .map(|(job, entry)| {
          let chords = match entry {
            OneOrMany::One(chord) => vec![chord],
            OneOrMany::Any(chords) => chords,
          };
          (job, chords)
        })
        .collect(),
    )
  }
}

impl From<At<String, At<u64, Unbound>>> for Unbound {
  fn from(fault: At<String, At<u64, Unbound>>) -> Self {
    Self::UnderAJob(fault.at, Box::new(fault.error.error))
  }
}

#[doc = "The jobs table accepts a single chord or a list per job. Missing jobs inherit defaults."]
pub struct Shortcuts;

impl Schema for Shortcuts {
  type Value = Tasks;
  type Encoded = str;
  type Description = Map<List<Shortcut>>;
  type Error = Unbound;
  type Requirements = ();

  fn describe(&self) -> Result<Self::Description, Never> {
    Ok(Map(List(Shortcut)))
  }

  fn check(&self, tasks: &Tasks) -> Result<(), Unbound> {
    let Ok(bindings) = self.describe();
    bindings.check(&tasks.moved).map_err(Unbound::from)
  }

  fn equivalence_of_valid(&self, left: &Tasks, right: &Tasks) -> Result<Equivalence, Never> {
    use std::cmp::Ordering;

    match left.moved.len().cmp(&right.moved.len()) {
      Ordering::Equal => {}
      Ordering::Less | Ordering::Greater => return Ok(Equivalence::Different),
    }

    let Ok(Map(List(chord))) = self.describe();

    for (job, assigned) in &left.moved {
      let other = match right.moved.get(job) {
        Some(other) => other,
        None => return Ok(Equivalence::Different),
      };

      match chord.equivalence_of_valid_sequence(assigned, other) {
        Ok(Equivalence::Equal) => {}
        Ok(Equivalence::Different) => return Ok(Equivalence::Different),
      }
    }

    Ok(Equivalence::Equal)
  }

  fn read(&self, said: &str, context: &mut ()) -> Result<Tasks, Unbound> {
    let written: Written = toml::from_str(said).map_err(Unbound::Untabled)?;
    let Ok(entries) = written.entries();
    let Ok(bindings) = self.describe();
    let moved = bindings.read(&entries, context).map_err(Unbound::from)?;
    Ok(Tasks { moved })
  }

  fn write(&self, tasks: &Tasks, context: &mut ()) -> Result<String, Unbound> {
    let Ok(bindings) = self.describe();
    let entries = bindings
      .write(&tasks.moved, context)
      .map_err(Unbound::from)?;
    let Ok(text) = document(entries);
    Ok(text)
  }
}

impl Tasks {
  pub fn read(said: &str) -> Result<Self, Unbound> {
    Shortcuts.decode(said)
  }

  pub fn none() -> Result<Self, Never> {
    Ok(Tasks::default())
  }

  pub fn rebound(&self) -> Result<Rebound, Never> {
    Ok(match self.moved.len() {
      0 => Rebound::None,
      1.. => Rebound::Some,
    })
  }

  pub fn bound(&self, job: &str) -> Result<Option<&[Binding]>, Never> {
    Ok(self.moved.get(job).map(Vec::as_slice))
  }

  pub fn add(
    &mut self,
    every: &BTreeMap<String, Vec<Binding>>,
    job: &str,
    onto: &Binding,
  ) -> Result<Moved, Never> {
    let Ok(already) = matching_binding(every.get(job).map_or(&[], Vec::as_slice), onto);
    let Ok(taken) = taken_from(every, job, onto);

    for lost in &taken {
      let Ok(standing) = without(every.get(lost), onto);

      self.moved.insert(lost.clone(), standing);
    }

    let Ok(ours) = ours_after(every.get(job), onto);
    self.moved.insert(job.to_string(), ours);

    moved_result(&taken, already)
  }

  pub fn remove(
    &mut self,
    every: &BTreeMap<String, Vec<Binding>>,
    job: &str,
    off: &Binding,
  ) -> Result<(), Never> {
    let Ok(standing) = without(every.get(job), off);

    self.moved.insert(job.to_string(), standing);

    Ok(())
  }

  pub fn serialize(&self) -> Result<String, Unbound> {
    Shortcuts.encode(self)
  }
}

fn document(entries: BTreeMap<String, Vec<String>>) -> Result<String, Never> {
  let mut said = String::from(
    "# What each thing this desktop does is bound to, on this machine.\n\
             #\n\
             # The left is the job. The right is the input, what is held, and the one\n\
             # thing pressed: `pad: l2 + dpad-up` is the d-pad pressed up with the left\n\
             # trigger held, and `keyboard: super + i` is I with Super held. An input\n\
             # no one names is the pad. An empty answer is a job with nothing on it at\n\
             # all, and a job listed here says the whole of where it is, on every input.\n\
             #\n\
             # Only what someone moved is here. Everything absent is where this desktop\n\
             # puts it, which is what `console-buttons` lists and what the setup screen\n\
             # shows. Written by the setup screen; the controller daemon reads it.\n\
             \n[jobs]\n",
  );

  for (job, each) in entries {
    let Ok(named) = toml_key(&job);

    match each.as_slice() {
      [one] => said.push_str(&format!("{named} = \"{one}\"\n")),
      _ => said.push_str(&format!(
        "{named} = [{}]\n",
        each
          .iter()
          .map(|one| format!("\"{one}\""))
          .collect::<Vec<_>>()
          .join(", ")
      )),
    }
  }

  Ok(said)
}

fn quote_char(character: char, quoted: &mut String) -> Result<(), Never> {
  match character {
    '"' => quoted.push_str("\\\""),
    '\\' => quoted.push_str("\\\\"),
    '\u{0000}'..='\u{001f}' | '\u{007f}' => {
      quoted.push_str(&format!("\\u{:04X}", u32::from(character)));
    }
    letter => quoted.push(letter),
  }

  Ok(())
}

struct NeedsQuotes;

const BARE_KEY: Text<NeedsQuotes> = Text(|key| match key.len() {
  0 => Err(NeedsQuotes),
  1.. => key.bytes().try_for_each(|byte| match byte {
    b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' => Ok(()),
    _ => Err(NeedsQuotes),
  }),
});

fn toml_key(key: &str) -> Result<String, Never> {
  match BARE_KEY.validate_str(key) {
    Ok(unquoted) => Ok(unquoted.to_owned()),
    Err(NeedsQuotes) => quoted_key(key),
  }
}

fn quoted_key(key: &str) -> Result<String, Never> {
  let mut quoted = String::from("\"");

  for character in key.chars() {
    let Ok(()) = quote_char(character, &mut quoted);
  }

  quoted.push('"');

  Ok(quoted)
}

fn matching_binding<'a>(
  bound: &'a [Binding],
  onto: &Binding,
) -> Result<Option<&'a Binding>, Never> {
  Ok(
    bound
      .iter()
      .find_map(|one| match Shortcut.equivalence_of_valid(onto, one) {
        Ok(Equivalence::Equal) => Some(one),
        Ok(Equivalence::Different) => None,
      }),
  )
}

fn taken_from(
  every: &BTreeMap<String, Vec<Binding>>,
  job: &str,
  onto: &Binding,
) -> Result<Vec<String>, Never> {
  let mut taken: Vec<String> = Vec::new();

  for (named, bound) in every {
    match Identity::<&str>::SCHEMA.equivalent(&named.as_str(), &job) {
      Ok(Equivalence::Equal) => continue,
      Ok(Equivalence::Different) => {}
    }

    let Ok(found) = matching_binding(bound, onto);
    taken.extend(found.map(|_| named.clone()));
  }

  Ok(taken)
}

fn other_bindings<'a>(
  bound: Option<&'a Vec<Binding>>,
  excluded: &'a Binding,
) -> Result<impl Iterator<Item = &'a Binding>, Never> {
  Ok(bound.into_iter().flatten().flat_map(move |one| {
    match Shortcut.equivalence_of_valid(excluded, one) {
      Ok(Equivalence::Equal) => None,
      Ok(Equivalence::Different) => Some(one),
    }
  }))
}

fn ours_after(existing: Option<&Vec<Binding>>, onto: &Binding) -> Result<Vec<Binding>, Never> {
  let Ok(others) = other_bindings(existing, onto);
  let mut ours = Vec::new();

  for one in others {
    match one.played() {
      Ok(Played::ByNothing) => {}
      Ok(Played::ByAPress) => ours.push(one.clone()),
    }
  }

  ours.push(onto.clone());
  ours.sort_by(|left, right| {
    let Ok(order) = Identity::<Binding>::SCHEMA.order_of_valid(left, right);
    order
  });

  Ok(ours)
}

fn moved_result(taken: &[String], already: Option<&Binding>) -> Result<Moved, Never> {
  Ok(match (taken.first(), already) {
    (Some(previous), _) => Moved::TookFrom(previous.clone()),
    (None, Some(_)) => Moved::Already,
    (None, None) => Moved::Onto,
  })
}

fn without(bound: Option<&Vec<Binding>>, off: &Binding) -> Result<Vec<Binding>, Never> {
  let Ok(others) = other_bindings(bound, off);
  let left: Vec<Binding> = others.cloned().collect();

  match left.len() {
    0 => {
      let nothing = Binding::unbound()?;

      Ok(vec![nothing])
    }
    1.. => Ok(left),
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::Input;
  use std::cmp::Ordering;
  use std::error::Error;

  #[test]
  fn shortcut_schema_keeps_unbound_jobs_and_rejects_malformed_typed_chords() -> Result<(), Unbound>
  {
    let saved = "[jobs]\n'foo.bar' = ''\nmenu = ['keyboard: super + i', 'x']";
    let mut jobs = Shortcuts.decode(saved)?;
    assert!(matches!(
      console_core_schema::laws::round_trip(&Shortcuts, &jobs),
      Ok(())
    ));
    assert!(matches!(
      console_core_schema::laws::idempotent(&Shortcuts, saved),
      Ok(())
    ));
    let Ok(invalid) = Binding::pad("not-a-button");
    jobs.moved.insert("invalid".to_owned(), vec![invalid]);
    assert!(matches!(jobs.serialize(), Err(Unbound::UnderAJob(job, _)) if job == "invalid"));
    Ok(())
  }

  #[test]
  fn inherited_empty_and_explicitly_unbound_jobs_stay_distinct() -> Result<(), Unbound> {
    let jobs = Tasks::read("[jobs]\nempty = []\n'un.bound' = ''\nlegacy = 'a'")?;
    let encoded = jobs.serialize()?;
    let saved = Shortcuts.decode(&encoded)?;
    assert_eq!(saved.bound("inherited"), Ok(None));
    assert_eq!(saved.bound("empty"), Ok(Some([].as_slice())));
    let Ok(unbound) = Binding::unbound();
    assert_eq!(saved.bound("un.bound"), Ok(Some([unbound].as_slice())));
    assert_eq!(jobs, saved);
    Ok(())
  }

  #[test]
  fn bare_job_keys_keep_only_the_allowed_ascii_spelling() {
    assert_eq!(toml_key("key-0_F"), Ok(String::from("key-0_F")));
    assert_eq!(toml_key(""), Ok(String::from("\"\"")));
    assert_eq!(toml_key("foo.bar"), Ok(String::from("\"foo.bar\"")));
  }

  #[test]
  fn the_table_uses_the_same_chord_equivalence_as_the_editor() -> Result<(), Unbound> {
    let saved = Shortcuts.decode("[jobs]\nmenu = 'keyboard: super + shift + i'")?;
    let reordered = Shortcuts.decode("[jobs]\nmenu = ['keyboard: shift + super + i']")?;
    let missing = Shortcuts.decode("[jobs]\nmenu = []")?;
    let different_job = Shortcuts.decode("[jobs]\nopen = 'keyboard: super + shift + i'")?;
    let same = Shortcuts.equivalent(&saved, &reordered)?;
    let removed = Shortcuts.equivalent(&saved, &missing)?;
    let moved = Shortcuts.equivalent(&saved, &different_job)?;
    assert_eq!(same, Equivalence::Equal);
    assert_eq!(removed, Equivalence::Different);
    assert_eq!(moved, Equivalence::Different);
    Ok(())
  }

  #[test]
  fn modifier_order_is_irrelevant_to_schema_comparison() -> Result<(), Unbound> {
    let left = Shortcut.decode("keyboard: shift + super + i")?;
    let right = Shortcut.decode("keyboard: super + shift + i")?;
    let other = Shortcut.decode("keyboard: shift + i")?;
    let reordered = Shortcut.equivalent(&left, &right)?;
    let missing_modifier = Shortcut.equivalent(&left, &other)?;
    let reordered_order = Shortcut.compare(&left, &right)?;
    let missing_order = Shortcut.compare(&left, &other)?;
    assert_eq!(reordered_order, Ordering::Equal);
    assert_ne!(missing_order, Ordering::Equal);
    assert_eq!(reordered, Equivalence::Equal);
    assert_eq!(missing_modifier, Equivalence::Different);
    assert!(matches!(
      Shortcut.decode("pad:"),
      Err(Unbound::NotOnThisMachine(_))
    ));
    Ok(())
  }

  #[test]
  fn pad_button_order_and_the_pressed_key_still_distinguish_chords() -> Result<(), Unbound> {
    let left = Shortcut.decode("pad: l2 + r2 + a")?;
    let right = Shortcut.decode("pad: r2 + l2 + a")?;
    let first = Shortcut.decode("keyboard: shift + i")?;
    let second = Shortcut.decode("keyboard: shift + m")?;

    for (one, other) in [(&left, &right), (&first, &second), (&left, &first)] {
      let relation = Shortcut.equivalent(one, other)?;
      let forward = Shortcut.compare(one, other)?;
      let backward = Shortcut.compare(other, one)?;
      assert_eq!(relation, Equivalence::Different);
      assert_ne!(forward, Ordering::Equal);
      assert_eq!(forward, backward.reverse());
    }

    Ok(())
  }

  #[test]
  fn editing_unchecked_chords_keeps_unknown_modifiers_distinct() {
    let Ok(first) = Binding::chord(Input::Keyboard, &["unknown"], "i");
    let Ok(second) = Binding::chord(Input::Keyboard, &["another"], "i");
    let every = BTreeMap::from([("menu".to_string(), vec![first.clone(), second.clone()])]);
    let mut jobs = Tasks::default();

    assert!(matches!(
      Shortcut.equivalent(&first, &first),
      Err(Unbound::AKey(_))
    ));
    assert!(matches!(
      Shortcut.compare(&first, &second),
      Err(Unbound::AKey(_))
    ));
    assert_eq!(jobs.add(&every, "menu", &first), Ok(Moved::Already));
    let Ok(()) = jobs.remove(&every, "menu", &first);
    assert_eq!(jobs.bound("menu"), Ok(Some([second].as_slice())));
  }

  #[test]
  fn the_file_holds_one_answer_or_several() -> Result<(), Box<dyn Error>> {
    let jobs = Tasks::read(
      "[jobs]\nscreenshot = \"l2 + right-paddle-bottom\"\nkeyboard = [\"x\", \"keyboard\"]\n",
    )?;
    let Ok(screenshot) = jobs.bound("screenshot");
    let Ok(keyboard) = jobs.bound("keyboard");

    assert_eq!(screenshot.map(<[Binding]>::len), Some(1));
    assert_eq!(keyboard.map(<[Binding]>::len), Some(2));
    assert_eq!(jobs.bound("menu"), Ok(None));
    Ok(())
  }

  #[test]
  fn a_job_can_be_on_one_input_and_another_at_once() -> Result<(), Box<dyn Error>> {
    let jobs = Tasks::read("[jobs]\nsettings = [\"legion-right\", \"keyboard: super + i\"]\n")?;
    let Ok(found) = jobs.bound("settings");
    let bound = found.ok_or("settings is bound to nothing")?;

    assert_eq!(
      bound.iter().map(|one| one.on).collect::<Vec<Input>>(),
      vec![Input::Pad, Input::Keyboard]
    );
    Ok(())
  }

  #[test]
  fn a_recorded_shortcut_replaces_a_binding_with_modifiers_in_the_old_order()
  -> Result<(), Box<dyn Error>> {
    let previous = Binding::read("keyboard: shift + super + i")?;
    let recorded = Binding::read("keyboard: super + shift + i")?;
    let every = BTreeMap::from([("settings".to_string(), vec![previous])]);
    let mut jobs = Tasks::default();

    assert_eq!(jobs.add(&every, "settings", &recorded), Ok(Moved::Already));
    assert_eq!(
      jobs.add(&every, "menu", &recorded),
      Ok(Moved::TookFrom("settings".to_string()))
    );
    let unbound = Binding::unbound()?;
    assert_eq!(jobs.bound("settings"), Ok(Some([unbound].as_slice())));
    assert_eq!(jobs.bound("menu"), Ok(Some([recorded].as_slice())));
    Ok(())
  }

  #[test]
  fn what_is_written_reads_back_the_same() -> Result<(), Box<dyn Error>> {
    let said = "[jobs]\nkeyboard = [\"x\", \"keyboard\"]\nmenu = \"\"\nscreenshot = \"keyboard: ctrl + shift + p\"\n";
    let jobs = Tasks::read(said)?;
    let written = jobs.serialize()?;
    let again = Tasks::read(&written)?;

    assert_eq!(jobs, again);
    Ok(())
  }

  #[test]
  fn a_file_written_before_there_was_more_than_a_pad_still_reads() -> Result<(), Box<dyn Error>> {
    let jobs = Tasks::read("[jobs]\nscreenshot = \"l2 + right-paddle-bottom\"\n")?;
    let Ok(found) = jobs.bound("screenshot");
    let bound = found.ok_or("the screenshot is bound to nothing")?;

    assert_eq!(bound.first().map(|one| one.on), Some(Input::Pad));
    Ok(())
  }

  #[test]
  fn a_binding_that_does_not_read_takes_the_file_with_it() {
    let fault = Tasks::read("[jobs]\nmenu = \"a\"\nscreenshot = \"nose + a\"\n")
      .expect_err("nose is nothing");

    assert!(
      matches!(fault, Unbound::UnderAJob(ref job, _) if job == "screenshot"),
      "{fault}"
    );
  }

  fn every() -> Result<BTreeMap<String, Vec<Binding>>, Never> {
    let Ok(top_paddle) = Binding::pad("left-paddle-top");
    let Ok(held_b) = Binding::chord(Input::Pad, &["l2"], "b");

    Ok(
      [
        ("menu".to_string(), vec![top_paddle]),
        ("screenshot".to_string(), vec![held_b]),
      ]
      .into_iter()
      .collect(),
    )
  }

  #[test]
  fn a_free_button_is_added_beside_the_one_a_job_already_has() {
    let Ok(mut jobs) = Tasks::none();
    let Ok(every) = every();
    let Ok(top_paddle) = Binding::pad("left-paddle-top");
    let Ok(menu) = Binding::pad("menu");

    assert_eq!(jobs.add(&every, "menu", &menu), Ok(Moved::Onto));
    assert_eq!(jobs.bound("menu"), Ok(Some([top_paddle, menu].as_slice())));
    assert_eq!(jobs.bound("screenshot"), Ok(None));
  }

  #[test]
  fn adding_a_button_another_job_is_on_takes_the_button() {
    let Ok(mut jobs) = Tasks::none();
    let Ok(every) = every();
    let Ok(onto) = Binding::pad("left-paddle-top");

    assert_eq!(
      jobs.add(&every, "screenshot", &onto),
      Ok(Moved::TookFrom("menu".to_string()))
    );

    let Ok(screenshot) = jobs.bound("screenshot");
    let Ok(menu) = jobs.bound("menu");

    let found = screenshot.and_then(|bound| {
      let Ok(matched) = matching_binding(bound, &onto);
      matched
    });
    assert_eq!(found, Some(&onto));
    assert_eq!(
      menu.and_then(|bound| bound.first()).map(|one| one.played()),
      Some(Ok(Played::ByNothing))
    );
  }

  #[test]
  fn a_chord_does_not_take_the_button_it_is_held_over() {
    let Ok(mut jobs) = Tasks::none();
    let Ok(mut every) = every();
    let Ok(b) = Binding::pad("b");

    every.insert("back".to_string(), vec![b]);

    let Ok(onto) = Binding::chord(Input::Pad, &["r2"], "b");

    assert_eq!(jobs.add(&every, "menu", &onto), Ok(Moved::Onto));
    assert_eq!(jobs.bound("back"), Ok(None), "b on its own is still back");
  }

  #[test]
  fn a_key_does_not_take_a_button_and_leaves_the_pad_where_it_was() -> Result<(), Box<dyn Error>>
  {
    let Ok(mut jobs) = Tasks::none();
    let Ok(every) = every();
    let Ok(onto) = Binding::chord(Input::Keyboard, &["super"], "m");
    let Ok(top_paddle) = Binding::pad("left-paddle-top");

    assert_eq!(jobs.add(&every, "menu", &onto), Ok(Moved::Onto));

    let Ok(found) = jobs.bound("menu");
    let bound = found.ok_or("the menu is bound to nothing")?;

    assert_eq!(
      bound.len(),
      2,
      "the paddle it was on is still the paddle it is on"
    );
    assert!(bound.contains(&top_paddle));
    assert!(bound.contains(&onto));
    Ok(())
  }

  #[test]
  fn a_second_key_for_one_job_is_kept_beside_the_first() -> Result<(), Box<dyn Error>> {
    let Ok(mut jobs) = Tasks::none();
    let Ok(every) = every();
    let Ok(first) = Binding::chord(Input::Keyboard, &["super"], "m");
    let Ok(_) = jobs.add(&every, "menu", &first);
    let Ok(mut now) = self::every();
    let Ok(menu) = jobs.bound("menu");
    let menu_2 = menu.ok_or("the menu is bound to nothing")?;

    now.insert("menu".to_string(), menu_2.to_vec());

    let Ok(second) = Binding::chord(Input::Keyboard, &["ctrl"], "m");
    let Ok(_) = jobs.add(&now, "menu", &second);
    let Ok(found) = jobs.bound("menu");
    let bound = found.ok_or("the menu is bound to nothing")?;

    assert!(bound.contains(&second));
    assert!(
      bound.contains(&first),
      "one job, as many places as someone gave it"
    );
    Ok(())
  }

  #[test]
  fn a_button_added_to_a_job_with_nothing_on_it_is_the_whole_of_it() {
    let Ok(mut jobs) = Tasks::none();
    let Ok(mut every) = every();
    let Ok(nothing) = Binding::unbound();
    let Ok(y) = Binding::pad("y");

    every.insert("menu".to_string(), vec![nothing]);

    let Ok(_) = jobs.add(&every, "menu", &y);

    assert_eq!(jobs.bound("menu"), Ok(Some([y].as_slice())));
  }

  #[test]
  fn removing_one_place_leaves_the_others() {
    let Ok(mut jobs) = Tasks::none();
    let Ok(key) = Binding::chord(Input::Keyboard, &["super"], "m");
    let Ok(top_paddle) = Binding::pad("left-paddle-top");
    let Ok(mut every) = every();

    every.insert("menu".to_string(), vec![top_paddle.clone(), key.clone()]);

    let Ok(()) = jobs.remove(&every, "menu", &top_paddle);

    assert_eq!(jobs.bound("menu"), Ok(Some([key].as_slice())));
  }

  #[test]
  fn removing_the_last_place_leaves_a_job_with_nothing_on_it_rather_than_its_default() {
    let Ok(mut jobs) = Tasks::none();
    let Ok(every) = every();
    let Ok(top_paddle) = Binding::pad("left-paddle-top");
    let Ok(()) = jobs.remove(&every, "menu", &top_paddle);
    let Ok(menu) = jobs.bound("menu");

    assert_eq!(
      menu.and_then(|bound| bound.first()).map(|one| one.played()),
      Some(Ok(Played::ByNothing))
    );
  }

  #[test]
  fn pressing_the_button_a_job_is_already_on_is_not_a_move() {
    let Ok(mut jobs) = Tasks::none();
    let Ok(every) = every();
    let Ok(top_paddle) = Binding::pad("left-paddle-top");

    assert_eq!(jobs.add(&every, "menu", &top_paddle), Ok(Moved::Already));
  }
}
