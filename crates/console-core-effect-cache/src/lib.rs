//! A caller-owned lookup table with explicit admission and invalidation.

#![no_std]
#![forbid(unsafe_code)]

use console_core_never::Never;
use console_core_state_machine::portable::Effect;

pub struct Cache<K, V, const N: usize> {
  slots: [Option<(K, V)>; N],
}

#[derive(Debug, PartialEq, Eq)]
pub enum Failure<E> {
  Full,
  Provider(E),
}

impl<K: Eq, V, const N: usize> Cache<K, V, N> {
  pub const EMPTY: Self = Self {
    slots: [const { None }; N],
  };

  #[doc = "Supply authorization separately from loading. Hits also pay for the"]
  #[doc = "check. A full table refuses a miss before the provider starts loading."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn lookup<P: ?Sized, A, E>(
    &mut self,
    key: K,
    authorize: impl FnOnce(&mut P, &K) -> Result<(), E>,
    load: impl FnOnce(&mut P, &K) -> Result<V, E>,
    use_value: impl FnOnce(&V) -> A,
  ) -> impl Effect<A, Failure<E>, P> {
    move |provider: &mut P| {
      authorize(provider, &key).map_err(Failure::Provider)?;

      let hit = self
        .slots
        .iter()
        .flatten()
        .find(|(stored, _)| *stored == key);
      let value = match hit {
        Some((_, value)) => value,
        None => {
          let slot = self
            .slots
            .iter_mut()
            .find(|entry| entry.is_none())
            .ok_or(Failure::Full)?;
          let loaded = load(provider, &key).map_err(Failure::Provider)?;
          &slot.insert((key, loaded)).1
        }
      };
      Ok(use_value(value))
    }
  }

  #[doc = "Transfer ownership back to the caller for retirement."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn invalidate(key: K) -> impl Effect<Option<V>, Never, Self> {
    move |cache: &mut Self| {
      Ok(
        cache
          .slots
          .iter_mut()
          .find(|slot| matches!(slot, Some((stored, _)) if *stored == key))
          .and_then(Option::take)
          .map(|(_, value)| value),
      )
    }
  }
}
