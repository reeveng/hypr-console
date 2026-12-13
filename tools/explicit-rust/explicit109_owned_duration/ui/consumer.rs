extern crate core;

use std::time::{Duration, Instant};
pub use core::time::Duration as Reexported;

pub type Span = core::time::Duration;
pub const LIMIT: Duration = std::time::Duration::from_secs(2);
pub const NONE: core::time::Duration = core::time::Duration::ZERO;
pub const RENAMED: Reexported = <Reexported>::ZERO;
pub fn alias(_: Span, _: Instant) {}

fn main() {}
