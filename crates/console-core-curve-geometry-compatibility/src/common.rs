//! Common mathematical operations
//!
//! Copyright 2018 the Kurbo Authors
//! SPDX-License-Identifier: Apache-2.0 OR MIT

#[cfg(not(feature = "std"))]
mod sealed {
  pub trait FloatFuncsSealed {}
}

use console_core_fixed_capacity_vectors::FixedVec;
use core::cmp::Ordering::{Equal, Greater, Less};

#[cfg_attr(
  dylint_lib = "explicit080_macro_budget",
  allow(
    explicit080_macro_budget,
    reason = "The shared function table keeps the f32 and f64 libm bindings synchronized with the fallback trait"
  )
)]
macro_rules! define_float_funcs {
    ($(
        fn $name:ident(self $(,$arg:ident: $arg_ty:ty)*) -> $ret:ty
        => $lname:ident/$lfname:ident;
    )+) => {
        #[cfg(not(feature = "std"))]
        pub trait FloatFuncs : Sized + sealed::FloatFuncsSealed {
            fn powi(self, n: i32) -> Self;
            fn signum(self) -> Self;

            fn rem_euclid(self, rhs: Self) -> Self;

            $(fn $name(self $(,$arg: $arg_ty)*) -> $ret;)+
        }

        #[cfg(not(feature = "std"))]
        impl sealed::FloatFuncsSealed for f32 {}

        #[cfg(not(feature = "std"))]
        impl FloatFuncs for f32 {
            #[inline]
            fn powi(self, n: i32) -> f32 {
                let Ok(exponent) = console_core_number_conversion::nearest_f32_from_i64(i64::from(n));
                libm::powf(self, exponent)
            }

            fn signum(self) -> f32 {
                if self.is_nan() {
                    f32::NAN
                } else {
                    1.0_f32.copysign(self)
                }
            }

            #[inline]
            fn rem_euclid(self, rhs: Self) -> Self {
                let r = self % rhs;
                if r < 0.0 {
                    r + rhs.abs()
                } else {
                    r
                }
            }

            $(fn $name(self $(,$arg: $arg_ty)*) -> $ret {
                libm::$lfname(self $(,$arg)*)
            })+
        }

        #[cfg(not(feature = "std"))]
        impl sealed::FloatFuncsSealed for f64 {}
        #[cfg(not(feature = "std"))]
        impl FloatFuncs for f64 {
            #[inline]
            fn powi(self, n: i32) -> f64 {
                libm::pow(self, f64::from(n))
            }

            fn signum(self) -> f64 {
                if self.is_nan() {
                    f64::NAN
                } else {
                    1.0_f64.copysign(self)
                }
            }

            #[inline]
            fn rem_euclid(self, rhs: Self) -> Self {
                let r = self % rhs;
                if r < 0.0 {
                    r + rhs.abs()
                } else {
                    r
                }
            }

            $(fn $name(self $(,$arg: $arg_ty)*) -> $ret {
                libm::$lname(self $(,$arg)*)
            })+
        }
    }
}

define_float_funcs! {
    fn abs(self) -> Self => fabs/fabsf;
    fn acos(self) -> Self => acos/acosf;
    fn atan2(self, other: Self) -> Self => atan2/atan2f;
    fn cbrt(self) -> Self => cbrt/cbrtf;
    fn ceil(self) -> Self => ceil/ceilf;
    fn cos(self) -> Self => cos/cosf;
    fn copysign(self, sign: Self) -> Self => copysign/copysignf;
    fn floor(self) -> Self => floor/floorf;
    fn hypot(self, other: Self) -> Self => hypot/hypotf;
    fn ln(self) -> Self => log/logf;
    fn log2(self) -> Self => log2/log2f;
    fn mul_add(self, a: Self, b: Self) -> Self => fma/fmaf;

    fn powf(self, n: Self) -> Self => pow/powf;
    fn round(self) -> Self => round/roundf;
    fn sin(self) -> Self => sin/sinf;
    fn sin_cos(self) -> (Self, Self) => sincos/sincosf;
    fn sqrt(self) -> Self => sqrt/sqrtf;
    fn tan(self) -> Self => tan/tanf;
    fn trunc(self) -> Self => trunc/truncf;
}

pub trait FloatExt<T> {
  fn expand(&self) -> T;
}

impl FloatExt<f64> for f64 {
  #[inline]
  fn expand(&self) -> f64 {
    self.abs().ceil().copysign(*self)
  }
}

impl FloatExt<f32> for f32 {
  #[inline]
  fn expand(&self) -> f32 {
    self.abs().ceil().copysign(*self)
  }
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "solve_cubic preserves its signature because Kurbo clients use its return values directly"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit024_no_swappable_params",
  allow(
    explicit024_no_swappable_params,
    reason = "Kurbo clients call solve_cubic with the upstream positional argument order"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "solve_cubic preserves its signature because polynomial coefficients and roots are dimensionless scalars"
  )
)]
#[must_use]
pub fn solve_cubic(c0: f64, c1: f64, c2: f64, c3: f64) -> FixedVec<f64, 3> {
  let mut result = FixedVec::new();
  let c3_recip = c3.recip();
  const ONETHIRD: f64 = 1. / 3.;
  let scaled_c2 = c2 * (ONETHIRD * c3_recip);
  let scaled_c1 = c1 * (ONETHIRD * c3_recip);
  let scaled_c0 = c0 * c3_recip;

  match crate::decision::Precision::from(matches!(
    (
      scaled_c0.is_finite(),
      scaled_c1.is_finite(),
      scaled_c2.is_finite()
    ),
    (true, true, true)
  )) {
    crate::decision::Precision::NonFinite => {
      return solve_quadratic(c0, c1, c2).iter().copied().collect();
    }
    crate::decision::Precision::Finite => {}
  }

  let (c0_2, c1_2, c2_2) = (scaled_c0, scaled_c1, scaled_c2);

  let d0 = (-c2_2).mul_add(c2_2, c1_2);
  let d1 = (-c1_2).mul_add(c2_2, c0_2);
  let linear_squared = c1_2 * c1_2;
  let d2 = c2_2 * c0_2 - linear_squared;

  let d = 4.0 * d0 * d2 - d1 * d1;

  let de = (-2.0 * c2_2).mul_add(d0, d1);

  match d.partial_cmp(&0.0) {
    Some(Less) => {
      let sq = (-0.25 * d).sqrt();
      let r = -0.5 * de;
      let t1 = (r + sq).cbrt() + (r - sq).cbrt();
      result.push(t1 - c2_2);
    }
    Some(Equal) => {
      let t1 = (-d0).sqrt().copysign(de);
      result.push(t1 - c2_2);
      result.push(-2.0 * t1 - c2_2);
    }
    Some(Greater) | None => {
      let th = d.sqrt().atan2(-de) * ONETHIRD;

      let (th_sin, th_cos) = th.sin_cos();

      let r0 = th_cos;
      let ss3 = th_sin * 3.0f64.sqrt();
      let r1 = 0.5 * (-th_cos + ss3);
      let r2 = 0.5 * (-th_cos - ss3);
      let t = 2.0 * (-d0).sqrt();
      result.push(t.mul_add(r0, -c2_2));
      result.push(t.mul_add(r1, -c2_2));
      result.push(t.mul_add(r2, -c2_2));
    }
  }

  result
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "solve_quadratic preserves its signature because Kurbo clients use its return values directly"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit024_no_swappable_params",
  allow(
    explicit024_no_swappable_params,
    reason = "Kurbo clients call solve_quadratic with the upstream positional argument order"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "solve_quadratic preserves its signature because polynomial coefficients and roots are dimensionless scalars"
  )
)]
#[must_use]
pub fn solve_quadratic(c0: f64, c1: f64, c2: f64) -> FixedVec<f64, 2> {
  let sc0 = c0 * c2.recip();
  let sc1 = c1 * c2.recip();

  let Ok(roots) = match (sc0.is_finite(), sc1.is_finite()) {
    (true, true) => monic_quadratic([sc0, sc1]),
    _ => linear_roots([c0, c1]),
  };
  roots
}

