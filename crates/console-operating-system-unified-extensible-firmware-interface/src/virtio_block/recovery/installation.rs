//! A marked QEMU volume with one approved program and immutable publication slots.
//! Only the installer marker permits provisioning. Publish the installed
//! marker last so a normal boot never repairs or replaces a damaged program.

use super::{
  Disk, EMPTY, Error, FIRST_SECTOR, RECORD_SECTOR, SELECTOR_SECTOR, Transfer, Volume,
  read_header, read_program,
};
use crate::virtio_block::LocalBlockStorage;
use alloc::vec::Vec;
use console_core_computer_concepts::Equality;
use console_core_state_machine::portable::Effect;
use console_operating_system_consoleos::publication;

const INSTALL: [u8; 8] = *b"CONS-IN1";
const INSTALLED: [u8; 8] = *b"CONS-OS1";

#[must_use = "provide the local block device to mount the installation"]
pub(crate) fn mount(approved: &[u8]) -> impl Effect<(Volume, Vec<u8>), Error, LocalBlockStorage> {
  move |_: &mut LocalBlockStorage| {
    match approved.len() {
      1..=4096 => {}
      _ => return Err(Error::Media(super::super::MediaError::UnapprovedImage)),
    }

    let mut disk = open(approved)?;
    let program = read_program(&mut disk, approved)?;
    let checked = validate(program, approved)?;
    Ok((publication::Volume(disk), checked))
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

fn install(disk: &mut Disk, approved: &[u8]) -> Result<(), Error> {
  let slot = disk.transfer(Transfer::Read(RECORD_SECTOR), EMPTY)?;

  match Equality::from(slot == EMPTY) {
    Equality::Equal => {}
    Equality::Unequal => return Err(Error::Media(super::super::MediaError::Record)),
  }

  #[cfg(feature = "native-network")]
  {
    use super::command::{COPY_BODY, COPY_SELECTOR};
    let body = disk.transfer(Transfer::Read(COPY_BODY), EMPTY)?;
    let selector = disk.transfer(Transfer::Read(COPY_SELECTOR), EMPTY)?;

    match (body, selector) {
      (EMPTY, EMPTY | publication::VACANT) => {}
      _ => return Err(Error::Media(super::super::MediaError::Record)),
    }

    let _empty = disk.transfer(Transfer::Write(COPY_SELECTOR), publication::VACANT)?;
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

  let _empty = disk.transfer(Transfer::Write(SELECTOR_SECTOR), publication::VACANT)?;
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

fn validate(program: Vec<u8>, approved: &[u8]) -> Result<Vec<u8>, Error> {
  match Equality::from(program == approved) {
    Equality::Equal => Ok(program),
    Equality::Unequal => Err(Error::Media(super::super::MediaError::UnapprovedImage)),
  }
}
