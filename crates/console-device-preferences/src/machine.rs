//! A single operation owns one store reply. Reading and committing run
//! through the caller's store. Successful writes are observed by the relay
//! from disk, never published speculatively by the editor.

use crate::{Preference, Setting, Store, Unread};
use console_core_never::Never;
use console_core_schema::{Codec, Effect};
use console_core_state_machine::{
  EffectDependencies, Service, SingleEffectMachine, SingleTransition,
};
use std::io;

#[derive(Debug)]
pub enum Failure<E> {
  Invalid(E),
  Unread(Unread),
  NoLocation,
  InvalidAssignment,
  Unwritten(io::Error),
  UnexpectedReply,
}

enum Operation<'a, S: Codec<Encoded = str>> {
  Load(&'a Preference<S>),
  Save(&'a Preference<S>, &'a S::Value),
}

enum Phase<'a, S: Codec<Encoded = str>> {
  Loading(&'a Preference<S>),
  Saving(&'a S::Value),
  Finished(Result<S::Value, Failure<S::Error>>),
}

enum Work {
  Read(&'static str),
  Commit(&'static str, String),
}

impl EffectDependencies for Work {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Read(_) => &[
        Service::Configuration,
        Service::FileSystem,
        Service::Console,
      ],
      Self::Commit(..) => &[
        Service::Configuration,
        Service::FileSystem,
        Service::Console,
      ],
    })
  }
}

enum Reply {
  Loaded(Result<Option<String>, Unread>),
  Saved(io::Result<()>),
  NoLocation,
}

type Turn<'a, S> = SingleTransition<Phase<'a, S>, Work>;

fn finished<'a, S: Codec<Encoded = str>>(
  result: Result<S::Value, Failure<S::Error>>,
) -> Result<Turn<'a, S>, Never> {
  Ok(SingleTransition {
    state: Phase::Finished(result),
    effect: None,
  })
}

fn prepare<'a, S: Codec<Encoded = str>>(
  preference: &Preference<S>,
  value: &'a S::Value,
) -> Result<Turn<'a, S>, Never> {
  let text = match preference.schema.encode(value) {
    Ok(text) => text,
    Err(error) => return finished(Err(Failure::Invalid(error))),
  };
  let key = preference.key;
  let assignment = format!("{key}={text}");
  let Ok(parsed) = console_core_initialization_files::assignment(&assignment);

  match (
    parsed
      .as_ref()
      .map(|(name, raw)| (name.as_str(), raw.as_str()))
      == Some((key, text.as_str())),
    assignment.contains(['\n', '\r']),
  ) {
    (true, false) => Ok(SingleTransition {
      state: Phase::Saving(value),
      effect: Some(Work::Commit(key, text)),
    }),
    _ => finished(Err(Failure::InvalidAssignment)),
  }
}

struct ConfigurationMachine<'a, S: Codec<Encoded = str>>(core::marker::PhantomData<&'a S>);

#[doc = "Owner = one caller holding the store and preference"]
#[doc = "Lifetime = 1 synchronous store reply"]
#[doc = "Cost = 1 read or locked atomic write, plus one encoded value"]
#[doc = "Failure = reject invalid values before issuing work and return I/O errors to the caller"]
#[doc = "Recovery = a fresh operation rereads persisted state, no speculative value survives"]
#[doc = "Late events = private ordered interpreter cannot overlap replies, finished states ignore repeats"]
#[doc = "Authorize Initialize by caller -> Read, Commit"]
#[doc = "Authorize Loaded by store -> none"]
#[doc = "Authorize Saved by store -> none"]
#[doc = "Authorize NoLocation by store -> none"]
impl<'a, S: Codec<Encoded = str>> SingleEffectMachine for ConfigurationMachine<'a, S>
where
  S::Value: Clone,
{
  type State = Phase<'a, S>;
  type Input = Operation<'a, S>;
  type Request = Reply;
  type Effect = Work;

  fn initialize(
    input: &Self::Input,
    _previous: Option<Self::State>,
  ) -> Result<Turn<'a, S>, Never> {
    match input {
      Operation::Load(preference) => Ok(SingleTransition {
        state: Phase::Loading(preference),
        effect: Some(Work::Read(preference.key)),
      }),
      Operation::Save(preference, value) => prepare(preference, value),
    }
  }

  fn handle(state: Self::State, reply: Reply) -> Result<Turn<'a, S>, Never> {
    match (state, reply) {
      (Phase::Finished(done), _) => finished(done),
      (Phase::Loading(preference), Reply::Loaded(result)) => {
        let outcome = result.map_err(Failure::Unread).and_then(|raw| {
          preference
            .schema
            .decode_or(raw.as_deref(), preference.fallback.clone())
            .map_err(Failure::Invalid)
        });
        finished(outcome)
      }
      (Phase::Saving(next), Reply::Saved(result)) => {
        finished(result.map(|()| next.clone()).map_err(Failure::Unwritten))
      }
      (Phase::Saving(_), Reply::NoLocation) => finished(Err(Failure::NoLocation)),
      (Phase::Loading(_), Reply::Saved(_) | Reply::NoLocation)
      | (Phase::Saving(_), Reply::Loaded(_)) => finished(Err(Failure::UnexpectedReply)),
    }
  }
}

#[must_use = "interpret one schema operation against the supplied store"]
fn perform<T: Store>(work: Work) -> impl Effect<Reply, Never, T> {
  move |store: &mut T| {
    Ok(match work {
      Work::Read(key) => Reply::Loaded(crate::lookup(store, key)),
      Work::Commit(key, text) => {
        let Ok(at) = store.path();

        match at {
          Some(path) => Reply::Saved(store.try_set(&path, Setting { key, value: &text })),
          None => Reply::NoLocation,
        }
      }
    })
  }
}

