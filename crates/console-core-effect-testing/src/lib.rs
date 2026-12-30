//! Deterministic providers with no process state or ambient authority.

#![no_std]
#![forbid(unsafe_code)]

use console_core_effect_environment::Environment;
use console_core_effect_persistence::{Failure, Store, Stored, next_revision};
use console_core_state_machine::Never;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Denied;

pub struct Variables<'a>(pub &'a [(&'a str, Option<&'a str>)]);

impl<'a> Environment for Variables<'a> {
  type Value = &'a str;
  type Error = Denied;

  fn lookup(&mut self, name: &str) -> Result<Option<Self::Value>, Denied> {
    self
      .0
      .iter()
      .find(|(key, _)| *key == name)
      .map(|(_, value)| *value)
      .ok_or(Denied)
  }
}

struct Slot<K, T> {
  key: K,
  record: Option<Stored<T>>,
  access: Access,
}

#[derive(Clone, Copy)]
enum Access {
  Granted,
  Revoked,
}

#[doc = "Reserve N slots on the caller's stack. Each access checks at most N keys."]
#[doc = "The owner retains revoked records, so late writes cannot reclaim their slots."]
#[doc = "For testing only. State survives a simulated restart if the owner keeps this value."]
pub struct Memory<K, T, const N: usize = 1> {
  slots: [Slot<K, T>; N],
}

impl<K, T> Memory<K, T> {
  pub fn empty(key: K) -> Result<Self, Never> {
    Self::granted([key])
  }

  #[doc = "Resume a deterministic test from an existing durable record."]
  pub fn restored(key: K, record: Stored<T>) -> Result<Self, Never> {
    Ok(Self {
      slots: [Slot {
        key,
        record: Some(record),
        access: Access::Granted,
      }],
    })
  }
}

impl<K, T, const N: usize> Memory<K, T, N> {
  pub fn granted(keys: [K; N]) -> Result<Self, Never> {
    Ok(Self {
      slots: keys.map(|key| Slot {
        key,
        record: None,
        access: Access::Granted,
      }),
    })
  }
}

impl<K: Eq, T, const N: usize> Memory<K, T, N> {
  fn find(&mut self, key: &K) -> Result<&mut Slot<K, T>, Denied> {
    let slot = self
      .slots
      .iter_mut()
      .find(|slot| &slot.key == key)
      .ok_or(Denied)?;

    match slot.access {
      Access::Granted => Ok(slot),
      Access::Revoked => Err(Denied),
    }
  }

  pub fn revoke(&mut self, key: &K) -> Result<(), Denied> {
    let slot = self.find(key)?;
    slot.access = Access::Revoked;
    Ok(())
  }
}

impl<K: Eq, T: Copy, const N: usize> Store<K, T> for Memory<K, T, N> {
  type Error = Denied;

  fn read(&mut self, key: &K) -> Result<Option<Stored<T>>, Denied> {
    let slot = self.find(key)?;
    Ok(slot.record)
  }

  fn replace(&mut self, key: &K, previous: Option<u64>, value: T) -> Result<(), Failure<Denied>> {
    let slot = self.find(key).map_err(Failure::Provider)?;

    (slot.record.map(|entry| entry.revision) == previous)
      .then_some(())
      .ok_or(Failure::Conflict)?;
    let revision = next_revision(previous)?;
    slot.record = Some(Stored { revision, value });
    Ok(())
  }
}
