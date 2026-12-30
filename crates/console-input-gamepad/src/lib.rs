//! A Legion Go you can press, on a machine that is not one.
//!
//! One fault for the whole crate, because one press walks all of it. A word in
//! a script names a button, a button is looked up in the vocabulary, a profile
//! says where it goes, and a device made through uinput is what it arrives on
//! -- so a press that fails fails at one of those four, and `GamepadError` is
//! which. What each of them used to say is the `Display` arm, so the emulator
//! prints the sentence it always printed and a caller that wants to tell a
//! word no one knows from a device this machine would not make now can.

use console_core_never::Never;

pub mod allowing;
pub mod axis;
mod bounded;
pub mod capture;
pub mod devices;
pub mod finding;
pub mod front;
pub mod go;

pub mod profile;
pub mod router;
pub mod routing;
pub mod script;
pub mod targets;
pub mod uinput;
pub mod vocabulary;

pub mod world;

console_core_failures::failure! {
  #[derive(Debug)]
  pub enum GamepadError {
    Capture(fault: serde_json::Error) => "the capture does not parse: {fault}",
    CaptureTooLarge(limit: u32) => "the capture exceeds {limit} bytes",
    NoAxis(role: String, code: u16) => "{role} has no axis {code}",
    Device(fault: console_operating_system::input::Unmade) => fault,
    ListNodes(fault: std::io::Error) => "the device's nodes would not be listed: {fault}",
    NotAKeyName(name: String) => "not a key name: {name:?}",
    NoSuchKey(name: String) => "no such key: {name:?}",
    NoSuchButton(spoken: String) => ("no button called {spoken:?}; try one of {}", {
      let Ok(names) = button_names();
      names
    }),
    NoMouseButton(name: String) => "no mouse button called {name:?}",
    NoPadButton(name: String) => "no pad button called {name:?}",
    NotOneCode(kind: profile::Kind, name: String) => "{kind:?} does not arrive as one code: {name:?}",
    NoSuchProfile(name: String, every: Vec<String>) =>
      ("no profile called {name:?}; there is {}", every.join(", ")),
    NoThumbstick(which: String) => "no thumbstick called {which:?}",
    NoTrigger(which: String) => "no trigger called {which:?}",
    InvalidProfileName(at: std::path::PathBuf) => ("{} has a non-UTF-8 file name", at.display()),
    Read(at: std::path::PathBuf, fault: std::io::Error) =>
      ("{} could not be read: {fault}", at.display()),
    #[cfg(feature = "read")]
    Parse(at: std::path::PathBuf, fault: serde_yaml_ng::Error) =>
      ("{} does not parse: {fault}", at.display()),
    NotANumber(word: String) => "{word:?} is not a number",
    NotFound(what: &'static str) => "no {what}",
    NoSuchStep(other: String) => "no such thing as {other:?}",
    AtLine(number: u32, fault: Box<GamepadError>) => "line {number}: {fault}",
  }
}

fn button_names() -> Result<String, Never> {
  let mut every: Vec<&str> = vocabulary::Button::SPOKEN_SCHEMA_VARIANTS
    .iter()
    .map(|row| row.encoded)
    .collect();
  every.sort_unstable();
  Ok(every.join(", "))
}

impl std::error::Error for GamepadError {}
