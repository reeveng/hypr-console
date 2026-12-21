//! A capability for one configuration file in an application-owned namespace.

use core::fmt;

use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
  Full,
  InvalidData,
  Unavailable,
  DurabilityUnknown,
}

impl fmt::Display for Error {
  fn fmt(&self, into: &mut fmt::Formatter<'_>) -> fmt::Result {
    into.write_str(match self {
      Self::Full => "the configuration store is full",
      Self::InvalidData => "the saved configuration is invalid",
      Self::Unavailable => "the configuration store is unavailable",
      Self::DurabilityUnknown => "the configuration replacement could not be confirmed",
    })
  }
}

impl core::error::Error for Error {}

pub trait File {
  #[doc = "Read the complete record, or return `None` for an absent record."]
  #[doc = "Records of any length other than `N` return `InvalidData`."]
  fn read<const N: usize>(&mut self) -> Result<Option<[u8; N]>, Error>;

  #[doc = "Replace the complete record. Success means the replacement is durable."]
  #[doc = ""]
  #[doc = "If publication or durability cannot be confirmed, return"]
  #[doc = "`DurabilityUnknown`. Subsequent readers can see either complete record."]
  fn replace(&mut self, bytes: &[u8]) -> Result<(), Error>;
}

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

#[must_use = "this effect does nothing until it is run"]
pub fn run<MachineDriver, ConfigurationFile, const LENGTH: usize>(
  input: &MachineDriver::Input,
  limit: u32,
) -> impl crate::Effect<
  MachineDriver::State,
  SingleTransition<MachineDriver::State, Effect<LENGTH>>,
  ConfigurationFile,
>
where
  MachineDriver: SingleEffectMachine<Effect = Effect<LENGTH>, Request = Reply<LENGTH>>,
  ConfigurationFile: File,
{
  move |file: &mut ConfigurationFile| {
    let Ok(first) = MachineDriver::initialize(input, None);

    MachineDriver::run_portable_effects(first, limit, file, |effect| {
      move |record: &mut ConfigurationFile| {
        Ok(match effect {
          Effect::Read => Reply::Read(record.read()),
          Effect::Replace(bytes) => Reply::Replaced(record.replace(&bytes)),
        })
      }
    })
  }
}
