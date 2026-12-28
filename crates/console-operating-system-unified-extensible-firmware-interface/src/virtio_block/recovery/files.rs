//! Open fresh two-sector capabilities from a single serialized queue. A
//! replacement service always rereads both sectors before accepting a retry.
use super::{Disk, Pair};
use crate::generation::appearance::{Preferences, Settings};
use crate::userspace::scheduled::probe::{Change, Package, Packages};
use console_operating_system_consoleos::files::{
  Configuration,
  directory::{Directory, Folders},
  document::{Documents, Receipt, Revision},
};
use console_operating_system_consoleos::login::layout::{Layout, Layouts};
use console_program_contract::configuration::{Error, File};

use console_core_state_machine::portable::Effect;
use console_operating_system_consoleos::login::seat::{Seat, User};

pub(crate) struct Home {
  disk: Disk,
  pub(crate) seat: Seat,
}

#[derive(Clone, Copy)]
struct Record {
  first_user: (u64, u64),
  second_user: (u64, u64),
}

impl Record {
  const PREFERENCES: Self = Self {
    first_user: (8, 9),
    second_user: (12, 13),
  };
  const DRAFT: Self = Self {
    first_user: (10, 11),
    second_user: (14, 15),
  };
  const PROBE: Self = Self {
    first_user: (24, 25),
    second_user: (26, 27),
  };
  const DIRECTORY: Self = Self {
    first_user: (28, 29),
    second_user: (30, 31),
  };
  const DISPLAY: Self = Self {
    first_user: (32, 33),
    second_user: (34, 35),
  };
  const LAYOUT: Self = Self {
    first_user: (36, 37),
    second_user: (38, 39),
  };
}

impl Home {
  pub(super) fn mount(mut disk: Disk, sector: &[u8; 512]) -> Result<(Option<u64>, Self), Error> {
    let seat = Seat::open(sector)?;
    let first = validate(&mut disk, User::First)?;
    let second = validate(&mut disk, User::Second)?;
    Ok((first.or(second), Self { disk, seat }))
  }

  fn file(&mut self, record: Record) -> Result<Configuration<Pair<'_>>, Error> {
    let user = self.seat.home()?;
    scoped(&mut self.disk, user, record)
  }
}

fn scoped(disk: &mut Disk, user: User, record: Record) -> Result<Configuration<Pair<'_>>, Error> {
  let (first, second) = match user {
    User::First => record.first_user,
    User::Second => record.second_user,
  };
  Configuration::open(Pair {
    disk,
    first,
    second,
  })
}

fn validate(disk: &mut Disk, user: User) -> Result<Option<u64>, Error> {
  let mut settings = scoped(disk, user, Record::PREFERENCES)?;
  let request = console_application_calculator_configuration::Request::Open;
  let _format = console_application_calculator_configuration::run(request).run(&mut settings)?;
  let revision = settings.revision()?;
  validate_files(disk, user)?;
  validate_desktop(disk, user)?;
  Ok(revision)
}

fn validate_files(disk: &mut Disk, user: User) -> Result<(), Error> {
  let mut draft = scoped(disk, user, Record::DRAFT)?;
  let _revision = draft.reopen()?;
  let mut probe = scoped(disk, user, Record::PROBE)?;
  let _installed = Package::read(&mut probe)?;
  let mut directory = scoped(disk, user, Record::DIRECTORY)?;
  Directory::open(&mut directory).map(|_| ())
}

fn validate_desktop(disk: &mut Disk, user: User) -> Result<(), Error> {
  let mut display = scoped(disk, user, Record::DISPLAY)?;
  let _settings = Settings::read(&mut display)?;
  let mut layout = scoped(disk, user, Record::LAYOUT)?;
  Layout::read(&mut layout).map(|_| ())
}

impl File for Home {
  fn read<const N: usize>(&mut self) -> Result<Option<[u8; N]>, Error> {
    let mut record = self.file(Record::PREFERENCES)?;
    record.read()
  }

  fn replace(&mut self, bytes: &[u8]) -> Result<(), Error> {
    let mut record = self.file(Record::PREFERENCES)?;
    record.replace(bytes)
  }
}

impl Documents for Home {
  fn reopen(&mut self) -> Result<Option<Revision>, Error> {
    let mut record = self.file(Record::DRAFT)?;
    record.reopen()
  }

  fn save(&mut self, edit: Revision) -> Result<Receipt, Error> {
    let mut record = self.file(Record::DRAFT)?;
    record.save(edit)
  }
}

#[cfg(feature = "consoleos-test")]
use crate::userspace::scheduled::probe::fixture;

#[cfg(feature = "consoleos-test")]
impl fixture::Source for Disk {
  fn read_sector(&mut self, sector: u64) -> Result<[u8; 512], Error> {
    self
      .transfer(super::Transfer::Read(sector), super::EMPTY)
      .map_err(|_| Error::Unavailable)
  }
}

impl Packages for Home {
  #[cfg(feature = "consoleos-test")]
  fn test_program<'page>(
    &mut self,
    page: &'page mut [u8; 4096],
  ) -> Result<fixture::Program<'page>, Error> {
    fixture::load(page).run(&mut self.disk)
  }

  fn installed(&mut self) -> Result<Package, Error> {
    let mut record = self.file(Record::PROBE)?;
    Package::read(&mut record)
  }

  fn change(&mut self, command: Change) -> Result<Package, Error> {
    let mut record = self.file(Record::PROBE)?;
    command.publish().run(&mut record)
  }
}

impl Folders for Home {
  fn directory(&mut self) -> Result<Directory, Error> {
    let mut record = self.file(Record::DIRECTORY)?;
    Directory::open(&mut record)
  }

  fn commit(&mut self, next: Directory) -> Result<(), Error> {
    let mut record = self.file(Record::DIRECTORY)?;
    next.write(&mut record)
  }
}

impl Preferences for Home {
  fn appearance(&mut self) -> Result<Settings, Error> {
    let mut record = self.file(Record::DISPLAY)?;
    Settings::read(&mut record)
  }

  fn set_appearance(&mut self, value: Settings) -> Result<(), Error> {
    let mut record = self.file(Record::DISPLAY)?;
    let Ok(bytes) = value.bytes();
    record.replace(&bytes)
  }
}

impl Layouts for Home {
  fn saved_layout(&mut self) -> Result<Option<Layout>, Error> {
    let mut record = self.file(Record::LAYOUT)?;
    Layout::read(&mut record)
  }

  fn save_layout(&mut self, layout: Layout) -> Result<(), Error> {
    let mut record = self.file(Record::LAYOUT)?;
    layout.write(&mut record)
  }
}
