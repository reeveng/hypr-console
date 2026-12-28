//! What a program decided, said without being carried out.
//! `console_input_controller::effect` is where this was written once already,
//! for one daemon, and it is the most reliable thing in this tree. What is here
//! is the same move made for every program: a decision that is a value can be
//! compared, printed, kept in a list and asserted on, and none of those are
//! things a decision that has already happened can be.  There is a second
//! reason no one wrote down until confinement was being argued about. A program
//! that says what it wants done rather than doing it is a program whose effects
//! can be held against a declaration *before* they are carried out, which makes
//! the loop that carries them out the one thing that has to be trusted instead
//! of every program. That is free once the programs are functions, and it is
//! the only path to confining the bar -- which needs to start whatever a person
//! chose, and so cannot be given a narrow enough list of its own.
//! [`Effect::Stream`] is [`Effect::Run`] with nothing between the program and the
//! screen. The difference is not tidiness: `just ready` and a cargo build over
//! ssh are minutes long, and a run whose output is captured is a run that
//! shows a person nothing until it has finished. What comes back is how it
//! went and no words, because the words already went somewhere a program
//! cannot read them.
//!
//! [`Effect::Fork`] is [`Effect::Run`] without the wait. A run is finished
//! before the next effect of its turn is carried out, and programs lean on
//! that: recovery reads a setting, sets it and restarts a unit in one turn, and
//! in no other order. But a loop waiting on a run hears nothing else while it
//! waits, and a daemon whose `busctl` is waiting on a service that is not on
//! the bus yet is deaf for as long as it waits. A fork is started and the turn
//! goes on. Its reply carries the job key, and the runtime cancels and reaps
//! any remaining forks when the program ends. [`Effect::Spawn`] starts an
//! independent application and has no reply.
//!
//! A [`Job`] is the program's key for a fork. Owners can number their work
//! independently, and a key can be reused after its completion. The runtime
//! identifies each launch separately. [`Effect::Interrupt`] addresses a job by
//! owner and ID. The first request asks the child to stop and the next insists.
//! An interrupted job still replies, and interruption preserves a successful
//! exit. A job that has already reported completion can no longer be interrupted.
//!
//! There is no deadline on a fork. A program that will not wait past a moment
//! subscribes to a `Timer` for it and interrupts what is still in flight when
//! that falls due, which is a decision in its transcript rather than a number
//! in a loop; a command with a timeout of its own (`curl --max-time`) says it
//! there first.
//!
//! [`Effect::Prompt`] is the one effect here that waits on a person. It is a
//! question at the terminal of whoever started the program, and the answer is
//! a [`Choice`] rather than a line: a program that reads what someone typed is
//! a program with a parser in it, and every use of this so far wanted yes or
//! no. [`Prompt::default`] is what an empty line means, which is the
//! difference between `[y/N]` and `[Y/n]` and is the only part of the prompt
//! that decides anything.

use crate::message_storage::{self, Owned, Words};
use alloc::string::{String, ToString};

use console_core_bytes::Bytes;
use console_core_external_programs::Program;
use console_core_internal_programs::InternalProgram;
use console_core_never::Never;
use console_core_state_machine::portable;
use console_core_state_machine::{EffectDependencies, Service};

