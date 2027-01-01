//! Whether applications open or close the on-screen keyboard automatically.

use console_operating_system_atomic_writes::Effect;
use console_core_never::Never;
use console_core_words::Words;
pub use console_device_preferences::Toggle;
pub use console_device_preferences::{LocalDefaults, Store};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
#[schema(key)]
pub enum Automatic {
  #[words(key = "on")]
  On,
  #[words(key = "off")]
  Off,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutomaticAction {
  Open,
  Close,
}

impl AutomaticAction {
  pub const EVERY: [Self; 2] = [Self::Open, Self::Close];

  pub fn schema(self) -> Result<Toggle<Automatic>, Never> {
    let (key, label) = match self {
      Self::Open => (
        "automatic-on-screen-keyboard",
        "Open the on-screen keyboard automatically",
      ),
      Self::Close => (
        "automatic-close-on-screen-keyboard",
        "Close the on-screen keyboard automatically",
      ),
    };
    Ok(Toggle {
      key,
      label,
      variants: Automatic::SCHEMA_VARIANTS,
    })
  }

  #[must_use = "read the keyboard preference"]
  pub fn setting<SettingsStore: Store>(self) -> impl Effect<Automatic, Never, SettingsStore> {
    move |settings: &mut SettingsStore| {
      let Ok(schema) = self.schema();
      let Ok(preference) = schema.preference(Automatic::On);
      preference.current().run(settings)
    }
  }

  #[must_use = "store the keyboard preference"]
  pub fn choose<SettingsStore: Store>(
    self,
    automatic: Automatic,
  ) -> impl Effect<(), Never, SettingsStore> {
    let Ok(schema) = self.schema();
    schema.choose(automatic)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn automatic<SettingsStore: Store>() -> impl Effect<Automatic, Never, SettingsStore> {
  AutomaticAction::Open.setting()
}

#[must_use = "this effect does nothing until it is run"]
pub fn choose<SettingsStore: Store>(
  automatic: Automatic,
) -> impl Effect<(), Never, SettingsStore> {
  AutomaticAction::Open.choose(automatic)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn both_actions_accept_exactly_the_automatic_variants() {
    for action in AutomaticAction::EVERY {
      let Ok(schema) = action.schema();
      let Ok(preference) = schema.preference(Automatic::On);
      assert_eq!(preference.read(None), Ok(Automatic::On));
      assert_eq!(preference.read(Some("yes")), Ok(Automatic::On));

      for value in Automatic::VARIANTS {
        assert_eq!(
          console_core_schema::laws::round_trip(&schema, value),
          Ok(())
        );
      }
    }
  }
}
