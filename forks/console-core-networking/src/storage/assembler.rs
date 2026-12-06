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

/// A contiguous chunk of absent data, followed by a contiguous chunk of present data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Contig {
  hole_size: usize,
  data_size: usize,
}

impl fmt::Display for Contig {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match { ::core::primitive::bool::then_some(self.has_hole(), ()) } {
      ::core::option::Option::Some(()) => {
        write!(f, "({})", self.hole_size)?;
      }
      ::core::option::Option::None => {}
    }

    match { ::core::primitive::bool::then_some(self.has_hole() && self.has_data(), ()) } {
      ::core::option::Option::Some(()) => {
        write!(f, " ")?;
      }
      ::core::option::Option::None => {}
    }

    match { ::core::primitive::bool::then_some(self.has_data(), ()) } {
      ::core::option::Option::Some(()) => {
        write!(f, "{}", self.data_size)?;
      }
      ::core::option::Option::None => {}
    }

    Ok(())
  }
}

impl Contig {
  #[must_use]
  const fn empty() -> Contig {
    Contig {
      hole_size: 0,
      data_size: 0,
    }
  }

  #[must_use]
  fn hole_and_data(hole_size: usize, data_size: usize) -> Contig {
    Contig {
      hole_size,
      data_size,
    }
  }

  #[must_use]
  fn has_hole(&self) -> bool {
    self.hole_size != 0
  }

  #[must_use]
  fn has_data(&self) -> bool {
    self.data_size != 0
  }

  #[must_use]
  fn total_size(&self) -> usize {
    self.hole_size + self.data_size
  }

  fn shrink_hole_by(&mut self, size: usize) {
    self.hole_size -= size;
  }

  fn shrink_hole_to(&mut self, size: usize) {
    debug_assert!(self.hole_size >= size);

    let total_size = self.total_size();
    self.hole_size = size;
    self.data_size = total_size - size;
  }
}

/// A buffer (re)assembler.
///
/// Currently, up to a hardcoded limit of 4 or 32 holes can be tracked in the buffer.
#[derive(Debug, PartialEq, Eq, Clone)]
pub struct Assembler {
  contigs: [Contig; ASSEMBLER_SEGMENT_CAPACITY],
}

impl fmt::Display for Assembler {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    write!(f, "[ ")?;

    for contig in self.contigs.iter() {
      match { ::core::primitive::bool::then_some(!contig.has_data(), ()) } {
        ::core::option::Option::Some(()) => {
          break;
        }
        ::core::option::Option::None => {}
      }

      write!(f, "{contig} ")?;
    }

    write!(f, "]")?;
    Ok(())
  }
}

impl Assembler {
  /// Create a new buffer assembler.
  #[must_use]
  pub const fn new() -> Assembler {
    const EMPTY: Contig = Contig::empty();
    Assembler {
      contigs: [EMPTY; ASSEMBLER_SEGMENT_CAPACITY],
    }
  }

  pub fn clear(&mut self) {
    self.contigs.fill(Contig::empty());
  }

  #[must_use]
  fn front(&self) -> Contig {
    match self.contigs {
      [_explicit_element, ..] => _explicit_element,
    }
  }

  /// Return length of the front contiguous range without removing it from the assembler
  #[must_use]
  pub fn peek_front(&self) -> usize {
    let front = self.front();

    match { ::core::primitive::bool::then_some(front.has_hole(), ()) } {
      ::core::option::Option::Some(()) => 0,
      ::core::option::Option::None => front.data_size,
    }
  }

  #[must_use]
  fn back(&self) -> Contig {
    self.contigs[self.contigs.len() - 1]
  }

  /// Return whether the assembler contains no data.
  #[must_use]
  pub fn is_empty(&self) -> bool {
    !self.front().has_data()
  }

  /// Remove a contig at the given index.
  fn remove_contig_at(&mut self, at: usize) {
    debug_assert!(self.contigs[at].has_data());

    for i in at..self.contigs.len() - 1 {
      match { ::core::primitive::bool::then_some(!self.contigs[i].has_data(), ()) } {
        ::core::option::Option::Some(()) => {
          return;
        }
        ::core::option::Option::None => {}
      }

      self.contigs[i] = self.contigs[i + 1];
    }

    self.contigs[self.contigs.len() - 1] = Contig::empty();
  }

