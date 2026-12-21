//! Scale from the corner opposite the press. The original points remain the
//! source of every draft so a long gesture cannot accumulate rounding errors.

use crate::{Path, outline::rounded};
use console_core_geometry::Point;
use console_core_number_conversion::whole_u32;
use console_core_state_machine::Never;
use std::collections::BTreeMap;

#[derive(Clone, Copy)]
pub(crate) struct Resize {
  anchor: Point<f64>,
  start: Point<f64>,
  pub percent: u32,
}

impl Resize {
  pub(crate) fn begin(paths: &BTreeMap<u32, Path>, at: Point<i32>) -> Result<Self, Never> {
    let mut low = at;
    let mut high = at;

    for point in paths.values().flat_map(|path| &path.points) {
      low.x = low.x.min(point.x);
      low.y = low.y.min(point.y);
      high.x = high.x.max(point.x);
      high.y = high.y.max(point.y);
    }

    let mut corner = low;

    match at.x.abs_diff(low.x).cmp(&at.x.abs_diff(high.x)) {
      std::cmp::Ordering::Less => corner.x = high.x,
      std::cmp::Ordering::Greater | std::cmp::Ordering::Equal => {}
    }

    match at.y.abs_diff(low.y).cmp(&at.y.abs_diff(high.y)) {
      std::cmp::Ordering::Less => corner.y = high.y,
      std::cmp::Ordering::Greater | std::cmp::Ordering::Equal => {}
    }

    let Ok(anchor) = corner.map(f64::from);
    let Ok(start) = at.map(f64::from);
    Ok(Self {
      anchor,
      start,
      percent: 100,
    })
  }

  pub(crate) fn drag(&mut self, at: Point<i32>) -> Result<(), Never> {
    let x = self.start.x - self.anchor.x;
    let y = self.start.y - self.anchor.y;
    let dx = f64::from(at.x) - self.anchor.x;
    let dy = f64::from(at.y) - self.anchor.y;
    let length = (x * x + y * y).max(1.0);
    let Ok(percent) = whole_u32(
      (100.0 * (dx * x + dy * y) / length)
        .round()
        .clamp(1.0, 10000.0),
    );
    self.percent = percent;
    Ok(())
  }

  pub(crate) fn place(self, point: Point<f64>) -> Result<Point<f64>, Never> {
    let ratio = f64::from(self.percent) / 100.0;
    Ok(Point {
      x: self.anchor.x + (point.x - self.anchor.x) * ratio,
      y: self.anchor.y + (point.y - self.anchor.y) * ratio,
    })
  }

  pub(crate) fn preview(self, source: &Path) -> Result<Path, Never> {
    let mut path = source.clone();

    for point in &mut path.points {
      let Ok(previous) = point.map(f64::from);
      let Ok(next) = self.place(previous);
      let Ok(result) = rounded(next);
      *point = result;
    }

    let Ok(size) = whole_u32(f64::from(source.font_size) * f64::from(self.percent) / 100.0);
    path.font_size = size.clamp(1, 1024);
    Ok(path)
  }
}
