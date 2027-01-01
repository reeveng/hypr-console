//! Session entry, compositor selection and shared restore arguments.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::string::String;
use console_core_arguments::{Flag, Takes};
use console_core_never::Never;

pub const DESKTOP_ENTRY: &str = "console.desktop";

pub trait LoginBackend {
  fn next_entry(&mut self) -> Result<String, Never>;
}

pub const APPLICATION: &str = "resume";
pub const SAVE_EVERY: Flag = Flag {
  spelling: "--save-interval",
  takes: Takes::Value("SECONDS"),
  about: "how long between two saves, and never nought",
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, console_core_words::Words)]
#[schema(word)]
pub enum Backend {
  #[words(word = "hyprland")]
  Hyprland,
  #[words(word = "console")]
  Console,
}
