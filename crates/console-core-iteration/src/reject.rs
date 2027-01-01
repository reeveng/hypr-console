//! Discard the items for which a predicate returns true.
//!
//! An absent value never invokes the predicate.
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
  use console_core_arithmetic::WithinLimitsAdd;
  use core::cell::Cell;
  use std::string::String;

  #[test]
  fn rejection_is_lazy_and_can_start_at_either_end() {
    let seen = Cell::new(None);
    let mut remaining = [Err(0), Ok(1), Err(2), Ok(3), Err(4)]
      .into_iter()
      .inspect(|item| seen.set(Some(*item)))
      .reject(Result::is_err);

    assert_eq!(remaining.size_hint(), (0, Some(5)));
    assert_eq!(seen.get(), None);
    assert_eq!(remaining.next_back(), Some(Ok(3)));
    assert_eq!(seen.get(), Some(Ok(3)));
    assert_eq!(remaining.next(), Some(Ok(1)));
    assert_eq!(seen.get(), Some(Ok(1)));
    assert_eq!(remaining.next(), None);
    assert_eq!(seen.get(), Some(Err(2)));
  }

  #[test]
  fn rejecting_everything_exhausts_the_iterator() {
    let mut remaining = [String::new(), String::new()]
      .into_iter()
      .reject(String::is_empty);
    assert_eq!(remaining.next(), None);
  }

  #[test]
  fn rejection_borrows_a_present_value_and_returns_ownership() {
    let word = String::from("word");
    assert_eq!(Some(word).reject(String::is_empty).as_deref(), Some("word"));
    assert_eq!(Some(String::new()).reject(String::is_empty), None);
  }

  #[test]
  fn rejection_checks_each_present_value_once_and_skips_absence() {
    let calls = Cell::new(0_u32);
    let discard = |_: &String| {
      calls.set(calls.get().within_limits_add(1));
      true
    };

    assert_eq!(None.reject(discard), None);
    assert_eq!(calls.get(), 0);
    assert_eq!(Some(String::new()).reject(discard), None);
    assert_eq!(calls.get(), 1);
  }
}
