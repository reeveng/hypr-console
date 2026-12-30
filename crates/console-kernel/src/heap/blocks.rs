//! Headers kept in free memory, and the arithmetic that splits and joins them.

use core::alloc::Layout;
use core::ptr::NonNull;

use super::{ByteCount, HeapError};

pub(crate) const UNIT: u64 = 16;

#[repr(C, align(16))]
pub(crate) struct Region {
  pub(crate) end: u64,
  pub(crate) next: Option<NonNull<Region>>,
}

#[derive(Clone, Copy)]
#[repr(C, align(16))]
pub(crate) struct Free {
  pub(crate) bytes: ByteCount,
  pub(crate) next: Option<NonNull<Free>>,
}

const _: [(); 16] = [(); core::mem::size_of::<Free>()];
const _: [(); 16] = [(); core::mem::size_of::<Region>()];

#[derive(Clone, Copy)]
pub(crate) struct Request {
  pub(crate) bytes: ByteCount,
  pub(crate) alignment: ByteCount,
}

#[derive(Clone, Copy)]
pub(crate) struct Fit {
  pub(crate) at: NonNull<u8>,
  pub(crate) bytes: ByteCount,
  pub(crate) before: ByteCount,
  pub(crate) after: ByteCount,
}

impl Request {
  pub(crate) fn new(layout: Layout) -> Result<Self, HeapError> {
    let size = u64::try_from(layout.size()).map_err(|_too_wide| HeapError::Overflow)?;
    let alignment = u64::try_from(layout.align()).map_err(|_too_wide| HeapError::Overflow)?;
    let bytes = size
      .max(UNIT)
      .checked_next_multiple_of(UNIT)
      .ok_or(HeapError::Overflow)?;

    Ok(Request {
      bytes: ByteCount(bytes),
      alignment: ByteCount(alignment.max(UNIT)),
    })
  }
}

pub(crate) fn advance(at: NonNull<u8>, bytes: ByteCount) -> Result<NonNull<u8>, HeapError> {
  let distance = console_core_number_conversion::checked_index(bytes.0)
    .map_err(|_too_wide| HeapError::Overflow)?;
  at.addr()
    .checked_add(distance)
    .map(|address| at.with_addr(address))
    .ok_or(HeapError::Overflow)
}

pub(crate) fn fit(
  at: NonNull<Free>,
  block: Free,
  request: Request,
) -> Result<Option<Fit>, HeapError> {
  let before = alignment_padding(at, request)?;
  let used = before
    .checked_add(request.bytes.0)
    .ok_or(HeapError::Overflow)?;

  match block.bytes.0.checked_sub(used) {
    Some(after) => {
      let pointer = advance(at.cast(), ByteCount(before))?;

      Ok(Some(Fit {
        at: pointer,
        bytes: request.bytes,
        before: ByteCount(before),
        after: ByteCount(after),
      }))
    }
    None => Ok(None),
  }
}

fn alignment_padding(at: NonNull<Free>, request: Request) -> Result<u64, HeapError> {
  let address = u64::try_from(at.as_ptr().addr()).map_err(|_too_wide| HeapError::Overflow)?;
  let start = address
    .checked_next_multiple_of(request.alignment.0)
    .ok_or(HeapError::Overflow)?;
  let before = start.checked_sub(address).ok_or(HeapError::Overflow)?;
  Ok(before)
}

pub(crate) fn merge(
  at: NonNull<Free>,
  mut block: Free,
  previous: Option<NonNull<Free>>,
) -> Result<(NonNull<Free>, Free), HeapError> {
  match block.next {
    Some(next) => {
      let joined = join_following(at, block, next)?;
      block = joined;
    }
    None => {}
  }

  match previous {
    Some(node) => {
      return join_previous(at, block, node);
    }
    None => {}
  }

  Ok((at, block))
}

fn following_bounds(
  at: NonNull<Free>,
  block: Free,
  next: NonNull<Free>,
) -> Result<(u64, u64), HeapError> {
  let address = u64::try_from(at.as_ptr().addr()).map_err(|_too_wide| HeapError::Overflow)?;
  let end = address
    .checked_add(block.bytes.0)
    .ok_or(HeapError::Overflow)?;
  let next_address =
    u64::try_from(next.as_ptr().addr()).map_err(|_too_wide| HeapError::Overflow)?;
  Ok((end, next_address))
}

fn preceding_bounds(
  at: NonNull<Free>,
  node: NonNull<Free>,
  preceding: Free,
) -> Result<(u64, u64), HeapError> {
  let address = u64::try_from(node.as_ptr().addr()).map_err(|_too_wide| HeapError::Overflow)?;
  let end = address
    .checked_add(preceding.bytes.0)
    .ok_or(HeapError::Overflow)?;
  let at_address = u64::try_from(at.as_ptr().addr()).map_err(|_too_wide| HeapError::Overflow)?;
  Ok((end, at_address))
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "the heap owns both neighboring free-list headers in place, with no other references to them"
  )
)]
fn join_following(
  at: NonNull<Free>,
  mut block: Free,
  next: NonNull<Free>,
) -> Result<Free, HeapError> {
  let (end, next_address) = following_bounds(at, block, next)?;

  match end.cmp(&next_address) {
    core::cmp::Ordering::Equal => {
      // SAFETY: next is initialized metadata for the adjacent free block, exclusively held by the heap.
      // SAFETY REVIEW: owner=heap successor | bounds=one initialized Free header at the verified adjacent address | lifetime=copied before coalescing | synchronization=exclusive free list insertion
      let following = unsafe { *next.as_ref() };

      let joined = block
        .bytes
        .0
        .checked_add(following.bytes.0)
        .ok_or(HeapError::Overflow)?;

      block.bytes = ByteCount(joined);
      block.next = following.next;
    }
    core::cmp::Ordering::Less => {}
    core::cmp::Ordering::Greater => return Err(HeapError::Overlap),
  }

  Ok(block)
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "the heap owns both neighboring free-list headers in place, with no other references to them"
  )
)]
fn join_previous(
  mut at: NonNull<Free>,
  mut block: Free,
  node: NonNull<Free>,
) -> Result<(NonNull<Free>, Free), HeapError> {
  // SAFETY: previous is initialized metadata in the heap's exclusive free list.
  // SAFETY REVIEW: owner=heap predecessor | bounds=one initialized Free header from the sorted list | lifetime=copied before merge | synchronization=exclusive free list insertion
  let preceding = unsafe { *node.as_ref() };
  let (end, at_address) = preceding_bounds(at, node, preceding)?;

  match end.cmp(&at_address) {
    core::cmp::Ordering::Equal => {
      at = node;
      let joined = block
        .bytes
        .0
        .checked_add(preceding.bytes.0)
        .ok_or(HeapError::Overflow)?;

      block.bytes = ByteCount(joined);
    }
    core::cmp::Ordering::Less => {}
    core::cmp::Ordering::Greater => return Err(HeapError::Overlap),
  }

  Ok((at, block))
}
