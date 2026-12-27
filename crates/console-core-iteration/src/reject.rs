//! Discard the items for which a predicate returns true.
//!
//! Discard a matching value. An absent value never invokes the predicate.

//!
//! ```
//! use console_core_iteration::Reject;
//!
//! let words = ["one", "", "two"].into_iter().reject(|word| word.is_empty());
//! assert!(words.eq(["one", "two"]));
//! ```

use core::iter::FusedIterator;

pub trait Reject: Iterator + Sized {
  fn reject<P>(self, predicate: P) -> Rejecting<Self, P>
  where
    P: FnMut(&Self::Item) -> bool;
}

impl<I: Iterator> Reject for I {
  fn reject<P>(self, predicate: P) -> Rejecting<Self, P>
  where
    P: FnMut(&Self::Item) -> bool,
  {
    Rejecting {
      items: self,
      predicate,
    }
  }
}

#[derive(Clone, Debug)]
#[must_use = "iterators are lazy and must be consumed"]
pub struct Rejecting<I, P> {
  items: I,
  predicate: P,
}

impl<I: Iterator, P: FnMut(&I::Item) -> bool> Iterator for Rejecting<I, P> {
  type Item = I::Item;

  fn next(&mut self) -> Option<Self::Item> {
    for item in self.items.by_ref() {
      match Some(item).reject(&mut self.predicate) {
        Some(retained) => return Some(retained),
        None => continue,
      }
    }

    None
  }

  #[cfg_attr(
    dylint_lib = "explicit051_no_machine_width",
    expect(
      explicit051_no_machine_width,
      reason = "Iterator::size_hint requires native element counts in both result fields"
    )
  )]
  fn size_hint(&self) -> (usize, Option<usize>) {
    (0, self.items.size_hint().1)
  }
}

impl<I: DoubleEndedIterator, P: FnMut(&I::Item) -> bool> DoubleEndedIterator for Rejecting<I, P> {
  fn next_back(&mut self) -> Option<Self::Item> {
    self.items.by_ref().rev().reject(&mut self.predicate).next()
  }
}

impl<I: FusedIterator, P: FnMut(&I::Item) -> bool> FusedIterator for Rejecting<I, P> {}

pub trait RejectSome<T> {
  #[must_use]
  fn reject(self, predicate: impl FnOnce(&T) -> bool) -> Option<T>;
}

impl<T> RejectSome<T> for Option<T> {
  fn reject(self, predicate: impl FnOnce(&T) -> bool) -> Option<T> {
    self.and_then(|value| (!predicate(&value)).then_some(value))
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use core::cell::Cell;
  use std::string::String;

  #[test]
  fn rejection_is_lazy_and_can_start_at_either_end() {
    let seen = Cell::new(None);
    let mut remaining = (0..=4).reject(|number| {
      seen.set(Some(*number));
      ::core::primitive::i32::wrapping_rem(*(number), 2) == 0
    });

    assert_eq!(remaining.size_hint(), (0, Some(5)));
    assert_eq!(seen.get(), None);
    assert_eq!(remaining.next_back(), Some(3));
    assert_eq!(seen.get(), Some(3));
    assert_eq!(remaining.next(), Some(1));
    assert_eq!(seen.get(), Some(1));
    assert_eq!(remaining.next(), None);
    assert_eq!(seen.get(), Some(2));
  }

  #[test]
  fn rejecting_everything_exhausts_the_iterator() {
    assert_eq!([1, 2].into_iter().reject(|_| true).next(), None);
  }

  #[test]
  fn rejection_borrows_a_present_value_and_returns_ownership() {
    let word = String::from("word");
    assert_eq!(Some(word).reject(String::is_empty).as_deref(), Some("word"));
    assert_eq!(Some(String::new()).reject(String::is_empty), None);
    let called = Cell::new(false);
    let absent = None::<String>.reject(|_| called.replace(true));
    assert_eq!(absent, None);
    assert!(!called.get());
  }
}
