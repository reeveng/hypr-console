//! Report bytes charged and remaining in a granted job budget.

#![no_std]
#![forbid(unsafe_code)]

use console_kernel::handles::{ByteCount, HandleError, HandleValue, Kernel, ProcessId};

#[derive(Debug, PartialEq, Eq)]
pub struct Usage {
  pub charged: ByteCount,
  pub remaining: ByteCount,
}

pub fn sample(
  kernel: &mut Kernel,
  caller: ProcessId,
  job: HandleValue,
) -> Result<Usage, HandleError> {
  let budget = kernel.budget(caller, job)?;
  let remaining = budget
    .share
    .0
    .checked_sub(budget.charged.0)
    .ok_or(HandleError::NoResources)?;
  Ok(Usage {
    charged: budget.charged,
    remaining: ByteCount(remaining),
  })
}
