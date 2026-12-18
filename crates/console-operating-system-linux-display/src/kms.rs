//! Linux display and input resources for an active login session.

#![forbid(unsafe_code)]

mod hotplug;
mod presentation;
mod routing;
mod scanout;
mod session;
mod shared_frame;
mod timeline;
pub use timeline::{Timeline, Timelines};

pub use hotplug::{DisplayChange, Hotplug};
pub use presentation::Slot;
pub use scanout::{
  AdaptiveSync, ConnectedOutput, Connector, DynamicRange, OutputMode, Power, PresentationClock,
  Presented, PresentedOutput, Scanout, SharedSubmission, Signal, Submission,
};
pub use session::{DeviceLease, Session, SessionEvent};
pub use shared_frame::{Producer, SharedFrame};
