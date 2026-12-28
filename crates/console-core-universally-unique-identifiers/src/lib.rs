//! Typed UUIDs in network byte order. The owner supplies fresh entropy and,
//! when uniqueness is required, atomically claims each candidate in its scope.
//! Preserve the kind separately on a mixed wire. All 122 random bits belong
//! to the UUID, even when two kinds share a registry.
//!
//! ```compile_fail
//! use console_core_universally_unique_identifiers::Uuid;
//! enum Worker {}
//! enum Job {}
//! fn accept(_: Uuid<Job>) {}
//! fn wrong(worker: Uuid<Worker>) { accept(worker) }
//! ```

#![no_std]
#![forbid(unsafe_code)]

use console_core_never::Never;
use core::fmt;
use core::marker::PhantomData;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(transparent)]
pub struct Uuid<Kind>(u128, PhantomData<fn() -> Kind>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Claim {
  Reserved,
  Occupied,
}

#[derive(Debug, PartialEq, Eq)]
pub enum IssueError<Source, Storage> {
  Source(Source),
  Storage(Storage),
  Collisions,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delivery {
  Immediate,
  Buffered,
}

impl<Kind> Uuid<Kind> {
  #[doc = "Restore a previously issued identifier verbatim, including older records."]
  pub const fn from_bits(bits: u128) -> Result<Self, Never> {
    Ok(Self(bits, PhantomData))
  }

  pub const fn bits(&self) -> Result<u128, Never> {
    Ok(self.0)
  }

  #[doc = "RFC 9562 §5.4. The provider must fill all 16 bytes on every success."]
  pub fn v4<E>(fill: impl FnOnce(&mut [u8; 16]) -> Result<(), E>) -> Result<Self, E> {
    let mut bytes = [0; 16];
    fill(&mut bytes)?;
    let random = u128::from_be_bytes(bytes);
    const FIELDS: u128 = 0x00000000_0000_f000_c000_000000000000;
    const VERSION_FOUR: u128 = 0x00000000_0000_4000_8000_000000000000;
    let bits = (random & !FIELDS) | VERSION_FOUR;
    Ok(Self(bits, PhantomData))
  }

  #[doc = "The claim must insert only if absent, in a single operation. Keep the"]
  #[doc = "reservation as long as a stale reference could still reach the owner."]
  pub fn reserve<E, S>(
    mut fill: impl FnMut(&mut [u8; 16]) -> Result<(), E>,
    mut claim: impl FnMut(&Self) -> Result<Claim, S>,
  ) -> Result<Self, IssueError<E, S>> {
    for _ in 0..8 {
      let candidate = Self::v4(&mut fill).map_err(IssueError::Source)?;
      let result = claim(&candidate).map_err(IssueError::Storage)?;

      match result {
        Claim::Reserved => return Ok(candidate),
        Claim::Occupied => {}
      }
    }

    Err(IssueError::Collisions)
  }

  #[doc = "Reserve on demand. Immediate never reads ahead. Buffered reserves"]
  #[doc = "16 at a time (256 bytes of entropy), then only the requested tail."]
  #[doc = "The first error ends the stream. Dropping it retires unread reservations."]
  pub fn stream<E, S>(
    count: u64,
    delivery: Delivery,
    fill: impl FnMut(&mut [u8]) -> Result<(), E>,
    claim: impl FnMut(&Self) -> Result<Claim, S>,
  ) -> Result<impl core::iter::FusedIterator<Item = Result<Self, IssueError<E, S>>>, Never> {
    let source = Some((fill, claim, None));
    let stream = (1..=count).rev().scan(source, move |state, remaining| {
      let (entropy, reserve, pending) = state.as_mut()?;
      let result = Self::pull(delivery, remaining, pending, entropy, reserve);

      match &result {
        Ok(_) => {}
        Err(_terminal) => *state = None,
      }

      Some(result)
    });
    Ok(stream.fuse())
  }

  fn pull<E, S>(
    delivery: Delivery,
    remaining: u64,
    pending: &mut Option<Batch<Kind, 16>>,
    fill: &mut impl FnMut(&mut [u8]) -> Result<(), E>,
    claim: &mut impl FnMut(&Self) -> Result<Claim, S>,
  ) -> Result<Self, IssueError<E, S>> {
    match pending.as_mut().and_then(Iterator::next) {
      Some(id) => return Ok(id),
      None => {}
    }

    match delivery {
      Delivery::Buffered => {
        let mut batch = Batch::reserve_up_to(remaining, fill, claim)?;
        let first = batch.next().ok_or(IssueError::Collisions);
        *pending = Some(batch);
        first
      }
      Delivery::Immediate => Self::reserve(move |bytes| fill(bytes), claim),
    }
  }
}

#[must_use = "consume the reserved IDs or discard them permanently"]
pub struct Batch<Kind, const N: usize> {
  ids: core::iter::Take<core::array::IntoIter<[u8; 16], N>>,
  kind: PhantomData<fn() -> Kind>,
}

impl<Kind, const N: usize> Batch<Kind, N> {
  #[doc = "Fill the batch in one request. Only a collision needs another draw."]
  #[doc = "Failure discards the batch and leaves prior reservations retired."]
  pub fn reserve<E, S>(
    fill: impl FnMut(&mut [u8]) -> Result<(), E>,
    claim: impl FnMut(&Uuid<Kind>) -> Result<Claim, S>,
  ) -> Result<Self, IssueError<E, S>> {
    let Ok(count) = console_core_number_conversion::fixed_index(N);
    Self::reserve_up_to(count, fill, claim)
  }

  fn reserve_up_to<E, S>(
    requested: u64,
    mut fill: impl FnMut(&mut [u8]) -> Result<(), E>,
    mut claim: impl FnMut(&Uuid<Kind>) -> Result<Claim, S>,
  ) -> Result<Self, IssueError<E, S>> {
    let mut ids = [[0; 16]; N];
    let Ok(count) = console_core_number_conversion::index(requested);
    let (active, _) = ids.split_at_mut(count.min(N));
    fill(active.as_flattened_mut()).map_err(IssueError::Source)?;

    for bytes in active {
      let mut first = Some(*bytes);
      let source = &mut fill;
      let id = Uuid::reserve(
        move |out| match first.take() {
          Some(initial) => {
            *out = initial;
            Ok(())
          }
          None => source(out),
        },
        &mut claim,
      )?;
      *bytes = id.0.to_be_bytes();
    }

    Ok(Self {
      ids: ids.into_iter().take(count),
      kind: PhantomData,
    })
  }
}

impl<Kind, const N: usize> Iterator for Batch<Kind, N> {
  type Item = Uuid<Kind>;

  fn next(&mut self) -> Option<Self::Item> {
    self
      .ids
      .next()
      .map(|bytes| Uuid(u128::from_be_bytes(bytes), PhantomData))
  }
}

impl<Kind, const N: usize> core::iter::FusedIterator for Batch<Kind, N> {}

impl<Kind> fmt::Display for Uuid<Kind> {
  fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    let bits = self.0;
    write!(
      out,
      "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
      bits.wrapping_shr(96),
      bits.wrapping_shr(80) & 0xffff,
      bits.wrapping_shr(64) & 0xffff,
      bits.wrapping_shr(48) & 0xffff,
      bits & 0xffff_ffff_ffff
    )
  }
}

impl<Kind> fmt::Debug for Uuid<Kind> {
  fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    fmt::Display::fmt(self, out)
  }
}

