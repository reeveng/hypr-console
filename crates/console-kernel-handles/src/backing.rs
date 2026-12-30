//! Byte storage reserved at boot and shared by memory objects.
//!
//! Live spans stay ordered by start. Claiming a gap clears its bytes and
//! inserts a span in that order without growing the reserved allocation.
//! The byte buffer initializes the reserved storage as claims reach it.
//! Released spans no longer occupy bytes, so adjacent gaps are reusable.

use alloc::alloc::Layout;
use alloc::vec::Vec;
use console_core_arithmetic::{WithinLimitsSubtract, checked_in};
use console_core_computer_concepts::Equality;

use console_core_number_conversion::{checked_index, fixed_index, index};

use crate::{ByteCount, HandleError};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Span {
  start: u64,
  end: u64,
}

impl Span {
  const EMPTY: Self = Self { start: 0, end: 0 };
}

pub(crate) struct BackingLimits {
  pub(crate) bytes: ByteCount,
  pub(crate) objects: u64,
}

pub(crate) struct Backing {
  bytes: Vec<u8>,
  byte_limit: ByteCount,
  live: Vec<Span>,
  object_limit: u64,
}

impl Backing {
  pub(crate) fn reserve_at_boot(limits: BackingLimits) -> Result<Self, HandleError> {
    let bytes = reserve_bytes(limits.bytes)?;
    let objects = checked_index(limits.objects).map_err(|_too_many| HandleError::NoResources)?;
    let _layout =
      Layout::array::<Span>(objects).map_err(|_too_large| HandleError::NoResources)?;

    #[cfg_attr(
      dylint_lib = "explicit066_no_heap_after_init",
      expect(
        explicit066_no_heap_after_init,
        reason = "live-span bookkeeping is reserved during Kernel::boot_with_memory_backing"
      )
    )]
    let mut live = Vec::new();

    #[cfg_attr(
      dylint_lib = "explicit088_no_arriving_length",
      expect(
        explicit088_no_arriving_length,
        reason = "this is a trusted boot limit and Layout::array checks the byte capacity against the allocator's representable range"
      )
    )]
    let reservation = live.try_reserve_exact(objects);

    reservation.map_err(|_no_reserve| HandleError::NoResources)?;

    Ok(Self {
      bytes,
      byte_limit: limits.bytes,
      live,
      object_limit: limits.objects,
    })
  }

  pub(crate) fn claim(&mut self, ByteCount(length): ByteCount) -> Result<Span, HandleError> {
    match length {
      0 => return Ok(Span::EMPTY),
      1.. => {}
    }

    let Ok(live) = fixed_index(self.live.len());

    match ::core::cmp::PartialOrd::partial_cmp(&(live), &(self.object_limit)) {
      Some(::core::cmp::Ordering::Greater | ::core::cmp::Ordering::Equal) => {
        return Err(HandleError::NoResources);
      }
      Some(::core::cmp::Ordering::Less) | None => {}
    }

    let mut start = 0_u64;
    let mut before = live;

    for (position, span) in (0..live).zip(&self.live) {
      match ::core::cmp::PartialOrd::partial_cmp(
        &(span.start.within_limits_subtract(start)),
        &(length),
      ) {
        Some(::core::cmp::Ordering::Greater | ::core::cmp::Ordering::Equal) => {
          before = position;

          break;
        }
        Some(::core::cmp::Ordering::Less) | None => start = span.end,
      }
    }

    let limit = start.checked_add(length).ok_or(HandleError::NoResources)?;
    let end = checked_in(limit, ..=self.byte_limit.0)
      .map_err(|_outside_reserve| HandleError::NoResources)?;
    let span = Span { start, end };
    self.claim_with_span(before, span)
  }

  fn claim_with_span(&mut self, before: u64, span: Span) -> Result<Span, HandleError> {
    self.clear_claimed(span)?;

    let Ok(position) = index(before);
    let mut carried = span;

    for later in self.live.iter_mut().skip(position) {
      core::mem::swap(later, &mut carried);
    }

    self.live.push(carried);

    Ok(span)
  }

  fn clear_claimed(&mut self, span: Span) -> Result<(), HandleError> {
    let Ok(initialized) = fixed_index(self.bytes.len());
    let reused_end = initialized.min(span.end);

    match ::core::cmp::PartialOrd::partial_cmp(&(span.start), &(reused_end)) {
      Some(::core::cmp::Ordering::Less) => {
        let reused = self.contents(Span {
          start: span.start,
          end: reused_end,
        })?;
        reused.fill(0);
      }
      Some(::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater) | None => {}
    }

    let end =
      checked_index(initialized.max(span.end)).map_err(|_too_far| HandleError::BadState)?;
    #[cfg_attr(
      dylint_lib = "explicit088_no_arriving_length",
      expect(
        explicit088_no_arriving_length,
        reason = "claim checked the requested end against the boot reservation, and initialized bytes are already within that limit"
      )
    )]
    self.bytes.resize(end, 0);

    Ok(())
  }

  pub(crate) fn release(&mut self, span: Span) -> Result<(), HandleError> {
    match Equality::from(span == Span::EMPTY) {
      Equality::Equal => return Ok(()),
      Equality::Unequal => {}
    }

    let position = match self
      .live
      .binary_search_by_key(&span.start, |live| live.start)
    {
      Ok(native) => {
        let Ok(fixed) = fixed_index(native);

        fixed
      }
      Err(_absent) => return Err(HandleError::BadState),
    };
    self.release_native(span, position)
  }

  fn release_native(&mut self, span: Span, position: u64) -> Result<(), HandleError> {
    let Ok(native) = index(position);
    let rest = self.live.get_mut(native..).ok_or(HandleError::BadState)?;

    match Equality::from(rest.first() == Some(&span)) {
      Equality::Equal => rest.rotate_left(1),
      Equality::Unequal => return Err(HandleError::BadState),
    }

    let _released = self.live.pop().ok_or(HandleError::BadState)?;

    Ok(())
  }

  pub(crate) fn contents(&mut self, span: Span) -> Result<&mut [u8], HandleError> {
    let start = checked_index(span.start).map_err(|_too_far| HandleError::BadState)?;
    let end = checked_index(span.end).map_err(|_too_far| HandleError::BadState)?;

    self.bytes.get_mut(start..end).ok_or(HandleError::BadState)
  }
}

fn reserve_bytes(ByteCount(count): ByteCount) -> Result<Vec<u8>, HandleError> {
  let length = checked_index(count).map_err(|_too_long| HandleError::NoResources)?;
  let _layout = Layout::array::<u8>(length).map_err(|_too_large| HandleError::NoResources)?;

  #[cfg_attr(
    dylint_lib = "explicit066_no_heap_after_init",
    expect(
      explicit066_no_heap_after_init,
      reason = "the byte buffer is allocated by Backing::reserve_at_boot before the kernel starts keeping objects"
    )
  )]
  let mut bytes = Vec::new();

  #[cfg_attr(
    dylint_lib = "explicit088_no_arriving_length",
    expect(
      explicit088_no_arriving_length,
      reason = "this is a trusted boot limit and Layout::array checks it against the allocator's representable range"
    )
  )]
  let reservation = bytes.try_reserve_exact(length);
  reservation.map_err(|_no_reserve| HandleError::NoResources)?;

  Ok(bytes)
}
