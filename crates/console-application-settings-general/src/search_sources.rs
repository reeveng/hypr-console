//! The sources the launcher may search while a query is present.

use std::collections::BTreeMap;

use console_core_atomic_writes::Effect;
use console_core_controls::Switch;
use console_core_never::Never;
use console_defaults::Store;
use console_panel_user_interface::page::{Aside, Handler, Row};

pub use console_defaults::LocalDefaults;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Source {
  Apps,
  Settings,
  Files,
  Folders,
  Web,
}

impl Source {
  const EVERY: [Self; 5] = [
    Self::Apps,
    Self::Settings,
    Self::Files,
    Self::Folders,
    Self::Web,
  ];

  const fn preference(self) -> Result<(&'static str, &'static str), Never> {
    Ok(match self {
      Self::Apps => ("launcher-search-apps", "Apps"),
      Self::Settings => ("launcher-search-settings", "Settings"),
      Self::Files => ("launcher-search-files", "Files"),
      Self::Folders => ("launcher-search-folders", "Folders"),
      Self::Web => ("launcher-search-web", "Web"),
    })
  }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Sources {
  apps: State,
  settings: State,
  files: State,
  folders: State,
  web: State,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum State {
  #[default]
  Included,
  Excluded,
}

impl Sources {
  pub fn state(self, source: Source) -> Result<State, Never> {
    Ok(match source {
      Source::Apps => self.apps,
      Source::Settings => self.settings,
      Source::Files => self.files,
      Source::Folders => self.folders,
      Source::Web => self.web,
    })
  }

  pub fn with(self, source: Source, state: State) -> Result<Self, Never> {
    Ok(match source {
      Source::Apps => Self {
        apps: state,
        ..self
      },
      Source::Settings => Self {
        settings: state,
        ..self
      },
      Source::Files => Self {
        files: state,
        ..self
      },
      Source::Folders => Self {
        folders: state,
        ..self
      },
      Source::Web => Self { web: state, ..self },
    })
  }

  fn from_settings(settings: &[(String, String)]) -> Result<Self, Never> {
    let values: BTreeMap<_, _> = settings
      .iter()
      .rev()
      .map(|(key, value)| (key.as_str(), value.as_str()))
      .collect();
    let mut sources = Self::default();

    for source in Source::EVERY {
      let Ok((key, _)) = source.preference();

      match values.get(key).copied() {
        Some("excluded") => {
          let Ok(updated) = sources.with(source, State::Excluded);
          sources = updated;
        }
        None | Some("included") => {}
        Some(unrecognized) => console_core_logging::warn!(
          "launcher search: ignoring {key}={unrecognized:?}, expected included or excluded"
        ),
      }
    }

    Ok(sources)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn current<SettingsStore: Store>() -> impl Effect<Sources, Never, SettingsStore> {
  |store: &mut SettingsStore| {
    let Ok(path) = store.path();
    let at = match path {
      Some(at) => at,
      None => return Ok(Sources::default()),
    };
    let text = match store.read(&at) {
      Ok(text) => text,
      Err(fault) => {
        console_core_logging::warn!("launcher search: reading defaults: {fault}");

        return Ok(Sources::default());
      }
    };
    let Ok(settings) = console_defaults::read(&text);

    Sources::from_settings(&settings)
  }
}

#[must_use = "this effect does nothing until it is run"]
fn set<SettingsStore: Store>(
  source: Source,
  state: State,
) -> impl Effect<(), Never, SettingsStore> {
  let Ok((key, _)) = source.preference();
  let value = match state {
    State::Included => "included",
    State::Excluded => "excluded",
  };

  console_defaults::set(console_defaults::Setting { key, value })
}

pub(crate) fn rows() -> Result<Vec<Row>, Never> {
  let Ok(sources) = LocalDefaults::run(current());
  let Ok(heading) = Row::naming("Search sources", Aside(""));
  let mut rows = vec![heading];

  for source in Source::EVERY {
    let Ok((_, title)) = source.preference();
    let Ok(state) = sources.state(source);
    let (switch, next) = match state {
      State::Included => (Switch::On, State::Excluded),
      State::Excluded => (Switch::Off, State::Included),
    };
    let Ok(change) = Handler::and_stay(move |showing| {
      let Ok(()) = LocalDefaults::run(set(source, next));
      showing.refresh();
    });
    let Ok(row) = Row::new(title, Aside(""), change);
    let Ok(switched) = row.switched(switch);
    rows.push(switched);
  }

  Ok(rows)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn search_sources_remain_independent_with_older_defaults() {
    let Ok(settings) =
      console_defaults::read("search=wikipedia\nlauncher-search-files=excluded\n");
    let Ok(sources) = Sources::from_settings(&settings);

    assert_eq!(sources.state(Source::Files), Ok(State::Excluded));
    assert_eq!(sources.state(Source::Folders), Ok(State::Included));
    assert_eq!(sources.state(Source::Web), Ok(State::Included));
    assert_eq!(sources.state(Source::Apps), Ok(State::Included));
    assert_eq!(sources.state(Source::Settings), Ok(State::Included));
  }
}
