#![forbid(unsafe_code)]

pub(crate) use console_core_iteration::const_for;

#[cfg_attr(
  dylint_lib = "explicit080_macro_budget",
  expect(
    explicit080_macro_budget,
    reason = "the wedge tables need a minimum that evaluates each argument once and is callable in const initializers"
  )
)]
macro_rules! const_min {
  ($a:expr, $b:expr) => {{
    let a = $a;
    let b = $b;
    if a < b { a } else { b }
  }};
}

pub(crate) use const_min;
