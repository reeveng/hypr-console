//! A cold launch can place the two built-in views once. The durable
//! format has no slot for commands, live handles or unsaved text.
use console_core_never::Never;
use console_program_contract::configuration::{Error, File};

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Desk {
  #[default]
  First,
  Second,
}

impl Desk {
  pub fn other(self) -> Result<Self, Never> {
    Ok(match self {
      Self::First => Self::Second,
      Self::Second => Self::First,
    })
  }
}

impl TryFrom<u8> for Desk {
  type Error = Error;

  fn try_from(value: u8) -> Result<Self, Error> {
    match value {
      1 => Ok(Self::First),
      2 => Ok(Self::Second),
      _ => Err(Error::InvalidData),
    }
  }
}

impl From<Desk> for u8 {
  fn from(value: Desk) -> Self {
    match value {
      Desk::First => 1,
      Desk::Second => 2,
    }
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
  editor: Desk,
  reader: Desk,
  scroll: u8,
}

impl TryFrom<[u8; 3]> for Layout {
  type Error = Error;

  fn try_from([editor, reader, scroll]: [u8; 3]) -> Result<Self, Error> {
    let first = Desk::try_from(editor)?;
    let second = Desk::try_from(reader)?;
    Self::new(first, second, scroll)
  }
}

impl Layout {
  pub fn new(editor: Desk, reader: Desk, scroll: u8) -> Result<Self, Error> {
    match scroll {
      0..=2 => Ok(Self {
        editor,
        reader,
        scroll,
      }),
      _ => Err(Error::InvalidData),
    }
  }

  pub fn placement(self) -> Result<(Desk, Desk, u8), Never> {
    Ok((self.editor, self.reader, self.scroll))
  }

  pub fn read(record: &mut impl File) -> Result<Option<Self>, Error> {
    let bytes = record.read::<3>()?;
    bytes.map(Self::try_from).transpose()
  }

  pub fn write(self, record: &mut impl File) -> Result<(), Error> {
    let bytes = [u8::from(self.editor), u8::from(self.reader), self.scroll];
    record.replace(&bytes)
  }
}

pub trait Layouts {
  fn saved_layout(&mut self) -> Result<Option<Layout>, Error>;

  fn save_layout(&mut self, layout: Layout) -> Result<(), Error>;
}

#[derive(Clone, Copy, Default)]
pub enum Views {
  #[default]
  Fresh,
  Live,
}

#[derive(PartialEq, Eq, Debug)]
pub enum Restore {
  KeepLive,
  NoLayout,
  Open(Layout),
}

impl Views {
  pub fn decide(self, checkpoint: Option<Layout>) -> Result<Restore, Never> {
    Ok(match (self, checkpoint) {
      (Self::Live, _) => Restore::KeepLive,
      (Self::Fresh, None) => Restore::NoLayout,
      (Self::Fresh, Some(layout)) => Restore::Open(layout),
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn all_placements_are_inert_after_first_use() -> Result<(), Error> {
    let mut accepted = 0u32;

    for first in 0..=3 {
      for second in 0..=3 {
        for page in 0..=255 {
          match Layout::try_from([first, second, page]) {
            Ok(layout) => {
              let count = accepted.checked_add(1).ok_or(Error::InvalidData)?;
              accepted = count;
              assert_eq!(Views::Fresh.decide(Some(layout)), Ok(Restore::Open(layout)));
              assert_eq!(Views::Live.decide(Some(layout)), Ok(Restore::KeepLive));
            }
            Err(error) => assert_eq!(error, Error::InvalidData),
          }
        }
      }
    }

    assert_eq!(accepted, 12);
    assert_eq!(Views::Fresh.decide(None), Ok(Restore::NoLayout));
    assert_eq!(Views::Live.decide(None), Ok(Restore::KeepLive));
    Ok(())
  }
}
