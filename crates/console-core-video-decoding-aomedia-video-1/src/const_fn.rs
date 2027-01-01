#![forbid(unsafe_code)]

pub(crate) use console_core_iteration::const_for;

macro_rules! const_min {
  ($a:expr, $b:expr) => {{
    let a = $a;
    let b = $b;
    if a < b { a } else { b }
  }};
}

pub(crate) use const_min;