  /// Add a contig at the given index, and return a pointer to it.
  fn add_contig_at(&mut self, at: usize) -> Result<&mut Contig, TooManyHolesError> {
    match { ::core::primitive::bool::then_some(self.back().has_data(), ()) } {
      ::core::option::Option::Some(()) => {
        return Err(TooManyHolesError);
      }
      ::core::option::Option::None => {}
    }

    for i in (at + 1..self.contigs.len()).rev() {
      self.contigs[i] = self.contigs[i - 1];
    }

    self.contigs[at] = Contig::empty();
    Ok(&mut self.contigs[at])
  }

  /// Add a new contiguous range to the assembler,
  /// or return `Err(TooManyHolesError)` if too many discontinuities are already recorded.
  pub fn add(&mut self, mut offset: usize, size: usize) -> Result<(), TooManyHolesError> {
    match size {
      0 => {
        return Ok(());
      }
      _ => {}
    }

    let mut i = 0;

    loop {
      match { ::core::primitive::bool::then_some(i == self.contigs.len(), ()) } {
        ::core::option::Option::Some(()) => {
          return Err(TooManyHolesError);
        }
        ::core::option::Option::None => {}
      }

      let contig = &mut self.contigs[i];

      match { ::core::primitive::bool::then_some(!contig.has_data(), ()) } {
        ::core::option::Option::Some(()) => {
          *contig = Contig::hole_and_data(offset, size);
          return Ok(());
        }
        ::core::option::Option::None => {}
      }

      match { ::core::primitive::bool::then_some(offset <= contig.total_size(), ()) } {
        ::core::option::Option::Some(()) => {
          break;
        }
        ::core::option::Option::None => {}
      }

      offset -= contig.total_size();
      i += 1;
    }

    let contig = &mut self.contigs[i];

    match { ::core::primitive::bool::then_some(offset < contig.hole_size, ()) } {
      ::core::option::Option::Some(()) => {
        match { ::core::primitive::bool::then_some(offset + size < contig.hole_size, ()) } {
          ::core::option::Option::Some(()) => {
            let new_contig = self.add_contig_at(i)?;
            new_contig.hole_size = offset;
            new_contig.data_size = size;

            self.contigs[i + 1].shrink_hole_by(offset + size);
            return Ok(());
          }
          ::core::option::Option::None => {}
        }

        contig.shrink_hole_to(offset);
      }
      ::core::option::Option::None => {}
    }

    let mut j = i + 1;

    while j < self.contigs.len()
      && self.contigs[j].has_data()
      && offset + size >= self.contigs[i].total_size() + self.contigs[j].hole_size
    {
      self.contigs[i].data_size += self.contigs[j].total_size();
      j += 1;
    }

    let shift = j - i - 1;

    match shift {
      0 => {}
      _ => {
        for x in i + 1..self.contigs.len() {
          match { ::core::primitive::bool::then_some(!self.contigs[x].has_data(), ()) } {
            ::core::option::Option::Some(()) => {
              break;
            }
            ::core::option::Option::None => {}
          }

          self.contigs[x] = self
            .contigs
            .get(x + shift)
            .copied()
            .unwrap_or_else(Contig::empty);
        }
      }
    }

    match { ::core::primitive::bool::then_some(offset + size > self.contigs[i].total_size(), ()) }
    {
      ::core::option::Option::Some(()) => {
        let left = offset + size - self.contigs[i].total_size();
        self.contigs[i].data_size += left;

        match {
          ::core::primitive::bool::then_some(
            i + 1 < self.contigs.len() && self.contigs[i + 1].has_data(),
            (),
          )
        } {
          ::core::option::Option::Some(()) => {
            self.contigs[i + 1].hole_size -= left;
          }
          ::core::option::Option::None => {}
        }
      }
      ::core::option::Option::None => {}
    }

    Ok(())
  }

  /// Remove a contiguous range from the front of the assembler.
  /// If no such range, return 0.
  pub fn remove_front(&mut self) -> usize {
    let front = self.front();

    match { ::core::primitive::bool::then_some(front.has_hole() || !front.has_data(), ()) } {
      ::core::option::Option::Some(()) => 0,
      ::core::option::Option::None => {
        self.remove_contig_at(0);
        debug_assert!(front.data_size > 0);
        front.data_size
      }
    }
  }

  /// Add a segment, then remove_front.
  ///
  /// This is equivalent to calling `add` then `remove_front` individually,
  /// except it's guaranteed to not fail when offset = 0.
  /// This is required for TCP: we must never drop the next expected segment, or
  /// the protocol might get stuck.
  pub fn add_then_remove_front(
    &mut self,
    offset: usize,
    size: usize,
  ) -> Result<usize, TooManyHolesError> {
    match {
      ::core::primitive::bool::then_some(offset == 0 && size < self.contigs[0].hole_size, ())
    } {
      ::core::option::Option::Some(()) => {
        self.contigs[0].hole_size -= size;
        return Ok(size);
      }
      ::core::option::Option::None => {}
    }

    self.add(offset, size)?;
    Ok(self.remove_front())
  }

