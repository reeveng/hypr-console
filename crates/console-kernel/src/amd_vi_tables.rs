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

pub struct PageEntry {
  pub table_offset: u64,
  pub word: u64,
}

impl DmaWindow {
  pub fn new(PhysicalPages { base, bytes }: PhysicalPages) -> Result<Self, InvalidWindow> {
    let limit = WINDOW_END.within_limits_subtract(WINDOW_START);

    match (bytes, bytes.is_multiple_of(PAGE_BYTES), bytes <= limit) {
      (1.., true, true) => Self::aligned(PhysicalPages { base, bytes }),
      _ => Err(InvalidWindow),
    }
  }

  fn aligned(PhysicalPages { base, bytes }: PhysicalPages) -> Result<Self, InvalidWindow> {
    let last = base.within_limits_add(bytes.within_limits_subtract(PAGE_BYTES));

    match (base, base & !PHYSICAL_PAGE_MASK, last & !PHYSICAL_PAGE_MASK) {
      (0 | WINDOW_START, _, _) => Err(InvalidWindow),
      (_, 0, 0) => Ok(Self {
        base,
        pages: bytes.div_euclid(PAGE_BYTES),
      }),
      _ => Err(InvalidWindow),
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
    let index = WINDOW_START
      .within_limits_add(offset)
      .div_euclid(PAGE_BYTES);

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

pub struct Timestamp(pub u64);

#[doc = "One command batch owns the wait. Only a pending sample can be polled again."]
pub struct Awaiting {
  completion: Completion,
  start: Timestamp,
  cycles: u64,
}

pub enum Poll {
  Pending(Awaiting),
  Complete,
  TimedOut,
}

impl Completion {
  pub fn wait(self, start: Timestamp, cycles: u64) -> Result<Awaiting, Never> {
    Ok(Awaiting {
      completion: self,
      start,
      cycles,
    })
  }
}

impl Awaiting {
  #[doc = "The device word is read before the clock. A matching word wins even when the clock sample reaches the deadline."]
  pub fn sample(self, stored: u64, now: Timestamp) -> Result<Poll, Never> {
    let Ok(status) = self.completion.observe(stored);
    Ok(
      match (status, now.0.wrapping_sub(self.start.0) >= self.cycles) {
        (CompletionStatus::Complete, _) => Poll::Complete,
        (CompletionStatus::Pending, true) => Poll::TimedOut,
        (CompletionStatus::Pending, false) => Poll::Pending(self),
      },
    )
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_late_write_cannot_finish_the_next_batch_or_move_its_deadline()
  -> Result<(), CompletionExhausted> {
    let mut sequence = CompletionSequence::default();
    let first = sequence.issue()?;
    let Ok((_, old)) = first.command(4096);
    let Ok(initial) = first.wait(Timestamp(5), 3);
    assert!(matches!(
      initial.sample(0, Timestamp(8)),
      Ok(Poll::TimedOut)
    ));

    let second = sequence.issue()?;
    let Ok(wrapping) = second.wait(Timestamp(u64::MAX), 3);
    let Ok(poll) = wrapping.sample(old, Timestamp(1));
    assert!(match poll {
      Poll::Pending(pending) => matches!(pending.sample(old, Timestamp(2)), Ok(Poll::TimedOut)),
      Poll::Complete | Poll::TimedOut => false,
    });

    let third = sequence.issue()?;
    let Ok((_, current)) = third.command(4096);
    let Ok(latest) = third.wait(Timestamp(5), 3);
    assert!(matches!(
      latest.sample(current, Timestamp(8)),
      Ok(Poll::Complete)
    ));
    Ok(())
  }
}

#[cfg(kani)]
#[path = "../proofs/amd_vi_tables.rs"]
mod proofs;
