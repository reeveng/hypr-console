//! A trusted installation owner assigns a unique nonzero 64-bit prefix and
//! one exclusive two-sector configuration grant. Never fork, roll back or
//! recycle the grant or prefix. If both sectors are lost, retire the prefix.
//! Checksums detect damage but cannot distinguish a restored old disk image.
//!
//! The high half of each namespace identifies the installation. The low half
//! counts reservations. Revisions 1 and 2 establish the two slots before
//! issuing anything. This keeps the loss of the first issued record from
//! looking like a valid single-slot initial configuration.
//!
//! The driver checks live access and bounds each transfer. Mount reads two
//! sectors and recovery confirms the last write. A reservation needs one
//! sector write and flush, plus one extra pair for the first reservation.
//! The issuer owns the fixed-size counter. Each volume needs a disjoint grant.

use super::{BlockDevice, Error, Never, Volume, header};
use crate::{Configuration, Record};
use console_core_effect::portable::Effect;
use console_program_contract::{
  configuration::{self, File},
  services::storage::{self, Block},
};
use core::num::NonZeroU64;

const MAGIC: [u8; 8] = *b"VNSP-001";

pub struct Namespaces<D> {
  prefix: NonZeroU64,
  counter: Configuration<D>,
}

impl From<configuration::Error> for Error {
  fn from(error: configuration::Error) -> Self {
    match error {
      configuration::Error::InvalidData => Self::Corrupt,
      configuration::Error::DurabilityUnknown => Self::Uncertain,
      configuration::Error::Unavailable => Self::Unavailable,
      configuration::Error::Full => Self::IdentityExhausted,
    }
  }
}

fn read_slot(
  device: &mut impl BlockDevice,
  block: Block,
  prefix: NonZeroU64,
) -> Result<Option<Record>, Error> {
  let mut sector = [0; 512];
  storage::read_blocks(block, &mut sector)
    .run(device)
    .map_err(|_| Error::Unavailable)?;
  let slot = Record::decode(sector)?;

  match slot {
    None => Ok(None),
    Some(record) => {
      let bytes = record.bytes()?;
      let (tag, origin) = bytes.split_first_chunk::<8>().ok_or(Error::Corrupt)?;
      let encoded: [u8; 8] = origin.try_into().map_err(|_| Error::Corrupt)?;

      (*tag == MAGIC).then_some(()).ok_or(Error::Corrupt)?;
      (u64::from_be_bytes(encoded) == prefix.get())
        .then_some(Some(record))
        .ok_or(Error::WrongNamespace)
    }
  }
}

impl<D: BlockDevice> Namespaces<D> {
  #[doc = "Claim an empty grant once. Use a fresh prefix for every new installation."]
  pub fn initialize(device: D, prefix: NonZeroU64) -> Result<Self, Error> {
    let counter = Configuration::open(device)?;

    let revision = counter.revision()?;

    match revision {
      Some(_) => Err(Error::AlreadyFormatted),
      None => {
        let mut issuer = Self { prefix, counter };
        issuer.advance()?;
        Ok(issuer)
      }
    }
  }

  #[doc = "Verify both surviving slots belong to this origin. Never initialize on absence."]
  pub fn recover(mut device: D, prefix: NonZeroU64) -> Result<Self, Error> {
    let even = read_slot(&mut device, Block(0), prefix)?;
    let odd = read_slot(&mut device, Block(1), prefix)?;
    let selected = crate::select(even, odd)?;
    let current = crate::confirm(&mut device, selected)?;

    match current {
      None => Err(Error::Unformatted),
      Some(record) => Ok(Self {
        prefix,
        counter: Configuration {
          device,
          current: Ok(Some(record)),
        },
      }),
    }
  }

  fn advance(&mut self) -> Result<(), Error> {
    let mut bytes = [0; 16];
    let (tag, origin) = bytes.split_first_chunk_mut::<8>().ok_or(Error::Corrupt)?;
    *tag = MAGIC;
    let prefix = origin.first_chunk_mut::<8>().ok_or(Error::Corrupt)?;
    *prefix = self.prefix.get().to_be_bytes();
    self.counter.replace(&bytes)?;
    Ok(())
  }

  fn revision(&self) -> Result<u64, Error> {
    let current = self.counter.revision()?;
    current.ok_or(Error::Corrupt)
  }

  fn origin(&self) -> Result<u128, Never> {
    Ok(u128::from(self.prefix.get()).wrapping_shl(u64::BITS))
  }

  #[doc = "The latest durable reservation may refer to a failed or uncertain format."]
  #[doc = "Use it for immediate reconciliation before attempting another format."]
  pub fn last_reserved(&self) -> Result<Option<u128>, Error> {
    let revision = self.revision()?;

    match revision {
      0 => Err(Error::Corrupt),
      1 | 2 => Ok(None),
      _ => {
        let serial = revision.checked_sub(2).ok_or(Error::Corrupt)?;
        let Ok(origin) = self.origin();
        Ok(Some(origin | u128::from(serial)))
      }
    }
  }

  fn reserve(&mut self) -> Result<u128, Error> {
    let revision = self.revision()?;

    match revision {
      0 => return Err(Error::Corrupt),
      1 => self.advance()?,
      u64::MAX => return Err(Error::IdentityExhausted),
      _ => {}
    }

    self.advance()?;
    let reserved = self.last_reserved()?;
    reserved.ok_or(Error::Corrupt)
  }

  pub fn into_device(self) -> Result<D, Never> {
    Ok(self.counter.device)
  }
}

#[doc = "Reserve durably before touching the target. A failed format consumes its"]
#[doc = "namespace. A lost counter acknowledgment seals the issuer until recovery."]
#[must_use = "run with the installation's exclusive namespace issuer"]
pub fn format<D: BlockDevice, Counter: BlockDevice>(
  device: D,
  blocks: u64,
) -> impl Effect<Volume<D>, Error, Namespaces<Counter>> {
  move |issuer: &mut Namespaces<Counter>| {
    let Ok(origin) = issuer.origin();
    let _geometry = header(origin, blocks)?;
    let namespace = issuer.reserve()?;
    Volume::format(device, namespace, blocks)
  }
}
