//! Subscribe within a grant and release the handle on success or failure.
#![no_std]
#![forbid(unsafe_code)]

use console_core_effect_scope::{ScopeError, using};
use console_core_state_machine::feed;
use console_core_state_machine::portable::Effect;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Subscription(pub u64);

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Delivery<T> {
  Changed(T),
  Fragment(T),
  Gap,
  Closed,
  CaughtUp,
}

pub fn deliver<T>(
  read: feed::Read<T>,
) -> Result<Option<Delivery<T>>, console_core_state_machine::Never> {
  Ok(match read {
    feed::Read::Durable(entry) => Some(Delivery::Changed(entry.body)),
    feed::Read::Fragment(body) => Some(Delivery::Fragment(body)),
    feed::Read::Gap { retained: _ }
    | feed::Read::Closed
    | feed::Read::CaughtUp
    | feed::Read::Unknown => {
      let Ok(delivery) = quiet(read);

      delivery
    }
  })
}

fn quiet<T>(
  read: feed::Read<T>,
) -> Result<Option<Delivery<T>>, console_core_state_machine::Never> {
  Ok(match read {
    feed::Read::Gap { retained: _ } => Some(Delivery::Gap),
    feed::Read::Closed => Some(Delivery::Closed),
    feed::Read::CaughtUp => Some(Delivery::CaughtUp),
    feed::Read::Unknown | feed::Read::Durable(_) | feed::Read::Fragment(_) => None,
  })
}

pub trait EventSubscription {
  type Error;
  type Group;
  type Change;

  fn subscribe(
    &mut self,
    group: Self::Group,
    watch: feed::Watch,
  ) -> Result<Subscription, Self::Error>;

  fn receive(
    &mut self,
    subscription: Subscription,
  ) -> Result<Delivery<Self::Change>, Self::Error>;

  fn rescan(&mut self, subscription: Subscription) -> Result<feed::Sequence, Self::Error>;

  fn unsubscribe(&mut self, subscription: Subscription) -> Result<(), Self::Error>;
}

pub trait EventPublication {
  type Error;
  type Change;

  fn publish(&mut self, notice: feed::Notice<Self::Change>) -> Result<(), Self::Error>;
}

#[must_use = "run the effect to start the subscription"]
pub fn subscribe<P: EventSubscription>(
  group: P::Group,
  watch: feed::Watch,
) -> impl Effect<Subscription, P::Error, P> {
  move |provider: &mut P| provider.subscribe(group, watch)
}

#[doc = "Run the body on the open handle and release it on success or failure."]
#[must_use = "this effect does nothing until it is run"]
pub fn with_subscription<P: EventSubscription, Value, BodyError, Work>(
  group: P::Group,
  watch: feed::Watch,
  body: impl FnOnce(Subscription) -> Work,
) -> impl Effect<Value, ScopeError<P::Error, BodyError>, P>
where
  Work: Effect<Value, BodyError, P>,
{
  using(subscribe(group, watch), body, unsubscribe)
}

#[must_use = "run the effect to receive the next change"]
pub fn receive<P: EventSubscription>(
  subscription: Subscription,
) -> impl Effect<Delivery<P::Change>, P::Error, P> {
  move |provider: &mut P| provider.receive(subscription)
}

#[must_use = "run the effect to rescan after a gap"]
pub fn rescan<P: EventSubscription>(
  subscription: Subscription,
) -> impl Effect<feed::Sequence, P::Error, P> {
  move |provider: &mut P| provider.rescan(subscription)
}

#[must_use = "run the effect to release the subscription"]
pub fn unsubscribe<P: EventSubscription>(
  subscription: Subscription,
) -> impl Effect<(), P::Error, P> {
  move |provider: &mut P| provider.unsubscribe(subscription)
}

#[must_use = "run the effect to publish the notice"]
pub fn publish<P: EventPublication>(
  notice: feed::Notice<P::Change>,
) -> impl Effect<(), P::Error, P> {
  move |provider: &mut P| provider.publish(notice)
}
