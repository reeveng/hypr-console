//! The kernel's input devices: read, taken, and made.
//!
//! Every event node is `input-event-codes.h` and a handful of ioctls, and
//! this is the one place in the tree that speaks them. It used to be the
//! `evdev` crate, which is a bitset library, a system-call library, an async
//! runtime's worth of streams and every event the kernel has, carried so that
//! a handheld's pad could be opened, grabbed, read and faked; what is here is
//! what that took, using rustix for the kernel calls.
//!
//! `devices` and `presses` are the pad for the programs that run where
//! nothing else is reading it: the way in runs before the controller daemon is
//! up and recovery runs when it may have fallen, so they read every node
//! themselves and agree on what a press is. `touches` is the same for a
//! finger on the screen, which the greeter reads and recovery does not.

#![cfg(target_os = "linux")]

pub mod device;
pub mod devices;
mod directory;
mod kernel;
pub mod virtual_device;

pub use device::Device;
pub use kernel::{AbsInfo, InputId};
pub use virtual_device::{Setup, Step, Unmade, VirtualDevice};

const EMPTY_BATCH: [u8; 64 * 24] = [0; 64 * 24];
