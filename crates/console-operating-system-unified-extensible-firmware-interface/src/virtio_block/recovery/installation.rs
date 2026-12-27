//! A marked QEMU volume with one approved program and one publication slot.
//! Only the installer marker permits provisioning. Publish the installed
//! marker last so a normal boot never repairs or replaces a damaged program.

use super::{
  Disk, Error, RECORD_SECTOR, SELECTOR_SECTOR, SectorData, Transfer, Volume, read_header, record,
};
use crate::virtio_block::LocalBlockStorage;
use alloc::vec::Vec;
use console_core_computer_concepts::Equality;
use console_core_state_machine::portable::Effect;

const INSTALL: [u8; 8] = *b"CONS-IN1";
const INSTALLED: [u8; 8] = *b"CONS-OS1";
const FIRST_SECTOR: u64 = 16;
const EMPTY: SectorData = [0; 512];

#[must_use]
pub(crate) fn mount(approved: &[u8]) -> impl Effect<(Volume, Vec<u8>), Error, LocalBlockStorage> {
  move |_: &mut LocalBlockStorage| {
    match approved.len() {
      1..=4096 => {}
      _ => return Err(Error::Media(super::super::MediaError::UnapprovedImage)),
    }

    let mut disk = open(approved)?;
    let program = read_program(&mut disk, approved)?;
    Ok((record::Volume(disk), program))
  }
}

fn open(approved: &[u8]) -> Result<Disk, Error> {
  let (mut disk, header) = read_header()?;

  match header {
    INSTALL => install(&mut disk, approved)?,
    INSTALLED => {}
    _ => return Err(Error::Media(super::super::MediaError::Record)),
  }

  Ok(disk)
}

#[cfg_attr(
  dylint_lib = "explicit066_no_heap_after_init",
  expect(
    explicit066_no_heap_after_init,
    reason = "the boot loader reserves at most one checked page for the installed image before scheduling"
  )
)]
fn read_program(disk: &mut Disk, approved: &[u8]) -> Result<Vec<u8>, Error> {
  let mut program = Vec::new();
  program
    .try_reserve_exact(approved.len())
    .map_err(|_| Error::SubmissionBudget)?;

  for (number, chunk) in (FIRST_SECTOR..).zip(approved.chunks(512)) {
    let sector = disk.transfer(Transfer::Read(number), EMPTY)?;
    let bytes = sector
      .get(..chunk.len())
      .ok_or(Error::Media(super::super::MediaError::UnapprovedImage))?;
    program.extend_from_slice(bytes);
  }

  validate(program, approved)
}

fn validate(program: Vec<u8>, approved: &[u8]) -> Result<Vec<u8>, Error> {
  match Equality::from(program == approved) {
    Equality::Equal => Ok(program),
    Equality::Unequal => Err(Error::Media(super::super::MediaError::UnapprovedImage)),
  }
}

fn install(disk: &mut Disk, approved: &[u8]) -> Result<(), Error> {
  let slot = disk.transfer(Transfer::Read(RECORD_SECTOR), EMPTY)?;

  match Equality::from(slot == EMPTY) {
    Equality::Equal => {}
    Equality::Unequal => return Err(Error::Media(super::super::MediaError::Record)),
  }

  write_program(disk, approved)?;
  activate(disk)
}

fn write_program(disk: &mut Disk, approved: &[u8]) -> Result<(), Error> {
  for (number, bytes) in (FIRST_SECTOR..).zip(approved.chunks(512)) {
    let mut sector = EMPTY;

    for (destination, source) in sector.iter_mut().zip(bytes) {
      *destination = *source;
    }

    let _written = disk.transfer(Transfer::Write(number), sector)?;
  }

  let _empty = disk.transfer(Transfer::Write(SELECTOR_SECTOR), record::VACANT)?;
  let _installed = disk.transfer(Transfer::Flush, EMPTY)?;
  Ok(())
}

fn activate(disk: &mut Disk) -> Result<(), Error> {
  let mut header = EMPTY;
  let prefix = header
    .first_chunk_mut::<8>()
    .ok_or(Error::Media(super::super::MediaError::Record))?;
  *prefix = INSTALLED;
  let _published = disk.transfer(Transfer::Write(0), header)?;
  let _committed = disk.transfer(Transfer::Flush, EMPTY)?;
  Ok(())
}