fn monic_quadratic([sc0, sc1]: [f64; 2]) -> Result<FixedVec<f64, 2>, Never> {
  let mut result = FixedVec::new();
  let arg = sc1 * sc1 - 4. * sc0;
  let root = match (arg.is_finite(), arg.partial_cmp(&0.0)) {
    (false, _) => -sc1,
    (true, Some(Less)) => return Ok(result),
    (true, Some(Equal)) => {
      result.push(-0.5 * sc1);
      return Ok(result);
    }
    (true, Some(Greater) | None) => -0.5 * (sc1 + arg.sqrt().copysign(sc1)),
  };
  ordered_roots([root, sc0 / root])
}

use console_core_never::Never;

fn linear_roots([c0, c1]: [f64; 2]) -> Result<FixedVec<f64, 2>, Never> {
  use core::num::FpCategory::Zero;
  let root = -c0 / c1;
  let mut result = FixedVec::new();

  match (root.is_finite(), c0.classify(), c1.classify()) {
    (true, _, _) => result.push(root),
    (false, Zero, Zero) => result.push(0.0),
    (false, _, _) => {}
  }

  Ok(result)
}

fn ordered_roots([first, second]: [f64; 2]) -> Result<FixedVec<f64, 2>, Never> {
  let mut result = FixedVec::new();

  match (second.is_finite(), second > first) {
    (true, true) => result.extend([first, second]),
    (true, false) => result.extend([second, first]),
    (false, _) => result.push(first),
  }

  Ok(result)
}

fn eps_rel([raw, a]: [f64; 2]) -> Result<f64, console_core_never::Never> {
  Ok(
    match crate::decision::Equality::from(matches!(f64::classify(a), core::num::FpCategory::Zero))
    {
      crate::decision::Equality::Equal => raw.abs(),
      crate::decision::Equality::Unequal => ((raw - a) / a).abs(),
    },
  )
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "solve_quartic preserves its signature because Kurbo clients use its return values directly"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit024_no_swappable_params",
  allow(
    explicit024_no_swappable_params,
    reason = "Kurbo clients call solve_quartic with the upstream positional argument order"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "solve_quartic preserves its signature because polynomial coefficients and roots are dimensionless scalars"
  )
)]
#[must_use]
pub fn solve_quartic(c0: f64, c1: f64, c2: f64, c3: f64, c4: f64) -> FixedVec<f64, 4> {
  use core::num::FpCategory::Zero;

  match (c4.classify(), c0.classify()) {
    (Zero, _) => solve_cubic(c0, c1, c2, c3).into_iter().collect(),
    (_, Zero) => solve_cubic(c1, c2, c3, c4)
      .into_iter()
      .chain(Some(0.0))
      .collect(),
    _ => {
      let Ok(roots) = monic_roots([c3 / c4, c2 / c4, c1 / c4, c0 / c4]);
      roots
    }
  }
}

fn monic_roots([a, b, c, d]: [f64; 4]) -> Result<FixedVec<f64, 4>, Never> {
  let Ok(direct) = solve_quartic_inner([a, b, c, d], Scaling::Original);

  match direct {
    Some(result) => return Ok(result),
    None => {}
  }

  const K_Q: f64 = 7.16e76;
  let normalized = [a / K_Q, b / K_Q.powi(2), c / K_Q.powi(3), d / K_Q.powi(4)];

  for scaling in [Scaling::Original, Scaling::Reduced] {
    let Ok(candidate) = solve_quartic_inner(normalized, scaling);

    match candidate {
      Some(roots) => return Ok(roots.iter().map(|x| x * K_Q).collect()),
      None => {}
    }
  }

  Ok(FixedVec::default())
}

#[derive(Copy, Clone)]
enum Scaling {
  Original,
  Reduced,
}

