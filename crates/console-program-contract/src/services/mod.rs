//! Each provider is scoped to the caller's grants. A program supplies the
//! protocol types and a backend implements just the services it can provide.
//! `Delivery::Fragment` is a live observation. It cannot advance a cursor or
//! be replayed.

use console_core_time::Duration;

pub use crate::configuration;
use crate::replication::Operation;
use console_core_effect::portable::{Effect, ScopeError, using};
pub use console_core_state_machine::identity::{self, Grant};
pub use console_core_state_machine::{admission, feed, registration};
pub use console_core_time::{MonotonicClock, monotonic_time};

pub mod accounts;
pub mod connectivity;
pub mod control;
pub mod desktop;
pub mod devices;
pub mod kernel;
pub mod library;
pub mod links;
pub mod platform;
pub mod software;
pub mod startup;
pub mod storage;
pub mod work;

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

pub trait Process<Command, Answer> {
  type Error;

  fn capture(&mut self, command: &Command) -> Result<Answer, Self::Error>;

  fn stream(&mut self, command: &Command) -> Result<Answer, Self::Error>;
}

#[must_use = "run the effect to capture the command result"]
pub fn capture<Command, Answer, P: Process<Command, Answer> + ?Sized>(
  command: &Command,
) -> impl Effect<Answer, P::Error, P> {
  move |provider: &mut P| provider.capture(command)
}

#[must_use = "run the effect to stream the command output"]
pub fn stream<Command, Answer, P: Process<Command, Answer> + ?Sized>(
  command: &Command,
) -> impl Effect<Answer, P::Error, P> {
  move |provider: &mut P| provider.stream(command)
}

pub trait Console {
  type Error;

  fn print(&mut self, line: &str) -> Result<(), Self::Error>;
}

#[must_use = "run the effect to print the line"]
pub fn print<P: Console + ?Sized>(line: &str) -> impl Effect<(), P::Error, P> {
  move |provider: &mut P| provider.print(line)
}

pub trait Terminal<Prompt, Choice, Correction> {
  type Error;

  fn prompt(
    &mut self,
    question: &Prompt,
  ) -> Result<console_core_state_machine::prompt::Answer<Choice, Correction>, Self::Error>;
}

#[must_use = "run the effect to ask for a choice"]
pub fn prompt<Prompt, Choice, Correction, P: Terminal<Prompt, Choice, Correction> + ?Sized>(
  question: &Prompt,
) -> impl Effect<console_core_state_machine::prompt::Answer<Choice, Correction>, P::Error, P> {
  move |provider: &mut P| provider.prompt(question)
}

pub trait Notifications<Notification> {
  type Error;

  fn notify(&mut self, notification: &Notification) -> Result<(), Self::Error>;
}

#[must_use = "run the effect to post the notification"]
pub fn notify<Notification, P: Notifications<Notification> + ?Sized>(
  notification: &Notification,
) -> impl Effect<(), P::Error, P> {
  move |provider: &mut P| provider.notify(notification)
}

pub trait Events {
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

  fn publish(&mut self, notice: feed::Notice<Self::Change>) -> Result<(), Self::Error>;
}

#[must_use = "run the effect to start the subscription"]
pub fn subscribe<P: Events>(
  group: P::Group,
  watch: feed::Watch,
) -> impl Effect<Subscription, P::Error, P> {
  move |provider: &mut P| provider.subscribe(group, watch)
}

#[doc = "Run the body on the open handle and release it on success or failure."]
#[must_use]
pub fn with_subscription<P: Events, Value, BodyError, Work>(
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
pub fn receive<P: Events>(
  subscription: Subscription,
) -> impl Effect<Delivery<P::Change>, P::Error, P> {
  move |provider: &mut P| provider.receive(subscription)
}

#[must_use = "run the effect to rescan after a gap"]
pub fn rescan<P: Events>(subscription: Subscription) -> impl Effect<feed::Sequence, P::Error, P> {
  move |provider: &mut P| provider.rescan(subscription)
}

#[must_use = "run the effect to release the subscription"]
pub fn unsubscribe<P: Events>(subscription: Subscription) -> impl Effect<(), P::Error, P> {
  move |provider: &mut P| provider.unsubscribe(subscription)
}

#[must_use = "run the effect to publish the notice"]
pub fn publish<P: Events>(notice: feed::Notice<P::Change>) -> impl Effect<(), P::Error, P> {
  move |provider: &mut P| provider.publish(notice)
}

pub trait Clock {
  type Error;

  fn schedule(&mut self, after: Duration) -> Result<Operation, Self::Error>;

  fn cancel_deadline(&mut self, deadline: Operation) -> Result<(), Self::Error>;
}

#[must_use = "run the effect to schedule the deadline"]
pub fn schedule<P: Clock>(after: Duration) -> impl Effect<Operation, P::Error, P> {
  move |provider: &mut P| provider.schedule(after)
}

#[must_use = "run the effect to cancel the deadline"]
pub fn cancel_deadline<P: Clock>(deadline: Operation) -> impl Effect<(), P::Error, P> {
  move |provider: &mut P| provider.cancel_deadline(deadline)
}
