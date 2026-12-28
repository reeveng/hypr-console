use crate::storage::BufferRegion;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use core::fmt;

use crate::capacity::ASSEMBLER_SEGMENT_CAPACITY;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TooManyHolesError;

impl fmt::Display for TooManyHolesError {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    write!(f, "too many holes")
  }
}

impl core::error::Error for TooManyHolesError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Contig {
  hole_size: u32,
  data_size: u32,
}

use console_core_never::Never;
use core::cmp::Ordering;

impl Contig {
  const EMPTY: Self = Self {
    hole_size: 0,
    data_size: 0,
  };
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub struct Assembler {
  contigs: [Contig; ASSEMBLER_SEGMENT_CAPACITY],
}

impl fmt::Display for Assembler {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    write!(f, "[ ")?;

    for segment in &self.contigs {
      match (segment.hole_size, segment.data_size) {
        (_, 0) => break,
        (0, size) => write!(f, "{size} ")?,
        (gap, size) => write!(f, "({gap}) {size} ")?,
      }
    }

    write!(f, "]")
  }
}

impl Assembler {
  pub const fn new() -> Result<Self, Never> {
    Ok(Self {
      contigs: [Contig::EMPTY; ASSEMBLER_SEGMENT_CAPACITY],
    })
  }

  pub fn clear(&mut self) -> Result<(), Never> {
    self.contigs.fill(Contig::EMPTY);
    Ok(())
  }

  pub fn peek_front(&self) -> Result<u32, Never> {
    let [first, ..] = self.contigs;
    Ok(match first.hole_size {
      0 => first.data_size,
      1.. => 0,
    })
  }

  pub fn is_empty(&self) -> Result<crate::explicit_answers::Emptiness, Never> {
    let [first, ..] = self.contigs;
    Ok(match first.data_size {
      0 => crate::explicit_answers::Emptiness::Empty,
      1.. => crate::explicit_answers::Emptiness::NonEmpty,
    })
  }

  #[doc = "Merge touching ranges in fixed storage. Commit only after every range fits."]
  pub fn add(
    &mut self,
    BufferRegion { offset, size }: BufferRegion,
  ) -> Result<(), TooManyHolesError> {
    match size {
      0 => return Ok(()),
      1.. => {}
    }

    let mut start = offset;
    let mut end = offset.checked_add(size).ok_or(TooManyHolesError)?;
    let mut merged = [Contig::EMPTY; ASSEMBLER_SEGMENT_CAPACITY];
    let mut slots = merged.iter_mut();
    let mut previous = 0;
    let Ok(ranges) = self.iter_data();

    for (left, right) in ranges {
      let (begin, finish) = match (right.cmp(&start), left.cmp(&end)) {
        (Ordering::Less, _) => (left, right),
        (_, Ordering::Greater) => {
          let pending = (start, end);
          (start, end) = (left, right);
          pending
        }
        (Ordering::Greater | Ordering::Equal, Ordering::Less | Ordering::Equal) => {
          start = start.min(left);
          end = end.max(right);
          continue;
        }
      };
      let slot = slots.next().ok_or(TooManyHolesError)?;
      *slot = Contig {
        hole_size: begin.within_limits_subtract(previous),
        data_size: finish.within_limits_subtract(begin),
      };
      previous = finish;
    }

    let last = slots.next().ok_or(TooManyHolesError)?;
    *last = Contig {
      hole_size: start.within_limits_subtract(previous),
      data_size: end.within_limits_subtract(start),
    };
    self.contigs = merged;
    Ok(())
  }

  pub fn remove_front(&mut self) -> Result<u32, Never> {
    let Ok(ready) = self.peek_front();

    match ready {
      0 => {}
      1.. => {
        self.contigs.rotate_left(1);
        let [.., last] = &mut self.contigs;
        *last = Contig::EMPTY;
      }
    }

    Ok(ready)
  }

  pub fn add_then_remove_front(
    &mut self,
    BufferRegion { offset, size }: BufferRegion,
  ) -> Result<u32, TooManyHolesError> {
    let [first, ..] = &mut self.contigs;

    match (offset, size.cmp(&first.hole_size)) {
      (0, Ordering::Less) => {
        first.hole_size = first.hole_size.within_limits_subtract(size);
        Ok(size)
      }
      (1.., _) | (0, Ordering::Equal | Ordering::Greater) => {
        self.add(BufferRegion { offset, size })?;
        let Ok(ready) = self.remove_front();
        Ok(ready)
      }
    }
  }