fn solve_quartic_inner(
  [a, b, c, d]: [f64; 4],
  scaling: Scaling,
) -> Result<Option<FixedVec<f64, 4>>, console_core_never::Never> {
  let rescale = matches!(scaling, Scaling::Reduced);
  Ok(factor_quartic_inner(a, b, c, d, rescale).map(|quadratics| {
    quadratics
      .iter()
      .flat_map(|(a_2, b_2)| solve_quadratic(*b_2, *a_2, 1.0))
      .collect()
  }))
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "factor_quartic_inner preserves its signature because Kurbo clients use its return values directly"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit008_no_bool_param",
  allow(
    explicit008_no_bool_param,
    reason = "factor_quartic_inner preserves its signature because the upstream entry point accepts a boolean from existing callers"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit024_no_swappable_params",
  allow(
    explicit024_no_swappable_params,
    reason = "Kurbo clients call factor_quartic_inner with the upstream positional argument order"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "factor_quartic_inner preserves its signature because polynomial coefficients and roots are dimensionless scalars"
  )
)]
#[must_use]
pub fn factor_quartic_inner(
  a: f64,
  b: f64,
  c: f64,
  d: f64,
  rescale: bool,
) -> Option<FixedVec<(f64, f64), 2>> {
  let scaling = match crate::decision::CriterionMet::from(rescale) {
    crate::decision::CriterionMet::Satisfied => Scaling::Reduced,
    crate::decision::CriterionMet::Unsatisfied => Scaling::Original,
  };
  let quartic = Monic([a, b, c, d]);
  let Ok(candidate) = quartic.resolvent(scaling);
  let root = candidate?;
  let Ok(seed) = quartic.seed(Root(root));
  let Ok(initial) = quartic.factors(seed);
  let pair = initial?;
  let Ok(factors) = quartic.refine(pair);
  Some(FixedVec::from(factors))
}

struct Monic<T>([T; 4]);

struct Root<T>(T);

type Factors = [(f64, f64); 2];

impl Monic<f64> {
  fn shifted(&self) -> Result<[f64; 4], Never> {
    let [a, b, c, d] = self.0;
    let disc = 9. * a * a - 24. * b;
    let s = match disc.partial_cmp(&0.0) {
      Some(Equal | Greater) => -2. * b / (3. * a + disc.sqrt().copysign(a)),
      Some(Less) | None => -0.25 * a,
    };
    let a_prime = a + 4. * s;
    let b_prime = b + 3. * s * (a + 2. * s);
    let c_prime = c + s * (2. * b + s * (3. * a + 4. * s));
    let d_prime = d + s * (c + s * (b + s * (a + s)));
    Ok([a_prime, b_prime, c_prime, d_prime])
  }

  fn resolvent(&self, scaling: Scaling) -> Result<Option<f64>, Never> {
    let Ok([g_prime, h_prime]) = self.depressed(scaling);

    match (g_prime.is_finite(), h_prime.is_finite()) {
      (true, true) => {
        let Ok(phi) = depressed_cubic_dominant([g_prime, h_prime]);
        Ok(Some(match scaling {
          Scaling::Reduced => phi * Self::K_C,
          Scaling::Original => phi,
        }))
      }
      _ => Ok(None),
    }
  }

  const K_C: f64 = 3.49e102;

  fn depressed(&self, scaling: Scaling) -> Result<[f64; 2], Never> {
    let Ok([a_prime, b_prime, c_prime, d_prime]) = self.shifted();
    let g_prime;
    let h_prime;
    const K_C: f64 = Monic::<f64>::K_C;

    match scaling {
      Scaling::Reduced => {
        let a_prime_s = a_prime / K_C;
        let b_prime_s = b_prime / K_C;
        let c_prime_s = c_prime / K_C;
        let d_prime_s = d_prime / K_C;
        g_prime = a_prime_s * c_prime_s - (4. / K_C) * d_prime_s - (1. / 3.) * b_prime_s.powi(2);
        h_prime = (a_prime_s * c_prime_s + (8. / K_C) * d_prime_s
          - (2. / 9.) * b_prime_s.powi(2))
          * (1. / 3.)
          * b_prime_s
          - c_prime_s * (c_prime_s / K_C)
          - a_prime_s.powi(2) * d_prime_s;
      }
      Scaling::Original => {
        g_prime = a_prime * c_prime - 4. * d_prime - (1. / 3.) * b_prime.powi(2);
        h_prime =
          (a_prime * c_prime + 8. * d_prime - (2. / 9.) * b_prime.powi(2)) * (1. / 3.) * b_prime
            - c_prime.powi(2)
            - a_prime.powi(2) * d_prime;
      }
    }

    Ok([g_prime, h_prime])
  }

  fn seed(&self, Root(phi_2): Root<f64>) -> Result<[f64; 4], Never> {
    let [a, b, c, d] = self.0;
    let l_1 = a * 0.5;
    let l_3 = (1. / 6.) * b + 0.5 * phi_2;
    let delt_2 = c - a * l_3;
    let d_2_cand_1 = (2. / 3.) * b - phi_2 - l_1 * l_1;
    let l_2_cand_1 = 0.5 * delt_2 / d_2_cand_1;
    let l_2_cand_2 = 2. * (d - l_3 * l_3) / delt_2;
    let d_2_cand_2 = 0.5 * delt_2 / l_2_cand_2;
    let d_2_cand_3 = d_2_cand_1;
    let l_2_cand_3 = l_2_cand_2;
    let mut best = [d_2_cand_1, l_2_cand_1];
    let mut error = None;

    for [d2, l2] in [best, [d_2_cand_2, l_2_cand_2], [d_2_cand_3, l_2_cand_3]] {
      let Ok(e0) = eps_rel([d2 + l_1 * l_1 + 2. * l_3, b]);
      let Ok(e1) = eps_rel([2. * (d2 * l2 + l_1 * l_3), c]);
      let Ok(e2) = eps_rel([d2 * l2 * l2 + l_3 * l_3, d]);
      let total = e0 + e1 + e2;

      match error.map(|prior| total.partial_cmp(&prior)) {
        None | Some(Some(Less)) => {
          best = [d2, l2];
          error = Some(total);
        }
        Some(Some(Equal | Greater) | None) => {}
      }
    }

    let [d2, l2] = best;
    Ok([l_1, l2, l_3, d2])
  }

  fn factors(&self, [l1, l2, l3, d2]: [f64; 4]) -> Result<Option<Factors>, Never> {
    let [_, _, _, d] = self.0;
    let (shift, spread) = match d2.partial_cmp(&0.0) {
      Some(Less) => ((-d2).sqrt(), (-d2).sqrt() * l2),
      Some(Equal) => (0.0, (l3 * l3 - d).sqrt()),
      Some(Greater) | None => return Ok(None),
    };
    let Ok([b1, b2]) = self.constants([l3, spread]);
    self.choose([(l1 + shift, b1), (l1 - shift, b2)]).map(Some)
  }

