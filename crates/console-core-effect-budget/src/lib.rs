//! Opt-in budgets for portable provider operations.
//!
//! Wrap each provider call before composing the program. [`call`] charges one
//! invocation. [`copying`] also charges the length of one supplied input buffer.
//! The counters measure admitted work, including failed attempts. A refusal
//! leaves both counters unchanged. Calls and copies inside an uninstrumented
//! provider are outside these counters.
//!
//! For observation without admission control, use [`WorkerBudget`]. It samples
//! the provider at the two boundaries of a run. The caller defines the
//! readings, their comparison and where to send the result.
//!
//! ```
//! use console_core_effect_budget::{Failure, Metered, copying};
//! use console_core_state_machine::portable::Effect;
//!
//! fn write(input: &[u8]) -> impl Effect<(), (), [u8; 3]> {
//!   move |buffer: &mut [u8; 3]| {
//!     let slot = buffer.get_mut(..input.len()).ok_or(())?;
//!
//!     for (out, byte) in slot.iter_mut().zip(input) {
//!       *out = *byte;
//!     }
//!
//!     Ok(())
//!   }
//! }
//!
//! let mut output = Metered { provider: [0; 3], calls_left: 2, copy_bytes_left: 3 };
//! let program = copying(b"abc", write).zip(copying(b"d", write));
//! assert_eq!(program.run(&mut output), Err(Failure::CopyBytesExhausted));
//! assert_eq!(output.provider, *b"abc");
//! assert_eq!(output.calls_left, 1);
//! ```

#![no_std]
#![forbid(unsafe_code)]

use console_core_state_machine::portable::Effect;

mod worker;
pub use worker::WorkerBudget;

#[doc = "Supply this in place of the provider to share one allowance across a recipe."]
pub struct Metered<Provider> {
  pub provider: Provider,
  pub calls_left: u32,
  pub copy_bytes_left: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure<E> {
  CallsExhausted,
  CopyBytesExhausted,
  Provider(E),
}

impl<Provider> Metered<Provider> {
  fn admit<E>(&mut self, input: &[u8]) -> Result<(), Failure<E>> {
    let calls = self
      .calls_left
      .checked_sub(1)
      .ok_or(Failure::CallsExhausted)?;
    let bytes = u64::try_from(input.len()).map_err(|_| Failure::CopyBytesExhausted)?;
    let remaining = self
      .copy_bytes_left
      .checked_sub(bytes)
      .ok_or(Failure::CopyBytesExhausted)?;

    self.calls_left = calls;
    self.copy_bytes_left = remaining;
    Ok(())
  }
}

#[doc = "Reserve one call at execution time for an operation that borrows its inputs."]
#[must_use = "the allowance is charged only when the effect runs"]
pub fn call<Value, Error, Provider>(
  work: impl Effect<Value, Error, Provider>,
) -> impl Effect<Value, Failure<Error>, Metered<Provider>> {
  move |meter: &mut Metered<Provider>| {
    meter.admit(&[])?;
    work.run(&mut meter.provider).map_err(Failure::Provider)
  }
}

#[doc = "Reserve a call and one copy before constructing the operation on the same input."]
#[must_use = "the allowance is charged only when the effect runs"]
pub fn copying<'input, Value, Error, Provider, Work>(
  input: &'input [u8],
  make: impl FnOnce(&'input [u8]) -> Work,
) -> impl Effect<Value, Failure<Error>, Metered<Provider>>
where
  Work: Effect<Value, Error, Provider>,
{
  move |meter: &mut Metered<Provider>| {
    meter.admit(input)?;
    make(input)
      .run(&mut meter.provider)
      .map_err(Failure::Provider)
  }
}
