use std::time::{Duration, Instant, SystemTime};
type Count = u32;
const MAX: u32 = u32::MAX.saturating_add(1);
const SQUARE: u16 = 7u16.saturating_mul(7);
const PERIOD: Duration = Duration::ZERO.saturating_mul(3);
struct Local;
impl Local {
    fn saturating_add(self, _: u8) {}
}

fn elapsed(end: Instant, start: Instant, wall: SystemTime) {
    let _ = end.duration_since(start);
    let _ = Instant::saturating_duration_since;
    let _ = end.checked_duration_since(start);
    let _ = wall.duration_since(SystemTime::UNIX_EPOCH);
}

fn main() {
    let _ = 3u32.saturating_sub(7);
    let _ = Count::saturating_add;
    let _ = i64::saturating_neg(-8);
    let _ = Duration::ZERO.saturating_sub(PERIOD);
    let _ = Duration::saturating_add;
    let _ = MAX.checked_add(1);
    let _ = SQUARE.wrapping_mul(3);
    Local.saturating_add(2);
}
