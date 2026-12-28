//! The native test owns the third code slot only while Probe is closed.
//! Validate the test header before reading the payload. A failed transfer
//! cannot hand out an executable slice, even if the caller reuses the page.
use console_core_number_conversion::index;
use console_core_state_machine::{Never, portable::Effect};
use console_program_contract::configuration::Error;

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Program<'page> {
  code: &'page [u8],
  offset: u16,
}

impl<'page> Program<'page> {
  pub(super) fn parts(self) -> Result<(&'page [u8], u64), Never> {
    Ok((self.code, u64::from(self.offset)))
  }
}

pub(crate) trait Source {
  fn read_sector(&mut self, sector: u64) -> Result<[u8; 512], Error>;
}

struct Header {
  size: u16,
  offset: u16,
}

impl Header {
  fn parse(bytes: &[u8; 512]) -> Result<Self, Error> {
    let payload = bytes.strip_prefix(b"COSTEST1").ok_or(Error::InvalidData)?;
    let &[a, b, c, d] = payload.first_chunk::<4>().ok_or(Error::InvalidData)?;
    let size = u16::from_le_bytes([a, b]);
    let offset = u16::from_le_bytes([c, d]);

    match (size, offset < size) {
      (1..=4096, true) => Ok(Self { size, offset }),
      _ => Err(Error::InvalidData),
    }
  }
}

#[must_use = "supply the disk containing the test fixture"]
pub(crate) fn load<S: Source>(page: &mut [u8; 4096]) -> impl Effect<Program<'_>, Error, S> {
  move |source: &mut S| {
    let destination = page;
    let raw = source.read_sector(64)?;
    let header = Header::parse(&raw)?;
    let (blocks, _) = destination.as_chunks_mut::<512>();

    for (number, block) in (65..).zip(blocks) {
      let bytes = source.read_sector(number)?;
      *block = bytes;
    }

    let Ok(size) = index(header.size);
    let code = destination.get(..size).ok_or(Error::InvalidData)?;
    Ok(Program {
      code,
      offset: header.offset,
    })
  }
}
