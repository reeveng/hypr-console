//! Validate the session disk before opening the active user’s files.
use super::{
  Disk, EMPTY, Effect, Error, SectorData, Transfer, Vec, files, open_disk, read_program,
  signature,
};
use crate::virtio_block::{LocalBlockStorage, MediaError};

#[doc = "The disposable preparation image has no user data. Wait for a new session header before admission."]
fn session_header(disk: &mut Disk, header: SectorData) -> Result<SectorData, Error> {
  match header.first_chunk::<8>() {
    Some(b"CONSWARM") => wait_for_session(disk),
    Some(_) | None => Ok(header),
  }
}

fn wait_for_session(disk: &mut Disk) -> Result<SectorData, Error> {
  let Ok(()) = crate::input::line(format_args!("ConsoleOS waiting for session disk"));

  for _ in 0..32_768 {
    let current = poll_header(disk)?;

    match current.first_chunk::<8>() {
      Some(b"CONSWARM") => {}
      Some(_) | None => return Ok(current),
    }
  }

  Err(Error::Media(MediaError::Record))
}

fn poll_header(disk: &mut Disk) -> Result<SectorData, Error> {
  for _ in 0..4096 {
    core::hint::spin_loop();
  }

  disk.transfer(Transfer::Read(0), EMPTY)
}

fn session_disk(approved: &[u8]) -> Result<Disk, Error> {
  console_operating_system_consoleos::login::validate_image(approved)
    .map_err(|_| Error::Media(MediaError::UnapprovedImage))?;
  let (mut disk, initial) = open_disk()?;
  let header = session_header(&mut disk, initial)?;
  console_operating_system_consoleos::mounts::validate(&header)
    .map_err(|_| Error::Media(MediaError::Record))?;
  directories(&mut disk)?;
  Ok(disk)
}

fn directories(disk: &mut Disk) -> Result<(), Error> {
  let sector = disk.transfer(Transfer::Read(2), EMPTY)?;
  let name = signature(&sector)?;
  (name == *b"APPS0005")
    .then_some(())
    .ok_or(Error::Media(MediaError::Record))
}

impl From<console_operating_system_consoleos::login::Refused> for Error {
  fn from(reason: console_operating_system_consoleos::login::Refused) -> Self {
    use console_operating_system_consoleos::login::Refused;

    match reason {
      Refused::Program => Error::Media(MediaError::UnapprovedImage),
      Refused::Settings(_) => Error::Media(MediaError::Record),
    }
  }
}

#[must_use = "provide the boot disk to validate and open the active home"]
pub(crate) fn mount_consoleos(
  approved: &[u8],
) -> impl Effect<
  (
    Vec<u8>,
    files::Home,
    console_operating_system_consoleos::login::Admission,
  ),
  Error,
  LocalBlockStorage,
> {
  move |_: &mut LocalBlockStorage| {
    let mut disk = session_disk(approved)?;
    let installed = read_program(&mut disk, approved)?;
    let sector = disk.transfer(Transfer::Read(1), EMPTY)?;
    let (admission, settings) =
      console_operating_system_consoleos::login::admit(approved, &installed, || {
        files::Home::mount(disk, &sector)
      })?;
    Ok((installed, settings, admission))
  }
}
