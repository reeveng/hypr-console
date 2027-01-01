//! Linux event-pool transport shared by programs and the event daemon.

#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]

pub mod place;
pub mod subscription;

pub mod wire {
  pub use console_device_events_wire::*;
}