  fn constants(&self, [l3, spread]: [f64; 2]) -> Result<[f64; 2], Never> {
    let [_, _, _, d] = self.0;
    let mut b1 = l3 + spread;
    let mut b2 = l3 - spread;

    match b2.abs().partial_cmp(&b1.abs()) {
      Some(Less) => b2 = d / b1,
      Some(Greater) => b1 = d / b2,
      Some(Equal) | None => {}
    }

    Ok([b1, b2])
  }

  fn choose(&self, pair: Factors) -> Result<Factors, Never> {
    let [(a1, b1), (a2, b2)] = pair;
    let [a, b, c, _] = self.0;
    let candidates = match a1.abs().partial_cmp(&a2.abs()) {
      Some(Equal) => return Ok(pair),
      Some(Less) => [
        [a - a2, a2],
        [(c - b1 * a2) / b2, a2],
        [(b - b2 - b1) / a2, a2],
      ],
      Some(Greater) | None => [
        [a1, a - a1],
        [a1, (c - a1 * b2) / b1],
        [a1, (b - b2 - b1) / a1],
      ],
    };
    self.best_pair(pair, candidates)
  }

  fn best_pair(&self, pair: Factors, candidates: [[f64; 2]; 3]) -> Result<Factors, Never> {
    let [(_, b1), (_, b2)] = pair;
    let mut best = pair;
    let mut error = f64::INFINITY;

    for [first, second] in candidates {
      let next = [(first, b1), (second, b2)];
      let Ok(score) = self.error(next);

      match score.partial_cmp(&error) {
        Some(Less) => {
          best = next;
          error = score;
        }
        Some(Equal | Greater) | None => {}
      }
    }

    Ok(best)
  }

  fn error(&self, [(a1, b1), (a2, b2)]: Factors) -> Result<f64, Never> {
    let [a, b, c, _] = self.0;
    let Ok(ea) = eps_rel([a1 + a2, a]);
    let Ok(eb) = eps_rel([b1 + a1 * a2 + b2, b]);
    let Ok(ec) = eps_rel([b1 * a2 + a1 * b2, c]);
    Ok(ea + eb + ec)
  }

  fn total_error(&self, pair: Factors) -> Result<f64, Never> {
    let [_, _, _, d] = self.0;
    let [(_, b1), (_, b2)] = pair;
    let Ok(error) = self.error(pair);
    let Ok(constant) = eps_rel([b1 * b2, d]);
    Ok(error + constant)
  }

  fn refine(&self, mut pair: Factors) -> Result<Factors, Never> {
    let Ok(mut error) = self.total_error(pair);

    for _ in 0..8 {
      let Ok(correction) = self.correct(pair);
      let next = match correction {
        Some(next) => next,
        None => break,
      };
      let Ok(score) = self.total_error(next);

      match score.partial_cmp(&error) {
        Some(Less) => {
          pair = next;
          error = score;
        }
        Some(Equal | Greater) | None => break,
      }
    }

    Ok(pair)
  }

  fn correct(
    &self,
    [(alpha_1, beta_1), (alpha_2, beta_2)]: Factors,
  ) -> Result<Option<Factors>, Never> {
    let [a, b, c, d] = self.0;
    let f_0 = beta_1 * beta_2 - d;
    let f_1 = beta_1 * alpha_2 + alpha_1 * beta_2 - c;
    let f_2 = beta_1 + alpha_1 * alpha_2 + beta_2 - b;
    let f_3 = alpha_1 + alpha_2 - a;
    let c_1 = alpha_1 - alpha_2;
    let det_j = beta_1 * beta_1 - beta_1 * (alpha_2 * c_1 + 2. * beta_2)
      + beta_2 * (alpha_1 * c_1 + beta_2);

    match det_j.classify() {
      core::num::FpCategory::Normal | core::num::FpCategory::Subnormal => {}
      core::num::FpCategory::Zero
      | core::num::FpCategory::Infinite
      | core::num::FpCategory::Nan => return Ok(None),
    }

    let inv = det_j.recip();
    let c_2 = beta_2 - beta_1;
    let c_3 = beta_1 * alpha_2 - alpha_1 * beta_2;
    let dz_0 = c_1 * f_0 + c_2 * f_1 + c_3 * f_2 - (beta_1 * c_2 + alpha_1 * c_3) * f_3;
    let dz_1 =
      (alpha_1 * c_1 + c_2) * f_0 - beta_1 * c_1 * f_1 - beta_1 * c_2 * f_2 - beta_1 * c_3 * f_3;
    let dz_2 = -c_1 * f_0 - c_2 * f_1 - c_3 * f_2 + (alpha_2 * c_3 + beta_2 * c_2) * f_3;
    let dz_3 =
      -(alpha_2 * c_1 + c_2) * f_0 + beta_2 * c_1 * f_1 + beta_2 * c_2 * f_2 + beta_2 * c_3 * f_3;
    let a1 = alpha_1 - inv * dz_0;
    let b1 = beta_1 - inv * dz_1;
    let a2 = alpha_2 - inv * dz_2;
    let b2 = beta_2 - inv * dz_3;
    Ok(Some([(a1, b1), (a2, b2)]))
  }
}

fn depressed_cubic_dominant([g, h]: [f64; 2]) -> Result<f64, console_core_never::Never> {
  let q = (-1. / 3.) * g;
  let r = 0.5 * h;
  let Ok(phi_0) = dominant_estimate([g, q, r]);
  let mut x = phi_0;
  let mut f = (x * x + g) * x + h;

  const EPS_M: f64 = 2.22045e-16;
  let tolerance = EPS_M * x.powi(3).max(g * x).max(h);

  for _ in 0..8 {
    let derivative = 3. * x * x + g;

    match (f.abs() < tolerance, derivative.classify()) {
      (true, _) | (_, core::num::FpCategory::Zero) => break,
      _ => {}
    }

    let next = x - f / derivative;
    let residual = (next * next + g) * next + h;

    match residual.abs().partial_cmp(&f.abs()) {
      Some(Less) => {
        x = next;
        f = residual;
      }
      Some(Equal | Greater) | None => break,
    }
  }

  Ok(x)
}

