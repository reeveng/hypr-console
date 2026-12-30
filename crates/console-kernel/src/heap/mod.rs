//! Memory lent to a heap, divided, and put back together when it is freed.
//!
//! The caller lends disjoint writable regions for the lifetime of the heap.
//! A region keeps its own header and every free block keeps its own next link
//! and size, so neither allocation nor freeing reaches for another allocator.
//! First fit splits a block at the requested alignment, keeps both remainders,
//! and freeing joins both neighbors when they meet. Region headers stay put:
//! even adjacent borrowed regions are never joined across their provenance.
//!
//! `allocate` hands out a raw pointer into the lent memory. The caller may
//! access exactly the bytes its layout requests, until `deallocate`, and must
//! finish every such access before the lent memory is returned. Deallocation
//! is unsafe: its pointer must be a live allocation from this heap, its layout
//! must be the original layout, and no reference into the allocation may be
//! used again. Moving a heap transfers its exclusive ownership of the regions;
//! sharing one between threads requires a lock around its mutable operations.
//!
//! This is deliberately the bookkeeping, not the kernel's policy. Frames,
//! page mappings, interrupts and synchronization belong to the caller. The
//! same allocator therefore runs over an ordinary borrowed buffer in tests.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply};
mod blocks;

use core::alloc::Layout;
use core::cmp::Ordering;
use core::fmt;
use core::marker::PhantomData;
use core::mem::MaybeUninit;
use core::ptr::NonNull;

pub use console_core_computer_concepts::ByteCount;
use console_core_never::Never;

use blocks::{Free, Region, Request, UNIT};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeapError {
  Overflow,
  TooSmall,
  Exhausted,
  Foreign,
  Overlap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ownership {
  Here,
  Elsewhere,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Statistics {
  pub capacity: ByteCount,
  pub free: ByteCount,
  pub allocations: u64,
}

struct Selection {
  previous: Option<NonNull<Free>>,
  pointer: NonNull<Free>,
  block: Free,
  fit: blocks::Fit,
}

pub struct Heap<'memory> {
  regions: Option<NonNull<Region>>,
  free: Option<NonNull<Free>>,
  statistics: Statistics,
  borrowed: PhantomData<&'memory mut [MaybeUninit<u8>]>,
}

// SAFETY: moving the heap transfers exclusive access to its borrowed regions; no pointers are shared through a safe reference, and all changes require `&mut self`.
#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "the heap transfers its exclusive borrow on move, which the raw metadata pointers cannot express to Send"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit069_lock_discipline",
  expect(
    explicit069_lock_discipline,
    reason = "moving the heap transfers its exclusive borrow of the regions; allocator metadata is accessible only through the new owner"
  )
)]
// SAFETY REVIEW: owner=moved Heap | bounds=links stay inside the borrowed regions | lifetime=region loans move with the heap | synchronization=Send transfers sole metadata access
unsafe impl Send for Heap<'_> {}

impl<'memory> Heap<'memory> {
  #[must_use]
  pub const fn new() -> Result<Self, Never> {
    Ok(Heap {
      regions: None,
      free: None,
      statistics: Statistics {
        capacity: ByteCount(0),
        free: ByteCount(0),
        allocations: 0,
      },
      borrowed: PhantomData,
    })
  }

  pub fn add(&mut self, memory: &'memory mut [MaybeUninit<u8>]) -> Result<(), HeapError> {
    let length = u64::try_from(memory.len()).map_err(|_too_wide| HeapError::Overflow)?;
    let address =
      u64::try_from(memory.as_mut_ptr().addr()).map_err(|_too_wide| HeapError::Overflow)?;
    let start = address
      .checked_next_multiple_of(UNIT)
      .ok_or(HeapError::Overflow)?;
    let limit = address.checked_add(length).ok_or(HeapError::Overflow)?;
    self.align_region(memory, (address, start, limit))
  }

