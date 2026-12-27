//! What was open when the desktop went away, put back, and kept current.
//!
//! A fork of `hyprsession`, carried here as source rather than as a binary
//! because it is the only program on this device that closes other people's
//! windows and it should be readable by whoever has to trust it.
//! `crates/console-manifest-publish/papers/forks.md` says where it came from and
//! what the fork changed; this is what the port changed.
//!
//! Everything that talks to the compositor goes through `console-compositor`.
//! The fork opened the IPC socket itself and had a second copy of where that
//! socket lives, and it read the event socket's words in its own vocabulary --
//! which is the third and fourth copy of a thing this tree keeps in one place.
//! `console_compositor::stirred` is where those words are now, and this crate
//! spells only what a *session* means by them.
//!
//! What upstream still has open, this answers rather than works around. A
//! special workspace is known by the name it was given and not by the number
//! -99, which is only ever the first of them. A window that floats comes back
//! at the size it had, and a tiled one is left where the layout puts it rather
//! than argued with in pixels. A session file that will not be read is a fault
//! and not a session with nothing in it, which is what turned one bad file into
//! a swept desktop. What is not answered is grouped windows: nothing on this
//! device groups any, a window's group is not something `console-compositor`
//! carries, and the dispatcher that would rebuild one takes a direction rather
//! than a window -- so it is a feature with a question inside it rather than a
//! fix someone is owed.
//!
//! Window recovery uses `/proc` to identify a terminal's shell and directory.
//! Foreground jobs belong to the running session. The hibernate command hands
//! that session to the kernel without saving or launching window commands.

use console_core_arguments::{Flag, Takes};

pub mod already;
pub mod ending;
pub mod hibernate;
pub mod lua;
pub mod session;
pub mod starting;
pub mod terminal;

pub const APPLICATION: &str = "resume";

struct LocalName<'a>(&'a str);

impl<'a> LocalName<'a> {
  fn read(name: &'a str) -> Result<Self, Unresumed> {
    let spelling = std::ffi::OsStr::new(name);
    let path = std::path::Path::new(spelling);

    match (path.file_name().cmp(&Some(spelling)), name.find('\0')) {
      (std::cmp::Ordering::Equal, None) => Ok(Self(name)),
      (std::cmp::Ordering::Equal, Some(_))
      | (std::cmp::Ordering::Less | std::cmp::Ordering::Greater, _) => {
        Err(Unresumed::InvalidName(name.to_owned()))
      }
    }
  }
}

impl AsRef<std::path::Path> for LocalName<'_> {
  fn as_ref(&self) -> &std::path::Path {
    std::path::Path::new(self.0)
  }
}

pub const SAVE_EVERY: Flag = Flag {
  spelling: "--save-interval",
  takes: Takes::Value("SECONDS"),
  about: "how long between two saves, and never nought",
};

#[derive(Debug)]
pub enum Unresumed {
  InvalidName(String),
  File(FileFailure),
  Process(ProcessFailure),
  Windows(WindowsFailure),
  Setup(SetupFailure),
}

impl std::fmt::Display for Unresumed {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Unresumed::InvalidName(name) => {
        write!(to, "session name {name:?} must be one path component")
      }
      Self::File(fault) => fault.fmt(to),
      Self::Process(fault) => fault.fmt(to),
      Self::Windows(fault) => fault.fmt(to),
      Self::Setup(fault) => fault.fmt(to),
    }
  }
}

#[derive(Debug)]
pub enum FileFailure {
  Making(std::path::PathBuf, std::io::Error),
  Unwritten(console_core_atomic_writes::Unwritten),
  Read(std::path::PathBuf, String),
  Unparsed(std::path::PathBuf, serde_json::Error),
  Removing(std::path::PathBuf, std::io::Error),
}

impl std::fmt::Display for FileFailure {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Self::Making(at, fault) => write!(to, "{}: making it: {fault}", at.display()),
      Self::Unwritten(fault) => write!(to, "{fault}"),
      Self::Read(at, fault) => {
        write!(to, "{}: reading it: {fault}", at.display())
      }
      Self::Unparsed(at, fault) => {
        write!(to, "{}: reading it: {fault}", at.display())
      }
      Self::Removing(at, fault) => {
        write!(to, "{}: removing it: {fault}", at.display())
      }
    }
  }
}

#[derive(Debug)]
pub enum ProcessFailure {
  Unsaid(String, std::io::Error),
  SaidNothing(String),
  Untitled(String),
  WindowCommands(console_concurrency::Error),
}

impl std::fmt::Display for ProcessFailure {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Self::Unsaid(at, fault) => write!(to, "{at}: {fault}"),
      Self::SaidNothing(at) => write!(to, "{at}: it is empty"),
      Self::Untitled(at) => write!(to, "{at}: it points at nothing with a name"),
      Self::WindowCommands(fault) => write!(to, "reading open window commands: {fault}"),
    }
  }
}

#[derive(Debug)]
pub enum WindowsFailure {
  Query(console_compositor::HyprctlError),
  StillOpen,
  WindowCheckpoint,
  Ending(String),
}

impl std::fmt::Display for WindowsFailure {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Self::Query(fault) => write!(to, "{fault}"),
      Self::StillOpen => write!(
        to,
        "something would not close, so what was saved is not put back"
      ),
      Self::WindowCheckpoint => write!(to, "could not save the open windows"),
      Self::Ending(why) => write!(to, "ending the session: {why}"),
    }
  }
}

#[derive(Debug)]
pub enum SetupFailure {
  NoSetup(std::path::PathBuf),
  NoDisplays,
  DisplaysChanged,
  ApplyingSetup(String),
}

impl std::fmt::Display for SetupFailure {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Self::NoSetup(at) => {
        write!(to, "{}: no setup for the connected displays", at.display())
      }
      Self::NoDisplays => write!(to, "there are no active displays to save"),
      Self::DisplaysChanged => {
        write!(to, "the connected displays changed during the operation")
      }
      Self::ApplyingSetup(fault) => write!(to, "restoring the display setup: {fault}"),
    }
  }
}

impl std::error::Error for Unresumed {}

impl From<console_compositor::HyprctlError> for Unresumed {
  fn from(fault: console_compositor::HyprctlError) -> Self {
    Unresumed::Windows(WindowsFailure::Query(fault))
  }
}