  pub fn iter_data(&self) -> Result<impl Iterator<Item = (u32, u32)> + '_, Never> {
    Ok(self.contigs.iter().scan(0_u32, |offset, segment| {
      let left = offset.within_limits_add(segment.hole_size);

      *offset = left.within_limits_add(segment.data_size);
      match segment.data_size {
        0 => None,
        1.. => Some((left, *offset)),
      }
    }))
  }
}

#[cfg(test)]
mod test {
  use super::*;
  use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
  use std::vec::Vec;

  fn completed_runs(bits: [bool; 256]) -> Result<Vec<(u32, u32)>, Never> {
    let mut runs = Vec::new();
    let mut gap = 0u32;
    let mut count = 0u32;

    for bit in bits {
      match (bit, count) {
        (true, _) => count = count.within_limits_add(1),
        (false, 0) => gap = gap.within_limits_add(1),
        (false, 1..) => {
          runs.push((gap, count));
          gap = 1;
          count = 0;
        }
      }
    }

    Ok(runs)
  }

  impl From<Vec<(u32, u32)>> for Assembler {
    fn from(vec: Vec<(u32, u32)>) -> Assembler {
      const EMPTY: Contig = Contig::EMPTY;

      let mut contigs = [EMPTY; ASSEMBLER_SEGMENT_CAPACITY];

      for (slot, (hole_size, data_size)) in contigs.iter_mut().zip(vec) {
        *slot = Contig {
          hole_size,
          data_size,
        };
      }

      Assembler { contigs }
    }
  }

  #[test]
  fn test_new() {
    let Ok(assr) = Assembler::new();
    assert_eq!(assr, Assembler::from(vec![]));
  }

  #[test]
  fn test_empty_add_full() {
    let Ok(mut assr) = Assembler::new();
    assert_eq!(
      assr.add(BufferRegion {
        offset: 0,
        size: 16
      }),
      Ok(())
    );
    assert_eq!(assr, Assembler::from(vec![(0, 16)]));
  }

  #[test]
  fn test_empty_add_front() {
    let Ok(mut assr) = Assembler::new();
    assert_eq!(assr.add(BufferRegion { offset: 0, size: 4 }), Ok(()));
    assert_eq!(assr, Assembler::from(vec![(0, 4)]));
  }

  #[test]
  fn test_empty_add_back() {
    let Ok(mut assr) = Assembler::new();
    assert_eq!(
      assr.add(BufferRegion {
        offset: 12,
        size: 4
      }),
      Ok(())
    );
    assert_eq!(assr, Assembler::from(vec![(12, 4)]));
  }

  #[test]
  fn test_empty_add_mid() {
    let Ok(mut assr) = Assembler::new();
    assert_eq!(assr.add(BufferRegion { offset: 4, size: 8 }), Ok(()));
    assert_eq!(assr, Assembler::from(vec![(4, 8)]));
  }

  #[test]
  fn test_partial_add_front() {
    let mut assr = Assembler::from(vec![(4, 8)]);
    assert_eq!(assr.add(BufferRegion { offset: 0, size: 4 }), Ok(()));
    assert_eq!(assr, Assembler::from(vec![(0, 12)]));
  }

  #[test]
  fn test_partial_add_back() {
    let mut assr = Assembler::from(vec![(4, 8)]);
    assert_eq!(
      assr.add(BufferRegion {
        offset: 12,
        size: 4
      }),
      Ok(())
    );
    assert_eq!(assr, Assembler::from(vec![(4, 12)]));
  }

  #[test]
  fn test_partial_add_front_overlap() {
    let mut assr = Assembler::from(vec![(4, 8)]);
    assert_eq!(assr.add(BufferRegion { offset: 0, size: 8 }), Ok(()));
    assert_eq!(assr, Assembler::from(vec![(0, 12)]));
  }

  #[test]
  fn test_partial_add_front_overlap_split() {
    let mut assr = Assembler::from(vec![(4, 8)]);
    assert_eq!(assr.add(BufferRegion { offset: 2, size: 6 }), Ok(()));
    assert_eq!(assr, Assembler::from(vec![(2, 10)]));
  }

  #[test]
  fn test_partial_add_back_overlap() {
    let mut assr = Assembler::from(vec![(4, 8)]);
    assert_eq!(assr.add(BufferRegion { offset: 8, size: 8 }), Ok(()));
    assert_eq!(assr, Assembler::from(vec![(4, 12)]));
  }

