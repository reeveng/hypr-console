//! Merge a burst into one value. The first push signals the parent to
//! schedule a flush. Further pushes update the batch without another wake.
//! Flush at a boundary chosen by the parent, such as the end of a frame.
//! A flush consumes whatever is pending at that instant.

use console_core_state_machine_contract::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

#[doc = "Combine earlier and later inputs in arrival order. Keep the result bounded"]
#[doc = "when the producer can outpace the consumer."]
pub trait Merge: Sized {
  fn merge(self, later: Self) -> Result<Self, Never>;
}

#[doc = "Use `Batch<()>` for a dirty flag when every change requires the same work."]
impl Merge for () {
  fn merge(self, (): Self) -> Result<Self, Never> {
    Ok(())
  }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Batch<T> {
  #[default]
  Empty,
  Pending(T),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request<T> {
  Push(T),
  Flush,
}

#[doc = "Both effects are local. The parent owns scheduling and any subsequent I/O."]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect<T> {
  Schedule,
  Ready(T),
}

impl<T> EffectDependencies for Effect<T> {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[])
  }
}

impl<T: Merge> Batch<T> {
  #[doc = "Use when the driver already has a flush boundary. To schedule a wake"]
  #[doc = "on the first push, handle `Request::Push` directly instead."]
  pub fn accumulate(&mut self, value: T) -> Result<(), Never> {
    let Ok(_already_scheduled) = Self::apply_to(self, Request::Push(value));
    Ok(())
  }

  pub fn flush(&mut self) -> Result<Option<T>, Never> {
    let Ok(effect) = Self::apply_to(self, Request::Flush);

    Ok(match effect {
      Some(Effect::Ready(value)) => Some(value),
      Some(Effect::Schedule) | None => None,
    })
  }
}

#[doc = "Owner = The parent owns one merged value and one flush obligation."]
#[doc = "Lifetime = 1 burst ending at the next flush or parent drop"]
#[doc = "Cost = 1 merge or emitted effect per request"]
#[doc = "Failure = An empty flush is silent and merging is infallible."]
#[doc = "Recovery = Restoring pending work schedules a new flush."]
#[doc = "Late events = Flush takes the current value once even if the wake was scheduled earlier."]
#[doc = "Authorize Initialize by batch owner -> Schedule"]
#[doc = "Authorize Push by producer -> Schedule"]
#[doc = "Authorize Flush by parent scheduler -> Ready"]
impl<T: Merge> SingleEffectMachine for Batch<T> {
  type Input = ();
  type State = Self;
  type Request = Request<T>;
  type Effect = Effect<T>;

  #[doc = "A new driver must schedule its own flush for a restored batch."]
  fn initialize(
    _: &(),
    previous: Option<Self>,
  ) -> Result<SingleTransition<Self, Effect<T>>, Never> {
    match previous {
      Some(Self::Pending(value)) => Self::handle(Self::Empty, Request::Push(value)),
      Some(Self::Empty) | None => Ok(SingleTransition {
        state: Self::Empty,
        effect: None,
      }),
    }
  }

  fn handle(
    state: Self,
    request: Self::Request,
  ) -> Result<SingleTransition<Self, Effect<T>>, Never> {
    let (next, effect) = match (state, request) {
      (Self::Empty, Request::Push(value)) => (Self::Pending(value), Some(Effect::Schedule)),
      (Self::Pending(earlier), Request::Push(later)) => {
        let Ok(value) = earlier.merge(later);
        (Self::Pending(value), None)
      }
      (Self::Empty, Request::Flush) => (Self::Empty, None),
      (Self::Pending(value), Request::Flush) => (Self::Empty, Some(Effect::Ready(value))),
    };

    Ok(SingleTransition {
      state: next,
      effect,
    })
  }
}
