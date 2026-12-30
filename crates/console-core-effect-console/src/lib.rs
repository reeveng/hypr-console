//! Write a line to the program's supplied console.

#![no_std]
#![forbid(unsafe_code)]

use console_core_state_machine::portable::Effect;

pub trait Console {
  type Error;

  fn print(&mut self, line: &str) -> Result<(), Self::Error>;
}

#[must_use = "run the effect to print the line"]
pub fn print<P: Console + ?Sized>(line: &str) -> impl Effect<(), P::Error, P> {
  move |provider: &mut P| provider.print(line)
}
