//! Linux event-pool transport shared by programs and the event daemon.

pub mod place;
pub mod subscription;

pub mod wire {
  pub use console_events_wire::*;
}
