//! Typed failures, defects, interruption and ordered cleanup failures.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::boxed::Box;
use core::fmt;

use alloc::string::String;
use alloc::vec::Vec;
use core::any::Any;

use console_core_iteration::{Endless, Step, iterate};
use console_core_never::Never;

#[derive(Debug)]
pub enum Defect {
  Panic(Box<dyn Any + Send>),
  ClosedScope,
  Iteration(Endless),
}

impl fmt::Display for Defect {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Panic(payload) => {
        let message = payload
          .downcast_ref::<&str>()
          .copied()
          .or_else(|| payload.downcast_ref::<String>().map(String::as_str));

        match message {
          Some(text) => write!(to, "panicked: {text}"),
          None => to.write_str("panicked"),
        }
      }
      Self::ClosedScope => to.write_str("the worker was already joined"),
      Self::Iteration(error) => error.fmt(to),
    }
  }
}

#[derive(Debug)]
pub enum Cause<E> {
  Fail(E),
  Die(Defect),
  Interrupt,
  Sequential(Box<Cause<E>>, Box<Cause<E>>),
}

enum Pending<E, F> {
  Unvisited(Cause<E>),
  Mapped(Cause<F>),
}

enum Work<E, F> {
  Visit(Cause<E>),
  Finish(Cause<F>),
}

impl<E> Cause<E> {
  pub fn map_error<F>(self, mut map: impl FnMut(E) -> F) -> Result<Cause<F>, Never> {
    let mut pending = Vec::new();
    let start = (Work::Visit(self), &mut pending, &mut map);
    let mapped = iterate(start, |(work, stack, convert)| {
      let Ok(step) = advance(work, stack, convert);
      Ok(match step {
        Step::Again(next) => Step::Again((next, stack, convert)),
        Step::Halt(cause) => Step::Halt(cause),
      })
    });
    Ok(match mapped {
      Ok(cause) => cause,
      Err(error) => Cause::Die(Defect::Iteration(error)),
    })
  }
}

fn advance<E, F>(
  work: Work<E, F>,
  pending: &mut Vec<Pending<E, F>>,
  map: &mut impl FnMut(E) -> F,
) -> Result<Step<Work<E, F>, Cause<F>>, Never> {
  match work {
    Work::Visit(cause) => Ok(Step::Again({
      let Ok(answer) = visit(cause, pending, map);

      answer
    })),
    Work::Finish(mapped) => finish(mapped, pending),
  }
}

fn visit<E, F>(
  cause: Cause<E>,
  pending: &mut Vec<Pending<E, F>>,
  map: &mut impl FnMut(E) -> F,
) -> Result<Work<E, F>, Never> {
  Ok(match cause {
    Cause::Fail(error) => Work::Finish(Cause::Fail(map(error))),
    Cause::Die(defect) => Work::Finish(Cause::Die(defect)),
    Cause::Interrupt => Work::Finish(Cause::Interrupt),
    Cause::Sequential(first, second) => {
      pending.push(Pending::Unvisited(*second));
      Work::Visit(*first)
    }
  })
}

fn finish<E, F>(
  mapped: Cause<F>,
  pending: &mut Vec<Pending<E, F>>,
) -> Result<Step<Work<E, F>, Cause<F>>, Never> {
  Ok(match pending.pop() {
    Some(Pending::Unvisited(second)) => {
      pending.push(Pending::Mapped(mapped));
      Step::Again(Work::Visit(second))
    }
    Some(Pending::Mapped(first)) => Step::Again(Work::Finish(Cause::Sequential(
      Box::new(first),
      Box::new(mapped),
    ))),
    None => Step::Halt(mapped),
  })
}

impl<E: fmt::Display> fmt::Display for Cause<E> {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Fail(error) => error.fmt(to),
      Self::Die(defect) => defect.fmt(to),
      Self::Interrupt => to.write_str("interrupted"),
      Self::Sequential(first, second) => write!(to, "{first}, then {second}"),
    }
  }
}
