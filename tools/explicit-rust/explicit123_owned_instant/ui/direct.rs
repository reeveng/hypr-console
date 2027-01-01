// run-rustfix
// edition:2024
// aux-build:console_operating_system_waiting.rs
extern crate console_operating_system_waiting;
pub use std::time::Instant as Stamp;
fn main() {
    let _: Option<::std::time::Instant> = None::<Stamp>;
    let _: Option<console_operating_system_waiting::clock::Instant> = None;
}
