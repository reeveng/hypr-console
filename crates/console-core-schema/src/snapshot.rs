//! Preserve the state machine's version, checksum and migration policy.
//! This adapter is optional so freestanding clients can omit snapshot support.
use super::{Never, Schema};
use alloc::vec::Vec;
use console_core_state_machine::{ParseError, SerializableMachine, Version, restore, snapshot};
use core::marker::PhantomData;

pub struct Snapshot<M>(PhantomData<fn() -> M>);

impl<M: SerializableMachine> Snapshot<M> {
  pub const SCHEMA: Self = Self(PhantomData);
}

impl<M: SerializableMachine> Schema for Snapshot<M> {
  type Value = M::State;
  type Encoded = [u8];
  type Requirements = ();
  type Error = ParseError;
  type Description = Version;

  fn describe(&self) -> Result<Version, Never> {
    Ok(M::VERSION)
  }

  fn check(&self, _: &M::State) -> Result<(), ParseError> {
    Ok(())
  }

  fn read(&self, data: &[u8], _: &mut ()) -> Result<M::State, ParseError> {
    restore::<M>(data)
  }

  fn write(&self, state: &M::State, _: &mut ()) -> Result<Vec<u8>, ParseError> {
    let Ok(bytes) = snapshot::<M>(state);
    let Ok(owned) = bytes.into_vec();
    Ok(owned)
  }
}
