//! Only the installed slot changes here. Already running tasks keep their
//! private page. Each mutation reads the current slot, replaces it at most
//! once and confirms the requested version from the same file capability.
use console_core_state_machine::{Never, portable::Effect};
use console_program_contract::configuration::{Error, File};

type Image = [u8; 9];

#[doc = "Each image returns a version through int 0x80 and loops back on resume."]
const FIRST: Image = [0xb8, 1, 0, 0, 0, 0xcd, 0x80, 0xeb, 0xf7];
const SECOND: Image = [0xb8, 2, 0, 0, 0, 0xcd, 0x80, 0xeb, 0xf7];
const ABSENT: Image = [0; 9];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Package {
  Empty,
  First,
  Second,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Change {
  Install,
  Update,
  Uninstall,
}

impl Package {
  pub(super) fn image(self) -> Result<Image, Never> {
    Ok(match self {
      Self::Empty => ABSENT,
      Self::First => FIRST,
      Self::Second => SECOND,
    })
  }

  pub(crate) fn read(record: &mut impl File) -> Result<Self, Error> {
    let stored = record.read()?;

    match stored {
      None | Some(ABSENT) => Ok(Self::Empty),
      Some(FIRST) => Ok(Self::First),
      Some(SECOND) => Ok(Self::Second),
      Some(_) => Err(Error::InvalidData),
    }
  }

  fn transition(self, command: Change) -> Result<Self, Error> {
    match (self, command) {
      (Self::Empty, Change::Install) => Ok(Self::First),
      (Self::First, Change::Update) => Ok(Self::Second),
      (Self::First | Self::Second, Change::Uninstall) => Ok(Self::Empty),
      (Self::Empty, Change::Update | Change::Uninstall)
      | (Self::First | Self::Second, Change::Install)
      | (Self::Second, Change::Update) => Err(Error::Unavailable),
    }
  }
}

impl Change {
  #[must_use = "provide the active user's installed package record"]
  pub(crate) fn publish<F: File>(self) -> impl Effect<Package, Error, F> {
    move |record: &mut F| {
      let installed = Package::read(record)?;
      let candidate = installed.transition(self)?;
      let Ok(bytes) = candidate.image();
      record.replace(&bytes)?;
      let observed = Package::read(record)?;
      (observed == candidate)
        .then_some(observed)
        .ok_or(Error::DurabilityUnknown)
    }
  }
}
