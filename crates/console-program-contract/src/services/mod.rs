//! Each provider is scoped to the caller's grants. A program supplies the
//! protocol types and a backend implements just the services it can provide.
//! `Delivery::Fragment` is a live observation. It cannot advance a cursor or
//! be replayed.
//!
//! Require the role used by the effect, even when the caller has a larger
//! provider. Reading a block needs no writer and grants no way to flush.
//!
//! ```
//! use console_core_effect::portable::Effect;
//! use console_program_contract::services::storage::{self, Block, BlockReading};
//! fn read<P: BlockReading>(device: &mut P, data: &mut [u8]) -> Result<(), P::Error> {
//!   storage::read_blocks(Block(0), data).run(device)
//! }
//! ```
//!
//! ```compile_fail,E0277
//! use console_core_effect::portable::Effect;
//! use console_program_contract::services::storage::{self, Block, BlockReading};
//! fn overwrite<P: BlockReading>(device: &mut P, data: &[u8]) -> Result<(), P::Error> {
//!   storage::write_blocks(Block(0), data).run(device)
//! }
//! ```

pub use crate::configuration;

use console_core_effect::portable::Effect;
pub use console_core_state_machine::identity::{self, Grant};
pub use console_core_state_machine::{admission, feed, registration};
pub use console_core_time::{MonotonicClock, monotonic_time};

pub mod accounts;
pub mod backup;
pub mod connectivity;
pub mod control;
pub mod desktop;
pub mod devices;
pub mod document_transfer;
pub mod kernel;
pub mod library;
pub mod links;
pub mod network_activity;
pub mod platform;
pub mod software;
pub mod startup;
pub mod storage;
pub mod work;

pub use console_core_effect::process::{Process, capture, stream};

pub use console_core_effect::console::{Console, print};
pub use console_core_effect::terminal::{Terminal, prompt};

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

pub use console_core_effect::deadline::{Clock, cancel_deadline, schedule};
pub use console_core_effect::subscription::*;
