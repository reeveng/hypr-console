//! Fixed storage, single delivery and drain-before-end shutdown.

#![no_std]
#![forbid(unsafe_code)]

use console_core_effect_pull::{Pull, Take};
use console_core_never::Never;
use console_core_state_machine::{bounded, portable::Effect};

#[derive(Clone, Copy)]
enum Admission {
  Open,
  Draining,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Refused<T> {
  Full(T),
  Closed(T),
}

#[derive(Clone, Copy)]
pub struct Queue<T, const N: usize> {
  entries: bounded::Queue<T, N>,
  admission: Admission,
}

impl<T, const N: usize> Queue<T, N> {
  pub const EMPTY: Self = Self {
    entries: bounded::Queue::EMPTY,
    admission: Admission::Open,
  };

  #[must_use = "this effect does nothing until it is run"]
  pub fn offer(item: T) -> impl Effect<(), Refused<T>, Self> {
    move |queue: &mut Self| match queue.admission {
      Admission::Open => queue.entries.push(item).map_err(Refused::Full),
      Admission::Draining => Err(Refused::Closed(item)),
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn close() -> impl Effect<(), Never, Self> {
    |queue: &mut Self| {
      queue.admission = Admission::Draining;
      Ok(())
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn take() -> impl Effect<Take<T>, Never, Self> {
    |queue: &mut Self| {
      let Ok(item) = queue.entries.pop();
      Ok(match (item, queue.admission) {
        (Some(value), _) => Take::Item(value),
        (None, Admission::Open) => Take::Pending,
        (None, Admission::Draining) => Take::End,
      })
    }
  }
}

impl<T, const N: usize, R: ?Sized> Pull<R> for Queue<T, N> {
  type Item = T;
  type Error = Never;

  fn pull(&mut self) -> impl Effect<Take<T>, Never, R> {
    move |_: &mut R| Self::take().run(self)
  }
}
