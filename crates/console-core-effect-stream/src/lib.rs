//! Drive an effectful source into a sink for a bounded number of pulls.

#![no_std]
#![forbid(unsafe_code)]

use console_core_effect_pull::{Pull, Take};
use console_core_effect_sink::{Demand, Sink};
use console_core_state_machine::portable::Effect;
use core::ops::ControlFlow;

mod machine;
pub use machine::{Machine, Update};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
  Budget,
  Pending,
  End,
  Sink,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Failure<Read, Write> {
  Read(Read),
  Write(Write),
}

#[doc = "Each delivered item belongs to the sink, including on failure. Resuming"]
#[doc = "starts with the next item. Dropping an unrun pump consumes nothing."]
#[must_use = "this effect does nothing until it is run"]
pub fn pump<R: ?Sized, S: Pull<R>, D: Sink<S::Item, R>>(
  source: &mut S,
  sink: &mut D,
  limit: u32,
) -> impl Effect<Stop, Failure<S::Error, D::Error>, R> {
  move |services: &mut R| {
    for _ in 0..limit {
      let progress = transfer(source, sink, services)?;

      match progress {
        ControlFlow::Break(reason) => return Ok(reason),
        ControlFlow::Continue(Demand::Stop) => return Ok(Stop::Sink),
        ControlFlow::Continue(Demand::More) => {}
      }
    }

    Ok(Stop::Budget)
  }
}

fn transfer<R: ?Sized, S: Pull<R>, D: Sink<S::Item, R>>(
  source: &mut S,
  sink: &mut D,
  services: &mut R,
) -> Result<ControlFlow<Stop, Demand>, Failure<S::Error, D::Error>> {
  let next = source.pull().run(services).map_err(Failure::Read)?;

  match next {
    Take::Pending => Ok(ControlFlow::Break(Stop::Pending)),
    Take::End => Ok(ControlFlow::Break(Stop::End)),
    Take::Item(item) => sink
      .push(item)
      .run(services)
      .map_err(Failure::Write)
      .map(ControlFlow::Continue),
  }
}
