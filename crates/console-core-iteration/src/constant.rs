//! Bounded range traversal for constant evaluation.

#[cfg_attr(
  dylint_lib = "explicit080_macro_budget",
  expect(
    explicit080_macro_budget,
    reason = "the bounded traversal can run in const initializers, where iterator loops are unavailable"
  )
)]
#[macro_export]
macro_rules! const_for {
    ($index:ident in $range:expr, step_by $step:expr => $block:block) => {{
        use ::core::ops::Range;

        let range: Range<_> = $range;
        let step = $step;
        let mut $index = range.start;
        #[cfg_attr(
          dylint_lib = "explicit053_no_while",
          expect(
            explicit053_no_while,
            reason = "table initialization has a fixed exclusive range end and a positive step, and iterator loops are unavailable in const evaluation"
          )
        )]
        while $index < range.end {
            $block
            $index += step;
        }
    }};
    ($index:ident in $range:expr => $block:block) => {
        $crate::const_for!($index in $range, step_by 1 => $block)
    };
}