  fn align_region(
    &mut self,
    memory: &'memory mut [MaybeUninit<u8>],
    (address, start, limit): (u64, u64, u64),
  ) -> Result<(), HeapError> {
    let end = limit
      .checked_sub(limit.rem_euclid(UNIT))
      .ok_or(HeapError::Overflow)?;
    let bytes = end
      .checked_sub(start)
      .and_then(|bytes| bytes.checked_sub(UNIT))
      .ok_or(HeapError::TooSmall)?;

    match bytes.cmp(&UNIT) {
      Ordering::Equal | Ordering::Greater => {}
      Ordering::Less => return Err(HeapError::TooSmall),
    }

    let capacity = self
      .statistics
      .capacity
      .0
      .checked_add(bytes)
      .ok_or(HeapError::Overflow)?;
    self.install_region(memory, (address, start, end), (bytes, capacity))
  }

  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "the exclusive slice and checked alignment reserve space for the region header within the provided buffer"
    )
  )]
  fn install_region(
    &mut self,
    memory: &'memory mut [MaybeUninit<u8>],
    (address, start, end): (u64, u64, u64),
    (bytes, capacity): (u64, u64),
  ) -> Result<(), HeapError> {
    let free = self
      .statistics
      .free
      .0
      .checked_add(bytes)
      .ok_or(HeapError::Overflow)?;
    let offset = start.checked_sub(address).ok_or(HeapError::Overflow)?;
    let base = NonNull::from(memory).cast::<u8>();
    let header = blocks::advance(base, ByteCount(offset))?;
    let region = header.cast::<Region>();

    // SAFETY: the reserved header is aligned, writable, and not part of any allocation.
    // SAFETY REVIEW: owner=Heap receiving the slice | bounds=aligned Region in the reserved leading unit | lifetime=header reserved until heap drop | synchronization=exclusive slice and heap borrows
    unsafe {
      region.as_ptr().write(Region {
        end,
        next: self.regions,
      })
    };

    let block = blocks::advance(region.cast(), ByteCount(UNIT))?;

    self.insert(block.cast(), ByteCount(bytes))?;
    self.regions = Some(region);
    self.statistics.capacity = ByteCount(capacity);
    self.statistics.free = ByteCount(free);

    Ok(())
  }

  pub fn required(layout: Layout) -> Result<ByteCount, HeapError> {
    let request = Request::new(layout)?;
    let bytes = request
      .bytes
      .0
      .checked_add(request.alignment.0)
      .and_then(|bytes| bytes.checked_add(UNIT.within_limits_multiply(2)))
      .ok_or(HeapError::Overflow)?;

    Ok(ByteCount(bytes))
  }

  #[must_use]
  pub fn statistics(&self) -> Result<Statistics, Never> {
    Ok(self.statistics)
  }

  #[must_use]
  pub fn owns(&self, at: NonNull<u8>) -> Result<Ownership, Never> {
    let address = match u64::try_from(at.as_ptr().addr()) {
      Ok(address) => address,
      Err(_too_wide) => return Ok(Ownership::Elsewhere),
    };
    self.find_region(address)
  }

  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "the region list contains only initialized headers reserved by the heap, whose immutable borrow holds them live"
    )
  )]
  fn find_region(&self, address: u64) -> Result<Ownership, Never> {
    let mut region = self.regions;

    for _ in 0..self.statistics.capacity.0.div_euclid(UNIT) {
      let pointer = match region {
        Some(pointer) => pointer,
        None => break,
      };

      // SAFETY: region headers remain initialized and reserved for the entire lifetime of the heap.
      // SAFETY REVIEW: owner=heap region list | bounds=one initialized aligned Region per link | lifetime=reserved throughout the heap borrow | synchronization=shared traversal excludes mutation
      let held = unsafe { pointer.as_ref() };
      let Ok(start) = region_start(pointer);

      match (address.cmp(&start), address.cmp(&held.end)) {
        (Ordering::Equal | Ordering::Greater, Ordering::Less) => return Ok(Ownership::Here),
        (Ordering::Less, _) | (_, Ordering::Equal | Ordering::Greater) => region = held.next,
      }
    }

    Ok(Ownership::Elsewhere)
  }

  pub fn allocate(&mut self, layout: Layout) -> Result<NonNull<u8>, HeapError> {
    let request = Request::new(layout)?;
    let selected = self.first_fit(request)?;
    let address = selected.fit.at;
    self.take(selected)?;
    Ok(address)
  }

  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "free-list links refer to initialized headers kept in the unavailable portion of the caller's borrowed storage"
    )
  )]
  fn first_fit(&self, request: Request) -> Result<Selection, HeapError> {
    let mut current = self.free;
    let mut previous = None;

    for _ in 0..self.statistics.capacity.0.div_euclid(UNIT) {
      let pointer = current.ok_or(HeapError::Exhausted)?;

      // SAFETY: every free-list link names an initialized header in exclusively borrowed, unallocated memory.
      // SAFETY REVIEW: owner=heap free list | bounds=one initialized Free header at the block start | lifetime=copied before any split | synchronization=shared heap borrow excludes allocation
      let block = unsafe { *pointer.as_ref() };
      let found = blocks::fit(pointer, block, request)?;

      match found {
        Some(fit) => {
          return Ok(Selection {
            previous,
            pointer,
            block,
            fit,
          });
        }
        None => {
          previous = current;
          current = block.next;
        }
      }
    }

    Err(HeapError::Exhausted)
  }

  #[doc = "# Safety"]
  #[doc = "Pass a live allocation from this heap with its original layout. End all access to its bytes before returning it."]
  // SAFETY REVIEW: owner=caller returning a live block | bounds=original layout within one owned region | lifetime=caller ends access before return | synchronization=exclusive heap borrow during reinsertion
  pub unsafe fn deallocate(&mut self, at: NonNull<u8>, layout: Layout) -> Result<(), HeapError> {
    let request = Request::new(layout)?;
    let Ok(ownership) = self.owns(at);

    match ownership {
      Ownership::Here => {}
      Ownership::Elsewhere => return Err(HeapError::Foreign),
    }

    self.return_allocation(at, request)
  }

  fn return_allocation(&mut self, at: NonNull<u8>, request: Request) -> Result<(), HeapError> {
    let free = self
      .statistics
      .free
      .0
      .checked_add(request.bytes.0)
      .ok_or(HeapError::Overflow)?;
    let allocations = self
      .statistics
      .allocations
      .checked_sub(1)
      .ok_or(HeapError::Overlap)?;

    self.insert(at.cast(), request.bytes)?;
    self.statistics.free = ByteCount(free);
    self.statistics.allocations = allocations;

    Ok(())
  }

  fn take(
    &mut self,
    Selection {
      previous,
      pointer,
      block,
      fit,
    }: Selection,
  ) -> Result<(), HeapError> {
    let free = self
      .statistics
      .free
      .0
      .checked_sub(fit.bytes.0)
      .ok_or(HeapError::Overflow)?;
    let allocations = self
      .statistics
      .allocations
      .checked_add(1)
      .ok_or(HeapError::Overflow)?;
    let mut next = block.next;

    split_free_block(pointer, fit, &mut next)?;

    let Ok(()) = self.link(previous, next);
    self.statistics.free = ByteCount(free);
    self.statistics.allocations = allocations;

    Ok(())
  }

  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "the predecessor's header lives in free memory and this mutable heap borrow exclusively owns the list"
    )
  )]
  fn link(
    &mut self,
    previous: Option<NonNull<Free>>,
    next: Option<NonNull<Free>>,
  ) -> Result<(), Never> {
    match previous {
      Some(mut node) => {
        // SAFETY: the predecessor is a live free-list node exclusively held through this mutable heap borrow.
        // SAFETY REVIEW: owner=free list predecessor | bounds=one next link in the retained header | lifetime=node stays free during relink | synchronization=mutable heap borrow
        unsafe { node.as_mut().next = next };
      }
      None => self.free = next,
    }

    Ok(())
  }

  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "the heap owns initialized free-list links and merge checks the bounds of the free block that receives the new header"
    )
  )]
  fn insert(&mut self, at: NonNull<Free>, bytes: ByteCount) -> Result<(), HeapError> {
    let mut next = self.free;
    let mut previous = None;

    for _ in 0..self.statistics.capacity.0.div_euclid(UNIT) {
      let pointer = match next {
        Some(pointer) => pointer,
        None => break,
      };

      match pointer.as_ptr().addr().cmp(&at.as_ptr().addr()) {
        Ordering::Less => {
          previous = Some(pointer);
          // SAFETY: the node is initialized free-list metadata and the heap is exclusively borrowed.
          // SAFETY REVIEW: owner=heap free list | bounds=next link of the initialized predecessor | lifetime=read before merging neighbors | synchronization=exclusive insertion
          next = unsafe { pointer.as_ref().next };
        }
        Ordering::Equal | Ordering::Greater => break,
      }
    }

    self.insert_between(at, bytes, previous, next)
  }

  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "the heap owns initialized free-list links and merge checks the bounds of the free block that receives the new header"
    )
  )]
  fn insert_between(
    &mut self,
    at: NonNull<Free>,
    bytes: ByteCount,
    previous: Option<NonNull<Free>>,
    next: Option<NonNull<Free>>,
  ) -> Result<(), HeapError> {
    let (merged, block) = blocks::merge(at, Free { bytes, next }, previous)?;

    // SAFETY: add supplies exclusive borrowed memory and deallocate requires a live allocation; merge retains only unallocated neighboring blocks.
    // SAFETY REVIEW: owner=heap after reclaim or region admission | bounds=aligned Free header fits the merged span | lifetime=written before publishing the link | synchronization=exclusive list mutation
    unsafe { merged.as_ptr().write(block) };

    self.link_merged(previous, merged)
  }

  fn link_merged(
    &mut self,
    previous: Option<NonNull<Free>>,
    merged: NonNull<Free>,
  ) -> Result<(), HeapError> {
    match previous.cmp(&Some(merged)) {
      Ordering::Equal => {}
      Ordering::Less | Ordering::Greater => {
        let Ok(()) = self.link(previous, Some(merged));
      }
    }

    Ok(())
  }
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "fit verifies the split and the heap owns the aligned prefix and suffix where it leaves free-list headers"
  )
)]
fn split_free_block(
  pointer: NonNull<Free>,
  fit: blocks::Fit,
  next: &mut Option<NonNull<Free>>,
) -> Result<(), HeapError> {
  match fit.after.0 {
    0 => {}
    _remaining => {
      let tail = blocks::advance(fit.at, fit.bytes)?;
      let suffix = tail.cast::<Free>();

      // SAFETY: the aligned suffix is at least a header long, lies within this free block, and does not overlap the allocation.
      // SAFETY REVIEW: owner=heap retaining the suffix | bounds=fit leaves a full aligned header beyond requested bytes | lifetime=initialized before linking | synchronization=exclusive split
      unsafe {
        suffix.as_ptr().write(Free {
          bytes: fit.after,
          next: *next,
        })
      };

      *next = Some(suffix);
    }
  }

  match fit.before.0 {
    0 => {}
    _remaining => {
      // SAFETY: the prefix is an aligned free block at least a header long, and the allocation starts after it.
      // SAFETY REVIEW: owner=heap retaining the prefix | bounds=fit leaves a full aligned header before the allocation | lifetime=initialized before relinking | synchronization=exclusive split
      unsafe {
        pointer.as_ptr().write(Free {
          bytes: fit.before,
          next: *next,
        })
      };

      *next = Some(pointer);
    }
  }

  Ok(())
}

impl fmt::Display for HeapError {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      HeapError::Overflow => to.write_str("the heap's size or address overflowed"),
      HeapError::TooSmall => to.write_str("the region cannot hold the heap's headers"),
      HeapError::Exhausted => to.write_str("no free block fits the allocation"),
      HeapError::Foreign => to.write_str("the allocation belongs to another allocator"),
      HeapError::Overlap => to.write_str("the block is already free"),
    }
  }
}

impl core::error::Error for HeapError {}

fn region_start(pointer: NonNull<Region>) -> Result<u64, Never> {
  let start = u64::try_from(pointer.as_ptr().addr())
    .map_or(u64::MAX, |origin| origin.within_limits_add(UNIT));
  Ok(start)
}