  #[test]
  fn test_partial_add_back_overlap_split() {
    let mut assr = Assembler::from(vec![(4, 8)]);
    assert_eq!(
      assr.add(BufferRegion {
        offset: 10,
        size: 4
      }),
      Ok(())
    );
    assert_eq!(assr, Assembler::from(vec![(4, 10)]));
  }

  #[test]
  fn test_partial_add_both_overlap() {
    let mut assr = Assembler::from(vec![(4, 8)]);
    assert_eq!(
      assr.add(BufferRegion {
        offset: 0,
        size: 16
      }),
      Ok(())
    );
    assert_eq!(assr, Assembler::from(vec![(0, 16)]));
  }

  #[test]
  fn test_partial_add_both_overlap_split() {
    let mut assr = Assembler::from(vec![(4, 8)]);
    assert_eq!(
      assr.add(BufferRegion {
        offset: 2,
        size: 12
      }),
      Ok(())
    );
    assert_eq!(assr, Assembler::from(vec![(2, 12)]));
  }

  #[test]
  fn test_rejected_add_keeps_state() {
    let Ok(mut assr) = Assembler::new();

    for c in (1_u32..).take(ASSEMBLER_SEGMENT_CAPACITY) {
      assert_eq!(
        assr.add(BufferRegion {
          offset: c.wrapping_mul(10),
          size: 3
        }),
        Ok(())
      );
    }

    let assr_before = assr.clone();
    assert_eq!(
      assr.add(BufferRegion { offset: 1, size: 3 }),
      Err(TooManyHolesError)
    );
    assert_eq!(assr_before, assr);
  }

  #[test]
  fn test_empty_remove_front() {
    let mut assr = Assembler::from(vec![]);
    let Ok(remove_front) = assr.remove_front();
    assert_eq!(remove_front, 0);
  }

  #[test]
  fn test_trailing_hole_remove_front() {
    let mut assr = Assembler::from(vec![(0, 4)]);
    let Ok(remove_front) = assr.remove_front();
    assert_eq!(remove_front, 4);
    assert_eq!(assr, Assembler::from(vec![]));
  }

  #[test]
  fn test_trailing_data_remove_front() {
    let mut assr = Assembler::from(vec![(0, 4), (4, 4)]);
    let Ok(remove_front) = assr.remove_front();
    assert_eq!(remove_front, 4);
    assert_eq!(assr, Assembler::from(vec![(4, 4)]));
  }

  #[test]
  fn test_boundary_case_remove_front() {
    let mut vec = vec![(1, 1); ASSEMBLER_SEGMENT_CAPACITY];

    match vec.first_mut() {
      Some(front) => *front = (0, 2),
      None => assert!(!vec.is_empty()),
    }

    let mut assr = Assembler::from(vec);
    let Ok(remove_front) = assr.remove_front();
    assert_eq!(remove_front, 2);
    let mut vec_2 = vec![(1, 1); ASSEMBLER_SEGMENT_CAPACITY];

    match vec_2.last_mut() {
      Some(back) => *back = (0, 0),
      None => assert!(!vec_2.is_empty()),
    }

    let exp_assr = Assembler::from(vec_2);
    assert_eq!(assr, exp_assr);
  }

  #[test]
  fn test_shrink_next_hole() {
    let Ok(mut assr) = Assembler::new();
    assert_eq!(
      assr.add(BufferRegion {
        offset: 100,
        size: 10
      }),
      Ok(())
    );
    assert_eq!(
      assr.add(BufferRegion {
        offset: 50,
        size: 10
      }),
      Ok(())
    );
    assert_eq!(
      assr.add(BufferRegion {
        offset: 40,
        size: 30
      }),
      Ok(())
    );
    assert_eq!(assr, Assembler::from(vec![(40, 30), (30, 10)]));
  }

  #[test]
  fn test_join_two() {
    let Ok(mut assr) = Assembler::new();
    assert_eq!(
      assr.add(BufferRegion {
        offset: 10,
        size: 10
      }),
      Ok(())
    );
    assert_eq!(
      assr.add(BufferRegion {
        offset: 50,
        size: 10
      }),
      Ok(())
    );
    assert_eq!(
      assr.add(BufferRegion {
        offset: 15,
        size: 40
      }),
      Ok(())
    );
    assert_eq!(assr, Assembler::from(vec![(10, 50)]));
  }