use crate::FilePath;
use crate::event::Choice;
use crate::subscription::Subscription;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect<F> {
  Run(Command),
  Stream(Command),
  Fork(Fork),
  Interrupt(Task),
  Prompt(Prompt),
  Spawn(Command),
  Subscribe(Subscription),
  Unsubscribe(Subscription),
  Write(FileWrite),
  Notify(Notification),
  Print(String),
  Stop(Exit),
  Custom(F),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EffectKind {
  Run,
  Stream,
  Fork,
  Interrupt,
  Prompt,
  Spawn,
  Subscribe,
  Unsubscribe,
  Write,
  Notify,
  Print,
  Stop,
  Custom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Task {
  pub owner: JobOwner,
  pub id: JobId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct JobOwner(pub &'static str);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct JobId(pub u64);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fork {
  pub job: Task,
  pub command: Command,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command<Arguments = Words> {
  pub program: Executable,
  pub arguments: Arguments,
}

impl<F> Effect<F> {
  pub const fn kind(&self) -> Result<EffectKind, Never> {
    match self.running_kind() {
      Ok(Some(kind)) => Ok(kind),
      Ok(None) => match self.asked_kind() {
        Ok(Some(kind)) => Ok(kind),
        Ok(None) => self.shown_kind(),
      },
    }
  }

  const fn running_kind(&self) -> Result<Option<EffectKind>, Never> {
    Ok(match self {
      Effect::Run(_) => Some(EffectKind::Run),
      Effect::Stream(_) => Some(EffectKind::Stream),
      Effect::Fork(_) => Some(EffectKind::Fork),
      Effect::Interrupt(_) => Some(EffectKind::Interrupt),
      Effect::Prompt(_)
      | Effect::Spawn(_)
      | Effect::Subscribe(_)
      | Effect::Unsubscribe(_)
      | Effect::Write(_)
      | Effect::Notify(_)
      | Effect::Print(_)
      | Effect::Stop(_)
      | Effect::Custom(_) => None,
    })
  }

  const fn asked_kind(&self) -> Result<Option<EffectKind>, Never> {
    Ok(match self {
      Effect::Prompt(_) => Some(EffectKind::Prompt),
      Effect::Spawn(_) => Some(EffectKind::Spawn),
      Effect::Subscribe(_) => Some(EffectKind::Subscribe),
      Effect::Unsubscribe(_) => Some(EffectKind::Unsubscribe),
      Effect::Run(_)
      | Effect::Stream(_)
      | Effect::Fork(_)
      | Effect::Interrupt(_)
      | Effect::Write(_)
      | Effect::Notify(_)
      | Effect::Print(_)
      | Effect::Stop(_)
      | Effect::Custom(_) => None,
    })
  }

  const fn shown_kind(&self) -> Result<EffectKind, Never> {
    match self {
      Effect::Write(_) => Ok(EffectKind::Write),
      Effect::Notify(_) => Ok(EffectKind::Notify),
      Effect::Print(_) => Ok(EffectKind::Print),
      Effect::Stop(_) => Ok(EffectKind::Stop),
      Effect::Custom(_)
      | Effect::Run(_)
      | Effect::Stream(_)
      | Effect::Fork(_)
      | Effect::Interrupt(_)
      | Effect::Prompt(_)
      | Effect::Spawn(_)
      | Effect::Subscribe(_)
      | Effect::Unsubscribe(_) => self.known_kind(),
    }
  }

  const fn known_kind(&self) -> Result<EffectKind, Never> {
    Ok(match self.running_kind() {
      Ok(Some(kind)) => kind,
      Ok(None) => match self.asked_kind() {
        Ok(Some(kind)) => kind,
        Ok(None) => EffectKind::Custom,
      },
    })
  }

  pub fn as_file_write(&self) -> Result<Option<&FileWrite>, Never> {
    Ok(match self {
      Effect::Write(writing) => Some(writing),
      Effect::Run(_)
      | Effect::Stream(_)
      | Effect::Fork(_)
      | Effect::Interrupt(_)
      | Effect::Prompt(_)
      | Effect::Spawn(_)
      | Effect::Subscribe(_)
      | Effect::Unsubscribe(_)
      | Effect::Notify(_)
      | Effect::Print(_)
      | Effect::Stop(_)
      | Effect::Custom(_) => None,
    })
  }

  pub fn as_spawn(&self) -> Result<Option<&Command>, Never> {
    Ok(match self {
      Effect::Spawn(runs) => Some(runs),
      Effect::Run(_)
      | Effect::Stream(_)
      | Effect::Fork(_)
      | Effect::Interrupt(_)
      | Effect::Prompt(_)
      | Effect::Write(_)
      | Effect::Subscribe(_)
      | Effect::Unsubscribe(_)
      | Effect::Notify(_)
      | Effect::Print(_)
      | Effect::Stop(_)
      | Effect::Custom(_) => None,
    })
  }
}

impl<F: EffectDependencies> Effect<F> {
  fn process_services(&self) -> Result<Option<&'static [Service]>, Never> {
    Ok(match self {
      Self::Run(_) | Self::Fork(_) | Self::Interrupt(_) | Self::Spawn(_) => {
        Some(&[Service::Process])
      }
      Self::Stream(_) => Some(&[Service::Process, Service::Console]),
      Self::Prompt(_)
      | Self::Subscribe(_)
      | Self::Unsubscribe(_)
      | Self::Write(_)
      | Self::Notify(_)
      | Self::Print(_)
      | Self::Stop(_)
      | Self::Custom(_) => None,
    })
  }

  fn other_services(&self) -> Result<&'static [Service], Never> {
    match self.desk_services() {
      Ok(Some(services)) => Ok(services),
      Ok(None) => self.io_services(),
    }
  }

  fn desk_services(&self) -> Result<Option<&'static [Service]>, Never> {
    Ok(match self {
      Self::Prompt(_) => Some(&[Service::Terminal]),
      Self::Subscribe(Subscription::Timer(_) | Subscription::Once(_))
      | Self::Unsubscribe(Subscription::Timer(_) | Subscription::Once(_)) => {
        Some(&[Service::Clock])
      }
      Self::Subscribe(Subscription::EventGroup(_))
      | Self::Unsubscribe(Subscription::EventGroup(_)) => Some(&[Service::Events]),
      Self::Write(_) => Some(&[Service::FileSystem]),
      Self::Run(_)
      | Self::Stream(_)
      | Self::Fork(_)
      | Self::Interrupt(_)
      | Self::Spawn(_)
      | Self::Notify(_)
      | Self::Print(_)
      | Self::Stop(_)
      | Self::Custom(_) => None,
    })
  }

  fn io_services(&self) -> Result<&'static [Service], Never> {
    match self {
      Self::Notify(_) => Ok(&[Service::Notifications]),
      Self::Print(_) => Ok(&[Service::Console]),
      Self::Stop(_) => Ok(&[]),
      Self::Custom(effect) => effect.services(),
      Self::Run(_)
      | Self::Stream(_)
      | Self::Fork(_)
      | Self::Interrupt(_)
      | Self::Spawn(_)
      | Self::Prompt(_)
      | Self::Subscribe(_)
      | Self::Unsubscribe(_)
      | Self::Write(_) => self.delegated_services(),
    }
  }

  fn delegated_services(&self) -> Result<&'static [Service], Never> {
    match self.desk_services() {
      Ok(Some(services)) => Ok(services),
      Ok(None) => match self.process_services() {
        Ok(Some(services)) => Ok(services),
        Ok(None) => Ok(&[]),
      },
    }
  }
}

