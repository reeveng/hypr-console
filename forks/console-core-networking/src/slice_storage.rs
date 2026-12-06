use core::ops::{Deref, DerefMut};

/// The memory supplied by the socket owner. The test harness can supply an
/// owned buffer to keep upstream socket fixtures independent of lifetimes.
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
