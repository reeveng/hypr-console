use console_core_arithmetic::WithinLimitsAdd;
use core::ops::{Deref, DerefMut};

#[derive(Debug)]
pub enum SliceStorage<'storage, Element> {
  Borrowed(&'storage mut [Element]),
  #[cfg(test)]
  Owned(Vec<Element>),
}

impl<'storage, Element> From<&'storage mut [Element]> for SliceStorage<'storage, Element> {
  fn from(elements: &'storage mut [Element]) -> Self {
    Self::Borrowed(elements)
  }
}

impl<'storage, Element, const CAPACITY: usize> From<&'storage mut [Element; CAPACITY]>
  for SliceStorage<'storage, Element>
{
  fn from(elements: &'storage mut [Element; CAPACITY]) -> Self {
    Self::Borrowed(elements.as_mut_slice())
  }
}

#[cfg(test)]
impl<Element> From<Vec<Element>> for SliceStorage<'_, Element> {
  fn from(elements: Vec<Element>) -> Self {
    Self::Owned(elements)
  }
}

impl<Element> Deref for SliceStorage<'_, Element> {
  type Target = [Element];

  fn deref(&self) -> &[Element] {
    match self {
      Self::Borrowed(elements) => elements,
      #[cfg(test)]
      Self::Owned(elements) => elements,
    }
  }
}

impl<Element> DerefMut for SliceStorage<'_, Element> {
  fn deref_mut(&mut self) -> &mut [Element] {
    match self {
      Self::Borrowed(elements) => elements,
      #[cfg(test)]
      Self::Owned(elements) => elements,
    }
  }
}

use console_core_never::Never;
use console_core_number_conversion::index;
use core::ops::{Bound, RangeBounds};

fn bounds(range: impl RangeBounds<u32>, length: u32) -> Result<core::ops::Range<u32>, Never> {
  let first = match range.start_bound() {
    Bound::Included(at) => *at,
    Bound::Excluded(at) => at.within_limits_add(1),
    Bound::Unbounded => 0,
  };
  let last = match range.end_bound() {
    Bound::Included(at) => at.within_limits_add(1),
    Bound::Excluded(at) => *at,
    Bound::Unbounded => length,
  };
  Ok(first..last)
}

pub(crate) fn region<T>(storage: &[T], range: impl RangeBounds<u32>) -> Result<&[T], Never> {
  let Ok(length) = console_core_number_conversion::fitted::<_, u32>(storage.len());
  let Ok(span) = bounds(range, length);
  let Ok(indices) = console_core_number_conversion::indices(span);
  Ok(match storage.get(indices) {
    Some(part) => part,
    None => &[],
  })
}

pub(crate) fn region_mut<T>(
  storage: &mut [T],
  range: impl RangeBounds<u32>,
) -> Result<&mut [T], Never> {
  let Ok(length) = console_core_number_conversion::fitted::<_, u32>(storage.len());
  let Ok(span) = bounds(range, length);
  let Ok(indices) = console_core_number_conversion::indices(span);
  Ok(match storage.get_mut(indices) {
    Some(part) => part,
    None => &mut [],
  })
}

pub(crate) fn octets<const WIDTH: usize>(data: &[u8]) -> Result<[u8; WIDTH], Never> {
  Ok(match data.first_chunk::<WIDTH>() {
    Some(bytes) => *bytes,
    None => [0; WIDTH],
  })
}

pub(crate) fn byte(data: &[u8], offset: u32) -> Result<u8, Never> {
  let Ok(at) = index(offset);
  Ok(match data.get(at).copied() {
    Some(present) => present,
    None => 0,
  })
}

pub(crate) fn put(data: &mut [u8], offset: u32, value: u8) -> Result<(), Never> {
  let Ok(at) = index(offset);

  match data.get_mut(at) {
    Some(slot) => *slot = value,
    None => net_debug!("Missing byte at offset {}", offset),
  }

  Ok(())
}

pub(crate) fn copy<T: Copy>(target: &mut [T], source: &[T]) -> Result<(), Never> {
  for (slot, value) in target.iter_mut().zip(source) {
    *slot = *value;
  }

  Ok(())
}
