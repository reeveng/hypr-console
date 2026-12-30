//! Transform each input with one effect using the same provider.

#![no_std]
#![forbid(unsafe_code)]

use console_core_effect_pull::{Pull, Take};
use console_core_state_machine::portable::Effect;
use core::marker::PhantomData;

#[derive(Debug, PartialEq, Eq)]
pub enum Failure<Read, Transform> {
  Read(Read),
  Transform(Transform),
}

pub struct Channel<Source, Map, Output, Error> {
  pub source: Source,
  transform: Map,
  result: PhantomData<fn() -> Result<Output, Error>>,
}

impl<S, M, T, E> Channel<S, M, T, E> {
  pub fn new(source: S, transform: M) -> Result<Self, console_core_state_machine::Never> {
    Ok(Self {
      source,
      transform,
      result: PhantomData,
    })
  }
}

impl<R: ?Sized, S: Pull<R>, M, T, E, Work> Pull<R> for Channel<S, M, T, E>
where
  M: FnMut(S::Item) -> Work,
  Work: Effect<T, E, R>,
{
  type Item = T;
  type Error = Failure<S::Error, E>;

  fn pull(&mut self) -> impl Effect<Take<T>, Self::Error, R> {
    let transform = &mut self.transform;
    transform_next(&mut self.source, move |value, services| {
      transform(value).run(services)
    })
  }
}

#[doc = "Run a single transformation while the input is borrowed. Both stages"]
#[doc = "share the supplied provider and only emitted items reach the transform."]
#[must_use = "this effect does nothing until it is run"]
pub fn transform_next<R: ?Sized, S: Pull<R>, T, E>(
  source: &mut S,
  transform: impl FnOnce(S::Item, &mut R) -> Result<T, E>,
) -> impl Effect<Take<T>, Failure<S::Error, E>, R> {
  move |services: &mut R| {
    let take = source.pull().run(services).map_err(Failure::Read)?;

    match take {
      Take::Item(value) => transform(value, services)
        .map(Take::Item)
        .map_err(Failure::Transform),
      Take::Pending => Ok(Take::Pending),
      Take::End => Ok(Take::End),
    }
  }
}
