use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
#[cfg(test)]
use crate::RenderResourcePolicy;
use crate::Result;
use crate::resources::OperationWorkMeter;
use std::sync::Arc;




const SWIMLANE_INTERNAL_TICKS_PER_WORK_UNIT: usize = 80;

pub(super) struct LayoutWorkBudget {
    meter: Arc<OperationWorkMeter>,
    pending_ticks: usize,
    ticks_per_work_unit: usize,
}

impl LayoutWorkBudget {
    #[must_use]
    pub(super) fn for_operation(meter: Arc<OperationWorkMeter>) -> Self {
        Self {
            meter,
            pending_ticks: 0,
            ticks_per_work_unit: SWIMLANE_INTERNAL_TICKS_PER_WORK_UNIT,
        }
    }

    #[cfg(test)]
    pub(super) fn new(policy: RenderResourcePolicy, initial: usize) -> Result<Self> {
        let meter = Arc::new(OperationWorkMeter::new(policy));
        meter.charge(initial)?;
        Ok(Self {
            meter,
            pending_ticks: 0,
            ticks_per_work_unit: 1,
        })
    }

    pub(super) fn preflight(&self, additional_ticks: usize) -> Result<()> {
        let ticks = self.pending_ticks.within_limits_add(additional_ticks);
        let whole_units = ticks / self.ticks_per_work_unit;
        let work_units = whole_units
            .within_limits_add(usize::from(!ticks.is_multiple_of(self.ticks_per_work_unit)));
        self.meter.preflight(work_units)?;
        Ok(())
    }

    pub(super) fn charge(&mut self, additional_ticks: usize) -> Result<()> {
        let ticks = self.pending_ticks.within_limits_add(additional_ticks);
        let work_units = ticks / self.ticks_per_work_unit;

        match work_units {
            0 => {},
            _ => {
                self.meter.charge(work_units)?;
            },
        }

        self.pending_ticks = ticks % self.ticks_per_work_unit;
        Ok(())
    }

    pub(super) fn finish(&mut self) -> Result<()> {
        match self.pending_ticks {
            0 => {},
            _ => {
                self.meter.charge(1)?;
                self.pending_ticks = 0;
            },
        }

        Ok(())
    }

    #[cfg(test)]
    pub(super) fn used(&self) -> usize {
        self.meter.used()
    }

    #[cfg(test)]
    pub(super) fn pending_ticks(&self) -> usize {
        self.pending_ticks
    }

    #[cfg(test)]
    pub(super) fn unbounded_for_tests() -> Self {
        Self::new(RenderResourcePolicy::unbounded_for_trusted_input(), 0)
            .expect("unbounded test policy accepts zero initial work")
    }
}

#[must_use]
pub(super) fn unordered_pair_count(items: usize) -> usize {
    let (first, second) = if items.is_multiple_of(2) {
        (items.wrapping_div(2), items.within_limits_subtract(1))
    } else {
        (items, items.within_limits_subtract(1).wrapping_div(2))
    };
    first.within_limits_multiply(second)
}

