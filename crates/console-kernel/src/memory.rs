//! Memory as the firmware leaves it, and the kernel's own bookkeeping over it.
//!
//! When boot services are exited the firmware hands over a memory map and
//! nothing else: a run of descriptors, each a kind, a physical start and a
//! count of pages. What is conventional memory is the kernel's from then on,
//! and everything else -- the firmware's runtime code, the loader's own image
//! and pool, the tables ACPI reads -- is left where it lies. Boot services
//! memory is free too once they are gone, but the stack the kernel is running
//! on is in it, so it stays unclaimed until the kernel has a stack of its own.
//! Every descriptor is checked before the map can supply frames. Overlapping
//! descriptors are rejected even when only one of them is conventional memory.
//!
//! The frames are handed out by a cursor that only climbs. The heap lends
//! chunks of those frames to `crate::heap`, which splits and rejoins
//! free blocks without allocating bookkeeping of its own. Freed bytes are
//! reused before another chunk is taken; chunks stay owned by the heap rather
//! than being returned to the frame cursor. The frame at address zero is never
//! handed out, because a pointer to it is the null the allocator answers
//! failure with. Firmware pool allocations are outside the heap's regions and
//! are retained after the firmware has gone rather than freed into this heap.
//! Constructing a physical heap is unsafe: every conventional region in the
//! map must be mapped writable RAM exclusively owned for the heap's lifetime,
//! and nobody may construct another allocator over the same frames.
//!
//! The map and frame cursor are arithmetic over bytes and addresses. The
//! physical heap is the edge that turns those addresses into writable memory;
//! its host test lends a real buffer rather than dereferencing a synthetic
//! firmware map.

use console_core_arithmetic::WithinLimitsSubtract;
use core::alloc::Layout;
use core::fmt;
use core::mem::MaybeUninit;
use core::num::NonZero;
use core::ptr::NonNull;
use core::slice::ChunksExact;

use crate::heap::{ByteCount, HeapError, Ownership};
use console_core_never::Never;

#[cfg(kani)]
#[path = "../proofs/memory.rs"]
mod proofs;

pub const PAGE: u64 = 4096;

pub const MEBIBYTE: u64 = 1_048_576;

const CHUNK_PAGES: u64 = 1024;

const CONVENTIONAL: u32 = 7;

const DESCRIPTOR_SIZE: u64 = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryError {
  DescriptorTooSmall(u64),
  IncompleteDescriptor,
  EmptyRegion(u64),
  EmptyReservation,
  UnalignedRegion(u64),
  OverlappingRegions,
  Overflow,
  OutOfFrames,
  Heap(HeapError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Region {
  pub start: u64,
  pub pages: u64,
}

#[derive(Debug, Clone)]
pub struct MemoryMap<'a> {
  descriptors: ChunksExact<'a, u8>,
}

#[derive(Debug)]
pub struct Frames<'a> {
  map: MemoryMap<'a>,
  next: u64,
  region_end: u64,
}

pub struct Heap<'a> {
  frames: Frames<'a>,
  blocks: crate::heap::Heap<'a>,
}

impl Region {
  pub fn end(&self) -> Result<u64, MemoryError> {
    let bytes = self.pages.checked_mul(PAGE).ok_or(MemoryError::Overflow)?;

    self.start.checked_add(bytes).ok_or(MemoryError::Overflow)
  }
}

impl<'a> MemoryMap<'a> {
  pub fn new(bytes: &'a [u8], descriptor_size: u64) -> Result<Self, MemoryError> {
    let descriptors = match (
      descriptor_size,
      console_core_number_conversion::checked_index(descriptor_size).map(NonZero::new),
    ) {
      (DESCRIPTOR_SIZE.., Ok(Some(width))) => bytes.chunks_exact(width.get()),
      (_, Ok(_)) => return Err(MemoryError::DescriptorTooSmall(descriptor_size)),
      (_, Err(_too_wide)) => return Err(MemoryError::Overflow),
    };

    checked_descriptors(descriptors)
  }

