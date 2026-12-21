//! Owner-local work control for the Dagre layout kernel.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum WorkError {
    Interrupted,
    ArithmeticOverflow,
}

impl std::fmt::Display for WorkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Interrupted => "layout work was interrupted by the caller",
            Self::ArithmeticOverflow => "layout work arithmetic overflowed",
        })
    }
}

impl std::error::Error for WorkError {}

pub trait WorkControl {
    fn charge(&mut self, units: usize) -> Result<(), WorkError>;
}

#[derive(Debug, Default, Clone, Copy)]
pub struct NoopWorkControl;

impl WorkControl for NoopWorkControl {
    fn charge(&mut self, _units: usize) -> Result<(), WorkError> {
        Ok(())
    }
}

pub(crate) fn checked_add(left: usize, right: usize) -> Result<usize, WorkError> {
    left.checked_add(right).ok_or(WorkError::ArithmeticOverflow)
}

pub(crate) fn checked_mul(left: usize, right: usize) -> Result<usize, WorkError> {
    left.checked_mul(right).ok_or(WorkError::ArithmeticOverflow)
}

#[must_use]
pub(crate) fn ceil_log2(value: usize) -> usize {
    match { let _explicit_ordering = ::core::cmp::Ord::cmp(&::core::convert::identity(value), &::core::convert::identity(1)); _explicit_ordering } {
        ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal => {
            0
        },
        ::core::cmp::Ordering::Greater => {
            (::core::num::Wrapping(usize::BITS as usize) - ::core::num::Wrapping((::core::num::Wrapping(value) - ::core::num::Wrapping(1)).0.leading_zeros() as usize)).0
        },
    }
}

pub(crate) fn checked_n_log_n(value: usize) -> Result<usize, WorkError> {
    checked_mul(value, ceil_log2(value).max(1))
}

pub(crate) fn checked_ordered_key_updates(
    entry_bound: usize,
    update_count: usize,
) -> Result<usize, WorkError> {
    let height = checked_add(ceil_log2(entry_bound), 1)?;
    checked_mul(update_count, height)
}

pub(crate) fn checked_unparented_parent_batch_work(
    node_slots: usize,
    existing_parent_count: usize,
    assignment_count: usize,
    numeric_assignment_count: usize,
) -> Result<usize, WorkError> {
    match assignment_count {
        0 => {
            return Ok(0);
        },
        _ => {},
    }

    let find_work = checked_mul(checked_add(ceil_log2(node_slots), 1)?, 4)?;
    let forest_items = checked_add(existing_parent_count, assignment_count)?;
    let union_work = checked_mul(forest_items, find_work)?;
    let linear_work = checked_add(
        checked_mul(node_slots, 6)?,
        checked_mul(assignment_count, 2)?,
    )?;
    let ordered_updates = checked_mul(numeric_assignment_count, 2)?;
    let ordered_work = checked_ordered_key_updates(node_slots, ordered_updates)?;
    checked_add(checked_add(union_work, linear_work)?, ordered_work)
}

pub(crate) fn checked_unparented_leaf_parent_batch_work(
    node_slots: usize,
    assignment_count: usize,
    numeric_assignment_count: usize,
) -> Result<usize, WorkError> {
    match assignment_count {
        0 => {
            return Ok(0);
        },
        _ => {},
    }

    let linear_work = checked_mul(assignment_count, 16)?;
    let ordered_updates = checked_mul(numeric_assignment_count, 2)?;
    let ordered_work = checked_ordered_key_updates(node_slots, ordered_updates)?;
    checked_add(linear_work, ordered_work)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checked_work_arithmetic_fails_closed() {
        assert_eq!(
            checked_add(usize::MAX, 1),
            Err(WorkError::ArithmeticOverflow)
        );
        assert_eq!(
            checked_mul(usize::MAX, 2),
            Err(WorkError::ArithmeticOverflow)
        );
    }

    #[test]
    fn logarithmic_work_is_monotonic_and_checked() {
        assert_eq!(ceil_log2(0), 0);
        assert_eq!(ceil_log2(1), 0);
        assert_eq!(ceil_log2(2), 1);
        assert_eq!(ceil_log2(3), 2);
        assert_eq!(ceil_log2(4), 2);
        assert_eq!(checked_n_log_n(4), Ok(8));
        assert_eq!(checked_ordered_key_updates(0, 3), Ok(3));
        assert_eq!(checked_ordered_key_updates(1, 3), Ok(3));
        assert_eq!(checked_ordered_key_updates(4, 3), Ok(9));
        assert_eq!(checked_unparented_parent_batch_work(0, 0, 0, 0), Ok(0));
        assert_eq!(checked_unparented_parent_batch_work(4, 3, 0, 0), Ok(0));
        assert_eq!(checked_unparented_parent_batch_work(4, 0, 3, 0), Ok(66));
        assert_eq!(checked_unparented_parent_batch_work(4, 0, 3, 2), Ok(78));
        assert_eq!(checked_unparented_parent_batch_work(4, 3, 3, 0), Ok(102));
        assert_eq!(checked_unparented_leaf_parent_batch_work(4, 0, 0), Ok(0));
        assert_eq!(checked_unparented_leaf_parent_batch_work(4, 3, 0), Ok(48));
        assert_eq!(checked_unparented_leaf_parent_batch_work(4, 3, 2), Ok(60));
        assert_eq!(
            checked_ordered_key_updates(usize::MAX, usize::MAX),
            Err(WorkError::ArithmeticOverflow)
        );
        assert_eq!(
            checked_unparented_parent_batch_work(usize::MAX, usize::MAX, usize::MAX, usize::MAX,),
            Err(WorkError::ArithmeticOverflow)
        );
        assert_eq!(
            checked_unparented_leaf_parent_batch_work(usize::MAX, usize::MAX, usize::MAX),
            Err(WorkError::ArithmeticOverflow)
        );
    }
}
