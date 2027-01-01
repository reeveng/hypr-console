//! The relay sends only a reason to reread. Never forward a setting or chord.

use std::io;
use std::path::Path;

use console_operating_system_atomic_writes::{LocalFiles, Stored};
use console_core_effect_hosted::LiveClock;
use console_core_never::Never;
use console_device_locations::{Base, LocalPlaces, home};
use console_core_schema::Schema;
use console_core_state_machine::{MultiEffectMachine, distinct::Distinct};
use console_device_preferences::input::DESKTOP;
use console_device_preferences::{Changed, Changes, Profile};
use console_input_bindings::Tasks;
use console_operating_system::latch::LocalWakeups;
use console_program_contract::{Change, EventGroup};

use crate::path_changes;
use crate::serving::Publisher;
use crate::sources::Subscribed;

pub(super) fn preferences(clock: LiveClock, say: Publisher) -> io::Result<Subscribed> {
  let Ok(location) = LocalPlaces::run(Base::Configuration.ours());
  let folder = match location {
    Some(directory) => directory,
    None => return Ok(Subscribed::No),
  };
  let Ok(initial) = LocalFiles::run(DESKTOP.load(&folder));
  let mut last = Some(initial);
  let watch = path_changes::watching(clock, folder.clone(), say, move |path| {
    let Ok(changes) = refresh(&folder, path, &mut last);
    changes
  });
  LocalWakeups::run(watch).map(Subscribed::Worker)
}

fn refresh(folder: &Path, path: &Path, last: &mut Option<Profile>) -> Result<Vec<Change>, Never> {
  let relative = match path.strip_prefix(folder) {
    Ok(relative) => relative,
    Err(_outside_configuration) => return Ok(Vec::new()),
  };
  let Ok(fields) = DESKTOP.describe();
  let dedicated = fields.iter().map(|key| {
    let Ok(definition) = key.describe();
    definition.key
  });
  let relevant = ["", DESKTOP.record, DESKTOP.factory]
    .into_iter()
    .chain(dedicated)
    .any(|name| relative == Path::new(name));
  let base = match relevant.then_some(folder) {
    Some(directory) => directory,
    None => return Ok(Vec::new()),
  };
  let Ok(next) = LocalFiles::run(DESKTOP.load(base));
  let Ok(turn) = Changes::transition(last.take(), next);
  *last = turn.state;
  let changes = turn
    .effects
    .into_iter()
    .map(|Changed(key)| Change {
      event_group: EventGroup::Default(key),
      text: String::new(),
    })
    .collect();
  Ok(changes)
}

pub(super) fn shortcuts(clock: LiveClock, say: Publisher) -> io::Result<Subscribed> {
  let Ok(location) = LocalPlaces::run(home());
  let directory = match location {
    Some(directory) => directory,
    None => return Ok(Subscribed::No),
  };
  let Ok(path) = console_input_bindings::path_in(&directory);
  let folder = match path.parent() {
    Some(parent) => parent.to_path_buf(),
    None => return Ok(Subscribed::No),
  };
  let Ok(initial) = bindings(&path);
  let mut last = Distinct::Current(initial);
  let watch = path_changes::watching(clock, folder.clone(), say, move |changed| {
    let relevant = [folder.as_path(), path.as_path()].contains(&changed);
    let Ok(changes) = shortcut_changes(relevant.then_some(path.as_path()), &mut last);
    changes
  });
  LocalWakeups::run(watch).map(Subscribed::Worker)
}

fn shortcut_changes(
  path: Option<&Path>,
  last: &mut Distinct<Option<Tasks>>,
) -> Result<Vec<Change>, Never> {
  let next = match path {
    Some(file) => {
      let Ok(tasks) = bindings(file);
      tasks
    }
    None => return Ok(Vec::new()),
  };
  let Ok(changed) = last.changed(next);
  Ok(
    changed
      .map(|_| Change {
        event_group: EventGroup::KeyboardShortcuts,
        text: String::new(),
      })
      .into_iter()
      .collect(),
  )
}

