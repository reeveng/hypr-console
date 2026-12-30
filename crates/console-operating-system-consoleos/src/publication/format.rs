//! Sector format shared by the publication schema and the freestanding
//! filesystem process. The document store owns the inner receipt.

use super::{Damaged, Never, block, fnv1a};

pub const VACANT: block::Sector = [0x55; 512];
const SIGNATURE: [u8; 8] = *b"CONSDOC2";

pub(super) fn checksum(record: &[u8; 16]) -> Result<[u8; 8], Never> {
  let Ok(value) = fnv1a::of64(record);
  Ok(value.to_le_bytes())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Image {
  Body([u8; 16]),
  Selector([u8; 8]),
}

impl Image {
  pub(super) fn for_receipt(record: [u8; 16]) -> Result<(Self, Self), Never> {
    let Ok(selected) = checksum(&record);
    Ok((Self::Body(record), Self::Selector(selected)))
  }

  pub fn encode(self, sector: &mut block::Sector) -> Result<(), Never> {
    let payload: &[u8] = match &self {
      Self::Body(record) => record,
      Self::Selector(checksum) => checksum,
    };

    sector.fill(0);

    for (place, byte) in sector.iter_mut().zip(SIGNATURE.iter().chain(payload)) {
      *place = *byte;
    }

    Ok(())
  }
}

pub(super) fn payload<const N: usize>(sector: &block::Sector) -> Result<[u8; N], Damaged> {
  let after = sector.strip_prefix(&SIGNATURE).ok_or(Damaged)?;
  let (bytes, padding) = after.split_first_chunk::<N>().ok_or(Damaged)?;

  for byte in padding {
    match byte {
      0 => {}
      _ => return Err(Damaged),
    }
  }

  Ok(*bytes)
}