  fn regions(&self) -> Result<impl Iterator<Item = (u32, Region)> + Clone + use<'a>, Never> {
    Ok(self.descriptors.clone().flat_map(|descriptor| {
      let (kind, rest) = descriptor.split_first_chunk::<4>()?;
      let (_padding, rest_2) = rest.split_first_chunk::<4>()?;
      let (start, rest_3) = rest_2.split_first_chunk::<8>()?;
      let (_virtual_start, rest_4) = rest_3.split_first_chunk::<8>()?;
      let (pages, _attributes) = rest_4.split_first_chunk::<8>()?;

      Some((
        u32::from_le_bytes(*kind),
        Region {
          start: u64::from_le_bytes(*start),
          pages: u64::from_le_bytes(*pages),
        },
      ))
    }))
  }

  fn validate(&self) -> Result<(), MemoryError> {
    let mut previous_start = 0;
    let mut previous_end = 0;
    let mut order = RegionOrder::Sorted;
    let Ok(regions) = self.regions();

    for (_, region) in regions {
      check_region(region, (previous_start, previous_end), &mut order)?;
      previous_start = region.start;
      let checked_value = region.end()?;
      previous_end = checked_value;
    }

    match order {
      RegionOrder::Sorted => Ok(()),
      RegionOrder::Unordered => self.validate_unordered(),
    }
  }

  fn validate_unordered(&self) -> Result<(), MemoryError> {
    let Ok(regions) = self.regions();
    let comparisons = self.descriptors.clone().scan(regions, |remaining, _| {
      let (_, region) = remaining.next()?;

      Some((region, remaining.clone()))
    });

    for (region, later_regions) in comparisons {
      check_overlap(region, later_regions)?;
    }

    Ok(())
  }

  pub fn usable(&self) -> Result<impl Iterator<Item = Region> + use<'a>, Never> {
    let Ok(regions) = self.regions();

    Ok(regions.flat_map(|(kind, region)| (kind == CONVENTIONAL).then_some(region)))
  }

  pub fn usable_bytes(&self) -> Result<u64, MemoryError> {
    let Ok(mut usable) = self.usable();

    usable.try_fold(0_u64, |sum, region| {
      let bytes = region
        .pages
        .checked_mul(PAGE)
        .ok_or(MemoryError::Overflow)?;

      sum.checked_add(bytes).ok_or(MemoryError::Overflow)
    })
  }
}

