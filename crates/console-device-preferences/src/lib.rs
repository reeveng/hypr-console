//! Shared preferences in the user-owned `defaults` file and the installed
//! `factory-defaults` file. Reads prefer the first assignment for a key.
//! Updates read only user assignments so inherited values remain adjustable.
//! The input schema also understands preferences from older installations.
//!
//! Settings, the bar and the browser all write here, and a write is a read of
//! the whole file, one line changed and the whole file put back. Two of those
//! close together each put back what they read before the other wrote, and one
//! setting is lost without a word. So a write holds the directory's lock from
//! the read to the rename. And it changes the one line it was asked to and
//! leaves every other line as it was, comments and all, because a file that
//! says it may be written by hand is one somebody did.

pub mod brightness;
pub mod haptics;
pub mod input;
pub mod setup;
mod machine;
mod preference;
mod profile;
mod toggle;
pub use machine::Failure;
pub use preference::{Preference, snapshot};
pub use profile::{Changed, Changes, FACTORY, Profile};
pub use toggle::Toggle;

use std::fmt;
use std::path::{Path, PathBuf};

use console_operating_system_atomic_writes::{Effect, LocalFiles};
use console_core_never::Never;
use console_device_locations::{Base, LocalPlaces};
use console_core_schema::{Identity, Schema};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unread {
  pub at: PathBuf,
  pub fault: String,
}

impl fmt::Display for Unread {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(to, "{}: {}", self.at.display(), self.fault)
  }
}

impl std::error::Error for Unread {}

pub const NAMED: &str = "defaults";

pub trait Store {
  fn path(&mut self) -> Result<Option<PathBuf>, Never>;

  fn read(&mut self, at: &Path) -> Result<String, Unread>;

  fn set(&mut self, at: &Path, setting: Setting<'_>) -> Result<(), Never>;

  fn try_set(&mut self, at: &Path, setting: Setting<'_>) -> std::io::Result<()> {
    let Ok(()) = self.set(at, setting);
    Ok(())
  }
}

pub struct LocalDefaults;

impl LocalDefaults {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide(Self).run(&mut ())
  }
}

impl Store for LocalDefaults {
  fn path(&mut self) -> Result<Option<PathBuf>, Never> {
    let Ok(ours) = LocalPlaces::run(Base::Configuration.ours());

    Ok(ours.map(|directory| directory.join(NAMED)))
  }

  fn read(&mut self, at: &Path) -> Result<String, Unread> {
    let user = profile::text(at, &mut LocalFiles)?;
    let factory = match profile::text(&at.with_file_name(FACTORY), &mut LocalFiles) {
      Ok(factory) => factory,
      Err(fault) => {
        console_core_logging::warn!("console-device-preferences: {fault}");
        return Ok(user);
      }
    };
    Ok(format!("{user}\n{factory}"))
  }

  fn try_set(&mut self, at: &Path, setting: Setting<'_>) -> std::io::Result<()> {
    update_file(at, setting)
  }

  fn set(&mut self, at: &Path, setting: Setting<'_>) -> Result<(), Never> {
    match self.try_set(at, setting) {
      Ok(()) => {}
      Err(fault) => console_core_logging::warn!("console-device-preferences: {}: {fault}", at.display()),
    }

    Ok(())
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn where_<SettingsStore: Store>() -> impl Effect<Option<PathBuf>, Never, SettingsStore> {
  SettingsStore::path
}

pub fn under(home: &std::path::Path) -> Result<PathBuf, Never> {
  let Ok(ours) = console_device_locations::Base::Configuration.application_under(home);

  Ok(ours.join(NAMED))
}

pub fn read(said: &str) -> Result<Vec<(String, String)>, Never> {
  console_core_initialization_files::assignments(said)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Setting<'a> {
  pub key: &'a str,
  pub value: &'a str,
}

struct SettingKey<'a>(&'a str);

impl SettingKey<'_> {
  fn assigned_value(&self, line: &str) -> Result<Option<String>, Never> {
    let Ok(pair) = console_core_initialization_files::assignment(line);

    match pair {
      Some((name, value)) => {
        Identity::<&str>::SCHEMA.when_equivalent(&name.as_str(), &self.0, || value)
      }
      None => Ok(None),
    }
  }
}

