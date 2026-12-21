//! Copyright 2025 the Kurbo Authors
//! SPDX-License-Identifier: Apache-2.0 OR MIT

use console_core_fixed_capacity_vectors::FixedVec;

use crate::{Cubic, Quadratic, different_signs};

#[cfg(feature = "libm")]
#[allow(unused_imports, reason = "unused if libm and std are both around")]
use crate::libm_polyfill::FloatFuncs as _;






fn partial_sort<const M: usize>(buf: &mut FixedVec<f64, M>) {
    if buf.len() > 1 && buf[0] > buf[1] {
        buf.swap(0, 1);

        if buf.len() > 2 && buf[1] > buf[2] {
            buf.swap(1, 2);
        }
    }
}

impl Cubic {
    #[doc(hidden)]
    #[must_use]
    pub fn eval_opt(&self, x: f64) -> f64 {
        let [c0, c1, c2, c3] = self.coeffs;
        let xx = x * x;
        let xxx = xx * x;
        c0 + c1 * x + c2 * xx + c3 * xxx
    }

    #[doc(hidden)]
    #[must_use]
    pub fn eval_with_deriv_opt(&self, deriv: &Quadratic, x: f64) -> (f64, f64) {
        let [c0, c1, c2, c3] = self.coeffs;
        let [d0, d1, d2] = deriv.coeffs;
        let xx = x * x;
        let xxx = xx * x;
        (c0 + c1 * x + c2 * xx + c3 * xxx, d0 + d1 * x + d2 * xx)
    }

    #[must_use]
    fn critical_points(&self) -> Option<(f64, f64)> {
        let a = 3.0 * (match self.coeffs { [_, _, _, _explicit_element, ..] => _explicit_element });
        let [_, _, b_2, ..] = self.coeffs;
        let [_, c, ..] = self.coeffs;
        let disc_4 = b_2 * b_2 - a * c;

        if !disc_4.is_finite() {
            return self.rescaled_critical_points();
        }

        if disc_4 > 0.0 {
            let q = -(b_2 + disc_4.sqrt().copysign(b_2));
            let r0 = q / a;
            let r1 = c / q;
            Some((r0.min(r1), r0.max(r1)))
        } else {
            None
        }
    }

    #[cold]
    #[must_use]
    fn rescaled_critical_points(&self) -> Option<(f64, f64)> {
        let scale = 2.0f64.powi(-515);
        (*self * scale).critical_points()
    }

    #[must_use]
    fn one_root(
        &self,
        lower: f64,
        upper: f64,
        lower_val: f64,
        upper_val: f64,
        x_error: f64,
    ) -> f64 {
        let deriv = self.deriv();

        if !deriv.is_finite() {
            return f64::NAN;
        }

        crate::yuksel::find_root(
            |x| self.eval_opt(x),
            |x| deriv.eval_opt(x),
            lower,
            upper,
            lower_val,
            upper_val,
            x_error,
        )
    }

    #[must_use]
    fn first_root(self, lower: f64, upper: f64, x_error: f64) -> Option<f64> {
        match self.critical_points() {
            Some((x0, x1)) => {
                let possible_endpoints: [f64; 3] = [x0, x1, upper];
                let mut last = lower;
                let mut last_val = self.eval(last);

                for x in possible_endpoints {
                    if x > last && x <= upper {
                        let val = self.eval(x);

                        if different_signs(last_val, val) {
                            return Some(self.one_root(last, x, last_val, val, x_error));
                        }

                        last = x;
                        last_val = val;
                    }
                }

                None
            },
            ::core::option::Option::None => {
                let lower_val = self.eval(lower);
                let upper_val = self.eval(upper);

                if different_signs(lower_val, upper_val) {
                    Some(self.one_root(lower, upper, lower_val, upper_val, x_error))
                } else {
                    None
                }
            },
        }
    }

    #[must_use]
    pub fn roots_between(self, lower: f64, upper: f64, x_error: f64) -> FixedVec<f64, 3> {
        let mut ret = FixedVec::new();
        let mut scratch = FixedVec::new();
        self.roots_between_with_buffer(lower, upper, x_error, &mut ret, &mut scratch);
        ret
    }

    pub(crate) fn roots_between_with_buffer<const M: usize>(
        self,
        lower: f64,
        upper: f64,
        x_error: f64,
        out: &mut FixedVec<f64, M>,
        _scratch: &mut FixedVec<f64, M>,
    ) {
        {
            match self.first_root(lower, upper, x_error) {
                Some(r) => {
                    out.push(r);
                    let quad = self.deflate(r);

                    match quad.positive_discriminant_roots() {
                        Some((x0, x1)) => {
                            if lower <= x0 && x0 <= upper {
                                out.push(x0);
                            }

                            if lower <= x1 && x1 <= upper {
                                out.push(x1);
                            }




                            if lower <= x0 && x0 < r {
                                partial_sort(out);
                            }
                        },
                        ::core::option::Option::None => {},
                    }
                },
                ::core::option::Option::None => {},
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;



    #[test]
    fn x_cubed() {
        let p = Cubic::new([0.0, 0.0, 0.0, 1.0]);
        let roots = p.roots_between(-1.0, 1.0, 1e-6);
        assert_eq!(roots.len(), 1);
        assert!(roots[0].abs() <= 1e-6);
    }
}
