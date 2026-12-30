// run-rustfix
// edition:2024
// aux-build:console_core_time.rs
extern crate console_core_time;

pub use core::time::Duration as Interval;

fn main() {
    let _: Interval = std::time::Duration::from_secs(3);
}
