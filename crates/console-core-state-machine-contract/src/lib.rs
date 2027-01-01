#![no_std]
#![forbid(unsafe_code)]

#[cfg(feature = "alloc")]
extern crate alloc;

#[cfg(feature = "alloc")]
use alloc::{collections::BTreeSet, vec, vec::Vec};

mod dependency;
pub mod identity;
pub mod portable;
pub mod scope;
mod single;

pub use console_core_never::Never;
pub use dependency::{EffectDependencies, Service};
pub use single::{RestorableMachine, SingleEffectMachine, SingleTransition};

pub enum Fit {
  Same,
  Different,
}

impl Fit {
  #[doc = "Compare borrowed keys without cloning or ordering them. An exact match"]
  #[doc = "consumes the single expected key and leaves no remainder."]
  #[doc = "Uses no services."]
  pub fn between<T: PartialEq + ?Sized>(expected: &T, received: &T) -> Result<Self, Never> {
    Ok(match [expected].strip_prefix(&[received]) {
      Some([]) => Self::Same,
      Some([_, ..]) | None => Self::Different,
    })
  }
}

#[doc = "The driver supplies a destination for one or more turns. A closure taking"]
#[doc = "an effect works without an allocator. With `alloc`, `Queue` stores the effects."]
#[doc = ""]
#[doc = "Accept each effect in order. Collect or inspect the values here and leave"]
#[doc = "execution to the driver after the transition. Offers are infallible, so a"]
#[doc = "bounded collector must have room for the turn or handle overflow itself."]
pub trait EffectCollector<E> {
  #[doc = "Uses no services."]
  fn offer(&mut self, effect: E) -> Result<(), Never>;

  #[doc = "Uses no services."]
  fn offer_all(&mut self, effects: impl IntoIterator<Item = E>) -> Result<(), Never> {
    for effect in effects {
      let Ok(()) = self.offer(effect);
    }

    Ok(())
  }
}

impl<E, F: FnMut(E)> EffectCollector<E> for F {
  fn offer(&mut self, effect: E) -> Result<(), Never> {
    self(effect);
    Ok(())
  }
}

#[doc = "Initialization and each request send zero or more effects to a supplied collector."]
#[doc = "With `alloc`, `initial_transition` and `transition` collect them in an owned vector."]
#[doc = "Use [`Queued`] to adapt a [`SingleEffectMachine`] to this interface."]
pub trait MultiEffectMachine {
  type Input;
  type State;
  type Request;
  type Effect: EffectDependencies;