fn dominant_estimate([g, q, r]: [f64; 3]) -> Result<f64, Never> {
  let k = match (q.abs() < 1e102, r.abs() < 1e154, q.abs() < r.abs()) {
    (true, true, _) => None,
    (_, _, true) => Some(1. - q * (q / r).powi(2)),
    (_, _, false) => Some(q.signum() * ((r / q).powi(2) / q - 1.0)),
  };

  match (k, r.classify()) {
    (Some(_), core::num::FpCategory::Zero) => Ok((-g).max(0.0).sqrt()),
    _ => estimate_root([q, r], k),
  }
}

fn estimate_root([q, r]: [f64; 2], scaled: Option<f64>) -> Result<f64, Never> {
  let negative = match scaled {
    Some(k) => k < 0.0,
    None => r * r < q.powi(3),
  };

  match (negative, scaled) {
    (true, Some(_)) => trig_root([q, r / q / q.sqrt()]),
    (true, None) => trig_root([q, r / q.powi(3).sqrt()]),
    (false, _) => radical_root([q, r], scaled),
  }
}

fn trig_root([q, t]: [f64; 2]) -> Result<f64, Never> {
  Ok(-2. * q.sqrt() * (t.abs().acos() * (1. / 3.)).cos().copysign(t))
}

fn radical_root([q, r]: [f64; 2], scaled: Option<f64>) -> Result<f64, Never> {
  let a = match (scaled, q.abs() < r.abs()) {
    (Some(k), true) => -r * (1. + k.sqrt()),
    (Some(k), false) => -r - (q.abs().sqrt() * q * k.sqrt()).copysign(r),
    (None, _) => -r - (r * r - q.powi(3)).sqrt().copysign(r),
  }
  .cbrt();
  let b = match a.classify() {
    core::num::FpCategory::Zero => 0.0,
    core::num::FpCategory::Normal
    | core::num::FpCategory::Subnormal
    | core::num::FpCategory::Nan
    | core::num::FpCategory::Infinite => q / a,
  };
  Ok(a + b)
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "solve_itp preserves its signature because Kurbo clients use its return values directly"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit024_no_swappable_params",
  allow(
    explicit024_no_swappable_params,
    reason = "Kurbo clients call solve_itp with the upstream positional argument order"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "solve_itp preserves its signature because polynomial coefficients and roots are dimensionless scalars"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit113_function_size",
  allow(
    explicit113_function_size,
    reason = "The upstream solve_itp entry point takes eight arguments. The solver receives a single Bracket instead."
  )
)]
#[expect(
  clippy::too_many_arguments,
  reason = "This is the Kurbo entry point. Internal calls group the solver inputs in Bracket."
)]
#[must_use]
pub fn solve_itp(
  mut f: impl FnMut(f64) -> f64,
  a: f64,
  b: f64,
  epsilon: f64,
  n0: console_core_application_programming_interface_compatibility::NativeSize,
  k1: f64,
  ya: f64,
  yb: f64,
) -> f64 {
  use core::convert::Infallible;
  let Ok(extra) = console_core_number_conversion::fitted::<_, u32>(n0);
  let bracket = Bracket {
    interval: [a, b],
    epsilon,
    extra,
    k1,
    values: [ya, yb],
  };
  let Ok((low, high)) = solve_itp_fallible(move |x| Ok::<_, Infallible>(f(x)), bracket);
  0.5 * (low + high)
}

pub(crate) struct Bracket<T> {
  pub(crate) interval: [T; 2],
  pub(crate) epsilon: T,
  pub(crate) extra: u32,
  pub(crate) k1: T,
  pub(crate) values: [T; 2],
}

fn projection(
  [a, b]: [f64; 2],
  [ya, yb]: [f64; 2],
  [scaled_epsilon, k1, epsilon]: [f64; 3],
) -> Result<Option<f64>, Never> {
  match (b - a).partial_cmp(&(2.0 * epsilon)) {
    Some(Greater) => {}
    Some(Less | Equal) | None => return Ok(None),
  }

  let Ok(x) = interpolate([a, b], [ya, yb], [scaled_epsilon, k1]);
  Ok(Some(x))
}

fn interpolate(
  [a, b]: [f64; 2],
  [ya, yb]: [f64; 2],
  [scaled_epsilon, k1]: [f64; 2],
) -> Result<f64, Never> {
  let x1_2 = 0.5 * (a + b);
  let r = scaled_epsilon - 0.5 * (b - a);
  let xf = (yb * a - ya * b) / (yb - ya);
  let sigma = x1_2 - xf;

  let delta = k1 * (b - a).powi(2);
  let xt = match (delta).partial_cmp(&((x1_2 - xf).abs())) {
    Some(Less | Equal) => xf + delta.copysign(sigma),
    Some(Greater) | None => x1_2,
  };
  let xitp = match ((xt - x1_2).abs()).partial_cmp(&(r)) {
    Some(Less | Equal) => xt,
    Some(Greater) | None => x1_2 - r.copysign(sigma),
  };
  Ok(xitp)
}

use console_core_curve_geometry::integration::Accuracy;

impl Bracket<f64> {
  fn step<E>(
    &mut self,
    f: &mut impl FnMut(f64) -> Result<f64, E>,
    Accuracy(scaled): Accuracy<f64>,
  ) -> Result<Option<(f64, f64)>, E> {
    let Ok(next) = projection(self.interval, self.values, [scaled, self.k1, self.epsilon]);
    let x = match next {
      Some(x) => x,
      None => {
        let [lo, hi] = self.interval;
        return Ok(Some((lo, hi)));
      }
    };
    let y = f(x)?;
    let Ok(root) = self.narrow([x, y]);
    Ok(root)
  }

  fn narrow(&mut self, [x, y]: [f64; 2]) -> Result<Option<(f64, f64)>, Never> {
    let [a, b] = &mut self.interval;
    let [ya, yb] = &mut self.values;

    match y.partial_cmp(&0.0) {
      Some(Greater) => {
        *b = x;
        *yb = y;
      }
      Some(Less) => {
        *a = x;
        *ya = y;
      }
      Some(Equal) | None => return Ok(Some((x, x))),
    }

    Ok(None)
  }
}

