//! Stores a disjoint collection of ranges over numeric types.
//!
//! Overlapping and adjacent ranges are automatically merged together.

use alloc::collections::BTreeMap;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use core::{
  cmp::{Ordering, max, min},
  fmt::{Debug, Formatter},
  iter::Peekable,
  ops::RangeInclusive,
};

use console_core_font_types::Fixed;

#[derive(Default, Clone, PartialEq, Eq)]
pub struct RangeSet<T> {
  ranges: BTreeMap<T, T>,
}

pub trait OrdAdjacency {
  fn are_adjacent(self, rhs: Self) -> bool;
}

impl<T> RangeSet<T>
where
  T: Ord + Copy + OrdAdjacency,
{
  pub fn is_empty(&self) -> Result<crate::Emptiness, console_core_never::Never> {
    let Ok(count) = console_core_number_conversion::fixed_index(self.ranges.len());
    crate::Emptiness::of_count(count)
  }

  pub fn insert(&mut self, range: RangeInclusive<T>) -> Result<(), console_core_never::Never> {
    match ::core::cmp::PartialOrd::partial_cmp(&(range.end()), &(range.start())) {
      Some(::core::cmp::Ordering::Less) => {}
      Some(::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater) | None => {
        let Ok(()) = self.insert_ordered(*range.start(), *range.end());
      }
    }

    Ok(())
  }

  fn insert_ordered(&mut self, start: T, end: T) -> Result<(), console_core_never::Never> {
    let Ok(merged_prev) = self.merge_previous(start, end);

    match merged_prev {
      InsertProgress::Covered => {}
      InsertProgress::Open {
        start: start_2,
        end: end_2,
      } => {
        let Ok(merged_next) = self.merge_following(start_2, end_2);

        match merged_next {
          InsertProgress::Covered => {}
          InsertProgress::Open {
            start: start_3,
            end: end_3,
          } => {
            self.ranges.insert(start_3, end_3);
          }
        }
      }
    }

    Ok(())
  }

  fn merge_previous(
    &mut self,
    start: T,
    end: T,
  ) -> Result<InsertProgress<T>, console_core_never::Never> {
    let Ok(prev_range) = self.prev_range(start);

    match prev_range {
      Some((prev_start, prev_end)) => self.merge_previous_range(start, end, prev_start, prev_end),
      ::core::option::Option::None => Ok(InsertProgress::Open { start, end }),
    }
  }

  fn merge_previous_range(
    &mut self,
    start: T,
    end: T,
    prev_start: T,
    prev_end: T,
  ) -> Result<InsertProgress<T>, console_core_never::Never> {
    match range_is_subset(start, end, prev_start, prev_end) {
      Ok(Containment::Subset) => Ok(InsertProgress::Covered),
      Ok(Containment::Outside) => self.merge_previous_overlap(start, end, prev_start, prev_end),
    }
  }

  fn merge_previous_overlap(
    &mut self,
    start: T,
    end: T,
    prev_start: T,
    prev_end: T,
  ) -> Result<InsertProgress<T>, console_core_never::Never> {
    match ranges_overlap_or_adjacent(start, end, prev_start, prev_end) {
      Ok(MergeDecision::Merge) => {
        self.ranges.remove(&prev_start);

        Ok(InsertProgress::Open {
          start: min(start, prev_start),
          end: max(end, prev_end),
        })
      }
      Ok(MergeDecision::KeepSeparate) => Ok(InsertProgress::Open { start, end }),
    }
  }

  fn merge_following(
    &mut self,
    start: T,
    end: T,
  ) -> Result<InsertProgress<T>, console_core_never::Never> {
    let mut start_2 = start;
    let mut end_2 = end;
    let Ok(max_removals) = console_core_number_conversion::fitted::<_, u64>(self.ranges.len());

    for _ in 0..max_removals {
      let Ok(step) = self.merge_next_range(start_2, end_2);

      match step {
        FollowStep::Covered => return Ok(InsertProgress::Covered),
        FollowStep::Stop {
          start: start_3,
          end: end_3,
        } => {
          return Ok(InsertProgress::Open {
            start: start_3,
            end: end_3,
          });
        }
        FollowStep::Merged {
          start: start_4,
          end: end_4,
        } => {
          start_2 = start_4;
          end_2 = end_4;
        }
      }
    }

    Ok(InsertProgress::Open {
      start: start_2,
      end: end_2,
    })
  }

  fn merge_next_range(
    &mut self,
    start: T,
    end: T,
  ) -> Result<FollowStep<T>, console_core_never::Never> {
    match self.next_range(start) {
      Ok(Some((next_start, next_end))) => self.merge_found_next(start, end, next_start, next_end),
      Ok(None) => Ok(FollowStep::Stop { start, end }),
    }
  }

  fn merge_found_next(
    &mut self,
    start: T,
    end: T,
    next_start: T,
    next_end: T,
  ) -> Result<FollowStep<T>, console_core_never::Never> {
    match range_is_subset(start, end, next_start, next_end) {
      Ok(Containment::Subset) => Ok(FollowStep::Covered),
      Ok(Containment::Outside) => self.merge_next_overlap(start, end, next_start, next_end),
    }
  }

  fn merge_next_overlap(
    &mut self,
    start: T,
    end: T,
    next_start: T,
    next_end: T,
  ) -> Result<FollowStep<T>, console_core_never::Never> {
    match ranges_overlap_or_adjacent(start, end, next_start, next_end) {
      Ok(MergeDecision::Merge) => {
        self.ranges.remove(&next_start);

        Ok(FollowStep::Merged {
          start: min(start, next_start),
          end: max(end, next_end),
        })
      }
      Ok(MergeDecision::KeepSeparate) => Ok(FollowStep::Stop { start, end }),
    }
  }

  #[must_use = "iterators are lazy and must be consumed"]
  pub fn iter(
    &'_ self,
  ) -> Result<impl Iterator<Item = RangeInclusive<T>> + '_, console_core_never::Never> {
    Ok(self.ranges.iter().map(|(a, b)| *a..=*b))
  }

  #[must_use = "iterators are lazy and must be consumed"]
  pub fn intersection<'a>(
    &'a self,
    other: &'a Self,
  ) -> Result<impl Iterator<Item = RangeInclusive<T>> + 'a, console_core_never::Never> {
    let Ok(left_count) = console_core_number_conversion::wrapped::<_, u64>(self.ranges.len());
    let Ok(right_count) = console_core_number_conversion::wrapped::<_, u64>(other.ranges.len());
    Ok(IntersectionIter {
      it_a: {
        let Ok(parsed) = self.iter();
        parsed
      }
      .peekable(),
      it_b: {
        let Ok(parsed) = other.iter();
        parsed
      }
      .peekable(),
      steps_remaining: left_count.within_limits_add(right_count),
    })
  }

  #[must_use]
  fn next_range(
    &self,
    start: T,
  ) -> core::result::Result<Option<(T, T)>, console_core_never::Never> {
    let (next_start, next_end) = match self.ranges.range(start..).next() {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };

    Ok(Some((*next_start, *next_end)))
  }

  #[must_use]
  fn prev_range(
    &self,
    start: T,
  ) -> core::result::Result<Option<(T, T)>, console_core_never::Never> {
    let (next_start, next_end) = match self.ranges.range(..start).next_back() {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };

    Ok(Some((*next_start, *next_end)))
  }
}

