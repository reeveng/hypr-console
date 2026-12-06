//! DEFLATE writes stay within the caller's expanded-output budget.

use super::{BackReference, DeflateError, Output};
use alloc::vec::Vec;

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
  let total = u64::from(written).saturating_add(u64::from(amount));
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
