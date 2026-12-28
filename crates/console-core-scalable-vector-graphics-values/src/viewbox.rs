use crate::Stream;

#[derive(Clone, Copy, Debug)]
pub enum ViewBoxError {
  InvalidNumber,

  InvalidSize,
}

impl core::fmt::Display for ViewBoxError {
  fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    match *self {
      Self::InvalidNumber => {
        write!(f, "viewBox contains an invalid number")
      }
      Self::InvalidSize => {
        write!(f, "viewBox has a negative or zero size")
      }
    }
  }
}

impl core::error::Error for ViewBoxError {
  fn description(&self) -> &str {
    "a viewBox parsing error"
  }
}

#[derive(Clone, Copy, PartialEq, Debug)]
#[cfg_attr(
  dylint_lib = "explicit065_checked_constructors",
  expect(
    explicit065_checked_constructors,
    reason = "the public rectangle representation is shared with SVG callers, while FromStr enforces the document viewBox size rule"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "the public x, y, width and height are expressed in SVG user-space units"
  )
)]
pub struct ViewBox {
  pub x: f64,
  pub y: f64,
  pub w: f64,
  pub h: f64,
}

impl ViewBox {
  #[cfg_attr(
    dylint_lib = "explicit067_no_unit_less_quantity",
    expect(
      explicit067_no_unit_less_quantity,
      reason = "the public x, y, width and height are expressed in SVG user-space units"
    )
  )]
  #[cfg_attr(
    dylint_lib = "explicit024_no_swappable_params",
    expect(
      explicit024_no_swappable_params,
      reason = "the established public constructor follows the argument order of the SVG grammar"
    )
  )]
  pub fn new(
    x: f64,
    y: f64,
    w: f64,
    h: f64,
  ) -> core::result::Result<Self, console_core_never::Never> {
    Ok(Self { x, y, w, h })
  }
}

impl core::str::FromStr for ViewBox {
  type Err = ViewBoxError;

  fn from_str(text: &str) -> Result<Self, ViewBoxError> {
    let mut stream = Stream::from(text);
    let region = stream
      .parse_region()
      .map_err(|_syntax| ViewBoxError::InvalidNumber)?;
    region.positive_size()
  }
}

impl Stream<'_> {
  pub(crate) fn parse_region(&mut self) -> Result<ViewBox, crate::Error> {
    let [x, y, w, h] = self.parse_numbers()?;
    Ok(ViewBox { x, y, w, h })
  }
}

impl ViewBox {
  pub(crate) fn positive_size(self) -> Result<Self, ViewBoxError> {
    [self.w, self.h]
      .into_iter()
      .all(|value| value > 0.0)
      .then_some(self)
      .ok_or(ViewBoxError::InvalidSize)
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use alloc::string::ToString;
  use core::str::FromStr;

  parse_case!(
    parse_1,
    ViewBox::from_str("-20 30 100 500").map_err(|fault| fault.to_string()),
    Ok(ViewBox {
      x: -20.0,
      y: 30.0,
      w: 100.0,
      h: 500.0
    })
  );

  parse_case!(
    parse_err_1,
    ViewBox::from_str("qwe").map_err(|fault| fault.to_string()),
    Err("viewBox contains an invalid number".to_string())
  );
  parse_case!(
    parse_err_2,
    ViewBox::from_str("10 20 30 0").map_err(|fault| fault.to_string()),
    Err("viewBox has a negative or zero size".to_string())
  );
  parse_case!(
    parse_err_3,
    ViewBox::from_str("10 20 0 40").map_err(|fault| fault.to_string()),
    Err("viewBox has a negative or zero size".to_string())
  );
  parse_case!(
    parse_err_4,
    ViewBox::from_str("10 20 0 0").map_err(|fault| fault.to_string()),
    Err("viewBox has a negative or zero size".to_string())
  );
  parse_case!(
    parse_err_5,
    ViewBox::from_str("10 20 -30 0").map_err(|fault| fault.to_string()),
    Err("viewBox has a negative or zero size".to_string())
  );
  parse_case!(
    parse_err_6,
    ViewBox::from_str("10 20 30 -40").map_err(|fault| fault.to_string()),
    Err("viewBox has a negative or zero size".to_string())
  );
  parse_case!(
    parse_err_7,
    ViewBox::from_str("10 20 -30 -40").map_err(|fault| fault.to_string()),
    Err("viewBox has a negative or zero size".to_string())
  );
}