impl<T> Extend<RangeInclusive<T>> for RangeSet<T>
where
  T: Copy + Ord + OrdAdjacency,
{
  fn extend<I: IntoIterator<Item = RangeInclusive<T>>>(&mut self, iter: I) {
    for range in iter {
      let Ok(()) = self.insert(range);
    }
  }
}

impl<T> FromIterator<RangeInclusive<T>> for RangeSet<T>
where
  T: Default + Copy + Ord + OrdAdjacency,
{
  fn from_iter<I: IntoIterator<Item = RangeInclusive<T>>>(iter: I) -> Self {
    let mut result: Self = Default::default();
    result.extend(iter);
    result
  }
}

impl<T> Debug for RangeSet<T>
where
  T: Debug,
{
  fn fmt(&self, f: &mut Formatter<'_>) -> Result<(), core::fmt::Error> {
    write!(f, "RangeSet {{")?;

    for (start, end) in self.ranges.iter() {
      write!(f, "[{:?}, {:?}], ", start, end)?;
    }

    write!(f, "}}")
  }
}

struct IntersectionIter<A, B, T>
where
  A: Iterator<Item = RangeInclusive<T>>,
  B: Iterator<Item = RangeInclusive<T>>,
{
  it_a: Peekable<A>,
  it_b: Peekable<B>,
  steps_remaining: u64,
}

