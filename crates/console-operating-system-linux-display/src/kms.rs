//! Linux display and input resources for an active login session.

#![forbid(unsafe_code)]

mod hotplug;
mod presentation;
mod routing;
mod scanout;
mod session;
mod shared_frame;

pub use hotplug::{DisplayChange, Hotplug};
pub use presentation::Slot;
pub use scanout::{
  ConnectedOutput, Connector, OutputMode, Power, PresentationClock, Presented, PresentedOutput,
  Scanout, SharedSubmission, Submission,
};
pub use session::{DeviceLease, Session, SessionEvent};
pub use shared_frame::{Producer, SharedFrame};
