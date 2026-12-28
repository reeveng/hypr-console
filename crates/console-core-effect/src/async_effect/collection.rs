//! Bounded scheduling for independent effects and for drivers that discover work as replies arrive.

use console_core_arithmetic::WithinLimitsSubtract;
use core::num::NonZeroU32;
use core::ops::ControlFlow;
use std::boxed::Box;
use std::collections::VecDeque;
use std::sync::Arc;
use std::vec::Vec;

use console_core_never::Never;
use console_core_number_conversion::{fixed_index, index};

use super::{
  ContextOf, Effect, Fiber, Interrupted, JoinMode, ScopedDriver, combine_failure, discard,
  registered,
};
use crate::{Cause, Defect, Exit};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Concurrency {
  Sequential,
  Bounded(NonZeroU32),
  #[default]
  Inherit,
}

#[doc = "The running children of a bounded batch, tied to the scope that starts them."]
#[doc = "Dropping the batch interrupts its pending children. The scope still drives their cleanup."]
pub struct PendingEffects<'scope, A, E, R> {
  driver: &'scope ScopedDriver<E, R>,
  limit: NonZeroU32,
  fibers: Vec<Fiber<A, E>>,
}

struct Queued<'a, T>(&'a mut VecDeque<T>);

impl<T> Iterator for Queued<'_, T> {
  type Item = T;

  fn next(&mut self) -> Option<T> {
    self.0.pop_front()
  }
}

impl<A, E, R> Drop for PendingEffects<'_, A, E, R> {
  fn drop(&mut self) {
    for fiber in &self.fibers {
      fiber.interrupt();
    }
  }
}

impl<E, R> ScopedDriver<E, R>
where
  E: Send + 'static,
  R: Send + Sync + 'static,
{
  #[doc = "Bound the number of children that a dynamic producer can start."]
  pub fn batch<A>(&self, limit: NonZeroU32) -> Result<PendingEffects<'_, A, E, R>, Never> {
    Ok(PendingEffects {
      driver: self,
      limit,
      fibers: Vec::new(),
    })
  }
}

impl<A, E, R> PendingEffects<'_, A, E, R>
where
  A: Send + 'static,
  E: Send + 'static,
  R: Send + Sync + 'static,
{
  pub fn available(&self) -> Result<u64, Never> {
    let Ok(running) = fixed_index(self.fibers.len());

    Ok(u64::from(self.limit.get()).within_limits_subtract(running))
  }

  async fn start_next(
    &mut self,
    queued: &mut (impl Iterator<Item = Effect<A, E, R>> + Send),
  ) -> Result<ControlFlow<()>, Cause<E>> {
    self
      .driver
      .0
      .cancel
      .check()
      .map_err(|Interrupted| Cause::Interrupt)?;
    let effect = match queued.next() {
      Some(effect) => effect,
      None => return Ok(ControlFlow::Break(())),
    };

    match registered(effect, self.driver.0.clone()).await {
      Exit::Success(fiber) => {
        self.fibers.push(fiber);
        Ok(ControlFlow::Continue(()))
      }
      Exit::Failure(cause) => Err(cause),
    }
  }

  #[doc = "Fill free slots from the iterator and collect the available replies."]
  #[doc = ""]
  #[doc = "Repeat with the same batch to refill it. Submission order breaks ties"]
  #[doc = "found in the same poll. Propagate a failed exit to close the driver scope,"]
  #[doc = "interrupt unfinished children, and wait for their cleanup."]
  pub async fn join(
    &mut self,
    queued: &mut (impl Iterator<Item = Effect<A, E, R>> + Send),
    mode: JoinMode,
  ) -> Exit<Vec<A>, E> {
    let Ok(available) = self.available();

    for _ in 0..available {
      match self.start_next(queued).await {
        Ok(ControlFlow::Continue(())) => {}
        Ok(ControlFlow::Break(())) => break,
        Err(cause) => return Exit::Failure(cause),
      }
    }

    self.driver.join_ready(&mut self.fibers, mode).await
  }

  #[doc = "Take waiting effects from the front of a dynamic queue as slots become available."]
  pub async fn join_queued(
    &mut self,
    queued: &mut VecDeque<Effect<A, E, R>>,
    mode: JoinMode,
  ) -> Exit<Vec<A>, E> {
    self.join(&mut Queued(queued), mode).await
  }
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "reusable traversal recipes lend their immutable inputs and mapper to each active run"
  )
)]
impl<A, E, R> Effect<A, E, R>
where
  A: Send + 'static,
  E: Send + 'static,
  R: Send + Sync + 'static,
{
  #[doc = "Set the inherited limit for this subtree. Each collection applies the"]
  #[doc = "limit to its own children. The runtime starts with a limit of one."]
  pub fn with_concurrency(self, limit: NonZeroU32) -> Self {
    Self::recipe(move |context| {
      self.run(ContextOf {
        concurrency: limit,
        ..context
      })
    })
  }

  #[doc = "Run effects in a rolling batch, returning values in input order."]
  pub fn all(effects: Vec<Self>, concurrency: Concurrency) -> Effect<Vec<A>, E, R> {
    Self::for_each(effects, concurrency, Clone::clone)
  }

  #[doc = "Make each effect when a slot is available. The first failure stops the traversal"]
  #[doc = "and the scope drains started work before returning."]
  pub fn for_each<T: Send + Sync + 'static>(
    items: Vec<T>,
    concurrency: Concurrency,
    make: impl Fn(&T) -> Self + Send + Sync + 'static,
  ) -> Effect<Vec<A>, E, R> {
    let plan = Arc::new((items, make));
    Effect::with_scoped_driver(move |driver| {
      let run = Arc::clone(&plan);
      Box::pin(async move {
        let Ok(limit) = limit(driver, concurrency);
        let effects = run.0.iter().map(&run.1);

        collect(driver, limit, effects).await
      })
    })
  }

  #[doc = "Traverse for side effects, dropping replies as they arrive."]
  pub fn for_each_discard<T: Send + Sync + 'static>(
    items: Vec<T>,
    concurrency: Concurrency,
    make: impl Fn(&T) -> Self + Send + Sync + 'static,
  ) -> Effect<(), E, R> {
    let plan = Arc::new((items, make));
    Effect::with_scoped_driver(move |driver| {
      let run = Arc::clone(&plan);
      Box::pin(async move {
        let Ok(limit) = limit(driver, concurrency);
        let effects = run.0.iter().map(&run.1);

        drain(driver, limit, effects, (), |&mut (), values| {
          drop(values);

          Ok(())
        })
        .await
      })
    })
  }

  #[doc = "Run effects in waves. Each wave drains fully before the next wave starts."]
  #[doc = "Use [`Self::all`] to refill individual slots as soon as they are free."]
  pub fn collect_bounded(effects: Vec<Self>, limit: NonZeroU32) -> Effect<Vec<A>, E, R> {
    let plan = Arc::new(effects);
    Effect::with_scoped_driver(move |driver| {
      let run = Arc::clone(&plan);
      Box::pin(async move {
        let Ok(width) = index(limit.get());
        let mut values = Vec::with_capacity(run.len());

        for wave in run.chunks(width) {
          match collect(driver, limit, wave.iter().cloned()).await {
            Exit::Success(replies) => values.extend(replies),
            Exit::Failure(cause) => return combine_failure(cause, discard(values)),
          }
        }

        Exit::Success(values)
      })
    })
  }
}

