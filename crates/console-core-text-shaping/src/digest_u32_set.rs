use crate::arguments::DigestRange;
use crate::explicit_answers::{PossibleMember, PossibleOverlap};
use crate::hb::set_digest::hb_set_digest_t;
use console_core_integer_sets::{Overlap, Presence};
use console_core_never::Never;

#[derive(Default)]
pub(crate) struct DigestU32Set(hb_set_digest_t);

impl DigestU32Set {
  pub(crate) fn insert(&mut self, value: u32) -> Result<(), Never> {
    self.0.add(value)
  }

  pub(crate) fn insert_range(
    &mut self,
    range: core::ops::RangeInclusive<u32>,
  ) -> Result<(), Never> {
    let (first, last) = range.into_inner();
    let Ok(_) = self.0.add_range(DigestRange { first, last });
    Ok(())
  }

  pub(crate) fn clear(&mut self) -> Result<(), Never> {
    let Ok(empty) = hb_set_digest_t::new();
    self.0 = empty;
    Ok(())
  }

  pub(crate) fn extend_unsorted(
    &mut self,
    iter: impl IntoIterator<Item = u32>,
  ) -> Result<(), Never> {
    self.0.add_array(iter)
  }

  pub(crate) fn contains(&self, value: u32) -> Result<Presence, Never> {
    let Ok(member) = self.0.may_have(value);
    Ok(match member {
      PossibleMember::Possible => Presence::Present,
      PossibleMember::Excluded => Presence::Absent,
    })
  }

  pub(crate) fn intersects_set(&self, other: &Self) -> Result<Overlap, Never> {
    let Ok(overlap) = self.0.may_intersect(&other.0);
    Ok(match overlap {
      PossibleOverlap::Possible => Overlap::Intersecting,
      PossibleOverlap::Disjoint => Overlap::Disjoint,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn clearing_removes_possible_membership_and_overlap() {
    let mut glyphs = DigestU32Set::default();
    let mut other = DigestU32Set::default();
    let Ok(()) = glyphs.insert_range(10..=12);
    let Ok(()) = glyphs.extend_unsorted([19, 16]);
    let Ok(()) = other.insert(11);

    for glyph in [10, 11, 12, 16, 19] {
      assert_eq!(glyphs.contains(glyph), Ok(Presence::Present));
    }

    assert_eq!(glyphs.intersects_set(&other), Ok(Overlap::Intersecting));
    let Ok(()) = glyphs.clear();
    assert_eq!(glyphs.contains(11), Ok(Presence::Absent));
    assert_eq!(glyphs.intersects_set(&other), Ok(Overlap::Disjoint));
  }
}