#[must_use]
pub(super) fn sorting_work_units(items: usize) -> usize {
    match { let _explicit_ordering = ::core::cmp::Ord::cmp(&::core::convert::identity(items), &::core::convert::identity(1)); _explicit_ordering } {
        ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal => {
            return 0;
        },
        ::core::cmp::Ordering::Greater => {},
    }

    let passes = ::core::primitive::u32::wrapping_sub(usize::BITS, items.within_limits_subtract(1).leading_zeros()) as usize;
    items.within_limits_multiply(passes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resources::{RenderResourcePolicy, ResourceLimitId};

    fn policy(max: usize) -> RenderResourcePolicy {
        RenderResourcePolicy::unbounded_for_trusted_input()
            .with_limit(ResourceLimitId::MaxLayoutWorkUnits, max)
            .unwrap()
    }

    #[test]
    fn exact_test_budget_accumulates_to_the_boundary() {
        let mut budget = LayoutWorkBudget::new(policy(10), 3).unwrap();
        budget.charge(4).unwrap();
        budget.charge(3).unwrap();
        assert_eq!(budget.used(), 10);
    }

    #[test]
    fn sorting_work_units_use_a_stable_ceiling_log_bound() {
        assert_eq!(sorting_work_units(0), 0);
        assert_eq!(sorting_work_units(1), 0);
        assert_eq!(sorting_work_units(2), 2);
        assert_eq!(sorting_work_units(3), 6);
        assert_eq!(sorting_work_units(4), 8);
        assert_eq!(sorting_work_units(5), 15);
    }

    #[test]
    fn rejected_charge_reports_the_maximum_and_leaves_usage_unchanged() {
        let mut budget = LayoutWorkBudget::new(policy(10), 8).unwrap();
        let error = budget.charge(usize::MAX).unwrap_err();
        let crate::Error::ResourceLimitExceeded(error) = error else {
            panic!("expected max_layout_work_units resource limit error");
        };
        assert_eq!(error.actual, usize::MAX);
        assert_eq!(error.max, 10);
        assert_eq!(budget.used(), 8);
    }

    #[test]
    fn internal_ticks_accumulate_before_rounding() {
        let meter = Arc::new(OperationWorkMeter::new(policy(2)));
        let mut budget = LayoutWorkBudget::for_operation(Arc::clone(&meter));

        budget.charge(79).unwrap();
        assert_eq!(meter.used(), 0);
        budget.charge(1).unwrap();
        assert_eq!(meter.used(), 1);
        budget.charge(79).unwrap();
        assert_eq!(meter.used(), 1);
        budget.finish().unwrap();
        assert_eq!(meter.used(), 2);
    }

    #[test]
    fn rejected_preflight_is_non_consuming_and_sticky() {
        let meter = Arc::new(OperationWorkMeter::new(policy(1)));
        let mut budget = LayoutWorkBudget::for_operation(Arc::clone(&meter));

        budget.charge(79).unwrap();
        budget.preflight(1).unwrap();
        let error = budget.preflight(2).unwrap_err();
        let crate::Error::ResourceLimitExceeded(error) = error else {
            panic!("expected max_layout_work_units resource limit error");
        };
        assert_eq!(error.actual, 2);
        assert_eq!(error.max, 1);
        assert_eq!(meter.used(), 0);
        assert_eq!(budget.pending_ticks(), 79);

        let replayed = budget.charge(1).unwrap_err();
        let crate::Error::ResourceLimitExceeded(replayed) = replayed else {
            panic!("expected sticky max_layout_work_units resource limit error");
        };
        assert_eq!(replayed, error);
        assert_eq!(meter.used(), 0);
        assert_eq!(budget.pending_ticks(), 79);
    }

    #[test]
    fn rejected_tick_flush_preserves_meter_and_pending_remainder() {
        let meter = Arc::new(OperationWorkMeter::new(policy(1)));
        let mut budget = LayoutWorkBudget::for_operation(Arc::clone(&meter));

        budget.charge(80).unwrap();
        budget.charge(79).unwrap();
        let finish_error = budget.finish().unwrap_err();
        let crate::Error::ResourceLimitExceeded(finish_error) = finish_error else {
            panic!("expected max_layout_work_units resource limit error");
        };
        assert_eq!(finish_error.actual, 2);
        assert_eq!(finish_error.max, 1);
        assert_eq!(meter.used(), 1);
        assert_eq!(budget.pending_ticks(), 79);

        let charge_error = budget.charge(1).unwrap_err();
        let crate::Error::ResourceLimitExceeded(charge_error) = charge_error else {
            panic!("expected max_layout_work_units resource limit error");
        };
        assert_eq!(charge_error.actual, 2);
        assert_eq!(charge_error.max, 1);
        assert_eq!(meter.used(), 1);
        assert_eq!(budget.pending_ticks(), 79);
    }

    #[test]
    fn unordered_pair_count_stops_at_the_largest_count() {
        assert_eq!(unordered_pair_count(4), 6);
        assert_eq!(unordered_pair_count(usize::MAX), usize::MAX);
    }
}
