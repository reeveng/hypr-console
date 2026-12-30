// run-rustfix
// edition:2024
// aux-build:console_waiting.rs
extern crate console_waiting;
pub use std::time::Instant as Stamp;
fn main() {
    let _: Option<::std::time::Instant> = None::<Stamp>;
    let _: Option<console_waiting::clock::Instant> = None;
}
