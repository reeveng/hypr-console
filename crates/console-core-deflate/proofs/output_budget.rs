//! DEFLATE writes stay within the caller's expanded-output budget.

use super::{BackReference, DeflateError, Output};
use alloc::vec::Vec;
use console_core_arithmetic::WithinLimitsAdd;

#[kani::proof]
fn output_budget_arithmetic_cannot_wrap_or_exceed_the_limit() {
  let written: u32 = kani::any();
  let amount: u32 = kani::any();
  let limit: u32 = kani::any();
  let output = Output {
    bytes: Vec::new(),
    written,
    most: limit,
  };
  let total = u64::from(written).within_limits_add(u64::from(amount));
  let held = output.room(amount);

  match held {
    Ok(value) => {
      assert_eq!(u64::from(value), total);
      assert!(value <= limit);
    }
    Err(fault) => {
      assert_eq!(fault, DeflateError::OutputLimitExceeded);
      assert!(total > u64::from(limit));
    }
  }

  kani::cover!(held == Ok(limit));
  kani::cover!(total > u64::from(u32::MAX));
}

#[kani::proof]
fn exceeding_the_output_budget_leaves_the_buffer_untouched() {
  let byte: u8 = kani::any();
  let distance: u32 = kani::any();
  let mut output = Output {
    bytes: Vec::new(),
    written: 0,
    most: 0,
  };
  let back = output.copy_back(BackReference {
    distance,
    length: 1,
  });
  assert_eq!(back, Err(DeflateError::OutputLimitExceeded));
  assert_eq!(output.written, 0);
  assert!(output.bytes.is_empty());

  assert_eq!(output.push(byte), Err(DeflateError::OutputLimitExceeded));
  assert_eq!(output.written, 0);
  assert!(output.bytes.is_empty());
}

// The last byte must come from the copy itself. Keep spare capacity so
// verification exercises the decoder without modeling allocator growth.
#[kani::proof]
#[kani::unwind(5)]
fn overlapping_copy_repeats_the_original_suffix() {
  let [a, b, c]: [u8; 3] = kani::any();
  let mut bytes = alloc::vec![a, b, c, 0, 0, 0];
  bytes.truncate(3);
  let mut output = Output {
    bytes,
    written: 3,
    most: 6,
  };
  let result = output.copy_back(BackReference {
    distance: 2,
    length: 3,
  });
  assert_eq!(result, Ok(()));
  assert_eq!(output.written, 6);
  assert_eq!(output.bytes.len(), 6);
  assert_eq!(output.bytes[0], a);
  assert_eq!(output.bytes[1], b);
  assert_eq!(output.bytes[2], c);
  assert_eq!(output.bytes[3], b);
  assert_eq!(output.bytes[4], c);
  assert_eq!(output.bytes[5], b);
  kani::cover!(b != c);
}