  #[doc = "Uses no services."]
  fn initialize(
    input: &Self::Input,
    previous: Option<Self::State>,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<Self::State, Never>;

  #[doc = "Uses no services."]
  fn handle(
    state: Self::State,
    request: Self::Request,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<Self::State, Never>;

  #[cfg(feature = "alloc")]
  #[doc = "Uses no services."]
  fn initial_transition(
    input: &Self::Input,
    previous: Option<Self::State>,
  ) -> Result<Transition<Self::State, Self::Effect>, Never> {
    let Ok(mut queued) = Queue::unbounded();
    let Ok(state) = Self::initialize(input, previous, &mut queued);
    let Ok(effects) = queued.take_all();

    Ok(Transition { state, effects })
  }

  #[cfg(feature = "alloc")]
  #[doc = "Uses no services."]
  fn transition(
    state: Self::State,
    request: Self::Request,
  ) -> Result<Transition<Self::State, Self::Effect>, Never> {
    let Ok(mut queued) = Queue::unbounded();
    let Ok(next) = Self::handle(state, request, &mut queued);
    let Ok(effects) = queued.take_all();

    Ok(Transition {
      state: next,
      effects,
    })
  }
}

#[doc = "Adapt a single-effect machine to a host that requires [`MultiEffectMachine`]."]
#[doc = "Forward the child's optional effect to the collector supplied by the host."]
pub struct Queued<M>(core::marker::PhantomData<fn() -> M>);

#[doc = "Owner = The queue adapter forwards ownership to its single-effect machine and collector."]
#[doc = "Lifetime = 1 delegated transition per call"]
#[doc = "Cost = 1 collected effect at most per transition"]
#[doc = "Failure = The underlying machine determines refusal and the collector owns admission."]
#[doc = "Recovery = Forward previous state to the underlying initializer."]
#[doc = "Late events = The wrapped machine validates each request against its own pending state."]
#[doc = "Authorize Initialize by wrapped machine owner -> Effect"]
#[doc = "Authorize Request by wrapped machine driver -> Effect"]
impl<M: SingleEffectMachine> MultiEffectMachine for Queued<M> {
  type Input = M::Input;
  type State = M::State;
  type Request = M::Request;
  type Effect = M::Effect;

  fn initialize(
    input: &Self::Input,
    previous: Option<Self::State>,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<Self::State, Never> {
    let Ok(turn) = M::initialize(input, previous);
    let Ok(()) = effects.offer_all(turn.effect);
    Ok(turn.state)
  }

  fn handle(
    state: Self::State,
    request: Self::Request,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<Self::State, Never> {
    let Ok(turn) = M::handle(state, request);
    let Ok(()) = effects.offer_all(turn.effect);
    Ok(turn.state)
  }
}

#[cfg(feature = "alloc")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transition<S, E> {
  pub state: S,
  pub effects: Vec<E>,
}

#[cfg(feature = "alloc")]
impl<S, E> Transition<S, E> {
  pub fn new(state: S, effects: Vec<E>) -> Result<Self, Never> {
    Ok(Transition { state, effects })
  }

  pub fn without_effects(state: S) -> Result<Self, Never> {
    Ok(Transition {
      state,
      effects: Vec::new(),
    })
  }

  #[doc = "Check every effect against the resulting state before handing any work to a driver. The policy may capture permissions derived from the previous state and request. On denial the entire transition is discarded."]
  pub fn authorize<F>(self, policy: impl Fn(&S, &E) -> Result<(), F>) -> Result<Self, F> {
    for effect in &self.effects {
      policy(&self.state, effect)?;
    }

    Ok(self)
  }

  pub fn offered(self, to: &mut impl EffectCollector<E>) -> Result<S, Never> {
    let Transition { state, effects } = self;
    let Ok(()) = to.offer_all(effects);

    Ok(state)
  }
}

#[cfg(feature = "alloc")]
impl<S, E: EffectDependencies> Transition<S, E> {
  pub fn services(&self) -> Result<BTreeSet<Service>, Never> {
    Ok(
      self
        .effects
        .iter()
        .flat_map(|effect| {
          let Ok(services) = effect.services();
          services.iter().copied()
        })
        .collect(),
    )
  }
}

#[cfg(feature = "alloc")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Queue<T> {
  items: Vec<T>,
}

#[cfg(feature = "alloc")]
impl<T> EffectCollector<T> for Queue<T> {
  fn offer(&mut self, item: T) -> Result<(), Never> {
    Queue::offer(self, item)
  }

  fn offer_all(&mut self, items: impl IntoIterator<Item = T>) -> Result<(), Never> {
    Queue::offer_all(self, items)
  }
}

#[cfg(feature = "alloc")]
impl<T> Queue<T> {
  pub fn unbounded() -> Result<Self, Never> {
    Ok(Queue { items: Vec::new() })
  }

  pub fn with_capacity(capacity: u32) -> Result<Self, Never> {
    let Ok(requested) = console_core_number_conversion::index(capacity);

    Ok(Queue {
      items: Vec::with_capacity(requested.min(4096)),
    })
  }

  #[doc = "Uses no services."]
  #[doc = "Reject unknown services."]
  pub fn offer(&mut self, item: T) -> Result<(), Never> {
    self.items.push(item);

    Ok(())
  }

  pub fn offer_all(&mut self, items: impl IntoIterator<Item = T>) -> Result<(), Never> {
    self.items.extend(items);

    Ok(())
  }

  pub fn take_all(&mut self) -> Result<Vec<T>, Never> {
    let items = core::mem::take(&mut self.items);
    Ok(items)
  }

  pub fn drain(&mut self) -> Result<vec::Drain<'_, T>, Never> {
    let items = self.items.drain(..);
    Ok(items)
  }
}

#[cfg(test)]
mod grouping {
  enum Request {
    Start,
    Stop,
    Replace(u8, u8),
    Remove { id: u8 },
  }