fn checked_descriptors(descriptors: ChunksExact<'_, u8>) -> Result<MemoryMap<'_>, MemoryError> {
  match descriptors.remainder().len() {
    1.. => {
      return Err(MemoryError::IncompleteDescriptor);
    }
    0 => {}
  }

  let map = MemoryMap { descriptors };
  map.validate()?;

  Ok(map)
}

fn check_overlap(
  region: Region,
  later_regions: impl Iterator<Item = (u32, Region)> + Clone,
) -> Result<(), MemoryError> {
  let end = region.end()?;

  for (_, later) in later_regions {
    let later_end = later.end()?;

    match (region.start < later_end, later.start < end) {
      (true, true) => return Err(MemoryError::OverlappingRegions),
      (false, _) | (_, false) => {}
    }
  }

  Ok(())
}

impl<'a> Frames<'a> {
  #[must_use]
  pub fn new(map: MemoryMap<'a>) -> Result<Self, Never> {
    Ok(Frames {
      map,
      next: PAGE,
      region_end: PAGE,
    })
  }

  pub fn take(&mut self, pages: u64) -> Result<u64, MemoryError> {
    match pages {
      0 => return Err(MemoryError::EmptyReservation),
      _ => {}
    }

    let bytes = pages.checked_mul(PAGE).ok_or(MemoryError::Overflow)?;
    self.advance_cursor(bytes)
  }

  fn advance_cursor(&mut self, bytes: u64) -> Result<u64, MemoryError> {
    let cursor = self.next;

    match ::core::cmp::PartialOrd::partial_cmp(
      &(self.region_end.within_limits_subtract(cursor)),
      &(bytes),
    ) {
      Some(::core::cmp::Ordering::Greater | ::core::cmp::Ordering::Equal) => {
        let checked_value = cursor.checked_add(bytes).ok_or(MemoryError::Overflow)?;
        self.next = checked_value;
        return Ok(cursor);
      }
      Some(::core::cmp::Ordering::Less) | None => {}
    }

    let (from, end) = self.lowest_usable((bytes, cursor))?;
    let checked_value_2 = from.checked_add(bytes).ok_or(MemoryError::Overflow)?;
    self.next = checked_value_2;
    self.region_end = end;

    Ok(from)
  }

  fn lowest_usable(&mut self, (bytes, cursor): (u64, u64)) -> Result<(u64, u64), MemoryError> {
    let Ok(usable) = self.map.usable();
    let mut lowest = None;

    for region in usable {
      let from = region.start.max(cursor);
      let end = region.end()?;

      match ::core::cmp::PartialOrd::partial_cmp(&(end.within_limits_subtract(from)), &(bytes)) {
        Some(::core::cmp::Ordering::Greater | ::core::cmp::Ordering::Equal) => {
          lowest = Some(lowest.map_or((from, end), |previous: (u64, u64)| {
            previous.min((from, end))
          }));
        }
        Some(::core::cmp::Ordering::Less) | None => {}
      }
    }

    let (from, end) = lowest.ok_or(MemoryError::OutOfFrames)?;
    Ok((from, end))
  }
}

impl<'a> Heap<'a> {
  #[must_use]
  #[doc = "# Safety"]
  #[doc = "Keep every conventional frame in the cursor identity-mapped, writable and exclusively owned by this heap for its lifetime."]
  // SAFETY REVIEW: owner=heap taking the frame cursor | bounds=caller supplies disjoint writable conventional regions | lifetime=identity mappings retained for heap lifetime | synchronization=exclusive cursor ownership
  pub unsafe fn new(frames: Frames<'a>) -> Result<Self, Never> {
    let Ok(blocks) = crate::heap::Heap::new();

    Ok(Heap { frames, blocks })
  }

  pub fn allocate(&mut self, layout: Layout) -> Result<NonNull<u8>, MemoryError> {
    match self.blocks.allocate(layout) {
      Ok(at) => Ok(at),
      Err(HeapError::Exhausted) => {
        self.grow(layout)?;

        self.blocks.allocate(layout).map_err(MemoryError::Heap)
      }
      Err(
        error @ (HeapError::Overflow
        | HeapError::TooSmall
        | HeapError::Foreign
        | HeapError::Overlap),
      ) => Err(MemoryError::Heap(error)),
    }
  }

  #[doc = "# Safety"]
  #[doc = "Pass a live allocation from this heap or the firmware pool with its original layout. End all access to its bytes before returning it."]
  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "the global allocator passes a live allocation with its original layout and the block owner is checked before returning it"
    )
  )]
  // SAFETY REVIEW: owner=allocator receiving a live pointer | bounds=original layout from heap or firmware pool | lifetime=all client access ended before return | synchronization=exclusive allocator borrow
  pub unsafe fn deallocate(
    &mut self,
    at: NonNull<u8>,
    layout: Layout,
  ) -> Result<(), MemoryError> {
    let Ok(ownership) = self.blocks.owns(at);

    match ownership {
      Ownership::Here => {
        // SAFETY: the caller supplies a live allocation and its original layout; ownership was checked before forwarding it to the heap.
        // SAFETY REVIEW: owner=block heap after region check | bounds=original layout for this allocation | lifetime=live until this single return | synchronization=exclusive block heap borrow
        unsafe { self.blocks.deallocate(at, layout) }.map_err(MemoryError::Heap)
      }
      Ownership::Elsewhere => Ok(()),
    }
  }

  #[cfg_attr(
    dylint_lib = "explicit096_no_unchecked_memory",
    expect(
      explicit096_no_unchecked_memory,
      reason = "length is checked from the page count; the frame allocator hands over disjoint identity-mapped pages owned by this kernel"
    )
  )]
  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "the physical heap takes disjoint writable frames from the cursor and lends them once as uninitialized storage"
    )
  )]
  fn grow(&mut self, layout: Layout) -> Result<(), MemoryError> {
    let ByteCount(needed) = crate::heap::Heap::required(layout).map_err(MemoryError::Heap)?;
    let pages = needed.div_ceil(PAGE).max(CHUNK_PAGES);
    let bytes = pages.checked_mul(PAGE).ok_or(MemoryError::Overflow)?;
    let length = console_core_number_conversion::checked_index(bytes)
      .map_err(|_too_wide| MemoryError::Overflow)?;
    let _layout = Layout::array::<MaybeUninit<u8>>(length).map_err(|_| MemoryError::Overflow)?;
    let start = self.frames.take(pages)?;
    let address = console_core_number_conversion::checked_index(start)
      .map_err(|_too_wide| MemoryError::Overflow)?;
    let pointer = core::ptr::with_exposed_provenance_mut::<MaybeUninit<u8>>(address);

    // SAFETY: the frame cursor lends disjoint conventional-memory pages, identity-mapped by UEFI and owned by the kernel after boot services exit; they stay mapped for the heap's lifetime.
    // SAFETY REVIEW: owner=physical heap | bounds=nonzero disjoint pages with checked byte extent | lifetime=identity mapped until heap drop | synchronization=monotonic cursor lends each page once
    let memory = unsafe { core::slice::from_raw_parts_mut(pointer, length) };

    self.blocks.add(memory).map_err(MemoryError::Heap)
  }
}

