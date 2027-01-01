//! A key, schema and recovery value form a complete preference. Read all
//! fields from one snapshot when consistency across fields matters.

use crate::{Profile, Store};
use console_core_never::Never;
use console_core_schema::{Codec, Effect};

pub struct Preference<S: Codec<Encoded = str>> {
  pub key: &'static str,
  pub schema: S,
  pub fallback: S::Value,
}

impl<S> Preference<S>
where
  S: Codec<Encoded = str>,
  S::Value: Clone,
  S::Error: std::fmt::Debug,
{
  pub fn read(&self, raw: Option<&str>) -> Result<S::Value, Never> {
    match self.schema.decode_or(raw, self.fallback.clone()) {
      Ok(value) => Ok(value),
      Err(fault) => {
        console_core_logging::warn!(
          "console-device-preferences: using fallback for {}: {fault:?}",
          self.key
        );
        Ok(self.fallback.clone())
      }
    }
  }

  pub fn resolve(&self, profile: &Profile) -> Result<S::Value, Never> {
    let Ok(raw) = profile.value(self.key);
    self.read(raw)
  }

  #[must_use = "load the preference using the supplied store"]
  pub fn current<T: Store>(&self) -> impl Effect<S::Value, Never, T> {
    move |store: &mut T| match self.load().run(store) {
      Ok(value) => Ok(value),
      Err(fault) => {
        console_core_logging::warn!(
          "console-device-preferences: using fallback for {}: {fault:?}",
          self.key
        );
        Ok(self.fallback.clone())
      }
    }
  }

  #[must_use = "validate before persisting a selection"]
  pub fn choose_encoded<T: Store>(&self, input: &str) -> impl Effect<(), Never, T> {
    move |store: &mut T| match self.schema.decode(input) {
      Ok(value) => self.choose(value).run(store),
      Err(fault) => self.refused(fault),
    }
  }

  #[must_use = "validate before persisting a selection"]
  pub fn choose<T: Store>(&self, next: S::Value) -> impl Effect<(), Never, T> {
    move |store: &mut T| match self.save(&next).run(store) {
      Ok(_) => Ok(()),
      Err(fault) => {
        console_core_logging::warn!("console-device-preferences: refusing {}: {fault:?}", self.key);
        Ok(())
      }
    }
  }

  fn refused(&self, fault: S::Error) -> Result<(), Never> {
    console_core_logging::warn!("console-device-preferences: refusing {}: {fault:?}", self.key);
    Ok(())
  }
}

#[must_use = "read the shared configuration once"]
pub fn snapshot<T: Store>() -> impl Effect<Profile, Never, T> {
  |store: &mut T| {
    let Ok(location) = store.path();
    let path = match location {
      Some(path) => path,
      None => return Ok(Profile::default()),
    };

    match store.read(&path) {
      Ok(text) => Profile::from_text(&text),
      Err(fault) => {
        console_core_logging::warn!("console-device-preferences: {fault}");
        Ok(Profile::default())
      }
    }
  }
}
