//! A machine: a state, one request handled, the next state, and what the world
//! has to be asked to do, said as values on a queue whoever drives it owns.
//!
//! The words are effect's, from `@effect/experimental/Machine`: a machine is
//! `initialize`d from its input and, when it was saved, from the state it had
//! before; it `handle`s one request at a time; one that can be written down
//! and read back is a `SerializableMachine`; an `Actor` is one running on a
//! thread of its own, and that is `console-actor`. What is not effect's is
//! that nothing here performs anything. A handler in effect forks the work it
//! wants; a handler here offers an `Effect` to a `Queue`, and whatever drives the
//! machine carries it out. That is what lets a recorded run replay on a laptop
//! with no compositor and reach the state the device reached, and it is the
//! split `console-program-contract` was already written on.
//! Work that can block belongs in an effect. The driver delivers its outcome
//! as another request.
//! Every effect names the services its driver needs through
//! [`EffectDependencies`]. A transition can report the union of those services
//! before the driver carries it out.
//! Disable default features to use [`SingleEffectMachine`] without a heap.
//! Use [`SingleEffectMachine::run_effects`] when each effect has an immediate
//! reply. Pass a transition from initialization or from handling a request,
//! a maximum effect count, and an interpreter with its context. The
//! interpreter returns a request, which can report a failed operation. The
//! runner returns the settled state or a pending transition when the count is
//! exhausted. Pass that transition back to resume without repeating effects.
//! A driver that waits for external events can handle each turn itself.
//! Enable `alloc` for growable queues, snapshots, and transcripts on targets
//! with an allocator. The default `std` feature also enables Unix path snapshots.
//! A driver can drain a queue in order while retaining its storage. An initial
//! reservation is limited to 4096 entries. The queue can grow past that as
//! effects are offered.
//!
//! **A handler cannot fail.** A request that means nothing in the state it
//! arrives in is a transition back to the same state, written as an arm; a
//! fault met while carrying an effect out comes back as a request. An error a
//! handler could return would be a third outcome beside the state and the
//! effects, and the one nobody draws on the map.
//!
//! **The state is moved, not borrowed.** `handle` takes the state and gives one
//! back, so a large state is never copied to change a small part of it, and a
//! machine made of machines hands each child its own part and puts back what
//! the child returns. An earlier draft asked every state, request and effect to
//! be `Copy`, which nothing that holds a path, a name or a list can be.
//!
//! **Saving is a machine's to choose.** With `alloc`, a machine can implement
//! `SerializableMachine`. `initialize` is handed the state a
//! saved machine had and decides what of it to keep: what a person owns -- the
//! page they were on, the workspace an app was on, a half-typed line -- comes
//! back, and a reading of the world -- which panel was up, how full the battery
//! was -- is asked again, because a reading restored after a reboot is one that
//! is confidently wrong.
//!
//! Compose [`deadline::Deadline`], [`latest::Latest`] and [`confirmed::Confirmed`]
//! for timed work, serialized replacements and acknowledged settings. Each
//! works without an allocator. Use [`distinct::Distinct`] to detect changes,
//! [`batch::Batch`] to merge them until a flush, and [`single_flight::SingleFlight`]
//! to ignore submissions while busy. [`join::Join`] combines independent replies
//! in either order. See the crate README for examples and callers.
//!
//! The `state-machines.md` note in Orbit is the rest of the argument.

#![no_std]
#![forbid(unsafe_code)]

#[cfg(feature = "alloc")]
extern crate alloc;
#[cfg(feature = "std")]
extern crate std;

#[cfg(feature = "alloc")]
use alloc::{collections::BTreeSet, vec, vec::Vec};

pub mod admission;
pub mod assignment;
pub mod batch;
pub mod checkpoint;
pub mod confirmed;
pub mod control;
pub mod deadline;
mod dependency;
pub mod distinct;
#[cfg(feature = "alloc")]
pub mod exploration;
pub mod feed;
pub mod handoff;
pub mod identity;
#[cfg(feature = "alloc")]
mod interleavings;
pub mod join;
pub mod latest;
pub mod observation;
pub mod pausable;
pub mod portable;
pub mod prompt;
#[cfg(feature = "alloc")]
pub mod refresh;
pub mod registration;
#[cfg(feature = "alloc")]
mod schema;
pub mod scope;
pub mod sequence;
mod single;
pub mod single_flight;
#[cfg(feature = "alloc")]
mod snapshot;
pub mod startup;
#[cfg(feature = "alloc")]
mod transcript;

