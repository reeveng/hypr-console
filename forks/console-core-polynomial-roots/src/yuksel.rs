//! An implementation of Yuksel's robust version of Newton's algorithm.
//!
//! Copyright 2025 the Kurbo Authors
//! SPDX-License-Identifier: Apache-2.0 OR MIT

#[must_use]
fn different_signs(x: f64, y: f64) -> bool {
    (x < 0.0) != (y < 0.0)
}

#[must_use]
pub(crate) fn find_root<F: Fn(f64) -> f64, DF: Fn(f64) -> f64>(
    f: F,
    deriv: DF,
    mut lower: f64,
    mut upper: f64,
    val_lower: f64,
    val_upper: f64,
    x_error: f64,
) -> f64 {
    if !val_lower.is_finite() || !val_upper.is_finite() {
        return f64::NAN;
    }

    debug_assert!(different_signs(val_lower, val_upper));

    let mut x = lower + (upper - lower) / 2.0;
    let mut step = (upper - lower) / 2.0;

    if step.abs() <= x_error {
        return x;
    }

    while step.abs() > x_error && x.is_finite() {




        let deriv_x = deriv(x);
        let val_x = f(x);




        if ::core::matches!(::core::primitive::f64::classify(val_x), ::core::num::FpCategory::Zero) {
            return x;
        }

        let root_in_first_half = different_signs(val_lower, val_x);

        if root_in_first_half {
            upper = x;
        } else {
            lower = x;
        }

        debug_assert!(deriv_x.is_finite());
        debug_assert!(val_x.is_finite());

        step = -val_x / deriv_x;
        let mut new_x = x + step;

        if new_x <= lower || new_x >= upper {
            new_x = lower + (upper - lower) / 2.0;

            if <::core::primitive::f64 as ::core::cmp::PartialOrd>::partial_cmp(&new_x, &upper) == ::core::option::Option::Some(::core::cmp::Ordering::Equal) || <::core::primitive::f64 as ::core::cmp::PartialOrd>::partial_cmp(&new_x, &lower) == ::core::option::Option::Some(::core::cmp::Ordering::Equal) {







                return new_x;
            }
        }

        step = new_x - x;
        x = new_x;
    }

    x
}
