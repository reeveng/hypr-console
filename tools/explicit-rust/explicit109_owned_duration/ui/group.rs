// run-rustfix
// edition:2024
// aux-build:console_core_time.rs
extern crate console_core_time;

pub use std::time::{Instant, Duration as Interval};

fn main() {
    let _: Option<(Instant, Interval)> = None;
}
