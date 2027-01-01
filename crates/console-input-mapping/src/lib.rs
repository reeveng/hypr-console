//! Where the buttons are moved, on a device that is not the one this grew on.
//!
//! Every default in this repository is written in a Legion Go's words. Five of
//! them -- the four paddles and Legion right -- name nothing on an ordinary
//! pad, and the menu, closing, dictation, the screenshot and the settings sit
//! on all five. On such a device this desktop installs, works, and has five
//! promises it cannot keep, which is what `console check` says and what the
//! notification after an apply says.
//!
//! This is where someone answers. One row per thing the desktop does, what
//! plays it now beside it, and moving one is pressing the button you want it
//! on -- with a trigger held first, if you want it on a layer. NoOne holding
//! a handheld knows which paddle `RightPaddle3` is, and a list of names is the
//! worse screen for the same question.
//!
//! `rows` is the screen and has never seen a machine. `mapping-panel` is the
//! screen with one, and `console-input-binding-prompt` captures the shortcut.

pub mod capture;
pub mod card;
pub mod rows;
pub mod table;
pub mod update;

pub use card::{COMMAND, WHO, card, door};

console_core_failures::failure! {
  #[derive(Debug)]
  pub enum Unmapped {
    NoOnes => "can't identify this controller",
    Defaults(fault: console_input_bindings::Unbound) => "encoding default shortcuts: {fault}",
    InvalidWorkspaceName =>
      "Enter a separate special workspace name. Quick Workspace has its own shortcut row.",
    Holding(at: std::path::PathBuf, fault: std::io::Error) => ("{}: {fault}", at.display()),
    Locking(at: std::path::PathBuf, fault: std::io::Error) =>
      ("locking {}: {fault}", at.display()),
    Reading(at: std::path::PathBuf, said: String) => ("reading {}: {said}", at.display()),
    Decoding(at: std::path::PathBuf, said: console_input_bindings::Unbound) =>
      ("reading {}: {said}", at.display()),
    Encoding(at: std::path::PathBuf, said: console_input_bindings::Unbound) =>
      ("writing {}: {said}", at.display()),
    Writing(said: console_operating_system_atomic_writes::Unwritten) => "{said}",
  }
}

impl std::error::Error for Unmapped {}
