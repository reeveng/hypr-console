//! Polynomials of dynamic (run-time) degree.
//!
//! Copyright 2025 the Kurbo Authors
//! SPDX-License-Identifier: Apache-2.0 OR MIT

use console_core_iteration::reject::*;
use console_core_arithmetic::WithinLimitsSubtract;
use crate::{Cubic, Quadratic, different_signs, yuksel};

#[derive(Clone, Debug)]
pub struct PolyDyn {
    coeffs: Vec<f64>,
}

impl<'a> std::ops::Mul<&'a PolyDyn> for &'a PolyDyn {
    type Output = PolyDyn;

    fn mul(self, rhs: &PolyDyn) -> PolyDyn {
        let mut coeffs = vec![0.0; self.coeffs.len().wrapping_add(rhs.coeffs.len()).within_limits_subtract(1)];

        for (i, c) in self.coeffs.iter().enumerate() {
            for (j, d) in rhs.coeffs.iter().enumerate() {
                coeffs[i.wrapping_add(j)] += c * d;
            }
        }

        PolyDyn { coeffs }
    }
}

impl std::ops::Mul<&PolyDyn> for PolyDyn {
    type Output = PolyDyn;

    fn mul(self, rhs: &PolyDyn) -> PolyDyn {
        (&self) * rhs
    }
}

impl PolyDyn {
    #[must_use]
    pub fn new(coeffs: impl IntoIterator<Item = f64>) -> Self {
        PolyDyn {
            coeffs: coeffs.into_iter().collect(),
        }
    }

    #[must_use]
    pub fn coeffs(&self) -> &[f64] {
        &self.coeffs
    }

    #[must_use]
    fn is_finite(&self) -> bool {
        self.coeffs.iter().all(|c| c.is_finite())
    }

    #[must_use]
    pub fn deriv(&self) -> PolyDyn {
        let mut coeffs = Vec::with_capacity(self.coeffs.len().within_limits_subtract(1));



        for (i, c) in self.coeffs.iter().enumerate().skip(1) {
            coeffs.push(c * (i as f64));
        }

        PolyDyn { coeffs }
    }

    #[must_use]
    pub fn eval(&self, x: f64) -> f64 {
        let mut ret = 0.0;
        let mut x_pow = 1.0;

        for &c in &self.coeffs {
            ret += c * x_pow;
            x_pow *= x;
        }

        ret
    }

    #[must_use]
    pub fn degree(&self) -> usize {
        self.coeffs.len().within_limits_subtract(1)
    }

    #[must_use]
    fn to_cubic(&self) -> Option<Cubic> {
        if self.degree() <= 3 {
            Some(Cubic::new([
                match self.coeffs.first().copied() {
                    ::core::option::Option::Some(present) => present,
                    ::core::option::Option::None => 0.0,
                },
                match self.coeffs.get(1).copied() {
                    ::core::option::Option::Some(present) => present,
                    ::core::option::Option::None => 0.0,
                },
                match self.coeffs.get(2).copied() {
                    ::core::option::Option::Some(present) => present,
                    ::core::option::Option::None => 0.0,
                },
                match self.coeffs.get(3).copied() {
                    ::core::option::Option::Some(present) => present,
                    ::core::option::Option::None => 0.0,
                },
            ]))
        } else {
            None
        }
    }

    #[must_use]
    fn to_quadratic(&self) -> Option<Quadratic> {
        if self.degree() <= 2 {
            Some(Quadratic::new([
                match self.coeffs.first().copied() {
                    ::core::option::Option::Some(present) => present,
                    ::core::option::Option::None => 0.0,
                },
                match self.coeffs.get(1).copied() {
                    ::core::option::Option::Some(present) => present,
                    ::core::option::Option::None => 0.0,
                },
                match self.coeffs.get(2).copied() {
                    ::core::option::Option::Some(present) => present,
                    ::core::option::Option::None => 0.0,
                },
            ]))
        } else {
            None
        }
    }

    #[must_use]
    pub fn roots_between(&self, lower: f64, upper: f64, x_error: f64) -> Vec<f64> {
        let mut ret = Vec::new();
        let mut scratch = Vec::new();
        self.roots_between_with_buffer(lower, upper, x_error, &mut ret, &mut scratch);
        ret
    }

    pub fn roots_between_with_buffer(
        &self,
        lower: f64,
        upper: f64,
        x_error: f64,
        out: &mut Vec<f64>,
        scratch: &mut Vec<f64>,
    ) {
        out.clear();
        scratch.clear();

        match self.to_quadratic() {
            Some(q) => {
                out.extend(q.roots().into_iter().reject(|&r| !(lower <= r) || !(r <= upper)));
                return;
            },
            ::core::option::Option::None => {},
        }

        match self.to_cubic() {
            Some(c) => {
                out.extend(c.roots_between(lower, upper, x_error));
                return;
            },
            ::core::option::Option::None => {},
        }

        let deriv = self.deriv();

        if !deriv.is_finite() {
            return;
        }

        deriv.roots_between_with_buffer(lower, upper, x_error, scratch, out);
        scratch.push(upper);
        out.clear();
        let mut last = lower;
        let mut last_val = self.eval(last);








        for &mut x in scratch {
            if x > last && x <= upper {
                let val = self.eval(x);

                if different_signs(last_val, val) {
                    out.push(yuksel::find_root(
                        |x_2| self.eval(x_2),
                        |x_3| deriv.eval(x_3),
                        last,
                        x,
                        last_val,
                        val,
                        x_error,
                    ));
                }

                last = x;
                last_val = val;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smoke() {
        let x_minus_1 = PolyDyn::new([-1.0, 1.0]);
        let x_minus_2 = PolyDyn::new([-2.0, 1.0]);
        let x_minus_3 = PolyDyn::new([-3.0, 1.0]);
        let x_minus_4 = PolyDyn::new([-4.0, 1.0]);

        let p = &x_minus_1 * &x_minus_2 * &x_minus_3 * &x_minus_4;

        let roots = p.roots_between(0.0, 5.0, 1e-6);
        assert_eq!(roots.len(), 4);
        assert!((roots[0] - 1.0).abs() <= 1e-6);
        assert!((roots[1] - 2.0).abs() <= 1e-6);
        assert!((roots[2] - 3.0).abs() <= 1e-6);
        assert!((roots[3] - 4.0).abs() <= 1e-6);
    }
}
