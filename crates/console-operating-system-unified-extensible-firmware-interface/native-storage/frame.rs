//! Scalar messages shared by the supervisor and isolated native processes.
//! The architecture adapter moves fields individually, never a pointer.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Call {
  pub handle: u64,
  pub argument: u64,
  pub action: u64,
  pub value: u64,
  pub extra: u64,
}

/// Only initial entry supplies an extension. The filesystem uses it for the
/// retained document, while its operation identifier travels in call.extra.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Entry {
  pub call: Call,
  pub extension: u64,
}