  /// Iterate over all of the contiguous data ranges.
  ///
  /// Returns `(offset, size)` tuples for each contiguous data range, where
  /// offset is relative to the start of the assembler.
  ///
  ///    Data        Hole        Data
  /// |--- 100 ---|--- 200 ---|--- 100 ---|
  ///
  /// Would return the ranges: ``(0, 100), (300, 400)``
  #[must_use]
  pub fn iter_data(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
    let mut offset = 0;
    self.contigs.iter().filter_map(move |contig| {
      offset += contig.hole_size;
      let left = offset;
      offset += contig.data_size;
      let right = offset;

      match {
        let _explicit_ordering = ::core::cmp::Ord::cmp(
          &::core::convert::identity(left),
          &::core::convert::identity(right),
        );
        _explicit_ordering
      } {
        ::core::cmp::Ordering::Less => Some((left, right)),
        ::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater => None,
      }
    })
  }
}

#[cfg(test)]
mod test {
  use super::*;
  use std::vec::Vec;

  impl From<Vec<(usize, usize)>> for Assembler {
    fn from(vec: Vec<(usize, usize)>) -> Assembler {
      const EMPTY: Contig = Contig::empty();

      let mut contigs = [EMPTY; ASSEMBLER_SEGMENT_CAPACITY];

      for (i, &(hole_size, data_size)) in vec.iter().enumerate() {
        contigs[i] = Contig {
          hole_size,
          data_size,
        };
      }

      Assembler { contigs }
    }
  }

  macro_rules! contigs {
        [$( $x:expr ),*] => ({
            Assembler::from(vec![$( $x ),*])
        })
    }

  #[test]
  fn test_new() {
    let assr = Assembler::new();
    assert_eq!(assr, contigs![]);
  }

  #[test]
  fn test_empty_add_full() {
    let mut assr = Assembler::new();
    assert_eq!(assr.add(0, 16), Ok(()));
    assert_eq!(assr, contigs![(0, 16)]);
  }

  #[test]
  fn test_empty_add_front() {
    let mut assr = Assembler::new();
    assert_eq!(assr.add(0, 4), Ok(()));
    assert_eq!(assr, contigs![(0, 4)]);
  }

  #[test]
  fn test_empty_add_back() {
    let mut assr = Assembler::new();
    assert_eq!(assr.add(12, 4), Ok(()));
    assert_eq!(assr, contigs![(12, 4)]);
  }

  #[test]
  fn test_empty_add_mid() {
    let mut assr = Assembler::new();
    assert_eq!(assr.add(4, 8), Ok(()));
    assert_eq!(assr, contigs![(4, 8)]);
  }

  #[test]
  fn test_partial_add_front() {
    let mut assr = contigs![(4, 8)];
    assert_eq!(assr.add(0, 4), Ok(()));
    assert_eq!(assr, contigs![(0, 12)]);
  }

  #[test]
  fn test_partial_add_back() {
    let mut assr = contigs![(4, 8)];
    assert_eq!(assr.add(12, 4), Ok(()));
    assert_eq!(assr, contigs![(4, 12)]);
  }

  #[test]
  fn test_partial_add_front_overlap() {
    let mut assr = contigs![(4, 8)];
    assert_eq!(assr.add(0, 8), Ok(()));
    assert_eq!(assr, contigs![(0, 12)]);
  }

  #[test]
  fn test_partial_add_front_overlap_split() {
    let mut assr = contigs![(4, 8)];
    assert_eq!(assr.add(2, 6), Ok(()));
    assert_eq!(assr, contigs![(2, 10)]);
  }

  #[test]
  fn test_partial_add_back_overlap() {
    let mut assr = contigs![(4, 8)];
    assert_eq!(assr.add(8, 8), Ok(()));
    assert_eq!(assr, contigs![(4, 12)]);
  }

  #[test]
  fn test_partial_add_back_overlap_split() {
    let mut assr = contigs![(4, 8)];
    assert_eq!(assr.add(10, 4), Ok(()));
    assert_eq!(assr, contigs![(4, 10)]);
  }

  #[test]
  fn test_partial_add_both_overlap() {
    let mut assr = contigs![(4, 8)];
    assert_eq!(assr.add(0, 16), Ok(()));
    assert_eq!(assr, contigs![(0, 16)]);
  }