fn bindings(path: &Path) -> Result<Option<Tasks>, Never> {
  let Ok(stored) = LocalFiles::run(console_operating_system_atomic_writes::read(path));

  match stored {
    Stored::Absent => Ok(Some(Tasks::default())),
    Stored::Text(text) => match Tasks::read(&text) {
      Ok(tasks) => Ok(Some(tasks)),
      Err(fault) => {
        console_core_logging::warn!("console-events: {}: {fault}", path.display());
        Ok(None)
      }
    },
    Stored::Failed(fault) => {
      console_core_logging::warn!("console-events: {}: {fault}", path.display());
      Ok(None)
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_operating_system_atomic_writes::{filesystem, whole};
  use console_operating_system_temporary_directories::{LocalTemporaryDirectories, fresh};
  use console_device_preferences::{FACTORY, NAMED, input};

  #[test]
  fn only_the_listeners_for_a_changed_value_wake() -> Result<(), Box<dyn std::error::Error>> {
    let folder = LocalTemporaryDirectories::run(fresh("relay-preferences"))?;
    let at = folder.join(NAMED);
    let factory = folder.join(FACTORY);
    LocalFiles::run(whole(&factory, b"pointer-speed=10\nclock=24\n"))?;
    let Ok(initial) = LocalFiles::run(DESKTOP.load(&folder));
    let mut last = Some(initial);
    let group = EventGroup::Default(input::SPEED.to_owned());
    check_listeners(&folder, &mut last, &group)?;
    LocalFiles::run(filesystem::remove_file(&at))?;
    assert_eq!(
      refresh(&folder, &at, &mut last),
      Ok(vec![Change {
        event_group: group,
        text: String::new()
      }])
    );
    LocalFiles::run(filesystem::remove_folder_tree(&folder))?;
    Ok(())
  }

  fn check_listeners(
    folder: &Path,
    last: &mut Option<Profile>,
    group: &EventGroup,
  ) -> Result<(), Box<dyn std::error::Error>> {
    let at = folder.join(NAMED);
    let factory = folder.join(FACTORY);
    let mut pool = crate::Pool::default();
    let Ok(pointer) = pool.joined();
    let Ok(clock) = pool.joined();
    let Ok(other) = pool.joined();
    let Ok(_) = pool.subscribe(pointer, group.clone());
    let Ok(_) = pool.subscribe(clock, EventGroup::Default("clock".to_owned()));
    let Ok(_) = pool.subscribe(other, group.clone());
    LocalFiles::run(whole(&at, b"pointer-speed=+20\n"))?;
    let Ok(changes) = refresh(folder, &at, last);
    assert_eq!(
      changes,
      [Change {
        event_group: group.clone(),
        text: String::new()
      }]
    );

    for change in changes {
      assert_eq!(pool.publish(&change), Ok(vec![pointer, other]));
    }

    LocalFiles::run(whole(&at, b"# reformatted\npointer-speed = 20\n"))?;
    assert_eq!(refresh(folder, folder, last), Ok(Vec::new()));
    LocalFiles::run(whole(&factory, b"pointer-speed=25\nclock=12\n"))?;
    let Ok(factory_changes) = refresh(folder, &factory, last);
    assert_eq!(factory_changes.len(), 1);

    for change in factory_changes {
      assert_eq!(pool.publish(&change), Ok(vec![clock]));
    }

    Ok(())
  }

  #[test]
  fn shortcut_comments_do_not_change_bindings() -> Result<(), Box<dyn std::error::Error>> {
    let folder = LocalTemporaryDirectories::run(fresh("relay-shortcuts"))?;
    let path = folder.join(console_input_bindings::NAMED);
    let Ok(initial) = bindings(&path);
    let mut last = Distinct::Current(initial);
    LocalFiles::run(whole(&path, b"[jobs]\nfocus-left='keyboard: super + q'\n"))?;
    let Ok(changes) = shortcut_changes(Some(&path), &mut last);
    assert_eq!(
      changes,
      [Change {
        event_group: EventGroup::KeyboardShortcuts,
        text: String::new()
      }]
    );
    LocalFiles::run(whole(
      &path,
      b"# edited\n[jobs]\nfocus-left = 'keyboard: super + q'\n",
    ))?;
    assert_eq!(shortcut_changes(Some(&path), &mut last), Ok(Vec::new()));
    LocalFiles::run(filesystem::remove_folder_tree(&folder))?;
    Ok(())
  }
}