pub(crate) fn solve_itp_fallible<E>(
  mut f: impl FnMut(f64) -> Result<f64, E>,
  mut bracket: Bracket<f64>,
) -> Result<(f64, f64), E> {
  let Bracket {
    interval: [a, b],
    epsilon,
    extra,
    ..
  } = bracket;
  let Ok(bisections) = console_core_number_conversion::toward_zero_u32(
    (((b - a) / epsilon).log2().ceil() - 1.0).max(0.0),
  );
  let steps = bisections.min(1023).wrapping_add(extra.min(1023)).min(1023);
  let Ok(power) = console_core_number_conversion::fitted::<_, i32>(steps);
  let mut scaled_epsilon = epsilon * 2.0_f64.powi(power);

  for _ in 0..=steps {
    let root = bracket.step(&mut f, Accuracy(scaled_epsilon))?;

    match root {
      Some(bounds) => return Ok(bounds),
      None => {}
    }

    scaled_epsilon *= 0.5;
  }

  let [low, high] = bracket.interval;
  Ok((low, high))
}

pub const GAUSS_LEGENDRE_COEFFS_3: &[(f64, f64)] = &[
  (0.8888888888888888, 0.0000000000000000),
  (0.5555555555555556, -0.7745966692414834),
  (0.5555555555555556, 0.7745966692414834),
];

pub const GAUSS_LEGENDRE_COEFFS_4: &[(f64, f64)] = &[
  (0.6521451548625461, -0.3399810435848563),
  (0.6521451548625461, 0.3399810435848563),
  (0.3478548451374538, -0.8611363115940526),
  (0.3478548451374538, 0.8611363115940526),
];

pub const GAUSS_LEGENDRE_COEFFS_5: &[(f64, f64)] = &[
  (0.5688888888888889, 0.0000000000000000),
  (0.4786286704993665, -0.5384693101056831),
  (0.4786286704993665, 0.5384693101056831),
  (0.2369268850561891, -0.906_179_845_938_664),
  (0.2369268850561891, 0.906_179_845_938_664),
];

pub const GAUSS_LEGENDRE_COEFFS_6: &[(f64, f64)] = &[
  (0.3607615730481386, 0.6612093864662645),
  (0.3607615730481386, -0.6612093864662645),
  (0.467_913_934_572_691, -0.2386191860831969),
  (0.467_913_934_572_691, 0.2386191860831969),
  (0.1713244923791704, -0.932_469_514_203_152),
  (0.1713244923791704, 0.932_469_514_203_152),
];

pub const GAUSS_LEGENDRE_COEFFS_7: &[(f64, f64)] = &[
  (0.4179591836734694, 0.0000000000000000),
  (0.3818300505051189, 0.4058451513773972),
  (0.3818300505051189, -0.4058451513773972),
  (0.2797053914892766, -0.7415311855993945),
  (0.2797053914892766, 0.7415311855993945),
  (0.1294849661688697, -0.9491079123427585),
  (0.1294849661688697, 0.9491079123427585),
];

pub const GAUSS_LEGENDRE_COEFFS_8: &[(f64, f64)] = &[
  (0.362_683_783_378_362, -0.1834346424956498),
  (0.362_683_783_378_362, 0.1834346424956498),
  (0.3137066458778873, -0.525_532_409_916_329),
  (0.3137066458778873, 0.525_532_409_916_329),
  (0.2223810344533745, -0.7966664774136267),
  (0.2223810344533745, 0.7966664774136267),
  (0.1012285362903763, -0.9602898564975363),
  (0.1012285362903763, 0.9602898564975363),
];

pub const GAUSS_LEGENDRE_COEFFS_8_HALF: &[(f64, f64)] = &[
  (0.362_683_783_378_362, 0.1834346424956498),
  (0.3137066458778873, 0.525_532_409_916_329),
  (0.2223810344533745, 0.7966664774136267),
  (0.1012285362903763, 0.9602898564975363),
];

pub const GAUSS_LEGENDRE_COEFFS_9: &[(f64, f64)] = &[
  (0.3302393550012598, 0.0000000000000000),
  (0.1806481606948574, -0.8360311073266358),
  (0.1806481606948574, 0.8360311073266358),
  (0.0812743883615744, -0.9681602395076261),
  (0.0812743883615744, 0.9681602395076261),
  (0.3123470770400029, -0.3242534234038089),
  (0.3123470770400029, 0.3242534234038089),
  (0.2606106964029354, -0.6133714327005904),
  (0.2606106964029354, 0.6133714327005904),
];

pub const GAUSS_LEGENDRE_COEFFS_11: &[(f64, f64)] = &[
  (0.2729250867779006, 0.0000000000000000),
  (0.2628045445102467, -0.269_543_155_952_345),
  (0.2628045445102467, 0.269_543_155_952_345),
  (0.2331937645919905, -0.5190961292068118),
  (0.2331937645919905, 0.5190961292068118),
  (0.1862902109277343, -0.7301520055740494),
  (0.1862902109277343, 0.7301520055740494),
  (0.1255803694649046, -0.8870625997680953),
  (0.1255803694649046, 0.8870625997680953),
  (0.0556685671161737, -0.978_228_658_146_057),
  (0.0556685671161737, 0.978_228_658_146_057),
];

pub const GAUSS_LEGENDRE_COEFFS_16: &[(f64, f64)] = &[
  (0.1894506104550685, -0.0950125098376374),
  (0.1894506104550685, 0.0950125098376374),
  (0.1826034150449236, -0.2816035507792589),
  (0.1826034150449236, 0.2816035507792589),
  (0.1691565193950025, -0.4580167776572274),
  (0.1691565193950025, 0.4580167776572274),
  (0.1495959888165767, -0.6178762444026438),
  (0.1495959888165767, 0.6178762444026438),
  (0.1246289712555339, -0.755_404_408_355_003),
  (0.1246289712555339, 0.755_404_408_355_003),
  (0.0951585116824928, -0.8656312023878318),
  (0.0951585116824928, 0.8656312023878318),
  (0.0622535239386479, -0.9445750230732326),
  (0.0622535239386479, 0.9445750230732326),
  (0.0271524594117541, -0.9894009349916499),
  (0.0271524594117541, 0.9894009349916499),
];

pub const GAUSS_LEGENDRE_COEFFS_16_HALF: &[(f64, f64)] = &[
  (0.1894506104550685, 0.0950125098376374),
  (0.1826034150449236, 0.2816035507792589),
  (0.1691565193950025, 0.4580167776572274),
  (0.1495959888165767, 0.6178762444026438),
  (0.1246289712555339, 0.755_404_408_355_003),
  (0.0951585116824928, 0.8656312023878318),
  (0.0622535239386479, 0.9445750230732326),
  (0.0271524594117541, 0.9894009349916499),
];

