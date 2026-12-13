// aux-build:console_core_time.rs

extern crate console_core_time;

pub use console_core_time::Duration;
use std::time::Instant;

pub type Delay = Duration;
pub const LIMIT: Delay = Duration::from_secs(2);

pub fn deadline(instant: Instant) -> Option<Instant> {
    instant.checked_add(LIMIT)
}

fn main() {}
