//! One stopped recording per run. Its driver owns the file until cleanup.
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Transcript {
  Preparing,
  Transcribing,
  Delivering,
  Cleaning,
  Finished,
}

pub(super) enum Reply {
  Ready,
  Text(String),
  Failed,
  Delivered,
  Cleaned,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Task {
  Prepare,
  Transcribe,
  Silence,
  Type(String),
  Clean,
}

impl Task {
  fn delivery(words: String) -> Result<Self, Never> {
    Ok(match words.len() {
      0 => Self::Silence,
      1.. => Self::Type(words),
    })
  }
}

impl EffectDependencies for Task {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Prepare => &[
        Service::FileSystem,
        Service::Process,
        Service::Network,
        Service::Notifications,
        Service::Console,
      ],
      Self::Transcribe => &[
        Service::FileSystem,
        Service::Process,
        Service::Notifications,
        Service::Clock,
        Service::Console,
      ],
      Self::Silence => &[Service::Notifications, Service::Clock, Service::Console],
      Self::Type(_) => &[
        Service::Input,
        Service::Process,
        Service::Notifications,
        Service::Clock,
        Service::Console,
      ],
      Self::Clean => &[Service::FileSystem, Service::Clock, Service::Console],
    })
  }
}

#[doc = "Reject unknown services."]
#[doc = "Owner = dictation driver"]
#[doc = "Lifetime = 1 recording through cleanup"]
#[doc = "Cost = 1 task per stage"]
#[doc = "Failure = Clean temporary data after preparation or transcription failure"]
#[doc = "Recovery = Prepare a fresh recording"]
#[doc = "Late events = Only the pending stage accepts a response"]
#[doc = "Authorize Initialize by dictation caller -> Prepare"]
#[doc = "Authorize Cleaned by cleanup driver -> none"]
#[doc = "Authorize Delivered by input driver -> Clean"]
#[doc = "Authorize Failed by task driver -> Clean"]
#[doc = "Authorize Ready by preparation driver -> Transcribe"]
#[doc = "Authorize Text by transcriber -> Silence, Type"]
impl SingleEffectMachine for Transcript {
  type Input = ();
  type State = Self;
  type Request = Reply;
  type Effect = Task;

  fn initialize(_: &(), _: Option<Self>) -> Result<SingleTransition<Self, Task>, Never> {
    Ok(SingleTransition {
      state: Self::Preparing,
      effect: Some(Task::Prepare),
    })
  }

  fn handle(state: Self, reply: Reply) -> Result<SingleTransition<Self, Task>, Never> {
    let (next, effect) = match (state, reply) {
      (Self::Preparing, Reply::Ready) => (Self::Transcribing, Some(Task::Transcribe)),
      (Self::Transcribing, Reply::Text(words)) => {
        let Ok(deliver) = Task::delivery(words);
        (Self::Delivering, Some(deliver))
      }
      (Self::Preparing | Self::Transcribing, Reply::Failed)
      | (Self::Delivering, Reply::Delivered) => (Self::Cleaning, Some(Task::Clean)),
      (Self::Cleaning, Reply::Cleaned) => (Self::Finished, None),
      _ => (state, None),
    };
    Ok(SingleTransition {
      state: next,
      effect,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn failed_model_or_recognition_cleans_once_without_typing() {
    for state in [Transcript::Preparing, Transcript::Transcribing] {
      let Ok(failed) = Transcript::handle(state, Reply::Failed);
      assert_eq!(failed.effect, Some(Task::Clean));
      let Ok(done) = Transcript::handle(failed.state, Reply::Cleaned);
      let Ok(late) = Transcript::handle(done.state, Reply::Text("late".to_owned()));
      assert_eq!(late.state, Transcript::Finished);
      assert_eq!(late.effect, None);
    }
  }

  #[test]
  fn only_recognized_speech_is_typed() {
    for (words, task) in [
      ("", Task::Silence),
      ("hello", Task::Type("hello".to_owned())),
    ] {
      let Ok(start) = Transcript::initialize(&(), None);
      assert_eq!(start.effect, Some(Task::Prepare));
      let Ok(ready) = Transcript::handle(start.state, Reply::Ready);
      assert_eq!(ready.effect, Some(Task::Transcribe));
      let Ok(heard) = Transcript::handle(ready.state, Reply::Text(words.to_owned()));
      assert_eq!(heard.effect, Some(task));
      let Ok(delivered) = Transcript::handle(heard.state, Reply::Delivered);
      assert_eq!(delivered.effect, Some(Task::Clean));
    }
  }
}
