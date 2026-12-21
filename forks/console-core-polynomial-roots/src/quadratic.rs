//! Copyright 2025 the Kurbo Authors
//! SPDX-License-Identifier: Apache-2.0 OR MIT

use console_core_fixed_capacity_vectors::FixedVec;

use crate::Quadratic;

#[cfg(feature = "libm")]
#[allow(unused_imports, reason = "unused if libm and std are both around")]
use crate::libm_polyfill::FloatFuncs as _;

impl Quadratic {
    #[doc(hidden)]
    #[must_use]
    pub fn eval_opt(&self, x: f64) -> f64 {
        let [c0, c1, c2] = self.coeffs;
        c0 + c1 * x + c2 * x * x
    }

    #[must_use]
    pub fn roots(&self) -> FixedVec<f64, 2> {
        let &[c, b, a] = self.coeffs();
        let disc = b * b - 4.0 * a * c;

        if disc.is_finite() {
            let mut ret = FixedVec::new();
            let mut push = |r: f64| {
                if r.is_finite() {
                    ret.push(r)
                }
            };

            if disc > 0.0 {
                let q = -0.5 * (b + disc.sqrt().copysign(b));
                let r0 = q / a;
                let r1 = c / q;
                push(r0.min(r1));
                push(r0.max(r1));
            } else if ::core::matches!(::core::primitive::f64::classify(disc), ::core::num::FpCategory::Zero) {
                let root = -0.5 * b / a;

                if root.is_finite() {
                    push(root);
                } else if ::core::matches!(::core::primitive::f64::classify(c), ::core::num::FpCategory::Zero) {








                    push(0.0);
                }
            } else {

            }

            ret
        } else {








            let scale = 2.0f64.powi(-515);


            if self.is_finite() {
                (*self * scale).roots()
            } else {
                FixedVec::new()
            }
        }
    }

    #[must_use]
    pub fn positive_discriminant_roots(&self) -> Option<(f64, f64)> {
        let &[c, b, a] = self.coeffs();
        let disc = b * b - 4.0 * a * c;

        if disc.is_finite() {
            if disc > 0.0 {
                let q = -0.5 * (b + disc.sqrt().copysign(b));
                let r0 = q / a;
                let r1 = c / q;
                Some((r0.min(r1), r0.max(r1)))
            } else {
                None
            }
        } else {
            self.positive_discriminant_roots_scaled()
        }
    }

    #[cold]
    #[must_use]
    fn positive_discriminant_roots_scaled(&self) -> Option<(f64, f64)> {
        if self.is_finite() {
            let scale = 2.0f64.powi(-515);
            (*self * scale).positive_discriminant_roots()
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn root_evaluation() {
        arbtest::arbtest(|u| {
            let q = crate::arbitrary::quadratic(u)?;


            let magnitude = q.max_abs_coefficient().max(1.0);

            for r in q.roots() {
                let y = q.eval(r);


                let r_magnitude = r.abs().max(1.0);
                let threshold = r_magnitude * 1e-14 * r_magnitude * magnitude;
                if y.is_finite() && threshold.is_finite() {
                    assert!(y.abs() <= threshold);
                }
            }
            Ok(())
        })
        .budget_ms(5_000);
    }
}