  #[test]
  fn test_join_two_reversed() {
    let Ok(mut assr) = Assembler::new();
    assert_eq!(
      assr.add(BufferRegion {
        offset: 50,
        size: 10
      }),
      Ok(())
    );
    assert_eq!(
      assr.add(BufferRegion {
        offset: 10,
        size: 10
      }),
      Ok(())
    );
    assert_eq!(
      assr.add(BufferRegion {
        offset: 15,
        size: 40
      }),
      Ok(())
    );
    assert_eq!(assr, Assembler::from(vec![(10, 50)]));
  }

  #[test]
  fn test_join_two_overlong() {
    let Ok(mut assr) = Assembler::new();
    assert_eq!(
      assr.add(BufferRegion {
        offset: 50,
        size: 10
      }),
      Ok(())
    );
    assert_eq!(
      assr.add(BufferRegion {
        offset: 10,
        size: 10
      }),
      Ok(())
    );
    assert_eq!(
      assr.add(BufferRegion {
        offset: 15,
        size: 60
      }),
      Ok(())
    );
    assert_eq!(assr, Assembler::from(vec![(10, 65)]));
  }

  #[test]
  fn test_iter_empty() {
    let Ok(assr) = Assembler::new();
    let Ok(iter_data) = assr.iter_data();
    let segments: Vec<_> = iter_data.collect();
    assert_eq!(segments, vec![]);
  }

  #[test]
  fn test_iter_full() {
    let Ok(mut assr) = Assembler::new();
    assert_eq!(
      assr.add(BufferRegion {
        offset: 0,
        size: 16
      }),
      Ok(())
    );
    let Ok(iter_data) = assr.iter_data();
    let segments: Vec<_> = iter_data.collect();
    assert_eq!(segments, vec![(0, 16)]);
  }

  #[test]
  fn test_iter_one_front() {
    let Ok(mut assr) = Assembler::new();
    assert_eq!(assr.add(BufferRegion { offset: 0, size: 4 }), Ok(()));
    let Ok(iter_data) = assr.iter_data();
    let segments: Vec<_> = iter_data.collect();
    assert_eq!(segments, vec![(0, 4)]);
  }

  #[test]
  fn test_iter_one_back() {
    let Ok(mut assr) = Assembler::new();
    assert_eq!(
      assr.add(BufferRegion {
        offset: 12,
        size: 4
      }),
      Ok(())
    );
    let Ok(iter_data) = assr.iter_data();
    let segments: Vec<_> = iter_data.collect();
    assert_eq!(segments, vec![(12, 16)]);
  }

  #[test]
  fn test_iter_one_mid() {
    let Ok(mut assr) = Assembler::new();
    assert_eq!(assr.add(BufferRegion { offset: 4, size: 8 }), Ok(()));
    let Ok(iter_data) = assr.iter_data();
    let segments: Vec<_> = iter_data.collect();
    assert_eq!(segments, vec![(4, 12)]);
  }

  #[test]
  fn test_iter_one_trailing_gap() {
    let assr = Assembler::from(vec![(4, 8)]);
    let Ok(iter_data) = assr.iter_data();
    let segments: Vec<_> = iter_data.collect();
    assert_eq!(segments, vec![(4, 12)]);
  }

  #[test]
  fn test_iter_two_split() {
    let assr = Assembler::from(vec![(2, 6), (4, 1)]);
    let Ok(iter_data) = assr.iter_data();
    let segments: Vec<_> = iter_data.collect();
    assert_eq!(segments, vec![(2, 8), (12, 13)]);
  }

  #[test]
  fn test_iter_three_split() {
    let assr = Assembler::from(vec![(2, 6), (2, 1), (2, 2)]);
    let Ok(iter_data) = assr.iter_data();
    let segments: Vec<_> = iter_data.collect();
    assert_eq!(segments, vec![(2, 8), (10, 11), (13, 15)]);
  }

  #[test]
  fn test_issue_694() {
    let Ok(mut assr) = Assembler::new();
    assert_eq!(assr.add(BufferRegion { offset: 0, size: 1 }), Ok(()));
    assert_eq!(assr.add(BufferRegion { offset: 2, size: 1 }), Ok(()));
    assert_eq!(assr.add(BufferRegion { offset: 1, size: 1 }), Ok(()));
  }

