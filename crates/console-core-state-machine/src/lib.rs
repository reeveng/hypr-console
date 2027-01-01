//! A machine handles one request at a time and describes the work for its driver.
//! [`SingleEffectMachine`] returns the next state and zero or one effect inline.
//! [`MultiEffectMachine`] returns the next state and offers zero or more effects
//! to the driver's [`EffectCollector`] in order. Count effects per transition.
//!
//! The words are effect's, from `@effect/experimental/Machine`: a machine is
//! `initialize`d from its input and, when it was saved, from the state it had
//! before; it `handle`s one request at a time; one that can be written down
//! and read back is a `SerializableMachine`; an `Actor` is one running on a
//! thread of its own, and that is `console_core_concurrency_actors`. What is not effect's is
//! that nothing here performs anything. A handler in effect forks the work it
//! wants; a handler here describes the work as values, and whatever drives the
//! machine carries it out. That is what lets a recorded run replay on a laptop
//! with no compositor and reach the state the device reached, and it is the
//! split `console-program-contract` was already written on.
//! Work that can block belongs in an effect. The driver delivers its outcome
//! as another request.
//! Every effect names the services its driver needs through
//! [`EffectDependencies`]. A transition can report the union of those services
//! before the driver carries it out.
//! Disable default features to use either machine trait without a heap.
//! [`bounded::Transitions`] commits copyable state and ordered effects together
//! in a fixed-capacity queue. Drivers can retry a rejected turn after draining
//! the queue or replenishing effect credits.
//! Use [`SingleEffectMachine::run_effects`] when each effect has an immediate
//! reply. Pass a transition from initialization or from handling a request,
//! a maximum effect count, and an interpreter with its context. The
//! interpreter returns a request, which can report a failed operation. The
//! runner returns the settled state or a pending transition when the count is
//! exhausted. Pass that transition back to resume without repeating effects.
//! A driver that waits for external events can handle each turn itself.
//! Enable `alloc` for growable queues, snapshots, and transcripts on targets
//! with an allocator. The default `std` feature includes `alloc`.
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
//! in either order. [`process::Process`] tracks one interruptible launch.
//! See the crate README for examples and callers.
//!
//! The `state-machines.md` note in Orbit is the rest of the argument.

#![no_std]
#![forbid(unsafe_code)]

#[doc = r"
The driver can change collectors between requests. A refresh with a pending
follow-up emits at most two effects on completion.

```
use console_core_state_machine::{EffectCollector, MultiEffectMachine, Never, Service};
use console_core_state_machine::refresh::{Effect, Policy, Publish, ReadId, Refresh, Request};

struct Batch<'a> {
    slots: core::slice::IterMut<'a, Option<Effect<u8>>>,
    overflow: Option<Effect<u8>>,
}

impl EffectCollector<Effect<u8>> for Batch<'_> {
    fn offer(&mut self, effect: Effect<u8>) -> Result<(), Never> {
        match self.slots.next() {
            Some(slot) => *slot = Some(effect),
            None => self.overflow = Some(effect),
        }
        Ok(())
    }
}

type Reader = Refresh<u8>;
let policy = Policy {
    publish: Publish::Each,
    reading: &[Service::FileSystem],
    publishing: &[],
};
let mut check = |effect| assert_eq!(effect, Effect::Read(ReadId(1), policy.reading));
let Ok(idle) = Reader::initialize(&policy, None, &mut check);
let Ok(reading) = Reader::handle(idle, Request::Refresh(ReadId(1)), &mut check);
let Ok(pending) = Reader::handle(reading, Request::Refresh(ReadId(2)), &mut check);

let mut work = [None, None];
let mut batch = Batch { slots: work.iter_mut(), overflow: None };
let Ok(next) = Reader::handle(pending, Request::Completed(ReadId(1), 7), &mut batch);
assert_eq!(batch.overflow, None);
assert_eq!(work, [Some(Effect::Publish(&[], 7)), Some(Effect::Read(ReadId(2), policy.reading))]);
assert_eq!(next.activity(), reading.activity());
```
"]
pub use console_core_state_machine_contract::EffectCollector;
#[doc = r"
Declare the services each effect needs with an exhaustive match. A driver
can inspect the returned slice before running the effect.

```
use console_core_state_machine::{EffectDependencies, Never, Service};

enum Work { Read, Idle }

impl EffectDependencies for Work {
    fn services(&self) -> Result<&'static [Service], Never> {
        Ok(match self {
            Self::Read => &[Service::FileSystem],
            Self::Idle => &[],
        })
    }
}

assert_eq!(Work::Read.services(), Ok([Service::FileSystem].as_slice()));
assert_eq!(Work::Idle.services(), Ok([].as_slice()));
```
"]
pub use console_core_state_machine_contract::EffectDependencies;
pub use console_core_state_machine_contract::{
  Fit, MultiEffectMachine, Never, Queued, RestorableMachine, Service, SingleEffectMachine,
  SingleTransition, identity, portable, scope,
};

#[cfg(feature = "alloc")]
pub use console_core_state_machine_contract::{Queue, Transition};
#[cfg(feature = "alloc")]
pub use console_core_state_machine_recovery::{
  Decoder, Encoder, ParseError, RecoveryRecord, Serializable, SerializableMachine, Version,
  restore, snapshot,
};
#[cfg(feature = "alloc")]
pub use console_core_state_machine_replay::{
  ExplorationError, Observation, Step, Trace, Transcript, exploration, interleavings, run,
  run_from, verify,
};

pub use console_core_state_machine_admission::admission;
pub use console_core_state_machine_assignment::assignment;
pub use console_core_state_machine_batch::batch;
pub use console_core_state_machine_bounded::bounded;
pub use console_core_state_machine_checkpoint::checkpoint;
pub use console_core_state_machine_confirmed::confirmed;
pub use console_core_state_machine_control::control;
pub use console_core_state_machine_deadline::deadline;
pub use console_core_state_machine_distinct::distinct;
pub use console_core_state_machine_feed::feed;
pub use console_core_state_machine_handoff::handoff;
pub use console_core_state_machine_join::join;
pub use console_core_state_machine_latest::latest;
pub use console_core_state_machine_observation::observation;
pub use console_core_state_machine_pair::pair;
pub use console_core_state_machine_pausable::pausable;
pub use console_core_state_machine_process::process;
pub use console_core_state_machine_prompt::prompt;
pub use console_core_state_machine_refresh::refresh;
pub use console_core_state_machine_registration::registration;
pub use console_core_state_machine_sequence::sequence;
pub use console_core_state_machine_single_flight::single_flight;
pub use console_core_state_machine_startup::startup;