impl<Kind> fmt::LowerHex for Uuid<Kind> {
  fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    fmt::LowerHex::fmt(&self.0, out)
  }
}

#[doc = "A single owner can reserve IDs for unrelated kinds without a heap."]
#[doc = "Retired IDs remain occupied until the whole scope goes away."]
pub struct Registry<const N: usize> {
  slots: [u128; N],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Full;

impl<const N: usize> Registry<N> {
  pub const EMPTY: Self = Self { slots: [0; N] };

  pub fn issue<Kind, E>(
    &mut self,
    fill: impl FnMut(&mut [u8; 16]) -> Result<(), E>,
  ) -> Result<Uuid<Kind>, IssueError<E, Full>> {
    Uuid::reserve(fill, move |candidate| self.claim(candidate.0))
  }

  pub fn batch<Kind, E, const COUNT: usize>(
    &mut self,
    fill: impl FnMut(&mut [u8]) -> Result<(), E>,
  ) -> Result<Batch<Kind, COUNT>, IssueError<E, Full>> {
    Batch::reserve(fill, move |candidate| self.claim(candidate.0))
  }

  pub fn stream<Kind, E>(
    &mut self,
    count: u64,
    delivery: Delivery,
    fill: impl FnMut(&mut [u8]) -> Result<(), E>,
  ) -> Result<impl core::iter::FusedIterator<Item = Result<Uuid<Kind>, IssueError<E, Full>>>, Never>
  {
    Uuid::stream(count, delivery, fill, move |candidate| {
      self.claim(candidate.0)
    })
  }

  #[doc = "Probe from a random offset, wrapping once. A v4 UUID is never zero."]
  fn probe(&mut self, bits: u128) -> Result<impl Iterator<Item = &mut u128>, Full> {
    let capacity = u128::try_from(N).map_err(|_| Full)?;
    let offset = bits.checked_rem(capacity).ok_or(Full)?;
    let Ok(start) = console_core_number_conversion::index(offset);
    let (before, after) = self.slots.split_at_mut_checked(start).ok_or(Full)?;

    Ok(after.iter_mut().chain(before))
  }

  fn claim(&mut self, bits: u128) -> Result<Claim, Full> {
    let slots = self.probe(bits)?;

    for slot in slots {
      match (*slot, *slot == bits) {
        (_, true) => return Ok(Claim::Occupied),
        (0, false) => {
          *slot = bits;
          return Ok(Claim::Reserved);
        }
        (_, false) => {}
      }
    }

    Err(Full)
  }
}

#[cfg(kani)]
#[path = "../proofs/issuance.rs"]
mod proofs;
