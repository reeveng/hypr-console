//! Mount validates both homes before admitting a seat. Single-record edits
//! and ordered journal sectors share one asynchronous publication queue.
mod volumes;
use super::{
  Disk, SectorData, Transfer,
  publication::{Outcome, Pending},
};
use crate::generation::appearance::{Preferences, Settings};
use crate::userspace::scheduled::{
  desktop::draft,
  probe::{Change, Package, Packages},
};
use console_core_number_conversion::index;
use console_core_state_machine::{Never, portable::Effect};
use console_operating_system_consoleos::files::{
  Configuration,
  directory::{Directory, Update},
  document::{DocumentReading, DocumentWriting, Receipt, Revision},
};
use console_operating_system_consoleos::login::{
  layout::Layout,
  seat::{Seat, User},
};
use console_program_contract::{
  configuration::{Error, File},
  services::storage::{Block, BlockReading, BlockSynchronization, BlockWriting},
};

pub(crate) struct Home {
  disk: Disk,
  pub(crate) seat: Seat,
  cache: Cache,
  volumes: volumes::Volumes,
  pending: Option<Write>,
}

struct Write {
  user: User,
  record: Record,
  sector: u64,
  data: SectorData,
  previous: SectorData,
  pending: Pending,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Record {
  Preferences,
  Draft,
  Probe,
  Directory,
  Display,
  Layout,
}

impl Record {
  fn first(self, user: User) -> Result<u64, Never> {
    let pair = match self {
      Self::Preferences => (8, 12),
      Self::Draft => (10, 14),
      Self::Probe => (24, 26),
      Self::Directory => (28, 30),
      Self::Display => (32, 34),
      Self::Layout => (36, 38),
    };
    Ok(match user {
      User::First => pair.0,
      User::Second => pair.1,
    })
  }
}

struct Cache {
  sectors: [Result<SectorData, Error>; 24],
}

impl Cache {
  fn offset(sector: u64) -> Result<u8, Error> {
    let offset = match sector {
      8..=15 => sector.checked_sub(8),
      24..=39 => sector.checked_sub(16),
      _ => None,
    }
    .ok_or(Error::InvalidData)?;
    u8::try_from(offset).map_err(|_| Error::InvalidData)
  }

  fn slot(&mut self, sector: u64) -> Result<&mut Result<SectorData, Error>, Error> {
    let offset = Self::offset(sector)?;
    let Ok(position) = index(offset);
    self.sectors.get_mut(position).ok_or(Error::InvalidData)
  }

  fn draft(&self, user: User) -> Result<Option<Revision>, Error> {
    let Ok(first) = Record::Draft.first(user);
    let mut snapshot = Configuration::open(Staging {
      cache: self,
      first,
      candidate: (),
    })?;
    snapshot.reopen()
  }

  fn open<'a>(
    &'a self,
    user: User,
    record: Record,
    candidate: &'a mut Option<(u64, SectorData)>,
  ) -> Result<Configuration<Staging<'a>>, Error> {
    let Ok(first) = record.first(user);
    Configuration::open(Staging {
      cache: self,
      first,
      candidate,
    })
  }

  fn validate(&mut self, user: User) -> Result<Option<u64>, Error> {
    let mut candidate = None;
    let mut settings = self.open(user, Record::Preferences, &mut candidate)?;
    let request = console_application_calculator_configuration::Request::Open;
    let _format =
      console_application_calculator_configuration::run(request).run(&mut settings)?;
    let revision = settings.revision()?;
    let _draft = self.draft(user)?;
    let mut probe = self.open(user, Record::Probe, &mut candidate)?;
    let _installed = Package::read(&mut probe)?;
    let mut display = self.open(user, Record::Display, &mut candidate)?;
    let _settings = Settings::read(&mut display)?;
    let mut layout = self.open(user, Record::Layout, &mut candidate)?;
    let _layout = Layout::read(&mut layout)?;
    Ok(revision)
  }
}

#[doc = "A confirmed snapshot has no candidate slot. Only the writer can stage a"]
#[doc = "replacement. Its flush cannot acknowledge durability to the caller."]
struct Staging<'a, Target = &'a mut Option<(u64, SectorData)>> {
  cache: &'a Cache,
  first: u64,
  candidate: Target,
}

