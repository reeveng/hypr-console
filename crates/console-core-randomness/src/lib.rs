//! Caller-supplied entropy and allocation-free UUID reservation.
//! Enable the host feature for the platform provider and a growable registry.
//!
//! ```
//! use console_core_randomness::{Randomness, Registry, Uuid, Full, IssueError};
//!
//! enum Worker {}
//!
//! fn start_id<R: Randomness>(
//!   session: &mut Registry<64>, source: &mut R,
//! ) -> Result<Uuid<Worker>, IssueError<R::Error, Full>> {
//!   session.issue(|bytes| source.fill(bytes))
//! }
//! ```

#![cfg_attr(not(feature = "host"), no_std)]
#![forbid(unsafe_code)]

pub use console_core_universally_unique_identifiers::{
  Batch, Claim, Delivery, Full, IssueError, Registry, Uuid,
};

pub trait Randomness {
  type Error;

  #[doc = "Fill the entire buffer on success. A failure may leave it partially filled."]
  fn fill(&mut self, bytes: &mut [u8]) -> Result<(), Self::Error>;
}

#[cfg(feature = "host")]
mod host;
#[cfg(feature = "host")]
pub use host::{Identifiers, SharedRegistry, SystemRandomness, reserve_identifier};
