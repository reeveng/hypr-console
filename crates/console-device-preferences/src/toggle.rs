//! A two-choice setting. The first variant is enabled and the second is
//! disabled. The same descriptions drive storage and the switch in Settings.

use console_operating_system_atomic_writes::Effect;
use console_core_never::Never;
use console_core_schema::{Choices, Schema, Unknown, Variant};

#[derive(Clone, Copy)]
pub struct Toggle<T: 'static> {
  pub key: &'static str,
  pub label: &'static str,
  pub variants: &'static [Variant<T>; 2],
}

impl<T: Copy + PartialEq> Schema for Toggle<T> {
  type Value = T;
  type Description = &'static [Variant<T>; 2];
  type Encoded = str;
  type Requirements = ();
  type Error = Unknown;

  fn describe(&self) -> Result<Self::Description, Never> {
    Ok(self.variants)
  }

  fn check(&self, value: &T) -> Result<(), Unknown> {
    Choices(self.variants).check(value)
  }

  fn read(&self, encoded: &str, _: &mut ()) -> Result<T, Unknown> {
    Choices(self.variants).read(encoded, &mut ())
  }

  fn write(&self, value: &T, _: &mut ()) -> Result<String, Unknown> {
    Choices(self.variants).write(value, &mut ())
  }
}

impl<T: Copy + PartialEq> Toggle<T> {
  pub fn preference(self, fallback: T) -> Result<crate::Preference<Self>, Never> {
    Ok(crate::Preference {
      key: self.key,
      schema: self,
      fallback,
    })
  }

  #[must_use = "store the validated choice"]
  pub fn choose<S: crate::Store>(self, next: T) -> impl Effect<(), Never, S> {
    move |store: &mut S| {
      let Ok(preference) = self.preference(next);
      preference.choose(next).run(store)
    }
  }
}

impl<T: Copy + PartialEq> console_core_schema::Structural for Toggle<T> {
  fn shape(&self) -> Result<console_core_schema::Shape, Never> {
    Choices(self.variants).shape()
  }
}