#[must_use = "supply the store before issuing any work"]
fn execute<S: Codec<Encoded = str>, T: Store>(
  operation: Operation<'_, S>,
) -> impl Effect<S::Value, Failure<S::Error>, T>
where
  S::Value: Clone,
{
  move |store: &mut T| {
    let run = ConfigurationMachine::program(operation, None, 1, perform);

    match run.run(store) {
      Ok(Phase::Finished(outcome)) => outcome,
      Ok(Phase::Loading(_) | Phase::Saving(_)) | Err(_) => Err(Failure::UnexpectedReply),
    }
  }
}

impl<S: Codec<Encoded = str>> Preference<S>
where
  S::Value: Clone,
{
  #[must_use = "read and validate one preference"]
  pub fn load<T: Store>(&self) -> impl Effect<S::Value, Failure<S::Error>, T> {
    execute(Operation::Load(self))
  }

  #[must_use = "report the outcome of the validated store write"]
  pub fn save<'a, T: Store>(
    &'a self,
    value: &'a S::Value,
  ) -> impl Effect<S::Value, Failure<S::Error>, T> {
    execute(Operation::Save(self, value))
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_schema::{Choices, Integer, InvalidInteger, Variant};
  use std::path::{Path, PathBuf};

  const LEVEL: Preference<Integer> = Preference {
    key: "level",
    schema: Integer(0..=100),
    fallback: 50,
  };

  enum Access {
    ReadOnly,
    Writable,
  }

  struct Memory {
    file: String,
    access: Access,
    writes: Vec<String>,
  }

  impl Store for Memory {
    fn path(&mut self) -> Result<Option<PathBuf>, Never> {
      Ok(Some(PathBuf::from("defaults")))
    }

    fn read(&mut self, _: &Path) -> Result<String, Unread> {
      Ok(self.file.clone())
    }

    fn set(&mut self, _: &Path, setting: Setting<'_>) -> Result<(), Never> {
      self.writes.push(setting.key.to_owned());
      let Ok(updated) = crate::with_setting(&self.file, setting);
      self.file = updated;
      Ok(())
    }

    fn try_set(&mut self, at: &Path, setting: Setting<'_>) -> io::Result<()> {
      match self.access {
        Access::ReadOnly => Err(io::Error::from(io::ErrorKind::PermissionDenied)),
        Access::Writable => {
          let Ok(()) = self.set(at, setting);
          Ok(())
        }
      }
    }
  }

  #[test]
  fn refused_writes_leave_the_committed_value_intact_and_recover() {
    let mut store = Memory {
      file: String::from("level=40\nother=kept\n"),
      access: Access::ReadOnly,
      writes: Vec::new(),
    };
    let save = LEVEL.save(&70);
    assert!(store.writes.is_empty());
    assert!(matches!(save.run(&mut store), Err(Failure::Unwritten(_))));
    assert!(matches!(LEVEL.load().run(&mut store), Ok(40)));
    store.access = Access::Writable;
    assert!(matches!(
      LEVEL.save(&101).run(&mut store),
      Err(Failure::Invalid(InvalidInteger::OutOfRange))
    ));
    assert!(store.writes.is_empty());
    assert!(matches!(LEVEL.save(&70).run(&mut store), Ok(70)));
    assert_eq!(store.file, "level=70\nother=kept\n");
    assert_eq!(store.writes, ["level"]);
  }

  #[test]
  fn missing_invalid_and_unrepresentable_are_different() {
    let mut store = Memory {
      file: String::new(),
      access: Access::Writable,
      writes: Vec::new(),
    };
    assert!(matches!(LEVEL.load().run(&mut store), Ok(50)));
    store.file = String::from("level=invalid");
    assert!(matches!(
      LEVEL.load().run(&mut store),
      Err(Failure::Invalid(InvalidInteger::Syntax))
    ));
    assert_eq!(LEVEL.current().run(&mut store), Ok(50));
    let injected = Preference {
      key: "one",
      schema: Choices(&[Variant {
        encoded: "x\ntwo=y",
        value: 1,
      }]),
      fallback: 1,
    };
    assert!(matches!(
      injected.save(&1).run(&mut store),
      Err(Failure::InvalidAssignment)
    ));
    assert!(store.writes.is_empty());
  }

  #[test]
  fn mismatched_or_repeated_replies_never_issue_a_write() {
    let Ok(failed) =
      ConfigurationMachine::<Integer>::handle(Phase::Loading(&LEVEL), Reply::Saved(Ok(())));
    assert!(matches!(
      failed.state,
      Phase::Finished(Err(Failure::UnexpectedReply))
    ));
    assert!(failed.effect.is_none());
    let Ok(done) =
      ConfigurationMachine::<Integer>::handle(Phase::Finished(Ok(7)), Reply::NoLocation);
    assert!(matches!(done.state, Phase::Finished(Ok(7))));
    assert!(done.effect.is_none());
  }
}

#[cfg(kani)]
mod proofs {
  use super::*;
  use console_core_schema::Integer;

  #[kani::proof]
  fn a_failed_commit_cannot_become_success_from_a_late_reply() {
    let proposed: i32 = kani::any();
    let Ok(refused) =
      ConfigurationMachine::<Integer>::handle(Phase::Saving(&proposed), Reply::NoLocation);
    assert!(refused.effect.is_none());
    let Ok(late) = ConfigurationMachine::<Integer>::handle(refused.state, Reply::Saved(Ok(())));
    assert!(late.effect.is_none());
    assert!(matches!(
      late.state,
      Phase::Finished(Err(Failure::NoLocation))
    ));
  }
}
