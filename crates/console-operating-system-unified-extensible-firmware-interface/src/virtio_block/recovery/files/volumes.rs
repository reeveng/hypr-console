//! The boot supervisor alone can open both seat grants. Once admitted, the
//! active seat authorizes each new operation. The publication queue retains
//! only the initiating user's grant while draining an accepted change.
use super::{
  Block, BlockReading, BlockSynchronization, BlockWriting, Cache, Directory, Disk, Effect, Error,
  Home, Never, Outcome, Record, SectorData, Transfer, Update, User, Write,
};
use console_operating_system_consoleos::{
  files::{
    directory,
    versioned::{
      self, Volume,
      staged::{Batch, Writer},
    },
  },
  filesystem::{boot, folders},
};
use core::num::NonZeroU64;

pub(super) struct Volumes {
  first: Writer,
  second: Writer,
}

struct Grant<'a> {
  disk: &'a mut Disk,
  user: User,
}

impl BlockReading for Grant<'_> {
  type Error = Error;

  fn read_blocks(&mut self, block: Block, into: &mut [u8]) -> Result<(), Error> {
    let sector = boot::sector(self.user, block).map_err(|_| Error::InvalidData)?;
    let target: &mut SectorData = into.try_into().map_err(|_| Error::InvalidData)?;
    *target = self
      .disk
      .transfer(Transfer::Read(sector), [0; 512])
      .map_err(|_| Error::Unavailable)?;
    Ok(())
  }
}

impl BlockWriting for Grant<'_> {
  type Error = Error;

  fn write_blocks(&mut self, block: Block, bytes: &[u8]) -> Result<(), Error> {
    let sector = boot::sector(self.user, block).map_err(|_| Error::InvalidData)?;
    let data = SectorData::try_from(bytes).map_err(|_| Error::InvalidData)?;
    let _written = self
      .disk
      .transfer(Transfer::Write(sector), data)
      .map_err(|_| Error::DurabilityUnknown)?;
    Ok(())
  }
}

impl BlockSynchronization for Grant<'_> {
  type Error = Error;

  fn flush(&mut self) -> Result<(), Error> {
    let _durable = self
      .disk
      .transfer(Transfer::Flush, [0; 512])
      .map_err(|_| Error::DurabilityUnknown)?;
    Ok(())
  }
}

fn source(
  disk: &mut Disk,
  cache: &Cache,
  user: User,
  prefix: NonZeroU64,
) -> Result<Directory, Error> {
  let mut grant = Grant { disk, user };
  let active = boot::active(user, prefix)
    .run(&mut grant)
    .map_err(|_| Error::InvalidData)?;

  match active {
    Some(()) => {
      let Ok(empty) = Directory::empty();
      Ok(empty)
    }
    None => {
      let mut candidate = None;
      let mut legacy = cache.open(user, Record::Directory, &mut candidate)?;
      Directory::open(&mut legacy)
    }
  }
}

fn mount(
  disk: &mut Disk,
  user: User,
  prefix: NonZeroU64,
  legacy: &Directory,
) -> Result<Writer, Error> {
  let grant = Grant { disk, user };
  let mut volume = boot::mount(user, prefix, legacy, grant)
    .run(&mut ())
    .map_err(|_| Error::InvalidData)?;
  let Ok(owner) = boot::owner(user);
  let mut view = folders::local(&mut volume, owner).map_err(|_| Error::InvalidData)?;
  let _valid = directory::read()
    .run(&mut view)
    .map_err(|_| Error::InvalidData)?;
  let (_grant, writer) = volume.into_staged().map_err(|_| Error::Full)?;
  Ok(writer)
}

impl Volumes {
  #[doc = "Validate both frozen inputs before granting the first write."]
  pub(super) fn open(disk: &mut Disk, cache: &Cache) -> Result<Self, Error> {
    let header = disk
      .transfer(Transfer::Read(boot::HEADER), [0; 512])
      .map_err(|_| Error::Unavailable)?;
    let prefix = boot::prefix(&header).map_err(|_| Error::InvalidData)?;
    let a = source(disk, cache, User::First, prefix)?;
    let b = source(disk, cache, User::Second, prefix)?;
    let first = mount(disk, User::First, prefix, &a)?;
    let second = mount(disk, User::Second, prefix, &b)?;
    Ok(Self { first, second })
  }

