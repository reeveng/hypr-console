//! Depth-first adaptive quadrature. A right half waits while its left half is
//! measured. Combining both estimates at their parent preserves the rounding
//! order of pairwise summation. A binary tree with 22 subdivisions along each
//! branch visits at most 2^23 - 1 nodes and holds at most 22 pending frames.
use console_core_fixed_capacity_vectors::FixedVec;
use console_core_never::Never;

#[derive(Clone, Copy)]
pub struct Accuracy<T>(pub T);

pub enum Estimate<T> {
  Accept(T),
  Refine(T),
}

#[derive(Clone, Copy)]
struct Interval<C> {
  curve: C,
  tolerance: Accuracy<f64>,
  remaining: u8,
}

#[derive(Clone, Copy)]
enum Pending<C, T> {
  Right(Interval<C>),
  Combine(T),
}

type Stack<C> = FixedVec<Pending<C, f64>, 22>;

fn resume<C: Copy>(pending: &mut Stack<C>, sum: &mut f64) -> Result<Option<Interval<C>>, Never> {
  for _ in 0..=22 {
    match pending.pop() {
      Some(Pending::Right(right)) => {
        pending.push(Pending::Combine(*sum));
        return Ok(Some(right));
      }
      Some(Pending::Combine(left)) => *sum += left,
      None => return Ok(None),
    }
  }

  Ok(None)
}

pub fn integrate<C: Copy>(
  root: C,
  tolerance: Accuracy<f64>,
  depth: u8,
  subdivide: impl Fn(C) -> (C, C),
  estimate: impl Fn(C, Accuracy<f64>) -> Result<Estimate<f64>, Never>,
) -> Result<f64, Never> {
  let mut pending = Stack::new();
  let mut current = Interval {
    curve: root,
    tolerance,
    remaining: depth.min(22),
  };
  let mut sum = 0.0;

  for _ in 0..8_388_607 {
    let Ok(result) = estimate(current.curve, current.tolerance);

    match (result, current.remaining) {
      (Estimate::Accept(value), _) | (Estimate::Refine(value), 0) => sum = value,
      (Estimate::Refine(_), remaining) => {
        let (left, right) = subdivide(current.curve);
        current.remaining = remaining.wrapping_sub(1);
        current.tolerance.0 *= 0.5;
        pending.push(Pending::Right(Interval {
          curve: right,
          ..current
        }));
        current.curve = left;
        continue;
      }
    }

    let Ok(next) = resume(&mut pending, &mut sum);
    current = match next {
      Some(interval) => interval,
      None => return Ok(sum),
    };
  }

  Ok(sum)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn nested_halves_preserve_the_sibling_tolerance() {
    let result = integrate(
      0_u8,
      Accuracy(1.0),
      3,
      |n| (n.wrapping_add(1), n),
      |n, Accuracy(t)| {
        Ok(match n {
          2 => Estimate::Accept(t),
          _ => Estimate::Refine(t),
        })
      },
    );
    assert_eq!(result, Ok(1.0));
  }
}