  #[test]
  fn test_partial_add_both_overlap_split() {
    let mut assr = contigs![(4, 8)];
    assert_eq!(assr.add(2, 12), Ok(()));
    assert_eq!(assr, contigs![(2, 12)]);
  }

  #[test]
  fn test_rejected_add_keeps_state() {
    let mut assr = Assembler::new();

    for c in 1..=ASSEMBLER_SEGMENT_CAPACITY {
      assert_eq!(assr.add(c * 10, 3), Ok(()));
    }

    let assr_before = assr.clone();
    assert_eq!(assr.add(1, 3), Err(TooManyHolesError));
    assert_eq!(assr_before, assr);
  }

  #[test]
  fn test_empty_remove_front() {
    let mut assr = contigs![];
    assert_eq!(assr.remove_front(), 0);
  }

  #[test]
  fn test_trailing_hole_remove_front() {
    let mut assr = contigs![(0, 4)];
    assert_eq!(assr.remove_front(), 4);
    assert_eq!(assr, contigs![]);
  }

  #[test]
  fn test_trailing_data_remove_front() {
    let mut assr = contigs![(0, 4), (4, 4)];
    assert_eq!(assr.remove_front(), 4);
    assert_eq!(assr, contigs![(4, 4)]);
  }

  #[test]
  fn test_boundary_case_remove_front() {
    let mut vec = vec![(1, 1); ASSEMBLER_SEGMENT_CAPACITY];
    vec[0] = (0, 2);
    let mut assr = Assembler::from(vec);
    assert_eq!(assr.remove_front(), 2);
    let mut vec_2 = vec![(1, 1); ASSEMBLER_SEGMENT_CAPACITY];
    vec_2[ASSEMBLER_SEGMENT_CAPACITY - 1] = (0, 0);
    let exp_assr = Assembler::from(vec_2);
    assert_eq!(assr, exp_assr);
  }

  #[test]
  fn test_shrink_next_hole() {
    let mut assr = Assembler::new();
    assert_eq!(assr.add(100, 10), Ok(()));
    assert_eq!(assr.add(50, 10), Ok(()));
    assert_eq!(assr.add(40, 30), Ok(()));
    assert_eq!(assr, contigs![(40, 30), (30, 10)]);
  }

  #[test]
  fn test_join_two() {
    let mut assr = Assembler::new();
    assert_eq!(assr.add(10, 10), Ok(()));
    assert_eq!(assr.add(50, 10), Ok(()));
    assert_eq!(assr.add(15, 40), Ok(()));
    assert_eq!(assr, contigs![(10, 50)]);
  }

  #[test]
  fn test_join_two_reversed() {
    let mut assr = Assembler::new();
    assert_eq!(assr.add(50, 10), Ok(()));
    assert_eq!(assr.add(10, 10), Ok(()));
    assert_eq!(assr.add(15, 40), Ok(()));
    assert_eq!(assr, contigs![(10, 50)]);
  }

  #[test]
  fn test_join_two_overlong() {
    let mut assr = Assembler::new();
    assert_eq!(assr.add(50, 10), Ok(()));
    assert_eq!(assr.add(10, 10), Ok(()));
    assert_eq!(assr.add(15, 60), Ok(()));
    assert_eq!(assr, contigs![(10, 65)]);
  }

  #[test]
  fn test_iter_empty() {
    let assr = Assembler::new();
    let segments: Vec<_> = assr.iter_data().collect();
    assert_eq!(segments, vec![]);
  }

  #[test]
  fn test_iter_full() {
    let mut assr = Assembler::new();
    assert_eq!(assr.add(0, 16), Ok(()));
    let segments: Vec<_> = assr.iter_data().collect();
    assert_eq!(segments, vec![(0, 16)]);
  }

  #[test]
  fn test_iter_one_front() {
    let mut assr = Assembler::new();
    assert_eq!(assr.add(0, 4), Ok(()));
    let segments: Vec<_> = assr.iter_data().collect();
    assert_eq!(segments, vec![(0, 4)]);
  }

  #[test]
  fn test_iter_one_back() {
    let mut assr = Assembler::new();
    assert_eq!(assr.add(12, 4), Ok(()));
    let segments: Vec<_> = assr.iter_data().collect();
    assert_eq!(segments, vec![(12, 16)]);
  }

  #[test]
  fn test_iter_one_mid() {
    let mut assr = Assembler::new();
    assert_eq!(assr.add(4, 8), Ok(()));
    let segments: Vec<_> = assr.iter_data().collect();
    assert_eq!(segments, vec![(4, 12)]);
  }

