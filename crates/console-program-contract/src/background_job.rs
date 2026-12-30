//! Requests for work with a lifetime independent of the program that starts it.

pub mod lifecycle;

use crate::message_storage::{OwnedBatch, OwnedText, Words};
pub use crate::pausable::{Activity, Control, Intent, Key, Pausable};
use console_core_never::Never;
use console_core_state_machine::{EffectDependencies, Service};

use crate::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Name(pub &'static str);

pub const MUSIC: Name = Name("music-library-conversion");

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum JobRun {}

pub type Id = console_core_universally_unique_identifiers::Uuid<JobRun>;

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

impl From<Status> for Activity {
  fn from(status: Status) -> Self {
    match status {
      Status::Running(_) => Self::Running,
      Status::Idle | Status::Finished { .. } => Self::Idle,
    }
  }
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

#[doc = "Shared by the panel, scheduler and service exit helper. A running installation cannot be managed, and interrupted file work needs its own worker pool."]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WorkPolicy {
  Local,
  Network,
  Installation,
  File,
}

impl From<&Work> for WorkPolicy {
  fn from(work: &Work) -> Self {
    match work {
      Work::BuiltIn(BuiltInJob::AnalyzeMusic | BuiltInJob::ConvertMusic) => Self::Local,
      Work::Download(_)
      | Work::Artwork { .. }
      | Work::BuiltIn(BuiltInJob::DictationModel | BuiltInJob::DictationEngine) => Self::Network,
      Work::Install { .. } => Self::Installation,
      Work::File { .. } => Self::File,
    }
  }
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
