//! Requests for work with a lifetime independent of the program that starts it.

use alloc::string::String;
pub use console_core_effect::Pausable;
pub use console_core_effect::pausable::{Activity, Control, Key};
use console_core_never::Never;
use console_core_state_machine::{EffectDependencies, Service};

use crate::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Name(pub &'static str);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Id(pub u128);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
  Succeeded,
  Failed,
  Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
  Idle,
  Running(Option<Id>),
  Finished { id: Id, outcome: Outcome },
}

#[doc = "Only operations with a safe restart strategy can be scheduled across sessions."]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Work {
  Download {
    media: Media,
    url: String,
    title: String,
  },
  ConvertMusic,
  AnalyzeMusic,
  Artwork {
    album: String,
    lookup: String,
  },
  File {
    path: String,
    operation: FileOperation,
  },
  DictationModel,
  DictationEngine,
  BrowserDownload {
    id: String,
    address: String,
    filename: String,
  },
  Install {
    package: String,
    title: String,
  },
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum FileOperation {
  ConvertFolder,
  RenderWallpaper,
  Extract { folder: String },
  Copy { into: String },
  Move { into: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Media {
  Audio,
  Video,
  Book,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
  Pausable(Pausable<Work>),
  Batch(alloc::vec::Vec<Work>),
  Start { job: Name, command: Command },
  Stop(Name),
  StopRun { job: Name, id: Id },
}

impl EffectDependencies for Action {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::FileSystem, Service::Process])
  }
}
