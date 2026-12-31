//! A bounded set of device pixel rectangles for repaint and buffer repair.

use super::Bounds;
use console_core_arithmetic::{
  OutsideRange, WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract, checked_in,
};
use console_core_never::Never;

/// Half-open, nonempty pixel bounds. A third independent change expands
/// the repair to the enclosing rectangle, keeping storage and work bounded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelRegions {
  One(Bounds<u32>),
  Pair([Bounds<u32>; 2]),
}

impl PixelRegions {
  pub fn parts(&self) -> Result<&[Bounds<u32>], Never> {
    Ok(match self {
      Self::One(area) => core::slice::from_ref(area),
      Self::Pair(areas) => areas,
    })
  }

  /// Discard empty clips and combine adjacent changes without filling gaps.
  pub fn collect(changes: impl IntoIterator<Item = Bounds<u32>>) -> Result<Option<Self>, Never> {
    let mut result: Option<Self> = None;
    for area in changes {
      let Ok(size) = area.size();
      match (size.width, size.height) {
        (0, _) | (_, 0) => continue,
        (1.., 1..) => {}
      }

      result = Some(match result {
        None => Self::One(area),
        Some(previous) => {
          let Ok(combined) = previous.include(area);
          combined
        }
      });
    }
    Ok(result)
  }

  pub fn clipped(self, frame: Bounds<u32>) -> Result<Option<Self>, Never> {
    let Ok(parts) = self.parts();
    Self::collect(parts.iter().map(|region| {
      let Ok(clipped) = region.intersect(frame);
      clipped
    }))
  }

  pub fn union(mut self, other: Self) -> Result<Self, Never> {
    let Ok(parts) = other.parts();
    for &part in parts {
      let Ok(combined) = self.include(part);
      self = combined;
    }
    Ok(self)
  }

  pub fn include(self, area: Bounds<u32>) -> Result<Self, Never> {
    let [first, second] = match self {
      Self::One(previous) => return Self::pair(previous, area),
      Self::Pair(pair) => pair,
    };
    let Ok(left) = joined(first, area);
    let Ok(right) = joined(second, area);

    match (left, right) {
      (Some(combined), Some(_) | None) => Self::pair(combined, second),
      (None, Some(combined)) => Self::pair(first, combined),
      (None, None) => {
        let Ok(both) = first.union(second);
        let Ok(all) = both.union(area);
        Ok(Self::One(all))
      }
    }
  }

  fn pair(first: Bounds<u32>, second: Bounds<u32>) -> Result<Self, Never> {
    let Ok(combined) = joined(first, second);

    Ok(match combined {
      Some(area) => Self::One(area),
      None => Self::Pair([first, second]),
    })
  }
}

fn pixels(area: Bounds<u32>) -> Result<u64, Never> {
  let Ok(size) = area.size();
  Ok(u64::from(size.width).within_limits_multiply(u64::from(size.height)))
}

/// Merge exactly when the bounding rectangle contains no clean pixels.
fn joined(first: Bounds<u32>, second: Bounds<u32>) -> Result<Option<Bounds<u32>>, Never> {
  let Ok(bounds) = first.union(second);
  let Ok(intersection) = first.intersect(second);
  let Ok(left) = pixels(first);
  let Ok(right) = pixels(second);
  let Ok(overlap) = pixels(intersection);
  let Ok(total) = pixels(bounds);
  let covered = left
    .within_limits_subtract(overlap)
    .within_limits_add(right);

  Ok(match checked_in(total, ..=covered) {
    Ok(_) => Some(bounds),
    Err(OutsideRange(_)) => None,
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn overlapping_rectangles_keep_clean_corners_and_clip_independently() {
    let Ok(a) = Bounds::new(0, 0, 4, 4);
    let Ok(b) = Bounds::new(2, 2, 6, 6);
    let Ok(clean) = Bounds::new(4, 0, 6, 2);
    let Ok(regions) = PixelRegions::One(a).include(b);
    assert_eq!(regions, PixelRegions::Pair([a, b]));
    assert_eq!(regions.clipped(clean), Ok(None));
    let Ok(overlap) = Bounds::new(2, 2, 4, 4);
    assert_eq!(
      regions.clipped(overlap),
      Ok(Some(PixelRegions::One(overlap)))
    );
  }

  #[test]
  fn a_third_independent_rectangle_bounds_the_repair_even_at_the_coordinate_limit() {
    let Ok(first) = Bounds::new(0, 0, u32::MAX, 1);
    let Ok(second) = Bounds::new(0, 3, u32::MAX, 4);
    let Ok(third) = Bounds::new(0, 6, u32::MAX, u32::MAX);
    let Ok(full) = Bounds::new(0, 0, u32::MAX, u32::MAX);
    let Ok(pair) = PixelRegions::One(first).include(second);
    assert_eq!(pair, PixelRegions::Pair([first, second]));
    assert_eq!(pair.include(third), Ok(PixelRegions::One(full)));
    assert_eq!(pair.include(full), Ok(PixelRegions::One(full)));
  }
}
