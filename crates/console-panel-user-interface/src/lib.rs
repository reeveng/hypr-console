//! A panel: tabs across the top, and under them only what that tab is about.
//!
//! Everything on this device that comes up over the desktop is drawn this way,
//! so that a section is a place you are rather than one more row to pick. A
//! tab that is the only one is a list with a name over it, which is what the
//! menu is.
//!
//! What is worked out and what is drawn are kept apart. Which tabs the strip
//! has room for, how many whole rows fit in the room the compositor granted,
//! and what a button means are arithmetic, and live in modules that have never
//! heard of a screen. `surface` reads their answers, places a list of shapes
//! and puts them in a buffer the compositor is reading: there is no toolkit
//! under any of it, and what a panel drew is written down from the same
//! placement rather than read back out of a widget tree.

#![cfg_attr(not(any(feature = "desktop", test)), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;
pub mod file_picker;

#[cfg(feature = "layer-input")]
pub mod layer_input;

pub mod frame {
  pub use console_panel_user_interface_frame::*;
}

#[cfg(feature = "desktop")]
pub mod arrivals;
#[cfg(feature = "desktop")]
pub mod asked;
#[cfg(feature = "desktop")]
pub mod background_job;
#[cfg(feature = "desktop")]
mod background_work;
#[cfg(feature = "desktop")]
pub mod before;
#[cfg(feature = "desktop")]
pub mod card;
#[cfg(feature = "desktop")]
pub mod picker;

#[cfg(feature = "desktop")]
pub mod door {
  pub use console_device_visibility::*;
}

#[cfg(feature = "desktop")]
pub mod completion;

#[cfg(feature = "desktop")]
pub mod description {
  pub use console_panel_user_interface_description::*;
}

#[cfg(feature = "desktop")]
use console_panel_user_interface_layout::row_window;
pub use console_panel_user_interface_layout::{fitting, scrolling, shape};
#[cfg(feature = "desktop")]
mod frame_target;
#[cfg(feature = "desktop")]
pub mod frames;
#[cfg(feature = "desktop")]
pub mod handoff;
#[cfg(feature = "desktop")]
pub mod left_open;
#[cfg(feature = "desktop")]
pub mod links;
#[cfg(feature = "desktop")]
pub mod notes;
#[cfg(feature = "desktop")]
pub mod opening;
#[cfg(feature = "desktop")]
pub mod page;
#[cfg(feature = "desktop")]
pub mod pictures;
#[cfg(feature = "desktop")]
pub mod running;
#[cfg(feature = "desktop")]
pub mod settings;

pub mod reading;
#[cfg(feature = "desktop")]
pub mod storefront;
#[cfg(feature = "desktop")]
pub mod surface;
#[cfg(feature = "desktop")]
pub mod tab;
#[cfg(feature = "desktop")]
pub mod tasks;
#[cfg(feature = "desktop")]
pub mod ui;
#[cfg(feature = "desktop")]
mod watch;

#[cfg(feature = "desktop")]
pub use console_panel_user_interface_activity::activity;
#[cfg(feature = "desktop")]
pub use console_panel_user_interface_canvas::canvas;
#[cfg(feature = "desktop")]
pub use console_panel_user_interface_icons::{icons, marks};
#[cfg(feature = "desktop")]
pub use console_panel_user_interface_strip::{keys, strip};
#[cfg(feature = "desktop")]
pub use ui::field;
#[cfg(feature = "desktop")]
pub mod whose;
#[cfg(feature = "desktop")]
pub mod window;
#[cfg(feature = "desktop")]
pub mod workspace;
#[cfg(feature = "desktop")]
pub mod zoom;
#[cfg(not(feature = "desktop"))]
pub use console_panel_user_interface_layout::zoom;
