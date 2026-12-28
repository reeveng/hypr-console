use console_core_geometry::Point;
use console_core_never::Never;

#[derive(Copy, Clone, PartialEq, Debug)]
pub enum SearchAxis {
  X,
  Y,
}

#[derive(Copy, Clone)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "the clip location is in path coordinate units along axis"
  )
)]
pub struct AxisIntercept {
  pub axis: SearchAxis,
  pub position: f64,
}

impl SearchAxis {
  pub fn coordinate(self, point: Point<f64>) -> Result<f64, Never> {
    Ok(match self {
      Self::X => point.x,
      Self::Y => point.y,
    })
  }
}
