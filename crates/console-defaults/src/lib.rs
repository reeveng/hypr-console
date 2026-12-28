//! The settings no one else owns, in one file of `key=value` lines.
//!
//! Which engine a question is asked of, where the battery starts saying
//! something, how the clock is written, which alphabets and which languages
//! are offered: each belongs to a crate that knows what the value means, and
//! none of them has a file of its own to keep it in. So there is one, named
//! for what Apple calls the same thing, and this reads and writes it. What a
//! key means is the caller's; this knows a key, a value and where they live.
//!
//! Settings, the bar and the browser all write here, and a write is a read of
//! the whole file, one line changed and the whole file put back. Two of those
//! close together each put back what they read before the other wrote, and one
//! setting is lost without a word. So a write holds the directory's lock from
//! the read to the rename. And it changes the one line it was asked to and
//! leaves every other line as it was, comments and all, because a file that
//! says it may be written by hand is one somebody did.

use std::fmt;
use std::path::{Path, PathBuf};

use console_core_atomic_writes::{Effect, LocalFiles, Stored};
use console_core_never::Never;
use console_core_places::{Base, LocalPlaces};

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

fn read_file(at: &std::path::Path) -> Result<String, Unread> {
  let Ok(held) = LocalFiles::run(console_core_atomic_writes::read(at));

  match held {
    Stored::Text(said) => Ok(said),
    Stored::Absent => Ok(String::new()),
    Stored::Failed(fault) => Err(Unread {
      at: at.to_path_buf(),
      fault,
    }),
  }
}

pub const NAMED: &str = "defaults";

pub trait Store {
  fn path(&mut self) -> Result<Option<PathBuf>, Never>;

  fn read(&mut self, at: &Path) -> Result<String, Unread>;

  fn set(&mut self, at: &Path, setting: Setting<'_>) -> Result<(), Never>;
}

pub struct LocalDefaults;

impl LocalDefaults {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide_service(Self).run(&mut ())
  }
}

impl Store for LocalDefaults {
  fn path(&mut self) -> Result<Option<PathBuf>, Never> {
    let Ok(ours) = LocalPlaces::run(Base::Configuration.ours());

    Ok(ours.map(|directory| directory.join(NAMED)))
  }

  fn read(&mut self, at: &Path) -> Result<String, Unread> {
    read_file(at)
  }

  fn set(&mut self, at: &Path, setting: Setting<'_>) -> Result<(), Never> {
    update_file(at, setting)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn where_<SettingsStore: Store>() -> impl Effect<Option<PathBuf>, Never, SettingsStore> {
  SettingsStore::path
}

pub fn under(home: &std::path::Path) -> Result<PathBuf, Never> {
  let Ok(ours) = console_core_places::Base::Configuration.application_under(home);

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

pub fn with_setting(said: &str, setting: Setting<'_>) -> Result<String, Never> {
  let Setting { key, value } = setting;
  let mut lines: Vec<String> = said.lines().map(str::to_string).collect();
  let line = format!("{key}={value}");

  let found = lines.iter_mut().find(|held| {
    let Ok(pair) = console_core_initialization_files::assignment(held);
    pair.is_some_and(|(named, _)| named == key)
  });

  match found {
    Some(found_2) => *found_2 = line,
    None => lines.push(line),
  }

  Ok(lines.iter().map(|held| format!("{held}\n")).collect())
}

pub struct Choice<T: 'static> {
  pub setting: &'static str,
  pub unless_told: &'static str,
  pub known: fn(&str) -> Result<Option<&'static T>, Never>,
}

#[must_use = "this effect does nothing until it is run"]
pub fn current_value<Item, SettingsStore: Store>(
  choice: Choice<Item>,
) -> impl Effect<String, Never, SettingsStore> {
  move |store: &mut SettingsStore| {
    let Ok(told) = setting(choice.setting).run(store);

    let said = match told {
      Some(said) => said,
      None => String::new(),
    };
    let Ok(known) = (choice.known)(&said);

    Ok(known.map_or_else(|| choice.unless_told.to_string(), |_recognised| said))
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn setting<SettingsStore: Store>(
  key: &str,
) -> impl Effect<Option<String>, Never, SettingsStore> {
  move |store: &mut SettingsStore| read_setting(store, key)
}

fn read_setting<S: Store>(store: &mut S, key: &str) -> Result<Option<String>, Never> {
  let Ok(at) = store.path();

  let path = match at.as_deref() {
    Some(path) => path,
    None => return Ok(None),
  };
  let said = match store.read(path) {
    Ok(said) => said,
    Err(fault) => {
      console_core_logging::warn!("console-defaults: {fault}; answering {key} as never chosen");

      return Ok(None);
    }
  };

  let settings = read(&said)?;

  Ok(
    settings
      .into_iter()
      .find(|(named, _)| named == key)
      .map(|(_, value)| value),
  )
}

#[must_use = "this effect does nothing until it is run"]
pub fn set<SettingsStore: Store>(setting: Setting<'_>) -> impl Effect<(), Never, SettingsStore> {
  move |store: &mut SettingsStore| {
    let Ok(keeping) = store.path();

    match keeping {
      Some(at) => store.set(&at, setting),
      None => {
        console_core_logging::warn!(
          "console-defaults: no home to keep {} in; leaving it as it is",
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

fn update_file(at: &Path, setting: Setting<'_>) -> Result<(), Never> {
  let parent = match at.parent() {
    Some(parent) => parent,
    None => {
      console_core_logging::warn!(
        "console-defaults: {} is in no directory; leaving it as it is",
        at.display()
      );

      return Ok(());
    }
  };

  match console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::create_folders(parent),
  ) {
    Ok(()) => {}
    Err(fault) => {
      console_core_logging::warn!(
        "console-defaults: {}: creating the settings directory: {fault}; leaving it as it is",
        parent.display()
      );

      return Ok(());
    }
  }

  let alone = match console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::open_read_only(parent),
  )
  .and_then(|directory| {
    console_core_atomic_writes::run_shared(
      console_core_atomic_writes::filesystem::lock(),
      &directory,
    )
    .map(|()| directory)
  }) {
    Ok(alone) => alone,
    Err(fault) => {
      console_core_logging::warn!(
        "console-defaults: {}: waiting to be the only writer: {fault}; leaving it as it is",
        parent.display()
      );

      return Ok(());
    }
  };

  let said = match read_file(at) {
    Ok(said) => said,
    Err(fault) => {
      console_core_logging::warn!("console-defaults: {fault}; leaving it as it is");

      return Ok(());
    }
  };

  let Ok(()) = update_with_setting(at, setting, &said);

  drop(alone);

  Ok(())
}

fn update_with_setting(at: &Path, setting: Setting<'_>, said: &str) -> Result<(), Never> {
  let written = with_setting(said, setting)?;

  match LocalFiles::run(console_core_atomic_writes::whole(at, written.as_bytes())) {
    Ok(()) => {}
    Err(fault) => console_core_logging::warn!("console-defaults: {}: {fault}", at.display()),
  }

  Ok(())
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
    let here = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh("defaults-two"),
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

    let said = LocalFiles::run(console_core_atomic_writes::read_text(&at))?;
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
