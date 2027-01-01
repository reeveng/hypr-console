// edition:2024
// aux-build:console_operating_system_waiting.rs
// aux-build:console_core_time.rs
extern crate console_operating_system_waiting;
extern crate console_core_time;

use console_core_time::MonotonicClock;
use std::time::Instant;

pub fn ambiguous(_a: &impl MonotonicClock<Instant = Instant>, _b: &impl MonotonicClock<Instant = Instant>) -> Instant {
    Instant::now()
}

pub fn boxed(start: Box<Instant>) -> std::time::Duration {
    start.elapsed()
}

pub fn shadowed(source: &impl MonotonicClock<Instant = Instant>) -> Instant {
    let source = Some(source);
    let _ = source;
    Instant::now()
}

pub fn incompatible(_source: &impl MonotonicClock<Instant = u64>) -> Instant {
    Instant::now()
}

fn main() {}