impl<A, B, T> Iterator for IntersectionIter<A, B, T>
where
  A: Iterator<Item = RangeInclusive<T>>,
  B: Iterator<Item = RangeInclusive<T>>,
  T: Ord + Copy,
{
  type Item = RangeInclusive<T>;

  fn next(&mut self) -> Option<Self::Item> {
    for _ in 0..self.steps_remaining {
      let (left, right) = match (self.it_a.peek(), self.it_b.peek()) {
        (Some(left), Some(right)) => (left.clone(), right.clone()),
        (None, _) | (_, None) => return None,
      };

      let Ok(()) = self.step_iterators(&left, &right);
      self.steps_remaining = self.steps_remaining.within_limits_subtract(1);

      match range_intersection(&left, &right) {
        Ok(Some(intersection)) => return Some(intersection),
        Ok(None) => {}
      }
    }

    None
  }
}

impl<A, B, T> IntersectionIter<A, B, T>
where
  A: Iterator<Item = RangeInclusive<T>>,
  B: Iterator<Item = RangeInclusive<T>>,
  T: Ord,
{
  fn step_iterators(
    &mut self,
    a: &RangeInclusive<T>,
    b: &RangeInclusive<T>,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      match ::core::cmp::PartialOrd::partial_cmp(&(a.end()), &(b.end())) {
        Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) => {
          self.it_a.next();
        }
        Some(::core::cmp::Ordering::Greater) | None => {}
      }

      match ::core::cmp::PartialOrd::partial_cmp(&(a.end()), &(b.end())) {
        Some(::core::cmp::Ordering::Greater | ::core::cmp::Ordering::Equal) => {
          self.it_b.next();
        }
        Some(::core::cmp::Ordering::Less) | None => {}
      }
    };

    Ok(())
  }
}

impl OrdAdjacency for u32 {
  fn are_adjacent(self, rhs: u32) -> bool {
    self.abs_diff(rhs) == 1
  }
}

impl OrdAdjacency for u16 {
  fn are_adjacent(self, rhs: u16) -> bool {
    self.abs_diff(rhs) == 1
  }
}

impl OrdAdjacency for Fixed {
  fn are_adjacent(self, rhs: Fixed) -> bool {
    let Ok(next) = self.min(rhs).checked_add(Fixed::EPSILON);
    next == Some(self.max(rhs))
  }
}

fn range_intersection<T: Ord + Copy>(
  a: &RangeInclusive<T>,
  b: &RangeInclusive<T>,
) -> ::core::result::Result<Option<RangeInclusive<T>>, ::console_core_never::Never> {
  match a.start().cmp(b.end()) {
    Ordering::Greater => return Ok(None),
    Ordering::Equal | Ordering::Less => {}
  }

  Ok(match b.start().cmp(a.end()) {
    Ordering::Greater => None,
    Ordering::Equal | Ordering::Less => Some(*max(a.start(), b.start())..=*min(a.end(), b.end())),
  })
}

enum MergeDecision {
  Merge,
  KeepSeparate,
}

enum InsertProgress<T> {
  Covered,
  Open { start: T, end: T },
}

enum FollowStep<T> {
  Covered,
  Stop { start: T, end: T },
  Merged { start: T, end: T },
}

