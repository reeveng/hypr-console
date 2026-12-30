//! Reproducible unit-square samples for the curve experiments and SVG round trips.
use console_core_never::Never;

#[derive(Default)]
pub struct Samples(u32);

impl Samples {
  pub fn points<
    const N: console_core_application_programming_interface_compatibility::NativeSize,
  >(
    &mut self,
  ) -> Result<[(f64, f64); N], Never> {
    let mut points = [(0.0, 0.0); N];

    for (x, y) in &mut points {
      let Ok(horizontal) = self.next_value();
      let Ok(vertical) = self.next_value();
      *x = horizontal;
      *y = vertical;
    }

    Ok(points)
  }

  pub fn next_value(&mut self) -> Result<f64, Never> {
    self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    Ok(f64::from(self.0) / 4_294_967_296.0)
  }
}
