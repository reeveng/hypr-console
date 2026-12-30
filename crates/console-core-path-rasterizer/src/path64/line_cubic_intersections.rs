use console_core_curve_geometry::bezier;
use console_core_never::Never;
use console_core_paths::ScalarProximity;

use super::{
  Scalar64,
  axis::AxisIntercept,
  cubic64::{Cubic64, unit_roots},
  quad64::Parameters,
};

pub fn intersect(cubic: &Cubic64, intercept: AxisIntercept) -> Result<Parameters, Never> {
  let Ok(axis) = cubic.axis_coordinates(intercept.axis);
  let Ok(coefficients) =
    bezier::cubic_intercept_coefficients(axis, bezier::Intercept(intercept.position));
  let Ok(roots) = unit_roots(coefficients);

  for &parameter in &roots {
    let Ok(point) = cubic.point_at(parameter);
    let Ok(position) = intercept.axis.coordinate(point);

    match position.approximately_equal(intercept.position) {
      ScalarProximity::WithinTolerance => {}
      ScalarProximity::OutsideTolerance => return cubic.search_roots(intercept),
    }
  }

  Ok(roots)
}