impl fmt::Display for MemoryError {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      MemoryError::DescriptorTooSmall(size) => write!(
        to,
        "a memory map descriptor of {size} bytes is smaller than the specification's"
      ),
      MemoryError::IncompleteDescriptor => {
        to.write_str("the memory map ends in the middle of a descriptor")
      }
      MemoryError::EmptyRegion(start) => write!(to, "the region at {start:#x} has no pages"),
      MemoryError::Overflow => to.write_str("an address went past the end of the address space"),
      MemoryError::EmptyReservation
      | MemoryError::UnalignedRegion(..)
      | MemoryError::OverlappingRegions
      | MemoryError::OutOfFrames
      | MemoryError::Heap(..) => self.write_region_error(to),
    }
  }
}

impl MemoryError {
  fn write_region_error(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      MemoryError::EmptyReservation => {
        to.write_str("a frame reservation must contain at least one page")
      }
      MemoryError::UnalignedRegion(start) => write!(
        to,
        "the region at {start:#x} starts between page boundaries"
      ),
      MemoryError::OverlappingRegions => to.write_str("memory map descriptors overlap"),
      MemoryError::OutOfFrames => to.write_str("no usable region has that many frames left"),
      MemoryError::DescriptorTooSmall(..)
      | MemoryError::IncompleteDescriptor
      | MemoryError::EmptyRegion(..)
      | MemoryError::Overflow
      | MemoryError::Heap(..) => self.write_heap_error(to),
    }
  }
}

impl MemoryError {
  fn write_heap_error(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      MemoryError::Heap(error) => write!(to, "{error}"),
      MemoryError::DescriptorTooSmall(..)
      | MemoryError::IncompleteDescriptor
      | MemoryError::EmptyRegion(..)
      | MemoryError::Overflow
      | MemoryError::EmptyReservation
      | MemoryError::UnalignedRegion(..)
      | MemoryError::OverlappingRegions
      | MemoryError::OutOfFrames => Err(fmt::Error),
    }
  }
}

enum RegionOrder {
  Sorted,
  Unordered,
}

