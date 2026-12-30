//! One versioned record per key. A provider must check current authority,
//! compare the version and confirm durable replacement atomically.

#![no_std]
#![forbid(unsafe_code)]

pub use console_core_state_machine::checkpoint::{Checkpoint, Coverage, Record};
use console_core_state_machine::portable::Effect;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stored<T> {
  pub revision: u64,
  pub value: T,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure<E> {
  Conflict,
  Exhausted,
  Provider(E),
}

#[doc = "The smallest revision a replacement can use. Check before dispatching work that requires a durable receipt."]
pub fn next_revision<E>(previous: Option<u64>) -> Result<u64, Failure<E>> {
  match previous {
    None => Ok(1),
    Some(number) => number.checked_add(1).ok_or(Failure::Exhausted),
  }
}

#[doc = "Scope keys to a single authority. Check its current grant on each read and replacement."]
#[doc = "None requires an absent record. Some requires that exact revision."]
#[doc = "Each commit assigns a strictly greater revision. A record at u64::MAX is terminal."]
#[doc = "Return Conflict without writing on a mismatch. A provider failure may mean an uncertain commit."]
pub trait Store<K, T> {
  type Error;

  fn read(&mut self, key: &K) -> Result<Option<Stored<T>>, Self::Error>;

  fn replace(
    &mut self,
    key: &K,
    previous: Option<u64>,
    value: T,
  ) -> Result<(), Failure<Self::Error>>;
}

#[must_use = "this effect does nothing until it is run"]
pub fn load<K, T, P: Store<K, T>>(
  key: &K,
) -> impl Effect<Option<Stored<T>>, Failure<P::Error>, P> {
  move |store: &mut P| store.read(key).map_err(Failure::Provider)
}

#[must_use = "this effect does nothing until it is run"]
pub fn commit<K, T, P: Store<K, T>>(
  key: &K,
  previous: Option<u64>,
  value: T,
) -> impl Effect<(), Failure<P::Error>, P> {
  move |store: &mut P| store.replace(key, previous, value)
}
