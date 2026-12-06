//! Input codes, events, and the interpretation of button and touch frames.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod codes;
pub mod event;
pub mod keys;
pub mod presses;
pub mod touches;

pub use codes::{
  AbsoluteAxisCode, BusType, EventType, ForceFeedbackCode, MiscCode, PropType, RelativeAxisCode,
  SynchronizationCode,
};
pub use event::InputEvent;
pub use keys::KeyCode;
