#![no_std]
#![forbid(unsafe_code)]

#[cfg(feature = "alloc")]
extern crate alloc;

mod decoder;
#[cfg(feature = "alloc")]
mod schema;
#[cfg(feature = "alloc")]
mod snapshot;

pub use console_core_never::Never;
pub use decoder::{Decoder, ParseError, Version};
#[cfg(feature = "alloc")]
pub use schema::{Encoder, RecoveryRecord, Serializable};
#[cfg(feature = "alloc")]
pub use snapshot::{SerializableMachine, restore, snapshot};
