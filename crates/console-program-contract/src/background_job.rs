//! Requests for work with a lifetime independent of the program that starts it.

use crate::message_storage::{OwnedBatch, OwnedText, Words};
pub use crate::pausable::{Activity, Control, Intent, Key, Pausable};
use console_core_never::Never;
use console_core_state_machine::{EffectDependencies, Service};

use crate::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Name(pub &'static str);

pub const MUSIC: Name = Name("music-library-conversion");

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
pub enum Work<Text = OwnedText> {
  Download(DownloadJob<Text>),
  BuiltIn(BuiltInJob),
  Artwork {
    album: Text,
    lookup: Text,
  },
  File {
    path: Text,
    operation: FileOperation<Text>,
  },
  Install {
    package: Text,
    title: Text,
  },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum BuiltInJob {
  ConvertMusic,
  AnalyzeMusic,
  DictationModel,
  DictationEngine,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum DownloadJob<Text = OwnedText> {
  Media {
    media: Media,
    url: Text,
    title: Text,
  },
  Browser {
    id: Text,
    address: Text,
    filename: Text,
  },
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum FileOperation<Text = OwnedText> {
  ConvertFolder,
  RenderWallpaper,
  Extract { folder: Text },
  Copy { into: Text },
  Move { into: Text },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Media {
  Audio,
  Video,
  Book,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action<Text = OwnedText, Batch = OwnedBatch<Text>, Arguments = Words> {
  Pausable(Pausable<Work<Text>>),
  Batch(Batch),
  Start {
    job: Name,
    command: Command<Arguments>,
  },
  Stop(Name),
  StopRun {
    job: Name,
    id: Id,
  },
}

impl<Text, Batch, Arguments> EffectDependencies for Action<Text, Batch, Arguments> {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::FileSystem, Service::Process])
  }
}
