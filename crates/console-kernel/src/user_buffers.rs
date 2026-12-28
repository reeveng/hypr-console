//! Validation and fixed-size copy-in for the prototype's two-page user window.
//! The window borrows consecutive leaf entries below a user-writable path.
//! Copy-in stages bytes through the caller's fault-aware loader and leaves
//! the destination untouched until the whole read succeeds.

use crate::frame_mappings::{Access, FrameAccess, user_access};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};

const PAGE: u64 = 4096;
const USER_END: u64 = 1 << 47;

#[derive(Debug, PartialEq, Eq)]
pub enum BufferError {
  Range,
  Permission,
  Length,
  MemoryAccess,
}

pub struct UserRange {
  pub start: u64,
  pub length: u64,
}

pub struct UserWindow<'table> {
  base: u64,
  entries: &'table [u64; 2],
}

pub struct UserBuffer<'table> {
  start: u64,
  end: u64,
  _window: &'table UserWindow<'table>,
}

impl<'table> UserWindow<'table> {
  pub fn new(base: u64, entries: &'table [u64; 2]) -> Result<Self, BufferError> {
    let last = USER_END.within_limits_subtract(PAGE.within_limits_multiply(2));

    match (base, base.is_multiple_of(PAGE), base <= last) {
      (1.., true, true) => Ok(Self { base, entries }),
      _ => Err(BufferError::Range),
    }
  }

  pub fn authorize(
    &self,
    range: UserRange,
    access: FrameAccess,
  ) -> Result<UserBuffer<'_>, BufferError> {
    let UserRange { start, length } = range;
    let end = start.checked_add(length).ok_or(BufferError::Range)?;
    let middle = self.base.within_limits_add(PAGE);

    match (
      length,
      start >= self.base,
      end <= middle.within_limits_add(PAGE),
    ) {
      (1.., true, true) => {}
      _ => return Err(BufferError::Range),
    }

    let [first, second] = *self.entries;
    let Ok(low) = user_access(first, access);
    let Ok(high) = user_access(second, access);

    check_extent((start, end, middle), low, high)?;

    Ok(UserBuffer {
      start,
      end,
      _window: self,
    })
  }
}

fn check_extent(
  (start, end, middle): (u64, u64, u64),
  low: Access,
  high: Access,
) -> Result<(), BufferError> {
  match (start < middle, end > middle, low, high) {
    (true, _, Access::Denied, _) | (_, true, _, Access::Denied) => Err(BufferError::Permission),
    _ => Ok(()),
  }
}

impl UserBuffer<'_> {
  pub fn copy_in<const N: usize>(
    &self,
    mut load: impl FnMut(u64) -> Result<u8, BufferError>,
    destination: &mut [u8; N],
  ) -> Result<(), BufferError> {
    (u64::try_from(N) == Ok(self.end.within_limits_subtract(self.start)))
      .then_some(())
      .ok_or(BufferError::Length)?;

    let mut staged = [0; N];

    for (byte, address) in staged.iter_mut().zip(self.start..self.end) {
      let checked_value = load(address)?;
      *byte = checked_value;
    }

    *destination = staged;
    Ok(())
  }
}

#[cfg(kani)]
#[path = "../proofs/user_buffers.rs"]
mod proofs;
