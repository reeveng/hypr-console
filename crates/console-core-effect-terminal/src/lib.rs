//! Borrow input, output or a typed prompt independently. The provider checks
//! live access and bounds each call by its deadline or readiness policy.

#![no_std]
#![forbid(unsafe_code)]

use console_core_effect_platform_error::{ArgumentError, Classify, PlatformError};
use console_core_state_machine::portable::Effect;
pub use console_core_state_machine::prompt::Answer;

pub trait Terminal<Prompt, Choice, Correction> {
  type Error;

  fn prompt(&mut self, question: &Prompt) -> Result<Answer<Choice, Correction>, Self::Error>;
}

#[must_use = "run the effect to ask for a choice"]
pub fn prompt<Prompt, Choice, Correction, P: Terminal<Prompt, Choice, Correction> + ?Sized>(
  question: &Prompt,
) -> impl Effect<Answer<Choice, Correction>, P::Error, P> {
  move |provider: &mut P| provider.prompt(question)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line<'buffer> {
  Text(&'buffer str),
  Quit,
  End,
}

impl<'buffer, Correction> From<Line<'buffer>> for Answer<&'buffer str, Correction> {
  fn from(line: Line<'buffer>) -> Self {
    match line {
      Line::Text(text) => Self::Chosen(text),
      Line::Quit => Self::Cancelled,
      Line::End => Self::Ended,
    }
  }
}

pub trait Input {
  type Error: Classify;

  #[doc = "Return a complete UTF-8 line borrowed from the supplied buffer, without its ending."]
  #[doc = "Empty text is a line. Reject oversized input without accepting a truncated choice."]
  fn read_line<'buffer>(
    &mut self,
    buffer: &'buffer mut [u8],
  ) -> Result<Line<'buffer>, Self::Error>;
}

#[must_use = "read at most one line when the effect runs"]
pub fn read_line<'buffer, P: Input + ?Sized>(
  buffer: &'buffer mut [u8],
) -> impl Effect<Line<'buffer>, PlatformError<P::Error>, P> {
  move |terminal: &mut P| {
    let input = buffer;

    match input {
      [] => Err(PlatformError::BadArgument {
        module: "Terminal",
        method: "read_line",
        reason: ArgumentError::EmptyBuffer,
      }),
      [_, ..] => terminal
        .read_line(input)
        .map_err(|source| PlatformError::from(("Terminal", "read_line", source))),
    }
  }
}

pub trait Output {
  type Error: Classify;

  #[doc = "Display exactly the supplied text. On error some bytes may already be visible."]
  fn display(&mut self, text: &str) -> Result<(), Self::Error>;
}

#[must_use = "submit the borrowed text once without adding a newline or retrying"]
pub fn display<P: Output + ?Sized>(text: &str) -> impl Effect<(), PlatformError<P::Error>, P> {
  move |terminal: &mut P| {
    terminal
      .display(text)
      .map_err(|source| PlatformError::from(("Terminal", "display", source)))
  }
}
