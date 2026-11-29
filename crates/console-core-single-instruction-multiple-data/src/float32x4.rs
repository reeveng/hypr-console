use console_core_never::Never;

#[doc = "Four floating-point lanes. The portable-lanes feature makes SIMD operators available to callers that select them at compile time."]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C, align(16))]
pub struct Float32x4<const PORTABLE: bool = false>([f32; 4]);

impl<const PORTABLE: bool> Float32x4<PORTABLE> {
  #[inline]
  #[cfg_attr(
    dylint_lib = "explicit067_no_unit_less_quantity",
    expect(
      explicit067_no_unit_less_quantity,
      reason = "broadcasting to floating-point lanes preserves the caller's unit"
    )
  )]
  pub fn splat(value: f32) -> Result<Self, Never> {
    Ok(Self([value; 4]))
  }

  #[inline]
  pub fn min(self, rhs: Self) -> Result<Self, Never> {
    self.combine(rhs, f32::min)
  }

  #[inline]
  pub fn max(self, rhs: Self) -> Result<Self, Never> {
    self.combine(rhs, f32::max)
  }

  #[inline]
  fn combine(self, rhs: Self, operation: impl Fn(f32, f32) -> f32) -> Result<Self, Never> {
    let [a, b, c, d] = self.0;
    let [e, f, g, h] = rhs.0;
    Ok(Self([
      operation(a, e),
      operation(b, f),
      operation(c, g),
      operation(d, h),
    ]))
  }
}

impl<const PORTABLE: bool> From<[f32; 4]> for Float32x4<PORTABLE> {
  #[inline]
  fn from(lanes: [f32; 4]) -> Self {
    Self(lanes)
  }
}

impl<const PORTABLE: bool> From<Float32x4<PORTABLE>> for [f32; 4] {
  #[inline]
  fn from(vector: Float32x4<PORTABLE>) -> Self {
    vector.0
  }
}

#[cfg_attr(
  dylint_lib = "explicit080_macro_budget",
  expect(
    explicit080_macro_budget,
    reason = "the four-lane arithmetic operators share the compile-time scalar and SIMD selection"
  )
)]
macro_rules! lane_operator {
  ($trait:ident, $operation:ident, $symbol:tt) => {
    impl<const PORTABLE: bool> core::ops::$trait for Float32x4<PORTABLE> {
      type Output = Self;

      #[inline]
      fn $operation(self, rhs: Self) -> Self {
        #[cfg(feature = "portable-lanes")]
        match PORTABLE.then_some(()) {
          Some(()) => {
            let left = core::simd::Simd::from_array(self.0);
            let right = core::simd::Simd::from_array(rhs.0);
            return Self((left $symbol right).to_array());
          }
          None => {}
        }

        let Ok(result) = self.combine(rhs, |left, right| left $symbol right);
        result
      }
    }
  };
}

lane_operator!(Add, add, +);
lane_operator!(Sub, sub, -);
lane_operator!(Mul, mul, *);

impl<const PORTABLE: bool> core::ops::AddAssign for Float32x4<PORTABLE> {
  #[inline]
  fn add_assign(&mut self, rhs: Self) {
    *self = *self + rhs;
  }
}

impl<const PORTABLE: bool> core::ops::MulAssign for Float32x4<PORTABLE> {
  #[inline]
  fn mul_assign(&mut self, rhs: Self) {
    *self = *self * rhs;
  }
}
