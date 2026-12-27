//! Scratch disk only. Publish the header after flushing the body. Consume it
//! durably before returning any state that can be dispatched a second time.
use super::{Error, Transfer, open};
use console_core_computer_concepts::Equality;
use console_core_never::Never;
use console_kernel::hibernation::{Checkpoint, Image, Invalid};
use console_operating_system_sleep::{Hibernate, Progress, Restore};

const FIXTURE: [u8; 8] = *b"CONS-HB1";
const HEADER: u64 = 8;
const BODY: u64 = HEADER + 1;
const EMPTY: [u8; 512] = [0; 512];

pub(crate) struct ScratchDisk<'a>(pub Checkpoint<'a>);

impl Hibernate for ScratchDisk<'_> {
  type Target = Image;
  type Error = Error;

  fn hibernate(&mut self, image: Image) -> Result<Progress, Error> {
    let header = image
      .header(&self.0)
      .map_err(|fault| Error::Media(super::super::MediaError::Image(fault)))?;
    let mut disk = open(FIXTURE)?;
    let previous = disk.transfer(Transfer::Read(HEADER), EMPTY)?;

    match Equality::from(previous == EMPTY) {
      Equality::Equal => {}
      Equality::Unequal => {
        return Err(Error::Media(super::super::MediaError::Image(
          Invalid::Contents,
        )));
      }
    }

    write_task(image, header, disk)
  }
}

fn write_task(image: Image, header: [u8; 512], mut disk: super::Disk) -> Result<Progress, Error> {
  for (number, sector) in (BODY..).zip(image.0) {
    let _written = disk.transfer(Transfer::Write(number), sector)?;
  }

  publish_task(header, disk)
}

fn publish_task(header: [u8; 512], mut disk: super::Disk) -> Result<Progress, Error> {
  let _flushed = disk.transfer(Transfer::Flush, EMPTY)?;
  let _published = disk.transfer(Transfer::Write(HEADER), header)?;
  let _committed = disk.transfer(Transfer::Flush, EMPTY)?;
  disk.device.close()?;
  Ok(Progress::Committed)
}

pub(crate) struct RestoredTask(Image);

impl RestoredTask {
  pub(crate) fn into_image(self) -> Result<Image, Never> {
    Ok(self.0)
  }
}

impl Restore for ScratchDisk<'_> {
  type Target = RestoredTask;
  type Error = Error;

  fn restore(&mut self) -> Result<Option<RestoredTask>, Error> {
    let mut disk = open(FIXTURE)?;
    let header = disk.transfer(Transfer::Read(HEADER), EMPTY)?;

    self.read_task(disk, header)
  }
}

impl<'a> ScratchDisk<'a> {
  fn read_task(
    &mut self,
    mut disk: super::Disk,
    header: [u8; 512],
  ) -> Result<Option<RestoredTask>, Error> {
    match Equality::from(header == EMPTY) {
      Equality::Equal => {
        disk.device.close()?;
        return Ok(None);
      }
      Equality::Unequal => {}
    }

    let mut image = Image([EMPTY; 10]);

    for (number, sector) in (BODY..).zip(&mut image.0) {
      let contents = disk.transfer(Transfer::Read(number), EMPTY)?;
      *sector = contents;
    }

    self.restore_task(disk, header, image)
  }
}

impl<'a> ScratchDisk<'a> {
  fn restore_task(
    &mut self,
    mut disk: super::Disk,
    header: [u8; 512],
    image: Image,
  ) -> Result<Option<RestoredTask>, Error> {
    image
      .verify(&self.0, &header)
      .map_err(|fault| Error::Media(super::super::MediaError::Image(fault)))?;
    let _consumed = disk.transfer(Transfer::Write(HEADER), EMPTY)?;
    let _flushed = disk.transfer(Transfer::Flush, EMPTY)?;
    disk.device.close()?;
    Ok(Some(RestoredTask(image)))
  }
}
