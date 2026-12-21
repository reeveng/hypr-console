use crate::explicit_answers::{PossibleMember, PossibleOverlap, RangeAddition};
use console_core_computer_concepts::Equality;
use console_core_font_reading::tables::layout::CoverageTable;
use console_core_never::Never;

type mask_t = u64;

const HB_SET_DIGEST_SHIFTS: [u32; 3] = [4, 0, 6];
const MASK_BITS: u32 = mask_t::BITS;
const MB1: u32 = MASK_BITS - 1;
const ONE: mask_t = 1;
const ALL: mask_t = mask_t::MAX;

#[derive(Clone, Debug)]
pub struct hb_set_digest_t {
  masks: [mask_t; HB_SET_DIGEST_SHIFTS.len()],
}

impl Default for hb_set_digest_t {
  fn default() -> Self {
    let Ok(explicit_value) = Self::new();
    explicit_value
  }
}

impl hb_set_digest_t {
  #[must_use]
  pub fn new() -> Result<Self, Never> {
    Ok(Self {
      masks: [0; HB_SET_DIGEST_SHIFTS.len()],
    })
  }

  #[must_use]
  pub fn from_coverage(coverage: &CoverageTable) -> Result<Self, Never> {
    let Ok(mut digest) = Self::new();
    let Ok(()) = digest.add_coverage(coverage);

    Ok(digest)
  }

  #[must_use]
  pub fn full() -> Result<Self, Never> {
    Ok(Self {
      masks: [ALL; HB_SET_DIGEST_SHIFTS.len()],
    })
  }

  pub fn union(&mut self, other: &Self) -> Result<(), Never> {
    for (mask, bits) in self.masks.iter_mut().zip(other.masks) {
      *mask |= bits;
    }

    Ok(())
  }

  pub fn add(&mut self, g: u32) -> Result<(), Never> {
    for (mask, shift) in self.masks.iter_mut().zip(HB_SET_DIGEST_SHIFTS) {
      let bit = u32::wrapping_shr(g, shift) & MB1;
      *mask |= u64::wrapping_shl(ONE, bit);
    }

    Ok(())
  }

  pub fn add_array(&mut self, array: impl IntoIterator<Item = u32>) -> Result<(), Never> {
    for g in array {
      let Ok(()) = self.add(g);
    }

    Ok(())
  }

  pub fn add_range(
    &mut self,
    crate::arguments::DigestRange { first: a, last: b }: crate::arguments::DigestRange,
  ) -> Result<RangeAddition, Never> {
    match crate::explicit_answers::Requirements::from(self.masks.iter().all(|&m| m == ALL)) {
      crate::explicit_answers::Requirements::Met => {
        return Ok(RangeAddition::from(false));
      }
      crate::explicit_answers::Requirements::Unmet => {}
    }

    let mut changed = false;

    for (mask, shift) in self.masks.iter_mut().zip(HB_SET_DIGEST_SHIFTS) {
      let first = a.wrapping_shr(shift);
      let last = b.wrapping_shr(shift);

      match crate::explicit_answers::Minimum::from(last.wrapping_sub(first) >= MB1) {
        crate::explicit_answers::Minimum::Reached => *mask = ALL,
        crate::explicit_answers::Minimum::NotReached => {
          let low = ONE.wrapping_shl(first & MB1);
          let high = ONE.wrapping_shl(last & MB1);
          *mask |= high
            .wrapping_add(high.wrapping_sub(low))
            .wrapping_sub(mask_t::from(high < low));
          changed = true;
        }
      }
    }

    Ok(RangeAddition::from(changed))
  }

  pub fn add_coverage(&mut self, coverage: &CoverageTable) -> Result<(), Never> {
    match coverage {
      CoverageTable::Format1(table) => {
        let Ok(glyph_array) = table.glyph_array();

        for glyph in glyph_array {
          let Ok(()) = self.add(<u32 as ::core::convert::From<
            ::console_core_font_reading::types::GlyphId16,
          >>::from({
            let Ok(value) = glyph.get();
            value
          }));
        }
      }
      CoverageTable::Format2(table) => {
        let Ok(range_records) = table.range_records();

        for range in range_records {
          let Ok(start) = range.start_glyph_id();
          let Ok(end) = range.end_glyph_id();
          let Ok(add_range) = self.add_range(crate::arguments::DigestRange {
            first: <u32 as ::core::convert::From<
              ::console_core_font_reading::types::GlyphId16,
            >>::from(start),
            last:
              <u32 as ::core::convert::From<::console_core_font_reading::types::GlyphId16>>::from(
                end,
              ),
          });
          matches!(add_range, RangeAddition::Added);
        }
      }
    };

    Ok(())
  }

  #[must_use]
  pub fn may_have(&self, g: u32) -> Result<PossibleMember, Never> {
    for (mask, shift) in self.masks.iter().zip(HB_SET_DIGEST_SHIFTS) {
      let bit = u32::wrapping_shr(g, shift) & MB1;

      match Equality::from(*mask & u64::wrapping_shl(ONE, bit) == 0) {
        Equality::Equal => {
          return Ok(PossibleMember::from(false));
        }
        Equality::Unequal => {}
      }
    }

    Ok(PossibleMember::from(true))
  }

