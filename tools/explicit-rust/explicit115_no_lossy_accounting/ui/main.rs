// aux-build:console_core_arithmetic.rs
extern crate console_core_arithmetic;
use console_core_arithmetic::WithinLimitsSubtract;

fn refund(value: u64) -> u64 {
    value.within_limits_subtract(1)
}

fn main() {
    let quota = 1u64;
    let _ = quota.saturating_add(5);
    let _ = u64::wrapping_sub(quota, 1);
    let _ = WithinLimitsSubtract::within_limits_subtract(quota, 1);
    let used = 3u64;
    let generation = used.wrapping_add(1);
    let ring_index = 1u16;
    let _ = ring_index.wrapping_add(1);
    let _ = quota.checked_add(generation);
    let _ = refund(1);
}