pub const GAUSS_LEGENDRE_COEFFS_24: &[(f64, f64)] = &[
  (0.1279381953467522, -0.0640568928626056),
  (0.1279381953467522, 0.0640568928626056),
  (0.1258374563468283, -0.1911188674736163),
  (0.1258374563468283, 0.1911188674736163),
  (0.1216704729278034, -0.3150426796961634),
  (0.1216704729278034, 0.3150426796961634),
  (0.1155056680537256, -0.4337935076260451),
  (0.1155056680537256, 0.4337935076260451),
  (0.1074442701159656, -0.5454214713888396),
  (0.1074442701159656, 0.5454214713888396),
  (0.0976186521041139, -0.6480936519369755),
  (0.0976186521041139, 0.6480936519369755),
  (0.0861901615319533, -0.7401241915785544),
  (0.0861901615319533, 0.7401241915785544),
  (0.0733464814110803, -0.820_001_985_973_903),
  (0.0733464814110803, 0.820_001_985_973_903),
  (0.0592985849154368, -0.8864155270044011),
  (0.0592985849154368, 0.8864155270044011),
  (0.0442774388174198, -0.9382745520027328),
  (0.0442774388174198, 0.9382745520027328),
  (0.0285313886289337, -0.9747285559713095),
  (0.0285313886289337, 0.9747285559713095),
  (0.0123412297999872, -0.9951872199970213),
  (0.0123412297999872, 0.9951872199970213),
];

pub const GAUSS_LEGENDRE_COEFFS_24_HALF: &[(f64, f64)] = &[
  (0.1279381953467522, 0.0640568928626056),
  (0.1258374563468283, 0.1911188674736163),
  (0.1216704729278034, 0.3150426796961634),
  (0.1155056680537256, 0.4337935076260451),
  (0.1074442701159656, 0.5454214713888396),
  (0.0976186521041139, 0.6480936519369755),
  (0.0861901615319533, 0.7401241915785544),
  (0.0733464814110803, 0.820_001_985_973_903),
  (0.0592985849154368, 0.8864155270044011),
  (0.0442774388174198, 0.9382745520027328),
  (0.0285313886289337, 0.9747285559713095),
  (0.0123412297999872, 0.9951872199970213),
];

pub const GAUSS_LEGENDRE_COEFFS_32: &[(f64, f64)] = &[
  (0.0965400885147278, -0.0483076656877383),
  (0.0965400885147278, 0.0483076656877383),
  (0.0956387200792749, -0.1444719615827965),
  (0.0956387200792749, 0.1444719615827965),
  (0.0938443990808046, -0.2392873622521371),
  (0.0938443990808046, 0.2392873622521371),
  (0.0911738786957639, -0.3318686022821277),
  (0.0911738786957639, 0.3318686022821277),
  (0.0876520930044038, -0.4213512761306353),
  (0.0876520930044038, 0.4213512761306353),
  (0.0833119242269467, -0.5068999089322294),
  (0.0833119242269467, 0.5068999089322294),
  (0.0781938957870703, -0.5877157572407623),
  (0.0781938957870703, 0.5877157572407623),
  (0.0723457941088485, -0.6630442669302152),
  (0.0723457941088485, 0.6630442669302152),
  (0.0658222227763618, -0.7321821187402897),
  (0.0658222227763618, 0.7321821187402897),
  (0.0586840934785355, -0.7944837959679424),
  (0.0586840934785355, 0.7944837959679424),
  (0.0509980592623762, -0.849_367_613_732_57),
  (0.0509980592623762, 0.849_367_613_732_57),
  (0.0428358980222267, -0.8963211557660521),
  (0.0428358980222267, 0.8963211557660521),
  (0.0342738629130214, -0.9349060759377397),
  (0.0342738629130214, 0.9349060759377397),
  (0.0253920653092621, -0.9647622555875064),
  (0.0253920653092621, 0.9647622555875064),
  (0.0162743947309057, -0.9856115115452684),
  (0.0162743947309057, 0.9856115115452684),
  (0.0070186100094701, -0.9972638618494816),
  (0.0070186100094701, 0.9972638618494816),
];

pub const GAUSS_LEGENDRE_COEFFS_32_HALF: &[(f64, f64)] = &[
  (0.0965400885147278, 0.0483076656877383),
  (0.0956387200792749, 0.1444719615827965),
  (0.0938443990808046, 0.2392873622521371),
  (0.0911738786957639, 0.3318686022821277),
  (0.0876520930044038, 0.4213512761306353),
  (0.0833119242269467, 0.5068999089322294),
  (0.0781938957870703, 0.5877157572407623),
  (0.0723457941088485, 0.6630442669302152),
  (0.0658222227763618, 0.7321821187402897),
  (0.0586840934785355, 0.7944837959679424),
  (0.0509980592623762, 0.849_367_613_732_57),
  (0.0428358980222267, 0.8963211557660521),
  (0.0342738629130214, 0.9349060759377397),
  (0.0253920653092621, 0.9647622555875064),
  (0.0162743947309057, 0.9856115115452684),
  (0.0070186100094701, 0.9972638618494816),
];

#[cfg(test)]
mod tests {
  use crate::common::*;
  use console_core_fixed_capacity_vectors::FixedVec;

  fn verify<const N: usize>(
    mut roots: FixedVec<f64, N>,
    expected: &[f64],
  ) -> Result<(), console_core_never::Never> {
    assert_eq!(expected.len(), roots.len());
    let epsilon = 1e-12;
    roots.sort_by(f64::total_cmp);

    for (root, expected_element) in roots.iter().zip(expected) {
      assert!((*root - *expected_element).abs() < epsilon);
    }

    Ok(())
  }

