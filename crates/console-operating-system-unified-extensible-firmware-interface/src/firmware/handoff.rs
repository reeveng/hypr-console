//! Bounded UEFI memory-map and boot-services handoff.

use console_core_iteration::reject::*;
use alloc::vec::Vec;
use core::fmt;
use core::ptr;
use core::sync::atomic::{AtomicPtr, Ordering};

use console_kernel::memory::{MemoryError, MemoryMap, PAGE};

pub type Status = u64;

pub const SUCCESS: Status = 0;

pub(super) const ERROR: Status = 1 << 63;
const INVALID_PARAMETER: Status = ERROR | 2;
pub(super) const BUFFER_TOO_SMALL: Status = ERROR | 5;
const ATTEMPTS: u32 = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FirmwareError {
  MemoryMap(Status),
  MapBufferAllocation,
  ExitBootServices(Status),
  UnstableMap,
  Memory(MemoryError),
}

pub(super) struct Reading {
  pub(super) size: u64,
  pub(super) key: u64,
  pub(super) descriptor_size: u64,
}

pub(super) enum MapReply {
  Ready(Reading),
  NeedsBuffer(u64),
}

#[cfg_attr(
  dylint_lib = "explicit051_no_machine_width",
  allow(
    explicit051_no_machine_width,
    reason = "the buffer the firmware writes the map into is a slice, measured in `usize`, and `console-core-number-conversion`, where the width is otherwise met, links `std` and so cannot be linked into a kernel"
  )
)]

fn checked_length(buffer: &[u8], size: u64) -> Result<usize, FirmwareError> {
  let read_length =
    usize::try_from(size).map_err(|_too_wide| FirmwareError::Memory(MemoryError::Overflow))?;
  let _reported_bytes = buffer
    .get(..read_length)
    .ok_or(FirmwareError::Memory(MemoryError::Overflow))?;

  Ok(read_length)
}

#[cfg_attr(
  dylint_lib = "explicit059_no_unchecked_api",
  allow(
    explicit059_no_unchecked_api,
    reason = "the map is the kernel's for as long as the machine is up, and the pool its buffer came from is gone once boot services are, so there is no owner left whose end could be said"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit069_lock_discipline",
  expect(
    explicit069_lock_discipline,
    reason = "the Release clears the firmware table for the Acquire loads in the global allocator"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit051_no_machine_width",
  allow(
    explicit051_no_machine_width,
    reason = "the buffer the firmware writes the map into is a slice, measured in `usize`, and `console-core-number-conversion`, where the width is otherwise met, links `std` and so cannot be linked into a kernel"
  )
)]
fn leave<T>(
  services: &AtomicPtr<T>,
  buffer: &mut Vec<u8>,
  reading: Reading,
  exit: &mut impl FnMut(u64) -> Status,
) -> Result<Option<MemoryMap<'static>>, FirmwareError> {
  let read_length = checked_length(buffer, reading.size)?;
  let status = exit(reading.key);

  match status {
    SUCCESS => {
      services.store(ptr::null_mut(), Ordering::Release);
      buffer.truncate(read_length);
      let held = core::mem::take(buffer);
      let bytes_2 = held.leak();

      MemoryMap::new(bytes_2, reading.descriptor_size)
        .map(Some)
        .map_err(FirmwareError::Memory)
    }
    INVALID_PARAMETER => Ok(None),
    failure => Err(FirmwareError::ExitBootServices(failure)),
  }
}

fn attempt<T>(
  services: &AtomicPtr<T>,
  buffer: &mut Vec<u8>,
  response: MapReply,
  exit: &mut impl FnMut(u64) -> Status,
) -> Result<Option<MemoryMap<'static>>, FirmwareError> {
  let reading = match response {
    MapReply::Ready(reading) => reading,
    MapReply::NeedsBuffer(needed) => {
      grow_map_buffer(buffer, needed)?;

      return Ok(None);
    }
  };

  leave(services, buffer, reading, exit)
}

#[cfg_attr(
  all(target_os = "uefi", dylint_lib = "explicit066_no_heap_after_init"),
  expect(
    explicit066_no_heap_after_init,
    reason = "this allocates the memory-map buffer before ExitBootServices, while the firmware allocator is active"
  )
)]
pub(super) fn finish<T>(
  services: &AtomicPtr<T>,
  mut read: impl FnMut(&mut [u8]) -> Result<MapReply, FirmwareError>,
  mut exit: impl FnMut(u64) -> Status,
) -> Result<MemoryMap<'static>, FirmwareError> {
  let mut buffer = Vec::new();

  for _attempt in 0..ATTEMPTS {
    let response = read(&mut buffer)?;

    let result = attempt(services, &mut buffer, response, &mut exit)?;

    match result {
      Some(map) => return Ok(map),
      None => {}
    }
  }

  Err(FirmwareError::UnstableMap)
}

