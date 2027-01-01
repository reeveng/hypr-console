use console_core_geometry::Point;
use console_core_never::Never;

#[derive(Copy, Clone, PartialEq, Debug)]
pub enum SearchAxis {
  X,
  Y,
}

#[derive(Copy, Clone)]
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
