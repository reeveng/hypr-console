//! Direction scoring for the AV1 constrained directional enhancement filter.

use console_core_geometry::Point;
use console_core_never::Never;
use console_core_number_conversion::index;

#[derive(Debug, Clone, Copy)]
pub struct DirectionBounds;

const DIAGONAL: [u32; 15] = [
  840, 420, 280, 210, 168, 140, 120, 105, 120, 140, 168, 210, 280, 420, 840,
];
const OFFSET: [u32; 11] = [420, 210, 140, 105, 105, 105, 105, 105, 140, 210, 420];
const AXIS: [u32; 8] = [105; 8];

#[doc = "Line sums for one centered 8×8 block. Diagonals are directions 0 and 4. Offsets are directions 1, 3, 5 and 7."]
#[derive(Default)]
pub struct DirectionSums {
  pub diagonals: [[i16; 16]; 2],
  pub offsets: [[i16; 16]; 4],
  pub horizontal: [i16; 8],
}

impl DirectionSums {
  #[inline]
  pub fn finish(self, vertical: [i16; 8], variance: &mut u32) -> Result<i32, DirectionBounds> {
    let Self {
      diagonals,
      offsets,
      horizontal,
    } = self;
    score(diagonals, offsets, [horizontal, vertical], variance)
  }
}

#[inline]
fn direction_bins(position: Point<u8>) -> Result<[u8; 8], Never> {
  let Point { x, y } = position;
  let half_x = x.wrapping_shr(1);
  let half_y = y.wrapping_shr(1);

  Ok([
    y.wrapping_add(x),
    y.wrapping_add(half_x),
    y,
    3_u8.wrapping_add(y).wrapping_sub(half_x),
    7_u8.wrapping_add(y).wrapping_sub(x),
    3_u8.wrapping_sub(half_y).wrapping_add(x),
    x,
    half_y.wrapping_add(x),
  ])
}

#[inline]
pub fn add_sample(
  sums: &mut [[i32; 15]; 8],
  position: Point<u8>,
  sample: i32,
) -> Result<(), DirectionBounds> {
  let Ok(bins) = direction_bins(position);

  for (lines, bin) in sums.iter_mut().zip(bins) {
    let Ok(bin_index) = index(bin);
    let line = lines.get_mut(bin_index).ok_or(DirectionBounds)?;
    *line = line.wrapping_add(sample);
  }

  Ok(())
}

#[inline]
pub fn finish_direction(
  sums: [[i32; 15]; 8],
  variance: &mut u32,
) -> Result<i32, DirectionBounds> {
  let [
    diagonal_0,
    offset_0,
    horizontal,
    offset_1,
    diagonal_1,
    offset_2,
    vertical,
    offset_3,
  ] = sums;
  score(
    [diagonal_0, diagonal_1],
    [offset_0, offset_1, offset_2, offset_3],
    [horizontal, vertical],
    variance,
  )
}

#[inline]
fn line_cost<const N: usize, Line: Into<i32>>(
  lines: impl IntoIterator<Item = Line>,
  weights: [u32; N],
) -> Result<u32, Never> {
  Ok(
    lines
      .into_iter()
      .zip(weights)
      .fold(0_u32, |sum, (line, weight)| {
        let signed_line = Into::<i32>::into(line);
        let square = signed_line.wrapping_mul(signed_line).cast_unsigned();
        sum.wrapping_add(square.wrapping_mul(weight))
      }),
  )
}

#[inline]
fn score<Line: Into<i32>, const N: usize, const A: usize>(
  [diagonal_0, diagonal_1]: [[Line; N]; 2],
  [offset_0, offset_1, offset_2, offset_3]: [[Line; N]; 4],
  [horizontal, vertical]: [[Line; A]; 2],
  variance: &mut u32,
) -> Result<i32, DirectionBounds> {
  let Ok(cost_0) = line_cost(diagonal_0, DIAGONAL);
  let Ok(cost_1) = line_cost(offset_0, OFFSET);
  let Ok(cost_2) = line_cost(horizontal, AXIS);
  let Ok(cost_3) = line_cost(offset_1, OFFSET);
  let Ok(cost_4) = line_cost(diagonal_1, DIAGONAL);
  let Ok(cost_5) = line_cost(offset_2, OFFSET);
  let Ok(cost_6) = line_cost(vertical, AXIS);
  let Ok(cost_7) = line_cost(offset_3, OFFSET);
  let costs = [
    cost_0, cost_1, cost_2, cost_3, cost_4, cost_5, cost_6, cost_7,
  ];

  let [first, ..] = costs;
  let mut best = (0, first);

  for (direction, cost) in (0..8_u8).zip(costs) {
    match ::core::cmp::PartialOrd::partial_cmp(&(cost), &(best.1)) {
      Some(::core::cmp::Ordering::Greater) => best = (direction, cost),
      Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) | None => {}
    }
  }

  let Ok(opposite) = index(best.0 ^ 4);
  let &opposite_cost = costs.get(opposite).ok_or(DirectionBounds)?;
  *variance = best.1.wrapping_sub(opposite_cost).wrapping_shr(10);

  Ok(i32::from(best.0))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn packed_and_scalar_lines_agree_for_every_direction() -> Result<(), DirectionBounds> {
    let mut variance = prepare_variance()?;
    let direction = DirectionSums::default().finish([0; 8], &mut variance)?;
    assert_eq!(direction, 0);
    assert_eq!(variance, 0);
    Ok(())
  }

  #[cfg(test)]
  fn prepare_variance() -> Result<u32, DirectionBounds> {
    for direction in 0..8_u8 {
      let mut sums = [[0; 15]; 8];
      let mut packed = DirectionSums::default();
      let mut vertical = [0; 8];
      let [diagonal_0, diagonal_1] = &mut packed.diagonals;
      let [offset_0, offset_1, offset_2, offset_3] = &mut packed.offsets;
      let lines: [&mut [i16]; 8] = [
        diagonal_0,
        offset_0,
        &mut packed.horizontal,
        offset_1,
        diagonal_1,
        offset_2,
        &mut vertical,
        offset_3,
      ];
      let Ok(position) = index(direction);
      let selected = sums
        .get_mut(position)
        .and_then(|line| line.first_mut())
        .ok_or(DirectionBounds)?;
      *selected = -16;
      let packed_selected = lines
        .into_iter()
        .nth(position)
        .and_then(<[_]>::first_mut)
        .ok_or(DirectionBounds)?;
      *packed_selected = -16;

      let mut variance = 0;
      let mut packed_variance = 0;
      let scalar_direction = finish_direction(sums, &mut variance)?;
      let packed_direction = packed.finish(vertical, &mut packed_variance)?;
      assert_eq!(scalar_direction, i32::from(direction));
      assert_eq!(packed_direction, scalar_direction);
      assert_eq!(variance, packed_variance);
    }

    let variance = u32::MAX;
    Ok(variance)
  }
}
