//! Layered defaults. A profile can be supplied as plain text in tests.
//! Writers always edit the original user file, never this merged view.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use console_operating_system_atomic_writes::{Effect, Reader, Stored};
use console_core_never::Never;
use console_core_state_machine::{
  EffectCollector, EffectDependencies, MultiEffectMachine, Service,
};

use crate::{NAMED, Unread, read};

pub const FACTORY: &str = "factory-defaults";

#[derive(Default, Debug, PartialEq, Eq)]
pub struct Profile(pub(crate) BTreeMap<String, String>);

impl Profile {
  pub fn from_text(text: &str) -> Result<Self, Never> {
    let Ok(settings) = read(text);
    let mut values = BTreeMap::new();

    for (key, value) in settings {
      values.entry(key).or_insert(value);
    }

    Ok(Self(values))
  }

  pub(crate) fn inheriting(mut self, factory: Self) -> Result<Self, Never> {
    for (key, value) in factory.0 {
      self.0.entry(key).or_insert(value);
    }

    Ok(self)
  }

  #[must_use = "use the readable layers even if another file is damaged"]
  pub fn available<Files: Reader>(folder: &Path) -> impl Effect<Self, Never, Files> {
    move |files: &mut Files| {
      let Ok(user) = layer(&folder.join(NAMED), files);
      let Ok(factory) = layer(&folder.join(FACTORY), files);
      let Ok(overrides) = Self::from_text(&user);
      let Ok(starting) = Self::from_text(&factory);

      overrides.inheriting(starting)
    }
  }

  pub fn value(&self, key: &str) -> Result<Option<&str>, Never> {
    Ok(self.0.get(key).map(String::as_str))
  }

  pub fn changes<'a>(&'a self, next: &'a Self) -> Result<BTreeSet<&'a str>, Never> {
    let mut changed = BTreeSet::new();

    for key in self.0.keys().chain(next.0.keys()) {
      changed.extend((self.0.get(key) != next.0.get(key)).then_some(key.as_str()));
    }

    Ok(changed)
  }
}

pub(crate) fn text(at: &Path, files: &mut impl Reader) -> Result<String, Unread> {
  let Ok(held) = console_operating_system_atomic_writes::read(at).run(files);

  match held {
    Stored::Text(said) => Ok(said),
    Stored::Absent => Ok(String::new()),
    Stored::Failed(fault) => Err(Unread {
      at: at.to_path_buf(),
      fault,
    }),
  }
}

pub(crate) fn layer(at: &Path, files: &mut impl Reader) -> Result<String, Never> {
  Ok(match text(at, files) {
    Ok(value) => value,
    Err(fault) => {
      console_core_logging::warn!("console-device-preferences: {fault}");
      String::new()
    }
  })
}

#[doc = "A stream of resolved profiles. The first observation establishes the"]
#[doc = "baseline. Each later observation emits one local notification per changed"]
#[doc = "key, including removed keys. Only the key can cross the relay boundary."]
pub struct Changes;

#[derive(Debug, PartialEq, Eq)]
pub struct Changed(pub String);

impl EffectDependencies for Changed {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[])
  }
}

#[doc = "Owner = desktop preferences watcher"]
#[doc = "Lifetime = 1 relay subscription group"]
#[doc = "Cost = 1 saved profile and one notification per distinct changed key"]
#[doc = "Failure = the reader resolves missing or invalid layers before observation"]
#[doc = "Recovery = seed the new watcher with the current profile"]
#[doc = "Late events = serialized callbacks reread current values, duplicate observations emit nothing"]
#[doc = "Authorize Initialize by relay -> none"]
#[doc = "Authorize Profile by watcher -> Changed"]
impl MultiEffectMachine for Changes {
  type Input = ();
  type State = Option<Profile>;
  type Request = Profile;
  type Effect = Changed;

  fn initialize(
    _: &(),
    previous: Option<Self::State>,
    _: &mut impl EffectCollector<Changed>,
  ) -> Result<Self::State, Never> {
    Ok(previous.flatten())
  }

  fn handle(
    previous: Self::State,
    next: Profile,
    effects: &mut impl EffectCollector<Changed>,
  ) -> Result<Self::State, Never> {
    match previous {
      None => {}
      Some(last) => {
        let Ok(keys) = last.changes(&next);
        let Ok(()) = effects.offer_all(keys.into_iter().map(|key| Changed(key.to_owned())));
      }
    }

    Ok(Some(next))
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_resumed_watch_reports_only_added_removed_and_updated_keys() {
    let Ok(start) = Changes::initial_transition(&(), None);
    let Ok(before) = Profile::from_text("old=1\nkeep=1\nchange=a");
    let Ok(first) = Changes::transition(start.state, before);
    assert!(first.effects.is_empty());
    let Ok(resumed) = Changes::initial_transition(&(), Some(first.state));
    let Ok(after) = Profile::from_text("new=1\nkeep=1\nchange=b");
    let Ok(update) = Changes::transition(resumed.state, after);
    assert_eq!(
      update.effects,
      ["change", "new", "old"].map(|key| Changed(key.to_owned()))
    );
  }
}
