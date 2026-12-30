//! Incremental results for the current request. The consumer owns one
//! generation and N slots. A producer can submit rows or a terminal reply
//! for that generation only. Use a fresh, increasing generation on replacement.
//!
//! A pull transfers one row. Finish and failure drain accepted rows before the
//! terminal outcome. Cancel on revocation to discard all outstanding data,
//! including a pending error. Replacement and cancellation drop at most N rows.
//! Use stream::pump to bound work per frame. A generation identifies a request,
//! and the supplying service checks live authority before publishing or reading.

#![no_std]
#![forbid(unsafe_code)]

use console_core_effect_pull::{Pull, Take};
use console_core_effect_queue::Refused;
use console_core_effect_sink::{Demand, Sink};
pub use console_core_state_machine::identity::{Generation, Tagged};
use console_core_state_machine::{Never, bounded::Queue, distinct::Distinct, portable::Effect};

pub struct Results<T, const N: usize, E = Never> {
  current: Generation,
  rows: Queue<T, N>,
  producer: Producer<E>,
}

enum Producer<E> {
  Open,
  Closed(Option<E>),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Rejection<T> {
  Stale(T),
  Queue(Refused<T>),
}

#[derive(Debug, PartialEq, Eq)]
pub struct Stale;

impl<T, const N: usize, E> Results<T, N, E> {
  pub fn new(current: Generation) -> Result<Self, Never> {
    Ok(Self {
      current,
      rows: Queue::EMPTY,
      producer: Producer::Open,
    })
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn replace(next: Generation) -> impl Effect<(), Stale, Self> {
    move |state: &mut Self| {
      (next.0 > state.current.0).then_some(()).ok_or(Stale)?;
      let Ok(fresh) = Self::new(next);
      *state = fresh;
      Ok(())
    }
  }

  fn check(&self, id: Generation) -> Result<(), Stale> {
    (id == self.current).then_some(()).ok_or(Stale)
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn push(row: Tagged<Generation, T>) -> impl Effect<(), Rejection<T>, Self> {
    move |state: &mut Self| match (state.check(row.id), &state.producer) {
      (Err(Stale), _) => Err(Rejection::Stale(row.value)),
      (Ok(()), Producer::Open) => state
        .rows
        .push(row.value)
        .map_err(|value| Rejection::Queue(Refused::Full(value))),
      (Ok(()), Producer::Closed(_)) => Err(Rejection::Queue(Refused::Closed(row.value))),
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn finish(id: Generation) -> impl Effect<(), Stale, Self> {
    Self::settle(id, None)
  }

  #[doc = "Deliver the first terminal failure exactly once after the final row."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn fail(reply: Tagged<Generation, E>) -> impl Effect<(), Stale, Self> {
    Self::settle(reply.id, Some(reply.value))
  }

  #[must_use]
  fn settle(id: Generation, failure: Option<E>) -> impl Effect<(), Stale, Self> {
    move |state: &mut Self| {
      state.check(id)?;

      match state.producer {
        Producer::Open => {
          state.producer = Producer::Closed(failure);
          Ok(())
        }
        Producer::Closed(_) => Err(Stale),
      }
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn cancel(id: Generation) -> impl Effect<(), Stale, Self> {
    move |state: &mut Self| {
      state.check(id)?;
      state.rows = Queue::EMPTY;
      state.producer = Producer::Closed(None);
      Ok(())
    }
  }
}

impl<T, const N: usize, R: ?Sized, E> Pull<R> for Results<T, N, E> {
  type Item = T;
  type Error = E;

  fn pull(&mut self) -> impl Effect<Take<T>, E, R> {
    move |_: &mut R| {
      let Ok(item) = self.rows.pop();

      match (item, &mut self.producer) {
        (Some(value), _) => Ok(Take::Item(value)),
        (None, Producer::Open) => Ok(Take::Pending),
        (None, Producer::Closed(failure)) => match failure.take() {
          Some(error) => Err(error),
          None => Ok(Take::End),
        },
      }
    }
  }
}

#[doc = "Project each input onto one comparable value and publish only changes."]
#[doc = "The projection runs for every row, including duplicates. Check read authority"]
#[doc = "there. A failed projection or write leaves the previous value in place."]
pub struct Derived<T, Project, Output> {
  last: Distinct<T>,
  project: Project,
  output: Output,
}

impl<T: Copy + Eq, Project, Output> Derived<T, Project, Output> {
  pub fn new(project: Project, output: Output) -> Result<Self, Never> {
    Ok(Self {
      last: Distinct::Unknown,
      project,
      output,
    })
  }

  #[doc = "Forget the last value on a source change, revocation or view reset."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn invalidate() -> impl Effect<(), Never, Self> {
    |derived: &mut Self| derived.last.invalidate()
  }
}

impl<T, Project, Output, Row, R: ?Sized> Sink<Row, R> for Derived<T, Project, Output>
where
  T: Copy + Eq,
  Project: FnMut(Row, &mut R) -> Result<T, Output::Error>,
  Output: Sink<T, R>,
{
  type Error = Output::Error;

  fn push(&mut self, row: Row) -> impl Effect<Demand, Self::Error, R> {
    move |services: &mut R| {
      let value = (self.project)(row, services)?;
      let mut candidate = self.last;
      let Ok(change) = candidate.changed(value);

      match change {
        None => Ok(Demand::More),
        Some(changed) => {
          let demand = self.output.push(*changed).run(services)?;
          self.last = candidate;
          Ok(demand)
        }
      }
    }
  }
}
