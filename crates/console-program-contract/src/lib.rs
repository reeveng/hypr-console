//! What a program on this device speaks: the events it can be told and the
//! effects it can ask for.
//!
//! This crate uses `core` and `alloc`. Provide [`message_storage::Inline`] to borrow
//! command and job text with fixed capacity. For queued messages, choose
//! [`message_storage::Owned`] or limit allocation requests and buffer bytes
//! with [`message_storage::Budgeted`]. Paths, output and notifications still own their data.
//! The service protocols, configuration records and
//! recovery machines use borrowed inputs or fixed storage. The `std` feature
//! enables host-specific program resolution and path events.
//!
//! The `programs.md` note in Orbit is the argument and this is the contract it
//! arrives at.
//! A program here is a `console_core_state_machine::MultiEffectMachine` whose input is
//! what it was started to do -- a host, a profile, whether to go once --
//! which its `main` reads off the command line against what it declares,
//! and `()` for a program started to do the one thing it does; whose
//! requests are [`Event`]s and whose effects are [`Effect`]s:
//! it holds a state, is told one event at a time, and answers with the state
//! it holds now and what it wants done. It never does any of it.
//! Something else -- the loop in the program's own `main`, which is the only
//! part of it that touches a machine -- carries the effects out.
//! The shared effect variants declare their required services here.
//! `Effect::Custom` gets its requirements from the effect it carries.
//!
//! Everything the plan claims falls out of that one split. A test is a list of
//! events and a list of the effects that should come back, and it runs on a
//! laptop with no compositor, no controller and no network, because nothing in
//! here can reach one. The transcript is that test. It was written here first
//! and moved into `console-core-state-machine` with the trait, when every
//! machine on the desktop, and not only a program, came to be written the same
//! way; this crate keeps the vocabulary only programs share.
//!
//! ## What is deliberately not here
//!
//! **The loop.** An earlier draft had a runtime in this crate that owned the
//! program's `main`. It cannot: GTK draws on one thread and will not be driven
//! from someone else's loop, so half the programs on this device have to keep
//! their own. What is shared is the shape of a decision, not the shape of a
//! loop, and a crate that promised the second would have been wrong for every
//! panel.
//!
//! **Drawing.** The `programs.md` note in Orbit listed "draw these pages" as an
//! effect and also gave the trait a `showing`, which is the same thing said
//! twice. Only one of them can be the truth about what is on the screen, and it
//! is `showing`: the runtime redraws from the state, which is the whole reason
//! a program's state is compared rather than told. So there is no
//! `Effect::Show` here, and `showing` is not on the machine either -- most
//! programs here never draw, and a `Vec<Page>` they all have to return empty is
//! the ceremony that document is against. A program that draws says so by
//! implementing a second trait, in the crate whose vocabulary a page is.
//!
//! **`offers()`.** Stage 6, and conditional on two programs wanting it. A
//! registry written before anything asks for one is the piece most likely to
//! be built bigger than anything needs.
//!
//! ## Its own events, and its own effects
//!
//! [`Event`] and [`Effect`] are closed sets shared by every program, which is
//! what makes them worth having and is also the way this can go wrong. A
//! variant no one else uses is one program's private business kept in a shared
//! type, and enough of those and this crate is the shelf `CLAUDE.md` forbids.
//!
//! The shape was settled against three real programs -- `controller-desktop`,
//! `console-wallpaper` and `settings-panel` -- and one of them broke it.
//! Everything `console-wallpaper` and `settings-panel` do is a kind of effect any
//! program might ask for: run this and tell me what it said, start this and forget
//! it, write this file, say this on the screen. `controller-desktop` emits pointer
//! motion on a virtual device it holds, and no other program on this machine will
//! ever want to, because the plan is that one program reads the input and the rest
//! are told.
//!
//! So the shared sets stay about kinds of effect, and a program names its own
//! in its own crate: `Event::Custom` carries the events only it can be told, and
//! `Effect::Custom` the effects only it can ask for. Both are
//! `console_core_never::Never` for a program that has neither, which is most of
//! them. What this does not give up is the transcript -- a private effect is
//! still a value that was decided rather than carried out, so it is still in
//! the list a test asserts on. What it gives up is that shared code can carry
//! it out, which is the honest cost: the program that asked for it is the one
//! that knows what it means.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;
#[cfg(feature = "std")]
extern crate std;

pub mod background_job;
pub mod effect;
pub mod event;
pub mod file_changes;
mod file_path;
pub mod message_storage;
pub mod subscription;

pub use console_core_effect::configuration;
pub mod pausable;
pub mod recovery;
pub mod replication;
pub mod save;
pub mod services;
pub mod sharing;
pub mod sync;

#[cfg(kani)]
#[path = "../proofs/save.rs"]
mod save_laws;
#[cfg(kani)]
#[path = "../proofs/sharing.rs"]
mod sharing_laws;
pub use effect::{
  Command, Effect, EffectKind, Executable, Exit, FileWrite, Fork, JobId, JobOwner, Notification,
  Prompt, Task,
};
pub use event::{
  Answer, Change, Choice, Elapsed, Event, EventGroup, ExitStatus, WriteAnswer, WriteFailure,
  WriteStage,
};
pub use file_path::FilePath;
pub use subscription::{Subscription, Timer};
