use super::{Span, visible_spans_bounded};
use console_core_arithmetic::WithinLimitsAdd;

#[kani::proof]
#[kani::unwind(6)]
fn visible_spans_partition_exact_complement_without_overflow() {
  let start: u32 = kani::any();
  let width: u32 = kani::any();
  kani::assume(width <= 64);
  let end = start.within_limits_add(width);
  let range = Span { start, end };
  let b0 = Span {
    start: kani::any(),
    end: kani::any(),
  };
  let b1 = Span {
    start: kani::any(),
    end: kani::any(),
  };
  let covered = [b0, b1];
  let Ok(visible) = visible_spans_bounded::<2, 3>(range, &covered);
  let Ok(spans) = visible.as_slice();
  let mut prev_end: Option<u32> = None;

  for span in spans {
    assert!(span.start < span.end);
    assert!(span.start >= range.start);
    assert!(span.end <= range.end);

    match prev_end {
      Some(before) => assert!(before < span.start),
      None => {}
    }

    prev_end = Some(span.end);
  }

  let probe: u32 = kani::any();
  kani::assume((range.start..range.end).contains(&probe));
  let in_covered = covered
    .iter()
    .any(|span| span.start < span.end && probe >= span.start && probe < span.end);
  let in_visible = spans
    .iter()
    .any(|span| (span.start..span.end).contains(&probe));
  assert_eq!(in_visible, !in_covered);
}