pub use dependency::{EffectDependencies, Service};
#[cfg(feature = "alloc")]
pub use interleavings::{ExplorationError, interleavings};
#[cfg(feature = "alloc")]
pub use schema::{Decoder, Encoder, ParseError, Serializable};
pub use single::{RestorableMachine, SingleEffectMachine, SingleTransition};
#[cfg(feature = "alloc")]
pub use snapshot::{SerializableMachine, Version, restore, snapshot};
#[cfg(feature = "alloc")]
pub use transcript::{Observation, Step, Trace, Transcript, run, run_from, verify};

pub use console_core_never::Never;

#[doc = "Declare a message enum and an exhaustive view grouped by handler."]
#[doc = "The original variants keep their order and payloads. Tuple field names"]
#[doc = "are bindings for the conversion. The view moves each payload, or borrows"]
#[doc = "it when the view and its groups carry a lifetime. A group containing"]
#[doc = "only unit variants needs no lifetime. The handlers remain ordinary Rust."]
#[macro_export]
#[cfg_attr(
  dylint_lib = "explicit080_macro_budget",
  expect(
    explicit080_macro_budget,
    reason = "a single declaration preserves public message variants while keeping handler groups and their exhaustive payload conversions in sync"
  )
)]
macro_rules! message_groups {
  (
    $(#[$attr:meta])*
    $public:vis enum $message:ident => $scope:vis enum $view:ident $(<$life:lifetime>)?
    { $($groups:tt)* }
  ) => {
    $crate::message_groups! {
      @declare [$($life)?] $(#[$attr])* $public enum $message =>
      $scope enum $view $(<$life>)? { $($groups)* }
    }
  };
  (
    @declare $mode:tt $(#[$attr:meta])*
    $public:vis enum $message:ident => $scope:vis enum $view:ident $(<$life:lifetime>)? {
      $(
        $group:ident $(<$borrow:lifetime>)? {
          $(
            $(#[doc = $doc:literal])*
            $variant:ident
            $(($($binding:ident: $payload:ty),+ $(,)?))?
            $({$($key:ident: $field:ty),+ $(,)?})?
          ),+ $(,)?
        }
      ),+ $(,)?
    }
  ) => {
    $(#[$attr])*
    $public enum $message {
      $($(
        $(#[doc = $doc])*
        $variant $(($($payload),+))? $({$($key: $field),+})?,
      )+)+
    }

    $scope enum $view $(<$life>)? {
      $($group($group $(<$borrow>)?),)+
    }

    $(
      $scope enum $group $(<$borrow>)? {
        $(
          $variant
            $(($($crate::message_groups!(@field $mode $payload)),+))?
            $({$($key: $crate::message_groups!(@field $mode $field)),+})?,
        )+
      }
    )+

    impl $(<$life>)? ::core::convert::From<$(&$life)? $message> for $view $(<$life>)? {
      fn from(message: $(&$life)? $message) -> Self {
        match message {
          $($(
            $message::$variant $(($($binding),+))? $({$($key),+})? =>
              Self::$group($group::$variant $(($($binding),+))? $({$($key),+})?),
          )+)+
        }
      }
    }
  };
  (@field [] $ty:ty) => { $ty };
  (@field [$life:lifetime] $ty:ty) => { &$life $ty };
}

#[cfg(feature = "alloc")]
pub trait Machine {
  type Input;
  type State;
  type Request;
  type Effect: EffectDependencies;

  #[doc = "Uses no services."]
  fn initialize(
    input: &Self::Input,
    previous: Option<Self::State>,
    effects: &mut Queue<Self::Effect>,
  ) -> Result<Self::State, Never>;

  #[doc = "Uses no services."]
  fn handle(
    state: Self::State,
    request: Self::Request,
    effects: &mut Queue<Self::Effect>,
  ) -> Result<Self::State, Never>;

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

  pub fn offered(self, to: &mut Queue<E>) -> Result<S, Never> {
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
    Ok(core::mem::take(&mut self.items))
  }

  pub fn drain(&mut self) -> Result<vec::Drain<'_, T>, Never> {
    Ok(self.items.drain(..))
  }
}

#[cfg(test)]
mod grouping {
  message_groups! {
    enum Request => enum Incoming {
      Controls {
        Start,
        Stop,
      },
      Items {
        Replace(old: u8, new: u8),
        Remove { id: u8 },
      },
    }
  }

  message_groups! {
    enum Reply => enum Outgoing<'a> {
      Status {
        Done,
      },
      Changed<'a> {
        Moved { id: u8, at: u16 },
        Removed(item: u8),
      },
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

      assert!(drained.eq(effects));
      assert_eq!(queue.items.as_ptr(), storage);
      assert!(queue.items.is_empty());
    }
  }
}