#[cfg_attr(
  dylint_lib = "explicit051_no_machine_width",
  expect(
    explicit051_no_machine_width,
    reason = "the checked firmware buffer requirement becomes a Rust vector capacity"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit088_no_arriving_length",
  expect(
    explicit088_no_arriving_length,
    reason = "a firmware memory-map requirement is checked for overflow and successfully reserved before the buffer is resized"
  )
)]
fn grow_map_buffer(buffer: &mut Vec<u8>, needed: u64) -> Result<(), FirmwareError> {
  let wanted = needed
    .checked_add(PAGE)
    .ok_or(FirmwareError::Memory(MemoryError::Overflow))?;
  let capacity =
    usize::try_from(wanted).map_err(|_wide| FirmwareError::Memory(MemoryError::Overflow))?;
  let additional = capacity
    .checked_sub(buffer.len())
    .reject(|additional| *additional == 0)
    .ok_or(FirmwareError::MemoryMap(BUFFER_TOO_SMALL))?;
  buffer
    .try_reserve_exact(additional)
    .map_err(|_error| FirmwareError::MapBufferAllocation)?;
  buffer.resize(capacity, 0);

  Ok(())
}

impl fmt::Display for FirmwareError {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      FirmwareError::MemoryMap(status) => write!(
        to,
        "the firmware would not give its memory map (status {status:#x})"
      ),
      FirmwareError::MapBufferAllocation => {
        to.write_str("could not allocate the memory map buffer")
      }
      FirmwareError::ExitBootServices(status) => {
        write!(to, "ExitBootServices returned status {status:#x}")
      }
      FirmwareError::UnstableMap => {
        write!(to, "the memory map kept changing during {ATTEMPTS} reads")
      }
      FirmwareError::Memory(error) => write!(to, "{error}"),
    }
  }
}

#[cfg(test)]
mod tests {
  use console_core_arithmetic::WithinLimitsAdd;
  use super::*;
  use core::cell::Cell;

  fn read_attempt(buffer: &mut [u8], next: u32) -> Result<MapReply, FirmwareError> {
    match next {
      1 => {
        assert!(buffer.is_empty());

        Ok(MapReply::NeedsBuffer(48))
      }
      2 | 3 => {
        let pages = buffer
          .get_mut(24..)
          .and_then(<[u8]>::first_chunk_mut::<8>)
          .ok_or(FirmwareError::MapBufferAllocation)?;
        *pages = 1u64.to_le_bytes();

        Ok(MapReply::Ready(Reading {
          size: 48,
          key: u64::from(next),
          descriptor_size: 48,
        }))
      }
      _ => Err(FirmwareError::UnstableMap),
    }
  }

  fn exit_attempt(next: u32) -> Result<Status, console_core_never::Never> {
    Ok(match next {
      1 => INVALID_PARAMETER,
      _ => SUCCESS,
    })
  }

  #[test]
  fn grows_the_buffer_and_retries_with_the_new_key() -> Result<(), FirmwareError> {
    let services = AtomicPtr::new(ptr::dangling_mut::<u8>());
    let reads = Cell::new(0u32);
    let exits = Cell::new(0u32);
    let result = finish(
      &services,
      |buffer| {
        assert!(!services.load(Ordering::SeqCst).is_null());
        let next = reads.get().within_limits_add(1);
        reads.set(next);

        read_attempt(buffer, next)
      },
      |key| {
        assert!(!services.load(Ordering::SeqCst).is_null());
        assert_eq!(key, u64::from(reads.get()));
        let next = exits.get().within_limits_add(1);
        exits.set(next);

        let Ok(status) = exit_attempt(next);
        status
      },
    );
    let _map = result?;
    assert_eq!(reads.get(), 3);
    assert_eq!(exits.get(), 2);
    assert!(services.load(Ordering::SeqCst).is_null());
    Ok(())
  }

  #[test]
  fn bounds_stale_key_retries() {
    let services = AtomicPtr::new(ptr::dangling_mut::<u8>());
    let reads = Cell::new(0u32);
    let result = finish(
      &services,
      |_| {
        let next = reads.get().within_limits_add(1);
        reads.set(next);
        Ok(MapReply::Ready(Reading {
          size: 0,
          key: u64::from(next),
          descriptor_size: 48,
        }))
      },
      |key| {
        assert_eq!(key, u64::from(reads.get()));
        INVALID_PARAMETER
      },
    );
    assert!(matches!(result, Err(FirmwareError::UnstableMap)));
    assert_eq!(reads.get(), ATTEMPTS);
    assert!(!services.load(Ordering::SeqCst).is_null());
  }

  #[test]
  fn successful_exit_clears_services_even_when_map_decoding_fails() {
    let services = AtomicPtr::new(ptr::dangling_mut::<u8>());
    let result = finish(
      &services,
      |_| {
        Ok(MapReply::Ready(Reading {
          size: 0,
          key: 1,
          descriptor_size: 0,
        }))
      },
      |_| SUCCESS,
    );
    assert!(matches!(
      result,
      Err(FirmwareError::Memory(MemoryError::DescriptorTooSmall(0)))
    ));
    assert!(services.load(Ordering::SeqCst).is_null());
  }
}
