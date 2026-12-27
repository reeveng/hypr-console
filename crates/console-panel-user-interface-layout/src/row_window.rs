//! The first row of a panel can include a taller stage. The viewport reports
//! only rows intersecting its visible bounds, including that stage.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use core::cmp::Ordering;
use core::ops::Range;

use console_core_never::Never;
use console_core_number_conversion::fitted;

pub struct RowViewport {
  pub count: u64,
  pub height: i32,
  pub scroll: i32,
  pub stage: i32,
  pub row: i32,
}

#[must_use]
pub fn visible_rows(viewport: RowViewport) -> Result<Range<u64>, Never> {
  match (viewport.height, viewport.row) {
    (..=0, _) | (_, ..=0) => return Ok(0..0),
    (1.., 1..) => {}
  }

  let start = i64::from(viewport.scroll);
  let end = start.within_limits_add(i64::from(viewport.height));
  let stage = i64::from(viewport.stage.max(0));
  let row = i64::from(viewport.row);
  let regular_start = start.within_limits_subtract(stage).div_euclid(row).max(1);
  let regular_end = end
    .within_limits_subtract(stage)
    .within_limits_subtract(1)
    .div_euclid(row)
    .within_limits_add(1)
    .max(1);
  let first = match (end, start.cmp(&stage.within_limits_add(row))) {
    (1.., Ordering::Less) => 0,
    _ => regular_start,
  };
  let Ok(first_row) = fitted::<_, u64>(first);
  let Ok(end_row) = fitted::<_, u64>(regular_end);
  let upper = end_row.min(viewport.count);

  Ok(first_row.min(upper)..upper)
}

#[cfg(kani)]
#[path = "../proofs/row_window.rs"]
mod proofs;
