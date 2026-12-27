//! Whether one thing the manifest names is the way the manifest says.
//!
//! One word for the answer, shared by everything the report has a line for: a
//! package, a program that has to be built, a file that has to be in place. It
//! is the same question in all three, and the report reads it the same way.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpToDate {
  Yes,
  No,
}

impl UpToDate {
  pub fn contents(expected: &[u8], installed: &[u8]) -> Result<Self, console_core_never::Never> {
    use std::cmp::Ordering;

    Ok(match expected.cmp(installed) {
      Ordering::Equal => Self::Yes,
      Ordering::Less | Ordering::Greater => Self::No,
    })
  }
}