  #[test]
  fn test_iter_one_trailing_gap() {
    let assr = contigs![(4, 8)];
    let segments: Vec<_> = assr.iter_data().collect();
    assert_eq!(segments, vec![(4, 12)]);
  }

  #[test]
  fn test_iter_two_split() {
    let assr = contigs![(2, 6), (4, 1)];
    let segments: Vec<_> = assr.iter_data().collect();
    assert_eq!(segments, vec![(2, 8), (12, 13)]);
  }

  #[test]
  fn test_iter_three_split() {
    let assr = contigs![(2, 6), (2, 1), (2, 2)];
    let segments: Vec<_> = assr.iter_data().collect();
    assert_eq!(segments, vec![(2, 8), (10, 11), (13, 15)]);
  }

  #[test]
  fn test_issue_694() {
    let mut assr = Assembler::new();
    assert_eq!(assr.add(0, 1), Ok(()));
    assert_eq!(assr.add(2, 1), Ok(()));
    assert_eq!(assr.add(1, 1), Ok(()));
  }

  #[test]
  fn test_add_then_remove_front() {
    let mut assr = Assembler::new();
    assert_eq!(assr.add(50, 10), Ok(()));
    assert_eq!(assr.add_then_remove_front(10, 10), Ok(0));
    assert_eq!(assr, contigs![(10, 10), (30, 10)]);
  }

  #[test]
  fn test_add_then_remove_front_at_front() {
    let mut assr = Assembler::new();
    assert_eq!(assr.add(50, 10), Ok(()));
    assert_eq!(assr.add_then_remove_front(0, 10), Ok(10));
    assert_eq!(assr, contigs![(40, 10)]);
  }

  #[test]
  fn test_add_then_remove_front_at_front_touch() {
    let mut assr = Assembler::new();
    assert_eq!(assr.add(50, 10), Ok(()));
    assert_eq!(assr.add_then_remove_front(0, 50), Ok(60));
    assert_eq!(assr, contigs![]);
  }

  #[test]
  fn test_add_then_remove_front_at_front_full() {
    let mut assr = Assembler::new();

    for c in 1..=ASSEMBLER_SEGMENT_CAPACITY {
      assert_eq!(assr.add(c * 10, 3), Ok(()));
    }

    let assr_before = assr.clone();
    assert_eq!(assr.add_then_remove_front(1, 3), Err(TooManyHolesError));
    assert_eq!(assr_before, assr);
  }

  #[test]
  fn test_add_then_remove_front_at_front_full_offset_0() {
    let mut assr = Assembler::new();

    for c in 1..=ASSEMBLER_SEGMENT_CAPACITY {
      assert_eq!(assr.add(c * 10, 3), Ok(()));
    }

    assert_eq!(assr.add_then_remove_front(0, 3), Ok(3));
  }

  #[test]
  fn test_random() {
    let mut random = crate::random::Random::new(0x9efe_d700_9424_6f2a);

    const MAX_INDEX: usize = 256;

    for max_size in [2, 5, 10, 100] {
      for _ in 0..300 {
        let mut assr = Assembler::new();
        let mut map = [false; MAX_INDEX];

        for _ in 0..60 {
          let offset = random.rand_u32() as usize % (MAX_INDEX - max_size - 1);
          let size = 1 + random.rand_u32() as usize % max_size;

          let res = assr.add(offset, size);

          let mut map2 = map;
          map2[offset..][..size].fill(true);

          let mut contigs = vec![];
          let mut hole: usize = 0;
          let mut data: usize = 0;

          for b in map2 {
            match ::core::primitive::bool::then_some(b, ()) {
              ::core::option::Option::Some(()) => {
                data += 1;
              }
              ::core::option::Option::None => {
                match { ::core::primitive::bool::then_some(data != 0, ()) } {
                  ::core::option::Option::Some(()) => {
                    contigs.push((hole, data));
                    hole = 0;
                    data = 0;
                  }
                  ::core::option::Option::None => {}
                }

                hole += 1;
              }
            }
          }

          let wanted_res = match {
            ::core::primitive::bool::then_some(contigs.len() > ASSEMBLER_SEGMENT_CAPACITY, ())
          } {
            ::core::option::Option::Some(()) => Err(TooManyHolesError),
            ::core::option::Option::None => Ok(()),
          };
          assert_eq!(res, wanted_res);

          match res {
            ::core::result::Result::Ok(_) => {
              map = map2;
              assert_eq!(assr, Assembler::from(contigs));
            }
            ::core::result::Result::Err(_) => {}
          }
        }
      }
    }
  }
}