  fn writer(&mut self, user: User) -> Result<&mut Writer, Never> {
    Ok(match user {
      User::First => &mut self.first,
      User::Second => &mut self.second,
    })
  }
}

impl directory::Folders for Home {
  type Failure = folders::Failure<versioned::Error>;

  fn directory(&mut self) -> Result<Directory, Self::Failure> {
    let user = self.owner(Record::Directory)?;
    let Ok(owner) = boot::owner(user);
    let Ok(writer) = self.volumes.writer(user);
    writer.access(|volume: &mut Volume<Batch>| {
      let mut view = folders::local(volume, owner)?;
      directory::read().run(&mut view)
    })
  }

  fn stage(&mut self, change: Update<'_>) -> Result<(), Self::Failure> {
    let user = self.owner(Record::Directory)?;
    self.require_idle()?;
    let Ok(owner) = boot::owner(user);
    let Ok(writer) = self.volumes.writer(user);
    writer.access(|volume: &mut Volume<Batch>| {
      let mut view = folders::local(volume, owner)?;
      directory::stage(change).run(&mut view)
    })?;
    let job = submit(&mut self.disk, user, writer)?;
    self.pending = Some(job);
    Ok(())
  }
}

fn submit(disk: &mut Disk, user: User, writer: &mut Writer) -> Result<Write, versioned::Error> {
  match start(disk, user, writer) {
    Ok(job) => Ok(job),
    Err(fault) => {
      let Ok(()) = writer.seal();
      Err(fault)
    }
  }
}

#[doc = "Any rejected sector seals the whole candidate, even on a verified zero."]
fn start(disk: &mut Disk, user: User, writer: &Writer) -> Result<Write, versioned::Error> {
  let queued = writer.pending()?;
  let next = queued.ok_or(versioned::Error::Corrupt)?;
  let sector = boot::sector(user, next.block).map_err(|_| versioned::Error::OutOfRange)?;
  let pending = disk
    .start_write(sector, next.data)
    .map_err(|_| versioned::Error::Uncertain)?;
  Ok(Write {
    user,
    record: Record::Directory,
    sector,
    data: next.data,
    previous: [0; 512],
    pending,
  })
}

fn confirm(writer: &mut Writer, job: &Write) -> Result<(), versioned::Error> {
  let pending = writer.pending()?;
  let sector = pending.ok_or(versioned::Error::Stale)?;
  let expected =
    boot::sector(job.user, sector.block).map_err(|_| versioned::Error::OutOfRange)?;
  (expected == job.sector)
    .then_some(())
    .ok_or(versioned::Error::Stale)?;
  writer.confirmed(sector.block)
}

impl Home {
  pub(super) fn published(
    &mut self,
    outcome: Result<Outcome, super::super::Error>,
  ) -> Result<Option<()>, Error> {
    let job = self.pending.take().ok_or(Error::Unavailable)?;
    let Ok(writer) = self.volumes.writer(job.user);
    let confirmed = match outcome {
      Ok(Outcome::Published) => confirm(writer, &job),
      Ok(Outcome::Preserved) => Err(versioned::Error::Uncertain),
      Err(_publication) => Err(versioned::Error::Uncertain),
    };

    match confirmed {
      Ok(()) => {}
      Err(_unconfirmed) => {
        let Ok(()) = writer.seal();
        return Err(Error::DurabilityUnknown);
      }
    }

    let pending = writer.pending().map_err(|_| Error::DurabilityUnknown)?;

    match pending {
      None => Ok(Some(())),
      Some(_) => {
        let next =
          submit(&mut self.disk, job.user, writer).map_err(|_| Error::DurabilityUnknown)?;
        self.pending = Some(next);
        Ok(None)
      }
    }
  }
}
