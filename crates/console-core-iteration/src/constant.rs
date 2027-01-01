//! Bounded range traversal for constant evaluation.

#[macro_export]
macro_rules! const_for {
    ($index:ident in $range:expr, step_by $step:expr => $block:block) => {{
        use ::core::ops::Range;

        let range: Range<_> = $range;
        let step = $step;
        let mut $index = range.start;
        while $index < range.end {
            $block
            $index += step;
        }
    }};
    ($index:ident in $range:expr => $block:block) => {
        $crate::const_for!($index in $range, step_by 1 => $block)
    };
}
