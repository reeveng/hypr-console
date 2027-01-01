//! The sources the launcher may search while a query is present.

use console_operating_system_atomic_writes::Effect;
use console_core_never::Never;
use console_core_words::Words;
use console_device_preferences::{Profile, Store};
use console_panel_user_interface::page::{Aside, Row};

pub use console_device_preferences::LocalDefaults;

pub use console_device_launcher_search::Source;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Sources {
  apps: State,
  settings: State,
  files: State,
  folders: State,
  web: State,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Words)]
#[schema(key)]
pub enum State {
  #[default]
  #[words(key = "included")]
  Included,
  #[words(key = "excluded")]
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

  fn from_settings(settings: &Profile) -> Result<Self, Never> {
    let mut sources = Self::default();

    for source in Source::EVERY {
      let Ok(schema) = preference(source);
      let Ok(stored) = schema.preference(State::default());
      let Ok(state) = stored.resolve(settings);
      let Ok(updated) = sources.with(source, state);
      sources = updated;
    }

    Ok(sources)
  }
}

#[must_use = "resolve every search source from a single snapshot"]
pub fn current<SettingsStore: Store>() -> impl Effect<Sources, Never, SettingsStore> {
  |store: &mut SettingsStore| {
    let Ok(settings) = console_device_preferences::snapshot().run(store);
    Sources::from_settings(&settings)
  }
}

fn preference(source: Source) -> Result<console_device_preferences::Toggle<State>, Never> {
  let Ok((key, label)) = source.preference();
  Ok(console_device_preferences::Toggle {
    key,
    label,
    variants: State::SCHEMA_VARIANTS,
  })
}

pub(crate) fn rows() -> Result<Vec<Row>, Never> {
  let Ok(sources) = LocalDefaults::run(current());
  let Ok(heading) = Row::naming("Search sources", Aside(""));
  let mut rows = vec![heading];

  for source in Source::EVERY {
    let Ok(schema) = preference(source);
    let Ok(state) = sources.state(source);
    let Ok(switched) = crate::preferences::toggle(schema, state, move |showing, next| {
      let Ok(()) = LocalDefaults::run(schema.choose(next));
      showing.refresh();
    });
    rows.push(switched);
  }

  Ok(rows)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn search_sources_remain_independent_with_older_defaults() {
    let Ok(settings) = Profile::from_text(
      "search=wikipedia\nlauncher-search-files=excluded\nlauncher-search-files=included\n",
    );
    let Ok(sources) = Sources::from_settings(&settings);

    assert_eq!(sources.state(Source::Files), Ok(State::Excluded));
    assert_eq!(sources.state(Source::Folders), Ok(State::Included));
    assert_eq!(sources.state(Source::Web), Ok(State::Included));
    assert_eq!(sources.state(Source::Apps), Ok(State::Included));
    assert_eq!(sources.state(Source::Settings), Ok(State::Included));
  }
}