  #[test]
  fn test_add_then_remove_front() {
    let Ok(mut assr) = Assembler::new();
    assert_eq!(
      assr.add(BufferRegion {
        offset: 50,
        size: 10
      }),
      Ok(())
    );
    assert_eq!(
      assr.add_then_remove_front(BufferRegion {
        offset: 10,
        size: 10
      }),
      Ok(0)
    );
    assert_eq!(assr, Assembler::from(vec![(10, 10), (30, 10)]));
  }

  #[test]
  fn test_add_then_remove_front_at_front() {
    let Ok(mut assr) = Assembler::new();
    assert_eq!(
      assr.add(BufferRegion {
        offset: 50,
        size: 10
      }),
      Ok(())
    );
    assert_eq!(
      assr.add_then_remove_front(BufferRegion {
        offset: 0,
        size: 10
      }),
      Ok(10)
    );
    assert_eq!(assr, Assembler::from(vec![(40, 10)]));
  }

  #[test]
  fn test_add_then_remove_front_at_front_touch() {
    let Ok(mut assr) = Assembler::new();
    assert_eq!(
      assr.add(BufferRegion {
        offset: 50,
        size: 10
      }),
      Ok(())
    );
    assert_eq!(
      assr.add_then_remove_front(BufferRegion {
        offset: 0,
        size: 50
      }),
      Ok(60)
    );
    assert_eq!(assr, Assembler::from(vec![]));
  }

  #[test]
  fn test_add_then_remove_front_at_front_full() {
    let Ok(mut assr) = Assembler::new();

    for c in (1_u32..).take(ASSEMBLER_SEGMENT_CAPACITY) {
      assert_eq!(
        assr.add(BufferRegion {
          offset: c.wrapping_mul(10),
          size: 3
        }),
        Ok(())
      );
    }

    let assr_before = assr.clone();
    assert_eq!(
      assr.add_then_remove_front(BufferRegion { offset: 1, size: 3 }),
      Err(TooManyHolesError)
    );
    assert_eq!(assr_before, assr);
  }

  #[test]
  fn test_add_then_remove_front_at_front_full_offset_0() {
    let Ok(mut assr) = Assembler::new();

    for c in (1_u32..).take(ASSEMBLER_SEGMENT_CAPACITY) {
      assert_eq!(
        assr.add(BufferRegion {
          offset: c.wrapping_mul(10),
          size: 3
        }),
        Ok(())
      );
    }

    assert_eq!(
      assr.add_then_remove_front(BufferRegion { offset: 0, size: 3 }),
      Ok(3)
    );
  }

  #[test]
  fn test_random() {
    let Ok(mut random) = crate::random::Random::new(0x9efe_d700_9424_6f2a);

    const MAX_INDEX: u32 = 256;

    for max_size in [2, 5, 10, 100] {
      for _ in 0..300 {
        let Ok(mut assr) = Assembler::new();
        let mut map = [false; 256];

        'operations: for _ in 0..60 {
          let Ok(rand_u32) = random.rand_u32();
          let offset = match rand_u32.checked_rem(
            MAX_INDEX
              .within_limits_subtract(max_size)
              .within_limits_subtract(1),
          ) {
            Some(at) => at,
            None => continue 'operations,
          };
          let Ok(random_rand_u32) = random.rand_u32();
          let size = match random_rand_u32.checked_rem(max_size) {
            Some(at) => at.wrapping_add(1),
            None => continue 'operations,
          };

          let before = assr.clone();
          let res = assr.add(BufferRegion { offset, size });

          let mut map2 = map;
          let Ok(bits) =
            crate::slice_storage::region_mut(&mut map2, offset..offset.within_limits_add(size));
          bits.fill(true);

          let Ok(contigs) = completed_runs(map2);
          let Ok(wanted_res) = test_max_size(&contigs);
          assert_eq!(res, wanted_res);

          match res {
            Ok(_) => {
              map = map2;
              assert_eq!(assr, Assembler::from(contigs));
            }
            Err(TooManyHolesError) => assert_eq!(assr, before),
          }
        }
      }
    }
  }

  #[cfg(test)]
  fn test_max_size(
    contigs: &[(u32, u32)],
  ) -> core::result::Result<core::result::Result<(), TooManyHolesError>, Never> {
    Ok(match (contigs.len()).cmp(&ASSEMBLER_SEGMENT_CAPACITY) {
      core::cmp::Ordering::Greater => Err(TooManyHolesError),
      core::cmp::Ordering::Less | core::cmp::Ordering::Equal => Ok(()),
    })
  }
}