pub fn with_setting(said: &str, setting: Setting<'_>) -> Result<String, Never> {
  let Setting { key, value } = setting;
  let mut lines: Vec<String> = said.lines().map(str::to_string).collect();
  let line = format!("{key}={value}");

  let found = lines.iter_mut().find_map(|held| {
    let Ok(previous) = SettingKey(key).assigned_value(held);
    previous.map(|_value| held)
  });

  match found {
    Some(found_2) => *found_2 = line,
    None => lines.push(line),
  }

  Ok(lines.iter().map(|held| format!("{held}\n")).collect())
}

#[must_use = "this effect does nothing until it is run"]
pub fn setting<SettingsStore: Store>(
  key: &str,
) -> impl Effect<Option<String>, Never, SettingsStore> {
  move |store: &mut SettingsStore| read_setting(store, key)
}

fn read_setting<S: Store>(store: &mut S, key: &str) -> Result<Option<String>, Never> {
  match lookup(store, key) {
    Ok(value) => Ok(value),
    Err(fault) => {
      console_core_logging::warn!("console-device-preferences: {fault}; answering {key} as never chosen");
      Ok(None)
    }
  }
}

fn lookup<S: Store>(store: &mut S, key: &str) -> Result<Option<String>, Unread> {
  let Ok(at) = store.path();
  let path = match at {
    Some(path) => path,
    None => return Ok(None),
  };
  let said = store.read(&path)?;
  Ok(said.lines().find_map(|line| {
    let Ok(value) = SettingKey(key).assigned_value(line);
    value
  }))
}

#[must_use = "this effect does nothing until it is run"]
pub fn set<SettingsStore: Store>(setting: Setting<'_>) -> impl Effect<(), Never, SettingsStore> {
  move |store: &mut SettingsStore| {
    let Ok(keeping) = store.path();

    match keeping {
      Some(at) => store.set(&at, setting),
      None => {
        console_core_logging::warn!(
          "console-device-preferences: no home to keep {} in; leaving it as it is",
          setting.key
        );

        Ok(())
      }
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn set_in<SettingsStore: Store>(
  at: &Path,
  setting: Setting<'_>,
) -> impl Effect<(), Never, SettingsStore> {
  move |store: &mut SettingsStore| store.set(at, setting)
}

#[must_use = "run the effect to save the preference"]
fn save_in(at: &Path, setting: Setting<'_>) -> impl Effect<(), std::io::Error, LocalDefaults> {
  move |_: &mut LocalDefaults| update_file(at, setting)
}

fn update_file(at: &Path, setting: Setting<'_>) -> std::io::Result<()> {
  edit_file(at, |said| {
    let Ok(updated) = with_setting(said, setting);
    Ok(updated)
  })
}

#[doc = "Merge a checked settings snapshot in one publication. A busy editor leaves the import pending for the next login."]
#[must_use]
pub fn merge<'a>(
  folder: &'a Path,
  assignments: &'a console_core_schema::Assignments,
) -> impl Effect<(), std::io::Error, LocalDefaults> + 'a {
  merge_with_removals(folder, assignments, &[])
}

/// Remove all occurrences of inherited settings under the same lock as
/// the assignments. A later duplicate must not become the active override.
#[must_use]
pub fn merge_with_removals<'a>(
  folder: &'a Path,
  assignments: &'a console_core_schema::Assignments,
  inherited: &'a [&str],
) -> impl Effect<(), std::io::Error, LocalDefaults> + 'a {
  move |_: &mut LocalDefaults| {
    use console_operating_system_atomic_writes::filesystem;
    LocalFiles::run(filesystem::create_folders(folder))?;
    let directory = LocalFiles::run(filesystem::open_read_only(folder))?;
    console_operating_system_atomic_writes::run_shared(filesystem::try_lock(), &directory)?;
    edit_locked(&folder.join(NAMED), |said| {
      let mut text = String::with_capacity(said.len());

      for line in said.split_inclusive('\n') {
        let Ok(pair) = console_core_initialization_files::borrowed_assignment(line);

        match pair {
          Some((key, _)) if inherited.contains(&key) => {}
          Some(_) | None => text.push_str(line),
        }
      }

      for (key, value) in assignments {
        match (
          key.as_str(),
          key.contains(['\n', '\r', '=', '\0']),
          value.contains(['\n', '\r', '\0']),
        ) {
          ("", _, _) | (_, true, _) | (_, _, true) => {
            return Err(std::io::ErrorKind::InvalidInput.into());
          }
          (_, false, false) => {
            let Ok(updated) = with_setting(&text, Setting { key, value });
            text = updated;
          }
        }
      }
      Ok(text)
    })
  }
}

