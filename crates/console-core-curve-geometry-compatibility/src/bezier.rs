//! Coordinate adapters for existing Kurbo drawing clients.
use crate::Point;
use console_core_curve_geometry::bezier::Parameter;
use console_core_never::Never;

mod diagram;
pub use diagram::*;

#[cfg(not(any(feature = "std", test)))]
#[allow(
  unused_imports,
  reason = "unified dependency features can supply std float methods even in a no_std build"
)]
use crate::common::FloatFuncs;

pub fn evaluate_bicubic_patch(points: [[Point; 4]; 4], parameter: Point) -> Result<Point, Never> {
  fn weights(Parameter(t): Parameter<f64>) -> Result<[f64; 4], Never> {
    Ok([
      (1.0 - t).powi(3),
      3.0 * t * (1.0 - t).powi(2),
      3.0 * t.powi(2) * (1.0 - t),
      t.powi(3),
    ])
  }

  let mut result = Point::ORIGIN;
  let Ok(across) = weights(Parameter(parameter.y));

  let Ok(along) = weights(Parameter(parameter.x));

  for (u, row) in along.into_iter().zip(points) {
    for (v, point) in across.into_iter().zip(row) {
      let basis = u * v;
      result.x += point.x * basis;
      result.y += point.y * basis;
    }
  }

  Ok(result)
}
