//! Desktop notification requests, inbox snapshots and delivery receipts.

pub mod notifications;
#[cfg(feature = "placement")]
pub mod placement;
pub mod reading;
pub mod requests;
pub mod saying;
pub mod updating;

pub mod delivery {
  pub use console_operating_system::notification::*;
}

pub use saying::{Application, LocalNotifications, notify};