fn edit_file(
  at: &Path,
  edit: impl FnOnce(&str) -> std::io::Result<String>,
) -> std::io::Result<()> {
  use console_operating_system_atomic_writes::filesystem;

  let parent = at
    .parent()
    .ok_or_else(|| std::io::Error::other("missing defaults directory"))?;
  LocalFiles::run(filesystem::create_folders(parent))?;
  let directory = LocalFiles::run(filesystem::open_read_only(parent))?;
  console_operating_system_atomic_writes::run_shared(filesystem::lock(), &directory)?;

  edit_locked(at, edit)
}

fn edit_locked(
  at: &Path,
  edit: impl FnOnce(&str) -> std::io::Result<String>,
) -> std::io::Result<()> {
  let said = profile::text(at, &mut LocalFiles).map_err(std::io::Error::other)?;
  let written = edit(&said)?;
  commit(at, &written)
}

fn commit(at: &Path, written: &str) -> std::io::Result<()> {
  let length = u32::try_from(written.len()).map_err(|_| std::io::ErrorKind::FileTooLarge)?;

  match length.cmp(&console_operating_system_atomic_writes::MAX_TEXT_BYTES) {
    std::cmp::Ordering::Greater => Err(std::io::Error::from(std::io::ErrorKind::FileTooLarge)),
    std::cmp::Ordering::Less | std::cmp::Ordering::Equal => {
      LocalFiles::run(console_operating_system_atomic_writes::whole(at, written.as_bytes()))
        .map_err(std::io::Error::other)
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_setting_is_a_key_and_a_value() {
    assert_eq!(
      read("search=startpage\n"),
      Ok(vec![("search".to_string(), "startpage".to_string())])
    );
  }

  #[test]
  fn a_file_written_by_hand_is_read_the_same() {
    let said = "# which engine\n  search = startpage  \n\nnonsense\n";

    assert_eq!(
      read(said),
      Ok(vec![("search".to_string(), "startpage".to_string())])
    );
  }

  #[test]
  fn setting_one_leaves_the_others_where_they_were() {
    let said = "browser=librewolf.desktop\nsearch=duckduckgo\n";

    assert_eq!(
      with_setting(
        said,
        Setting {
          key: "search",
          value: "startpage"
        }
      ),
      Ok("browser=librewolf.desktop\nsearch=startpage\n".to_string())
    );
  }

  #[test]
  fn an_empty_first_value_still_owns_the_setting() {
    let said = "# search=ignored\n search =  \nsearch=later\n";
    let Ok(value) = SettingKey("search").assigned_value(" search =  ");
    assert_eq!(value.as_deref(), Some(""));
    let Ok(updated) = with_setting(
      said,
      Setting {
        key: "search",
        value: "next",
      },
    );
    assert_eq!(updated, "# search=ignored\nsearch=next\nsearch=later\n");
  }

  #[test]
  fn setting_one_that_was_never_there_writes_it() {
    assert_eq!(
      with_setting(
        "",
        Setting {
          key: "search",
          value: "wikipedia"
        }
      ),
      Ok("search=wikipedia\n".to_string())
    );
  }

  #[test]
  fn setting_one_keeps_what_was_written_by_hand() {
    let said = "# which engine\n  search = duckduckgo  \n\nnonsense\n";

    assert_eq!(
      with_setting(
        said,
        Setting {
          key: "search",
          value: "startpage"
        }
      ),
      Ok("# which engine\nsearch=startpage\n\nnonsense\n".to_string())
    );
  }

  #[test]
  fn two_settings_written_at_once_are_both_kept() -> Result<(), Box<dyn std::error::Error>> {
    let here = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("defaults-two"),
    )?;
    let at = here.join(NAMED);

    std::thread::scope(|scope| {
      let write = |key| {
        for round in 0..50 {
          let Ok(()) = LocalDefaults::run(set_in(
            &at,
            Setting {
              key,
              value: &round.to_string(),
            },
          ));
        }
      };

      scope.spawn(move || write("one"));
      scope.spawn(move || write("two"));
      scope.spawn(move || write("three"));
      scope.spawn(move || write("four"));
    });

    let said = LocalFiles::run(console_operating_system_atomic_writes::read_text(&at))?;
    let Ok(mut settings) = read(&said);
    settings.sort();

    let every = ["four", "one", "three", "two"].map(|key| (key.to_string(), "49".to_string()));

    assert_eq!(
      settings,
      every.to_vec(),
      "a setting written beside another was lost"
    );

    Ok(())
  }
}