impl<Target> Staging<'_, Target> {
  fn sector(&self, block: Block) -> Result<u64, Error> {
    match block {
      Block(0) => Ok(self.first),
      Block(1) => self.first.checked_add(1).ok_or(Error::InvalidData),
      Block(2..) => Err(Error::InvalidData),
    }
  }
}

impl<Target> BlockReading for Staging<'_, Target> {
  type Error = Error;

  fn read_blocks(&mut self, block: Block, into: &mut [u8]) -> Result<(), Error> {
    let sector = self.sector(block)?;
    let target = <&mut SectorData>::try_from(into).map_err(|_| Error::InvalidData)?;
    let offset = Cache::offset(sector)?;
    let Ok(position) = index(offset);
    let source = self.cache.sectors.get(position).ok_or(Error::InvalidData)?;
    let data = (*source)?;
    *target = data;
    Ok(())
  }
}

impl BlockWriting for Staging<'_> {
  type Error = Error;

  fn write_blocks(&mut self, block: Block, bytes: &[u8]) -> Result<(), Error> {
    self.candidate.is_none().then_some(()).ok_or(Error::Full)?;

    let sector = self.sector(block)?;
    let data = SectorData::try_from(bytes).map_err(|_| Error::InvalidData)?;
    *self.candidate = Some((sector, data));
    Ok(())
  }
}

impl<Target> BlockSynchronization for Staging<'_, Target> {
  type Error = Error;

  fn flush(&mut self) -> Result<(), Error> {
    Ok(())
  }
}

impl Home {
  pub(super) fn mount(mut disk: Disk, sector: &SectorData) -> Result<(Option<u64>, Self), Error> {
    let seat = Seat::open(sector)?;
    let mut cache = Cache {
      sectors: [Err(Error::Unavailable); 24],
    };

    for number in (8..=15).chain(24..=39) {
      let bytes = disk
        .transfer(Transfer::Read(number), super::EMPTY)
        .map_err(|_| Error::Unavailable)?;
      let slot = cache.slot(number)?;
      *slot = Ok(bytes);
    }

    let _confirmed = disk
      .transfer(Transfer::Flush, super::EMPTY)
      .map_err(|_| Error::DurabilityUnknown)?;
    let first = cache.validate(User::First)?;
    let second = cache.validate(User::Second)?;
    let volumes = volumes::Volumes::open(&mut disk, &cache)?;
    Ok((
      first.or(second),
      Self {
        disk,
        seat,
        cache,
        volumes,
        pending: None,
      },
    ))
  }

  fn owner(&self, record: Record) -> Result<User, Error> {
    let user = self.seat.home()?;

    let current = self.pending.as_ref().map(|job| (job.user, job.record));
    (current != Some((user, record)))
      .then_some(user)
      .ok_or(Error::Unavailable)
  }

  fn require_idle(&self) -> Result<(), Error> {
    self
      .pending
      .is_none()
      .then_some(())
      .ok_or(Error::Unavailable)
  }