enum Containment {
  Subset,
  Outside,
}

fn ranges_overlap_or_adjacent<T>(
  a_start: T,
  a_end: T,
  b_start: T,
  b_end: T,
) -> Result<MergeDecision, console_core_never::Never>
where
  T: Ord + OrdAdjacency,
{
  match (a_start <= b_end, b_start <= a_end) {
    (true, true) => return Ok(MergeDecision::Merge),
    _ => {}
  }

  for (end, start) in [(a_end, b_start), (b_end, a_start)] {
    match crate::Presence::from(end.are_adjacent(start)) {
      crate::Presence::Present => return Ok(MergeDecision::Merge),
      crate::Presence::Absent => {}
    }
  }

  Ok(MergeDecision::KeepSeparate)
}

fn range_is_subset<T: Ord>(
  a_start: T,
  a_end: T,
  b_start: T,
  b_end: T,
) -> Result<Containment, console_core_never::Never> {
  Ok(match (a_start >= b_start, a_end <= b_end) {
    (true, true) => Containment::Subset,
    _ => Containment::Outside,
  })
}

#[cfg(test)]
mod test {

  use super::*;

  #[test]
  fn insert_invalid() {
    let mut map: RangeSet<u32> = Default::default();
    let Ok(()) = map.insert(core::ops::RangeInclusive::new(12, 11));
    assert_eq!(
      {
        let Ok(parsed) = map.iter();
        parsed
      }
      .collect::<Vec<_>>(),
      vec![],
    );
  }

  #[test]
  fn insert_non_overlapping() {
    let mut map: RangeSet<u32> = Default::default();

    let Ok(()) = map.insert(11..=11);
    let Ok(()) = map.insert(2..=3);
    let Ok(()) = map.insert(6..=9);

    assert_eq!(
      {
        let Ok(parsed) = map.iter();
        parsed
      }
      .collect::<Vec<_>>(),
      vec![2..=3, 6..=9, 11..=11],
    );
  }

  #[test]
  fn insert_subset_before() {
    let mut map: RangeSet<u32> = Default::default();

    let Ok(()) = map.insert(2..=8);
    let Ok(()) = map.insert(3..=7);

    assert_eq!(
      {
        let Ok(parsed) = map.iter();
        parsed
      }
      .collect::<Vec<_>>(),
      vec![2..=8],
    );
  }

  #[test]
  fn insert_subset_after() {
    let mut map: RangeSet<u32> = Default::default();

    let Ok(()) = map.insert(2..=8);
    let Ok(()) = map.insert(2..=7);
    let Ok(()) = map.insert(2..=8);

    assert_eq!(
      {
        let Ok(parsed) = map.iter();
        parsed
      }
      .collect::<Vec<_>>(),
      vec![2..=8],
    );
  }

  #[test]
  fn insert_overlapping_before() {
    let mut map: RangeSet<u32> = Default::default();

    let Ok(()) = map.insert(2..=8);
    let Ok(()) = map.insert(7..=11);

    assert_eq!(
      {
        let Ok(parsed) = map.iter();
        parsed
      }
      .collect::<Vec<_>>(),
      vec![2..=11],
    );
  }

  #[test]
  fn insert_overlapping_after() {
    let mut map: RangeSet<u32> = Default::default();
    let Ok(()) = map.insert(10..=14);
    let Ok(()) = map.insert(7..=11);
    assert_eq!(
      {
        let Ok(parsed) = map.iter();
        parsed
      }
      .collect::<Vec<_>>(),
      vec![7..=14],
    );

    let mut map_2: RangeSet<u32> = Default::default();
    let Ok(()) = map_2.insert(10..=14);
    let Ok(()) = map_2.insert(10..=17);
    assert_eq!(
      {
        let Ok(parsed) = map_2.iter();
        parsed
      }
      .collect::<Vec<_>>(),
      vec![10..=17],
    );
  }

