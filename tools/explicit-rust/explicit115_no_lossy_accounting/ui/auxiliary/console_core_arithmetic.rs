pub trait WithinLimitsSubtract {
    fn within_limits_subtract(self, amount: u64) -> u64;
}
impl WithinLimitsSubtract for u64 {
    fn within_limits_subtract(self, amount: u64) -> u64 { self.saturating_sub(amount) }
}