  #[must_use]
  pub fn may_intersect(&self, other: &Self) -> Result<PossibleOverlap, Never> {
    for (mask, bits) in self.masks.iter().zip(other.masks) {
      match Equality::from(*mask & bits == 0) {
        Equality::Equal => {
          return Ok(PossibleOverlap::from(false));
        }
        Equality::Unequal => {}
      }
    }

    Ok(PossibleOverlap::from(true))
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn test_single() {
    let Ok(mut set) = hb_set_digest_t::new();
    let Ok(()) = set.add(2);
    let Ok(may_have) = set.may_have(2);
    assert!(matches!(may_have, PossibleMember::Possible));
  }

  #[test]
  fn test_multiple_1() {
    let Ok(mut set) = hb_set_digest_t::new();
    let Ok(()) = set.add(2);
    let Ok(()) = set.add(10);
    let Ok(()) = set.add(300);
    let Ok(()) = set.add(255);
    let Ok(may_have) = set.may_have(2);
    assert!(matches!(may_have, PossibleMember::Possible));
    let Ok(set_may_have) = set.may_have(10);
    assert!(matches!(set_may_have, PossibleMember::Possible));
    assert!(matches!(
      {
        let Ok(explicit_value) = set.may_have(255);
        explicit_value
      },
      PossibleMember::Possible
    ));
    assert!(matches!(
      {
        let Ok(explicit_value) = set.may_have(300);
        explicit_value
      },
      PossibleMember::Possible
    ));
  }

  #[test]
  fn test_multiple_2() {
    let Ok(mut set) = hb_set_digest_t::new();
    let Ok(()) = set.add(245);
    let Ok(()) = set.add(1060);
    let Ok(()) = set.add(300);
    let Ok(()) = set.add(599);
    let Ok(may_have) = set.may_have(245);
    assert!(matches!(may_have, PossibleMember::Possible));
    let Ok(set_may_have) = set.may_have(1060);
    assert!(matches!(set_may_have, PossibleMember::Possible));
    assert!(matches!(
      {
        let Ok(explicit_value) = set.may_have(300);
        explicit_value
      },
      PossibleMember::Possible
    ));
    assert!(matches!(
      {
        let Ok(explicit_value) = set.may_have(599);
        explicit_value
      },
      PossibleMember::Possible
    ));
  }

  #[test]
  fn test_range_1() {
    let Ok(mut set) = hb_set_digest_t::new();
    let Ok(add_range) = set.add_range(crate::arguments::DigestRange {
      first: 10,
      last: 12,
    });
    matches!(add_range, RangeAddition::Added);
    let Ok(may_have) = set.may_have(10);
    assert!(matches!(may_have, PossibleMember::Possible));
    let Ok(set_may_have) = set.may_have(11);
    assert!(matches!(set_may_have, PossibleMember::Possible));
    assert!(matches!(
      {
        let Ok(explicit_value) = set.may_have(12);
        explicit_value
      },
      PossibleMember::Possible
    ));
  }

  #[test]
  fn test_range_2() {
    let Ok(mut set) = hb_set_digest_t::new();
    let Ok(add_range) = set.add_range(crate::arguments::DigestRange {
      first: 20,
      last: 15,
    });
    matches!(add_range, RangeAddition::Added);
    let Ok(set_add_range) = set.add_range(crate::arguments::DigestRange {
      first: 15,
      last: 20,
    });
    matches!(set_add_range, RangeAddition::Added);

    for gid in 15..=20 {
      let Ok(may_have) = set.may_have(gid);
      assert!(matches!(may_have, PossibleMember::Possible));
    }
  }

  #[test]
  fn test_range_3() {
    let Ok(mut set) = hb_set_digest_t::new();

    for i in 170..=239 {
      let Ok(()) = set.add(i);
    }

    let Ok(may_have) = set.may_have(200);
    assert!(matches!(may_have, PossibleMember::Possible));
  }

  #[test]
  fn test_complex() {
    let Ok(mut set) = hb_set_digest_t::new();
    let Ok(add_range) = set.add_range(crate::arguments::DigestRange {
      first: 5670,
      last: 5675,
    });
    matches!(add_range, RangeAddition::Added);
    let Ok(()) = set.add(3);
    let Ok(()) = set.add(8769);
    let Ok(()) = set.add(10000);
    let Ok(set_add_range) = set.add_range(crate::arguments::DigestRange {
      first: 3456,
      last: 3460,
    });
    matches!(set_add_range, RangeAddition::Added);

    let Ok(may_have) = set.may_have(3);
    assert!(matches!(may_have, PossibleMember::Possible));
    let Ok(set_may_have) = set.may_have(5670);
    assert!(matches!(set_may_have, PossibleMember::Possible));
    assert!(matches!(
      {
        let Ok(explicit_value) = set.may_have(5675);
        explicit_value
      },
      PossibleMember::Possible
    ));
    assert!(matches!(
      {
        let Ok(explicit_value) = set.may_have(8769);
        explicit_value
      },
      PossibleMember::Possible
    ));
    assert!(matches!(
      {
        let Ok(explicit_value) = set.may_have(10000);
        explicit_value
      },
      PossibleMember::Possible
    ));
    assert!(matches!(
      {
        let Ok(explicit_value) = set.may_have(3456);
        explicit_value
      },
      PossibleMember::Possible
    ));
    assert!(matches!(
      {
        let Ok(explicit_value) = set.may_have(3460);
        explicit_value
      },
      PossibleMember::Possible
    ));
  }

  #[test]
  fn test_intersect() {
    let Ok(mut a) = hb_set_digest_t::new();
    let Ok(mut b) = hb_set_digest_t::new();

    let Ok(()) = a.add(123);
    let Ok(()) = b.add(456);
    let Ok(may_intersect) = a.may_intersect(&b);
    assert!(!matches!(may_intersect, PossibleOverlap::Possible));

    let Ok(()) = b.add(123);
    let Ok(a_may_intersect) = a.may_intersect(&b);
    assert!(matches!(a_may_intersect, PossibleOverlap::Possible));
  }
}