  #[test]
  fn test_solve_cubic() {
    let Ok(()) = verify(solve_cubic(-5.0, 0.0, 0.0, 1.0), &[5.0f64.cbrt()]);
    let Ok(()) = verify(solve_cubic(-5.0, -1.0, 0.0, 1.0), &[1.90416085913492]);
    let Ok(()) = verify(solve_cubic(0.0, -1.0, 0.0, 1.0), &[-1.0, 0.0, 1.0]);
    let Ok(()) = verify(solve_cubic(-2.0, -3.0, 0.0, 1.0), &[-1.0, 2.0]);
    let Ok(()) = verify(solve_cubic(2.0, -3.0, 0.0, 1.0), &[-2.0, 1.0]);
    let Ok(()) = verify(
      solve_cubic(2.0 - 1e-12, 5.0, 4.0, 1.0),
      &[
        -1.9999999999989995,
        -1.0000010000848456,
        -0.9999989999161546,
      ],
    );
    let Ok(()) = verify(solve_cubic(2.0 + 1e-12, 5.0, 4.0, 1.0), &[-2.0]);
  }

  #[test]
  fn test_solve_quadratic() {
    let Ok(()) = verify(
      solve_quadratic(-5.0, 0.0, 1.0),
      &[-(5.0f64.sqrt()), 5.0f64.sqrt()],
    );
    let Ok(()) = verify(solve_quadratic(5.0, 0.0, 1.0), &[]);
    let Ok(()) = verify(solve_quadratic(5.0, 1.0, 0.0), &[-5.0]);
    let Ok(()) = verify(solve_quadratic(1.0, 2.0, 1.0), &[-1.0]);
  }

  use console_core_curve_geometry::integration::Accuracy;

  fn test_with_roots(
    coeffs: [f64; 4],
    roots: &[f64],
    Accuracy(rel_err): Accuracy<f64>,
  ) -> Result<(), console_core_never::Never> {
    let [c3, c2, c1, c0] = coeffs;
    let mut computed = solve_quartic(c0, c1, c2, c3, 1.0);
    computed.sort_by(f64::total_cmp);
    assert_eq!(computed.len(), roots.len());

    for (actual, expected) in computed.iter().zip(roots) {
      assert!(
        (actual - expected).abs() < rel_err * expected.abs(),
        "actual {:e}, expected {:e}, err {:e}",
        actual,
        expected,
        actual - expected
      );
    }

    Ok(())
  }

  fn test_vieta_roots(
    [x1, x2, x3, x4]: [f64; 4],
    roots: &[f64],
    Accuracy(rel_err): Accuracy<f64>,
  ) -> Result<(), console_core_never::Never> {
    let a = -(x1 + x2 + x3 + x4);
    let b = x1 * (x2 + x3) + x2 * (x3 + x4) + x4 * (x1 + x3);
    let c = -x1 * x2 * (x3 + x4) - x3 * x4 * (x1 + x2);
    let d = x1 * x2 * x3 * x4;
    let Ok(()) = test_with_roots([a, b, c, d], roots, Accuracy(rel_err));
    Ok(())
  }

  fn test_vieta(
    [x1, x2, x3, x4]: [f64; 4],
    Accuracy(rel_err): Accuracy<f64>,
  ) -> Result<(), console_core_never::Never> {
    let Ok(()) = test_vieta_roots([x1, x2, x3, x4], &[x1, x2, x3, x4], Accuracy(rel_err));
    Ok(())
  }

  #[test]
  fn test_solve_quartic() {
    let Ok(()) = test_vieta([1., 1e3, 1e6, 1e9], Accuracy(1e-16));

    let Ok(()) = test_vieta([2., 2.001, 2.002, 2.003], Accuracy(1e-6));

    let Ok(()) = test_vieta([1e47, 1e49, 1e50, 1e53], Accuracy(2e-16));

    let Ok(()) = test_vieta([-1., 1., 2., 1e14], Accuracy(1e-16));

    let Ok(()) = test_vieta([-2e7, -1., 1., 1e7], Accuracy(1e-16));

    let Ok(()) = test_with_roots(
      [-9000002.0, -9999981999998.0, 19999982e6, -2e13],
      &[-1e6, 1e7],
      Accuracy(1e-16),
    );

    let Ok(()) = test_with_roots(
      [2000011.0, 1010022000028.0, 11110056e6, 2828e10],
      &[-7., -4.],
      Accuracy(1e-16),
    );

    let Ok(()) = test_with_roots(
      [-100002011.0, 201101022001.0, -102200111000011.0, 11000011e8],
      &[11., 1e8],
      Accuracy(1e-16),
    );

    let Ok(()) = test_vieta_roots(
      [1000., 1000., 1000., 1000.],
      &[1000., 1000.],
      Accuracy(1e-16),
    );

    let Ok(()) = test_vieta_roots(
      [1e-15, 1000., 1000., 1000.],
      &[1e-15, 1000., 1000.],
      Accuracy(1e-15),
    );

    let Ok(()) = test_vieta([10000., 10001., 10010., 10100.], Accuracy(1e-6));

    let Ok(()) = test_vieta_roots([1., 1e30, 1e30, 1e44], &[1., 1e30, 1e44], Accuracy(1e-16));

    let Ok(()) = test_vieta([1., 1e7, 1e7, 1e14], Accuracy(1e-7));

    let Ok(()) = test_vieta([1., 10., 1e152, 1e154], Accuracy(3e-16));

    let Ok(()) = test_with_roots(
      [1., 1., 3. / 8., 1e-3],
      &[-0.497314148060048, -0.00268585193995149],
      Accuracy(2e-15),
    );

    const S: f64 = 1e30;
    let Ok(()) = test_with_roots(
      [-(1. + 1. / S), 1. / S - S * S, S * S + S, -S],
      &[-S, 1e-30, 1., S],
      Accuracy(2e-16),
    );
  }

  #[test]
  fn test_solve_itp() {
    let f = |x: f64| x.powi(3) - x - 2.0;
    let x = solve_itp(f, 1., 2., 1e-12, 0, 0.2, f(1.), f(2.));
    assert!(f(x).abs() < 6e-12);
  }

  #[test]
  fn test_inv_arclen() {
    use crate::{ParamCurve, ParamCurveArclen};
    let c = crate::CubicBez::new(
      (0.0, 0.0),
      (100.0 / 3.0, 0.0),
      (200.0 / 3.0, 100.0 / 3.0),
      (100.0, 100.0),
    );
    let target = 100.0;
    let _ = solve_itp(
      |t| c.subsegment(0.0..t).arclen(1e-9) - target,
      0.,
      1.,
      1e-6,
      1,
      0.2,
      -target,
      c.arclen(1e-9) - target,
    );
  }
}
