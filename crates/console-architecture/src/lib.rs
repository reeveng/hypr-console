//! How the running desktop is connected: which unit starts which program, and
//! what each program runs, subscribes to, asks and opens.
//!
//! The name is the industry's word for exactly that picture. A map is a type
//! every Rust reader already has in mind, and a graph is the mechanism the
//! picture is drawn in rather than what it is of; `use console_architecture::`
//! says what is coming.
//!
//! Three things are read, and the one that matters most is the one no file in
//! the tree could have said. `desktop.conf` says which units are enabled and
//! the unit files say what each one starts and what it is ordered against --
//! both are text, and a test can read them. What a program *does* once it is
//! running is in its code, and that is asked of the compiler by
//! `tools/explicit-rust/architecture_facts` and kept, one line per fact, in
//! `docs/architecture/facts.jsonl`. The facts are committed rather than
//! collected on every test, because collecting them wants the lint suite's
//! nightly and a check of every crate, which takes minutes. `just map` collects
//! the facts, and `just map-check` validates the saved snapshot on demand.
//!
//! A crate's link to a library is kept only when that library does something
//! the map draws. Every crate links most of the core, and the one question a
//! link answers -- does this process subscribe through a library it linked --
//! is only ever asked of a library that does.
//!
//! What the facts are for is the rules in `tests/the_rules.rs`: questions
//! about the whole desktop that no single crate can answer about itself, asked
//! over what the compiler saw rather than over what a search of the text
//! found.

pub mod facts;
mod metadata;

pub use metadata::ConsoleMetadata;

#[cfg(feature = "map")]
pub mod drawing;
#[cfg(feature = "map")]
mod map;
#[cfg(feature = "map")]
pub mod operating_system;
#[cfg(feature = "map")]
pub mod units;

#[cfg(feature = "map")]
pub use map::{Architecture, MAP, PAGE, UNITS, Unread};

pub const FACTS: &str = "docs/architecture/facts.jsonl";