  #[test]
  fn insert_overlapping_multiple_after() {
    let mut map: RangeSet<u32> = Default::default();
    let Ok(()) = map.insert(10..=14);
    let Ok(()) = map.insert(16..=17);
    let Ok(()) = map.insert(7..=16);
    assert_eq!(
      {
        let Ok(parsed) = map.iter();
        parsed
      }
      .collect::<Vec<_>>(),
      vec![7..=17],
    );

    let mut map_2: RangeSet<u32> = Default::default();
    let Ok(()) = map_2.insert(10..=14);
    let Ok(()) = map_2.insert(16..=17);
    let Ok(()) = map_2.insert(10..=16);
    assert_eq!(
      {
        let Ok(parsed) = map_2.iter();
        parsed
      }
      .collect::<Vec<_>>(),
      vec![10..=17],
    );

    let mut map_3: RangeSet<u32> = Default::default();
    let Ok(()) = map_3.insert(10..=14);
    let Ok(()) = map_3.insert(16..=17);
    let Ok(()) = map_3.insert(10..=17);
    assert_eq!(
      {
        let Ok(parsed) = map_3.iter();
        parsed
      }
      .collect::<Vec<_>>(),
      vec![10..=17],
    );
  }

  #[test]
  fn insert_overlapping_before_and_after() {
    let mut map: RangeSet<u32> = Default::default();

    let Ok(()) = map.insert(6..=8);
    let Ok(()) = map.insert(10..=14);
    let Ok(()) = map.insert(16..=20);

    let Ok(()) = map.insert(7..=19);

    assert_eq!(
      {
        let Ok(parsed) = map.iter();
        parsed
      }
      .collect::<Vec<_>>(),
      vec![6..=20],
    );
  }

  #[test]
  fn insert_joins_adjacent() {
    let mut map: RangeSet<u32> = Default::default();
    let Ok(()) = map.insert(6..=8);
    let Ok(()) = map.insert(9..=10);
    assert_eq!(
      {
        let Ok(parsed) = map.iter();
        parsed
      }
      .collect::<Vec<_>>(),
      vec![6..=10],
    );

    let mut map_2: RangeSet<u32> = Default::default();
    let Ok(()) = map_2.insert(9..=10);
    let Ok(()) = map_2.insert(6..=8);
    assert_eq!(
      {
        let Ok(parsed) = map_2.iter();
        parsed
      }
      .collect::<Vec<_>>(),
      vec![6..=10],
    );

    let mut map_3: RangeSet<u32> = Default::default();
    let Ok(()) = map_3.insert(6..=8);
    let Ok(()) = map_3.insert(10..=10);
    let Ok(()) = map_3.insert(9..=9);
    assert_eq!(
      {
        let Ok(parsed) = map_3.iter();
        parsed
      }
      .collect::<Vec<_>>(),
      vec![6..=10],
    );
  }

  #[test]
  fn from_iter_and_extend() {
    let mut map: RangeSet<u32> = [2..=5, 13..=64, 7..=9].into_iter().collect();
    assert_eq!(
      {
        let Ok(parsed) = map.iter();
        parsed
      }
      .collect::<Vec<_>>(),
      vec![2..=5, 7..=9, 13..=64],
    );

    map.extend([6..=17, 100..=101]);

    assert_eq!(
      {
        let Ok(parsed) = map.iter();
        parsed
      }
      .collect::<Vec<_>>(),
      vec![2..=64, 100..=101],
    );
  }

  #[test]
  fn intersection() {
    let a: RangeSet<u32> = [2..=5, 7..=9, 13..=64].into_iter().collect();
    let b: RangeSet<u32> = [1..=3, 5..=8, 13..=64, 67..=69].into_iter().collect();

    let expected = vec![2..=3, 5..=5, 7..=8, 13..=64];

    assert_eq!(
      {
        let Ok(parsed) = a.intersection(&b);
        parsed
      }
      .collect::<Vec<_>>(),
      expected
    );
    assert_eq!(
      {
        let Ok(parsed) = b.intersection(&a);
        parsed
      }
      .collect::<Vec<_>>(),
      expected
    );
  }
}
