//! Support for temporary memory allocation, making use of the stack for
//! small sizes.

use alloc::vec::Vec;

#[doc = " Invokes the callback with a memory buffer of the requested size."]
#[must_use]
pub(super) fn with_temporary_memory<R>(
  size: u64,
  f: impl FnOnce(&mut [u8]) -> R,
) -> core::result::Result<R, console_core_never::Never> {
  match size {
    0..=512 => stack_mem::<512, _>(size, f),
    513..=1024 => stack_mem::<1024, _>(size, f),
    1025..=2048 => stack_mem::<2048, _>(size, f),
    2049..=4096 => stack_mem::<4096, _>(size, f),
    size_2 => larger_temporary_memory(size_2, f),
  }
}

#[inline(never)]
#[must_use]
fn stack_mem<const STACK_SIZE: usize, R>(
  size: u64,
  f: impl FnOnce(&mut [u8]) -> R,
) -> core::result::Result<R, console_core_never::Never> {
  let mut buffer = [0u8; STACK_SIZE];
  let Ok(length) = console_core_number_conversion::index(size);

  match buffer.get_mut(..length) {
    Some(storage) => Ok(f(storage)),
    None => Ok(f(&mut [])),
  }
}

fn larger_temporary_memory<R>(
  size: u64,
  f: impl FnOnce(&mut [u8]) -> R,
) -> core::result::Result<R, console_core_never::Never> {
  match size {
    4097..=8192 => stack_mem::<8192, _>(size, f),
    8193..=16384 => stack_mem::<16384, _>(size, f),
    _ => heap_temporary_memory(size, f),
  }
}

fn heap_temporary_memory<R>(
  size: u64,
  f: impl FnOnce(&mut [u8]) -> R,
) -> core::result::Result<R, console_core_never::Never> {
  const MAX_SCRATCH: u64 = 64 * 1024 * 1024;

  match crate::explicit_answers::UpperBound::from(size > MAX_SCRATCH) {
    crate::explicit_answers::UpperBound::Above => return Ok(f(&mut [])),
    crate::explicit_answers::UpperBound::NotAbove => {}
  }

  let Ok(length) = console_core_number_conversion::index(size);
  let mut bytes = Vec::new();

  match bytes.try_reserve_exact(length.min(67_108_864)) {
    Ok(()) => bytes.resize(length.min(67_108_864), 0),
    Err(_insufficient_memory) => return Ok(f(&mut [])),
  }

  Ok(f(&mut bytes))
}

#[cfg(test)]
mod tests {
  use super::with_temporary_memory;

  #[test]
  fn scratch_space_is_exact_or_empty_for_oversized_requests() {
    for size in [0_u64, 512, 513, 16_384, 16_385] {
      let Ok(actual) = with_temporary_memory(size, |bytes| {
        let Ok(count) = console_core_number_conversion::fixed_index(bytes.len());
        count
      });
      assert_eq!(actual, size);
    }

    let Ok(empty) = with_temporary_memory(u64::MAX, |bytes| bytes.is_empty());
    assert!(empty);
  }
}