  fn access<T>(
    &mut self,
    record: Record,
    operation: impl FnOnce(&mut Configuration<Staging<'_>>) -> Result<T, Error>,
  ) -> Result<T, Error> {
    let user = self.owner(record)?;
    let mut candidate = None;
    let mut file = self.cache.open(user, record, &mut candidate)?;
    let output = operation(&mut file)?;

    match candidate {
      Some((sector, data)) => self.stage_write(user, record, sector, data)?,
      None => {}
    }

    Ok(output)
  }

  fn stage_write(
    &mut self,
    user: User,
    record: Record,
    sector: u64,
    data: SectorData,
  ) -> Result<(), Error> {
    self.require_idle()?;
    let cached = self.cache.slot(sector)?;
    let previous = (*cached)?;
    let pending = self
      .disk
      .start_write(sector, data)
      .map_err(|_| Error::Unavailable)?;
    self.pending = Some(Write {
      user,
      record,
      sector,
      data,
      previous,
      pending,
    });
    Ok(())
  }

  pub(crate) fn busy(&self) -> Result<Option<Record>, Never> {
    Ok(self.pending.as_ref().map(|job| job.record))
  }

  pub(crate) fn progress(&mut self) -> Result<Option<(Record, Result<(), Error>)>, Never> {
    let job = match &mut self.pending {
      Some(active) => active,
      None => return Ok(None),
    };
    let result = match self
      .disk
      .advance(&mut job.pending, &job.data, &job.previous)
    {
      Ok(None) => return Ok(None),
      Ok(Some(outcome)) => Ok(outcome),
      Err(fault) => Err(fault),
    };

    match job.record {
      Record::Directory => {
        return Ok(match self.published(result) {
          Ok(None) => None,
          Ok(Some(())) => Some((Record::Directory, Ok(()))),
          Err(fault) => Some((Record::Directory, Err(fault))),
        });
      }
      Record::Preferences | Record::Draft | Record::Probe | Record::Display | Record::Layout => {}
    }

    let updated = self.cache.slot(job.sector).and_then(|slot| match result {
      Ok(Outcome::Published) => {
        *slot = Ok(job.data);
        Ok(())
      }
      Ok(Outcome::Preserved) => Err(Error::DurabilityUnknown),
      Err(_publication) => {
        *slot = Err(Error::DurabilityUnknown);
        Err(Error::DurabilityUnknown)
      }
    });
    let record = job.record;
    self.pending = None;
    Ok(Some((record, updated)))
  }
}

impl crate::generation::Formats for Home {
  fn configure(
    &mut self,
    request: console_application_calculator_configuration::Request,
  ) -> Result<console_application_calculator_configuration::Format, Error> {
    self.access(Record::Preferences, |file| {
      console_application_calculator_configuration::run(request).run(file)
    })
  }
}

impl draft::DocumentReading for Home {
  fn reopen(&mut self) -> Result<Option<Revision>, Error> {
    let user = self.owner(Record::Draft)?;
    self.cache.draft(user)
  }
}

impl draft::DocumentWriting for Home {
  fn save(&mut self, edit: Revision) -> Result<draft::Submission, Error> {
    let receipt = self.access(Record::Draft, |file| file.save(edit))?;

    match receipt {
      Receipt::Published => Ok(draft::Submission::Pending),
      Receipt::Recovered => Ok(draft::Submission::Ready(Receipt::Recovered)),
    }
  }
}

#[cfg(feature = "test-program")]
use crate::userspace::scheduled::probe::fixture;

#[cfg(feature = "test-program")]
impl fixture::Source for Disk {
  fn read_sector(&mut self, sector: u64) -> Result<[u8; 512], Error> {
    self
      .transfer(Transfer::Read(sector), super::EMPTY)
      .map_err(|_| Error::Unavailable)
  }
}

impl Packages for Home {
  #[cfg(feature = "test-program")]
  fn test_program<'page>(
    &mut self,
    page: &'page mut [u8; 4096],
  ) -> Result<fixture::Program<'page>, Error> {
    self.require_idle()?;
    fixture::load(page).run(&mut self.disk)
  }

  fn installed(&mut self) -> Result<Package, Error> {
    self.access(Record::Probe, |file| Package::read(file))
  }

  fn change(&mut self, command: Change) -> Result<Package, Error> {
    self.access(Record::Probe, |file| command.publish().run(file))
  }
}

impl crate::generation::SessionFiles for Home {
  fn seat(&mut self) -> &mut Seat {
    &mut self.seat
  }

  fn busy(&self) -> Result<Option<Record>, Never> {
    Home::busy(self)
  }

  fn progress(&mut self) -> Result<Option<(Record, Result<(), Error>)>, Never> {
    Home::progress(self)
  }

  fn saved_layout(&mut self) -> Result<Option<Layout>, Error> {
    self.access(Record::Layout, |file| Layout::read(file))
  }

  fn stage_layout(&mut self, layout: Layout) -> Result<(), Error> {
    self.access(Record::Layout, |file| layout.write(file))
  }
}

impl Preferences for Home {
  fn appearance(&mut self) -> Result<Settings, Error> {
    self.access(Record::Display, |file| Settings::read(file))
  }

  fn set_appearance(&mut self, value: Settings) -> Result<(), Error> {
    let Ok(bytes) = value.bytes();
    self.access(Record::Display, |file| file.replace(&bytes))
  }
}
