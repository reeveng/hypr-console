//! Drive configuration machines with one scoped record.

#![no_std]
#![forbid(unsafe_code)]

pub use console_core_effect_configuration_provider::{Error, File};

use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect<const N: usize> {
  Read,
  Replace([u8; N]),
}

impl<const N: usize> EffectDependencies for Effect<N> {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Configuration])
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reply<const N: usize> {
  Read(Result<Option<[u8; N]>, Error>),
  Replaced(Result<(), Error>),
}

impl<F: File, const N: usize> console_core_state_machine::portable::Effect<Reply<N>, Never, F>
  for Effect<N>
{
  fn run(self, record: &mut F) -> Result<Reply<N>, Never> {
    Ok(match self {
      Effect::Read => Reply::Read(record.read()),
      Effect::Replace(bytes) => Reply::Replaced(record.replace(&bytes)),
    })
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn run<MachineDriver, ConfigurationFile, const LENGTH: usize>(
  input: &MachineDriver::Input,
  limit: u32,
) -> impl console_core_state_machine::portable::Effect<
  MachineDriver::State,
  SingleTransition<MachineDriver::State, Effect<LENGTH>>,
  ConfigurationFile,
>
where
  MachineDriver: SingleEffectMachine<Effect = Effect<LENGTH>, Request = Reply<LENGTH>>,
  ConfigurationFile: File,
{
  MachineDriver::program(input, None, limit, core::convert::identity)
}