fn limit<E, R>(
  driver: &ScopedDriver<E, R>,
  concurrency: Concurrency,
) -> Result<NonZeroU32, Never> {
  Ok(match concurrency {
    Concurrency::Sequential => NonZeroU32::MIN,
    Concurrency::Bounded(limit) => limit,
    Concurrency::Inherit => driver.0.concurrency,
  })
}

async fn collect<A, E, R>(
  driver: &ScopedDriver<E, R>,
  limit: NonZeroU32,
  effects: impl ExactSizeIterator<Item = Effect<A, E, R>> + Send,
) -> Exit<Vec<A>, E>
where
  A: Send + 'static,
  E: Send + 'static,
  R: Send + Sync + 'static,
{
  let slots: Vec<Option<A>> = (0..effects.len()).map(|_| None).collect();
  let indexed = effects.enumerate().map(|(position, effect)| {
    let Ok(at) = fixed_index(position);
    effect.map(move |value| (at, value))
  });
  let collected = drain(driver, limit, indexed, slots, |ordered, replies| {
    place_replies(ordered, replies)
  })
  .await;

  match collected {
    Exit::Success(ordered) => match ordered.into_iter().collect::<Option<Vec<A>>>() {
      Some(values) => Exit::Success(values),
      None => Exit::Failure(Cause::Die(Defect::ClosedScope)),
    },
    Exit::Failure(cause) => Exit::Failure(cause),
  }
}

fn place_replies<A>(ordered: &mut [Option<A>], replies: Vec<(u64, A)>) -> Result<(), Defect> {
  for (position, value) in replies {
    let Ok(at) = index(position);
    let slot = ordered.get_mut(at).ok_or(Defect::ClosedScope)?;
    *slot = Some(value);
  }

  Ok(())
}

fn receive_batch<A, E, S>(
  batch: Exit<Vec<A>, E>,
  state: &mut S,
  receive: &mut impl FnMut(&mut S, Vec<A>) -> Result<(), Defect>,
) -> Result<ControlFlow<()>, Cause<E>> {
  let replies = match batch {
    Exit::Success(replies) => replies,
    Exit::Failure(cause) => return Err(cause),
  };

  match replies.as_slice() {
    [] => Ok(ControlFlow::Break(())),
    [_, ..] => {
      receive(state, replies).map_err(Cause::Die)?;
      Ok(ControlFlow::Continue(()))
    }
  }
}

async fn drain<A, E, R, S>(
  driver: &ScopedDriver<E, R>,
  limit: NonZeroU32,
  mut effects: impl ExactSizeIterator<Item = Effect<A, E, R>> + Send,
  mut state: S,
  mut receive: impl FnMut(&mut S, Vec<A>) -> Result<(), Defect> + Send,
) -> Exit<S, E>
where
  A: Send + 'static,
  E: Send + 'static,
  R: Send + Sync + 'static,
  S: Send,
{
  let Ok(mut batch) = driver.batch(limit);
  let Ok(count) = fixed_index(effects.len());

  for _ in 0..=count {
    let replies = batch.join(&mut effects, JoinMode::Wait).await;

    match receive_batch(replies, &mut state, &mut receive) {
      Ok(ControlFlow::Break(())) => return Exit::Success(state),
      Ok(ControlFlow::Continue(())) => {}
      Err(cause) => return combine_failure(cause, discard(state)),
    }
  }

  combine_failure(Cause::Die(Defect::ClosedScope), discard(state))
}