  enum Incoming {
    Controls(Controls),
    Items(Items),
  }

  enum Controls {
    Start,
    Stop,
  }

  enum Items {
    Replace(u8, u8),
    Remove { id: u8 },
  }

  impl From<Request> for Incoming {
    fn from(message: Request) -> Self {
      match message {
        Request::Start => Self::Controls(Controls::Start),
        Request::Stop => Self::Controls(Controls::Stop),
        Request::Replace(old, new) => Self::Items(Items::Replace(old, new)),
        Request::Remove { id } => Self::Items(Items::Remove { id }),
      }
    }
  }

  enum Reply {
    Done,
    Moved { id: u8, at: u16 },
    Removed(u8),
  }

  enum Outgoing<'a> {
    Status(Status),
    Changed(Changed<'a>),
  }

  enum Status {
    Done,
  }

  enum Changed<'a> {
    Moved { id: &'a u8, at: &'a u16 },
    Removed(&'a u8),
  }

  impl<'a> From<&'a Reply> for Outgoing<'a> {
    fn from(message: &'a Reply) -> Self {
      match message {
        Reply::Done => Self::Status(Status::Done),
        Reply::Moved { id, at } => Self::Changed(Changed::Moved { id, at }),
        Reply::Removed(item) => Self::Changed(Changed::Removed(item)),
      }
    }
  }

  #[test]
  fn routing_keeps_the_variant_and_moves_its_fields_in_order() {
    assert!(matches!(
      Incoming::from(Request::Start),
      Incoming::Controls(Controls::Start)
    ));
    assert!(matches!(
      Incoming::from(Request::Stop),
      Incoming::Controls(Controls::Stop)
    ));
    assert!(matches!(
      Incoming::from(Request::Replace(3, 5)),
      Incoming::Items(Items::Replace(3, 5))
    ));
    assert!(matches!(
      Incoming::from(Request::Remove { id: 8 }),
      Incoming::Items(Items::Remove { id: 8 })
    ));
  }

  #[test]
  fn a_borrowed_view_points_into_the_original_message() {
    let reply = Reply::Removed(21);
    let original = match &reply {
      Reply::Removed(item) => Some(item),
      Reply::Moved { .. } | Reply::Done => None,
    };
    let routed = match Outgoing::from(&reply) {
      Outgoing::Changed(Changed::Removed(item)) => Some(item),
      Outgoing::Changed(Changed::Moved { .. }) | Outgoing::Status(Status::Done) => None,
    };
    assert_eq!(original, Some(&21));
    assert_eq!(
      original.map(core::ptr::from_ref),
      routed.map(core::ptr::from_ref)
    );
    assert!(matches!(
      Outgoing::from(&Reply::Done),
      Outgoing::Status(Status::Done)
    ));
    assert!(matches!(
      Outgoing::from(&Reply::Moved { id: 5, at: 13 }),
      Outgoing::Changed(Changed::Moved { id: &5, at: &13 })
    ));
  }
}

#[cfg(all(test, feature = "alloc"))]
mod tests {
  use super::*;

  #[test]
  fn draining_preserves_effect_order_and_reserved_storage() {
    let Ok(mut queue) = Queue::with_capacity(2);
    let storage = queue.items.as_ptr();

    for effects in [[1, 2], [3, 4]] {
      let Ok(()) = queue.offer_all(effects);
      let Ok(drained) = queue.drain();

      assert_eq!(drained.as_slice(), effects);
      drop(drained);
      assert_eq!(queue.items.as_ptr(), storage);
      assert_eq!(queue.items, []);
    }
  }
}
