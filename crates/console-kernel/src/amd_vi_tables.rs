//! Checked geometry and command data used by the AMD-Vi remapper.
//! The caller owns the physical pages and supplies their addresses. A window
//! describes only the translations written into the single-level table.
//! Completion values are issued once per command batch. A timed-out batch
//! can still write its value while a later batch is waiting.

#![forbid(unsafe_code)]

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_computer_concepts::Equality;
use console_core_never::Never;

pub const PAGE_BYTES: u64 = 4096;
pub const PHYSICAL_PAGE_MASK: u64 = 0x000f_ffff_ffff_f000;
pub const DMA_READ_WRITE: u64 = 3 << 61;
const WINDOW_START: u64 = 0x1_0000;
const WINDOW_END: u64 = 0x20_0000;
const FORCE_COHERENT: u64 = 1 << 60;
const PRESENT: u64 = 1;
const COMPLETION_WAIT: u64 = 1 << 60;
const STORE_COMPLETION: u64 = 1;

#[derive(Debug)]
pub struct InvalidWindow;

pub struct PhysicalPages {
  pub base: u64,
  pub bytes: u64,
}

#[derive(Clone, Copy)]
pub struct DmaWindow {
  base: u64,
  pages: u64,
}

enum WindowValidity {
  Usable,
  Invalid,
}

impl From<bool> for WindowValidity {
  fn from(usable: bool) -> Self {
    match usable {
      true => Self::Usable,
      false => Self::Invalid,
    }
  }
}

pub struct PageEntry {
  pub table_offset: u64,
  pub word: u64,
}

impl DmaWindow {
  pub fn new(PhysicalPages { base, bytes }: PhysicalPages) -> Result<Self, InvalidWindow> {
    (bytes != 0
      && bytes.is_multiple_of(PAGE_BYTES)
      && bytes <= WINDOW_END.within_limits_subtract(WINDOW_START))
    .then_some(())
    .ok_or(InvalidWindow)?;
    Self::aligned(PhysicalPages { base, bytes })
  }

  fn aligned(PhysicalPages { base, bytes }: PhysicalPages) -> Result<Self, InvalidWindow> {
    let last = base.within_limits_add(bytes.within_limits_subtract(PAGE_BYTES));

    match WindowValidity::from(
      base != 0
        && base != WINDOW_START
        && base & PHYSICAL_PAGE_MASK == base
        && last & PHYSICAL_PAGE_MASK == last,
    ) {
      WindowValidity::Usable => Ok(Self {
        base,
        pages: bytes.div_euclid(PAGE_BYTES),
      }),
      WindowValidity::Invalid => Err(InvalidWindow),
    }
  }

  pub fn bus_address(self) -> Result<u64, Never> {
    Ok(WINDOW_START)
  }

  pub fn entries(self) -> Result<impl Iterator<Item = PageEntry>, Never> {
    Ok((0..self.pages).map(move |page| {
      let Ok(entry) = self.page_entry(page);
      entry
    }))
  }

  fn page_entry(self, page: u64) -> Result<PageEntry, Never> {
    let offset = page.within_limits_multiply(PAGE_BYTES);
    let index = WINDOW_START.within_limits_add(offset).div_euclid(PAGE_BYTES);

    Ok(PageEntry {
      table_offset: index.within_limits_multiply(8),
      word: self.base.within_limits_add(offset) | PRESENT | FORCE_COHERENT | DMA_READ_WRITE,
    })
  }
}

#[derive(Default)]
pub struct CompletionSequence {
  last: u64,
}

#[derive(Debug)]
pub struct CompletionExhausted;

pub struct Completion(u64);

pub enum CompletionStatus {
  Pending,
  Complete,
}

impl CompletionSequence {
  pub fn issue(&mut self) -> Result<Completion, CompletionExhausted> {
    let issued = self.last.checked_add(1).ok_or(CompletionExhausted);
    let value = issued?;
    self.last = value;

    Ok(Completion(value))
  }
}

impl Completion {
  pub fn command(&self, address: u64) -> Result<(u64, u64), Never> {
    Ok((COMPLETION_WAIT | address | STORE_COMPLETION, self.0))
  }

  pub fn observe(&self, stored: u64) -> Result<CompletionStatus, Never> {
    Ok(match Equality::from(stored == self.0) {
      Equality::Equal => CompletionStatus::Complete,
      Equality::Unequal => CompletionStatus::Pending,
    })
  }
}

#[cfg(kani)]
#[path = "../proofs/amd_vi_tables.rs"]
mod proofs;
