use std::time::{Instant as Host, SystemTime};
pub use std::time::Instant as Exported;
use std::time as host;

pub type Stamp = host::Instant;
pub fn read(_: Host, _: SystemTime) -> std::time::Instant {
    Exported::now()
}

struct Instant;
trait Clock { type Instant; }
fn portable<C: Clock>(_: C::Instant, _: Instant) {}

fn main() {}