fn check_region(
  region: Region,
  (previous_start, previous_end): (u64, u64),
  order: &mut RegionOrder,
) -> Result<(), MemoryError> {
  (region.pages != 0)
    .then_some(())
    .ok_or(MemoryError::EmptyRegion(region.start))?;
  region
    .start
    .is_multiple_of(PAGE)
    .then_some(())
    .ok_or(MemoryError::UnalignedRegion(region.start))?;

  match (region.start < previous_start, region.start < previous_end) {
    (true, _) => *order = RegionOrder::Unordered,
    (false, true) => return Err(MemoryError::OverlappingRegions),
    (false, false) => {}
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use alloc::vec::Vec;
  use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply};

  use super::*;

  const LOADER_DATA: u32 = 2;

  const BOOT_SERVICES_DATA: u32 = 4;

  const FIRMWARE_STRIDE: u64 = 48;

  #[derive(Debug)]
  enum Missed {
    Memory(MemoryError),
    Layout,
  }

  impl fmt::Display for Missed {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
      match self {
        Missed::Memory(error) => write!(to, "{error}"),
        Missed::Layout => to.write_str("the test asked for a layout that is not one"),
      }
    }
  }

  impl From<MemoryError> for Missed {
    fn from(error: MemoryError) -> Self {
      Missed::Memory(error)
    }
  }

  #[cfg_attr(
    dylint_lib = "explicit066_no_heap_after_init",
    expect(
      explicit066_no_heap_after_init,
      reason = "this hosted fixture emulates a firmware memory map inside a buffer owned by the test harness"
    )
  )]
  fn map(regions: &[(u32, Region)]) -> Result<Vec<u8>, Missed> {
    let mut bytes = Vec::new();

    for (kind, region) in regions {
      bytes.extend_from_slice(&kind.to_le_bytes());
      bytes.extend_from_slice(&[0; 4]);
      bytes.extend_from_slice(&region.start.to_le_bytes());
      bytes.extend_from_slice(&region.start.to_le_bytes());
      bytes.extend_from_slice(&region.pages.to_le_bytes());
      bytes.extend_from_slice(&[0; 16]);
    }

    Ok(bytes)
  }

  fn firmware() -> Result<Vec<u8>, Missed> {
    map(&[
      (
        CONVENTIONAL,
        Region {
          start: 0,
          pages: 160,
        },
      ),
      (
        LOADER_DATA,
        Region {
          start: 0x10_0000,
          pages: 16,
        },
      ),
      (
        CONVENTIONAL,
        Region {
          start: 0x20_0000,
          pages: 2048,
        },
      ),
      (
        BOOT_SERVICES_DATA,
        Region {
          start: 0xa0_0000,
          pages: 64,
        },
      ),
      (
        CONVENTIONAL,
        Region {
          start: 0x100_0000,
          pages: 4,
        },
      ),
    ])
  }

  fn layout((size, align): (u64, u64)) -> Result<Layout, Missed> {
    let size_2 =
      console_core_number_conversion::checked_index(size).map_err(|_too_wide| Missed::Layout)?;
    let align_2 =
      console_core_number_conversion::checked_index(align).map_err(|_too_wide| Missed::Layout)?;

    Layout::from_size_align(size_2, align_2).map_err(|_not_a_layout| Missed::Layout)
  }

  #[test]
  fn only_conventional_memory_is_usable_at_the_firmwares_stride() -> Result<(), Missed> {
    let bytes = firmware()?;
    let map = MemoryMap::new(&bytes, FIRMWARE_STRIDE)?;

    let Ok(usable) = map.usable();

    assert_eq!(
      usable.collect::<Vec<_>>(),
      [
        Region {
          start: 0,
          pages: 160
        },
        Region {
          start: 0x20_0000,
          pages: 2048
        },
        Region {
          start: 0x100_0000,
          pages: 4
        }
      ]
    );
    let usable_bytes = map.usable_bytes()?;
    assert_eq!(usable_bytes, PAGE.within_limits_multiply(2212));

    Ok(())
  }

  #[test]
  fn a_descriptor_smaller_than_the_specifications_is_refused() -> Result<(), Missed> {
    let bytes = firmware()?;

    for size in [0, 32, 39] {
      assert_eq!(
        MemoryMap::new(&bytes, size).map(|_map| ()),
        Err(MemoryError::DescriptorTooSmall(size))
      );
    }

    Ok(())
  }

  #[test]
  fn a_partial_final_descriptor_is_refused() -> Result<(), Missed> {
    let mut bytes = firmware()?;
    let _last = bytes.pop();

    assert!(matches!(
      MemoryMap::new(&bytes, FIRMWARE_STRIDE),
      Err(MemoryError::IncompleteDescriptor)
    ));

    Ok(())
  }

  #[test]
  fn frames_follow_physical_addresses_in_an_unordered_map() -> Result<(), Missed> {
    let bytes = map(&[
      (
        CONVENTIONAL,
        Region {
          start: PAGE.within_limits_multiply(16),
          pages: 1,
        },
      ),
      (
        CONVENTIONAL,
        Region {
          start: PAGE,
          pages: 2,
        },
      ),
    ])?;
    let map = MemoryMap::new(&bytes, FIRMWARE_STRIDE)?;
    let Ok(mut frames) = Frames::new(map);

    let first = frames.take(1)?;
    let second = frames.take(1)?;
    let third = frames.take(1)?;
    assert_eq!(first, PAGE);
    assert_eq!(second, PAGE.within_limits_multiply(2));
    assert_eq!(third, PAGE.within_limits_multiply(16));
    assert_eq!(frames.take(1), Err(MemoryError::OutOfFrames));

    Ok(())
  }

  #[test]
  fn frames_skip_zero_and_move_on_when_a_region_is_too_small() -> Result<(), Missed> {
    let bytes = firmware()?;
    let map = MemoryMap::new(&bytes, FIRMWARE_STRIDE)?;
    let Ok(frames) = Frames::new(map);

    take_usable_frames(frames)
  }

  fn take_usable_frames(mut frames: Frames<'_>) -> Result<(), Missed> {
    let frame = frames.take(159)?;
    assert_eq!(frame, PAGE);
    let frame_2 = frames.take(1)?;
    assert_eq!(frame_2, 0x20_0000);
    let frame_3 = frames.take(2047)?;
    assert_eq!(frame_3, 0x20_1000);
    let frame_4 = frames.take(2)?;
    assert_eq!(frame_4, 0x100_0000);
    assert_eq!(frames.take(4), Err(MemoryError::OutOfFrames));
    let frame_5 = frames.take(2)?;
    assert_eq!(frame_5, 0x100_2000);
    assert_eq!(frames.take(1), Err(MemoryError::OutOfFrames));

    Ok(())
  }

  #[test]
  #[cfg_attr(
    dylint_lib = "explicit066_no_heap_after_init",
    expect(
      explicit066_no_heap_after_init,
      reason = "this hosted test supplies the simulated physical storage before exercising the allocator"
    )
  )]
  fn the_heap_reuses_freed_blocks_after_growing_and_exhausting_its_frames() -> Result<(), Missed>
  {
    let mut memory = alloc::vec![0_u8; 0x80_1000];
    let bytes = heap_map(&mut memory)?;
    let map = MemoryMap::new(&bytes, FIRMWARE_STRIDE)?;
    exercise_heap(map)
  }

  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "the test owns the backing buffer and returns only its live allocation with the exact original layout"
    )
  )]
  fn exercise_heap(map: MemoryMap<'_>) -> Result<(), Missed> {
    let Ok(frames) = Frames::new(map);

    // SAFETY: the map describes only the aligned interior of the live buffer, exclusively lent to this heap until it is dropped before the buffer.
    // SAFETY REVIEW: owner=test heap | bounds=aligned interior of the backing vector | lifetime=fixture outlives heap | synchronization=no other buffer access during exercise
    let Ok(mut heap) = unsafe { Heap::new(frames) };
    let wanted = layout((0x30_0000, 4096))?;
    let first = heap.allocate(wanted)?;
    let second = heap.allocate(wanted)?;

    assert_eq!(first.as_ptr().addr().rem_euclid(4096), 0);
    assert_eq!(second.as_ptr().addr().rem_euclid(4096), 0);
    assert!(second.as_ptr().addr() >= first.as_ptr().addr().within_limits_add(0x30_0000));
    let too_large = layout((0x80_0000, 16))?;

    assert_eq!(heap.allocate(too_large), Err(MemoryError::OutOfFrames));

    reuse_block(heap, wanted, first)
  }

  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "the test owns the backing buffer and returns only its live allocation with the exact original layout"
    )
  )]
  fn reuse_block(mut heap: Heap<'_>, wanted: Layout, first: NonNull<u8>) -> Result<(), Missed> {
    // SAFETY: first is a live allocation from this heap, the layout is unchanged, and no references into it exist.
    // SAFETY REVIEW: owner=test returning first block | bounds=original wanted layout | lifetime=no references survive reuse | synchronization=heap moved into this function
    unsafe { heap.deallocate(first, wanted) }?;

    let reused = heap.allocate(wanted)?;

    assert_eq!(reused, first);

    Ok(())
  }

  fn heap_map(memory: &mut [u8]) -> Result<alloc::vec::Vec<u8>, Missed> {
    let address = u64::try_from(memory.as_mut_ptr().expose_provenance())
      .map_err(|_too_wide| Missed::Layout)?;
    let start = address
      .checked_next_multiple_of(PAGE)
      .ok_or(Missed::Layout)?;
    let bytes = map(&[(CONVENTIONAL, Region { start, pages: 2048 })])?;
    Ok(bytes)
  }
}