impl<F: EffectDependencies> EffectDependencies for Effect<F> {
  fn services(&self) -> Result<&'static [Service], Never> {
    match self.process_services() {
      Ok(Some(services)) => Ok(services),
      Ok(None) => self.other_services(),
    }
  }
}

impl Command {
  pub fn external(program: Program, arguments: &[&str]) -> Result<Self, Never> {
    let request = message_storage::command(Executable::External(program), arguments);
    portable::Effect::run(request, &mut Owned)
  }

  pub fn internal(program: InternalProgram, arguments: &[&str]) -> Result<Self, Never> {
    let request = message_storage::command(Executable::Internal(program), arguments);
    portable::Effect::run(request, &mut Owned)
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Executable {
  External(Program),
  Internal(InternalProgram),
}

impl Executable {
  pub const fn name(self) -> Result<&'static str, Never> {
    match self {
      Executable::External(program) => program.name(),
      Executable::Internal(program) => program.name(),
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prompt {
  pub message: String,
  pub default: Choice,
}

impl Prompt {
  pub fn unless(message: &str, default: Choice) -> Result<Self, Never> {
    Ok(Prompt {
      message: message.to_string(),
      default,
    })
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileWrite {
  pub path: FilePath,
  pub contents: Bytes,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notification {
  pub summary: String,
  pub body: Option<String>,
}

impl Notification {
  pub fn of(summary: &str) -> Result<Self, Never> {
    Ok(Notification {
      summary: summary.to_string(),
      body: None,
    })
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Exit {
  Success,
  Failure(String),
}

#[cfg(test)]
mod tests {
  use alloc::vec;
  use console_core_time::Duration;

  use console_core_state_machine::Transition;

  use super::*;
  use crate::{EventGroup, Timer};

  struct Redraw;

  impl EffectDependencies for Redraw {
    fn services(&self) -> Result<&'static [Service], Never> {
      Ok(&[Service::Display])
    }
  }

  #[test]
  fn a_transition_combines_shared_and_custom_requirements() {
    let Ok(command) = Command::external(Program::True, &[]);
    let timer = Timer {
      name: "refresh",
      interval: Duration::from_secs(1),
    };
    let Ok(turn) = Transition::new(
      (),
      vec![
        Effect::Stream(command),
        Effect::Subscribe(Subscription::Once(timer)),
        Effect::Unsubscribe(Subscription::Timer(timer)),
        Effect::Subscribe(Subscription::EventGroup(EventGroup::Compositor)),
        #[cfg(feature = "std")]
        Effect::Write(FileWrite {
          path: FilePath::from("example"),
          contents: Bytes::default(),
        }),
        Effect::Custom(Redraw),
        Effect::Stop(Exit::Success),
      ],
    );
    let Ok(services) = turn.services();
    assert_eq!(
      services,
      [
        Service::Process,
        Service::Console,
        Service::Clock,
        Service::Events,
        #[cfg(feature = "std")]
        Service::FileSystem,
        Service::Display,
      ]
      .into_iter()
      .collect()
    );
  }
}
