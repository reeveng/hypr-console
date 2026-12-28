//! Compose the document save machine with delivery to a focused editor.
//! A write runs once on approval. Its receipt waits while the reader owns
//! focus. Successful replacement invalidates it before reopening the file.
//! A failed replacement leaves the original delivery available.
use console_core_state_machine::{Never, SingleEffectMachine, portable::Effect};
use console_operating_system_consoleos::files::document::{
  Action, Documents, Event, Phase, Receipt, Revision, Save,
};
use console_program_contract::configuration::Error;

#[derive(Clone, Copy)]
pub(super) enum Saving {
  Ready(Save),
  Waiting(Save, Result<Receipt, Error>),
}

pub(super) enum Input {
  Request(Revision),
  Approve,
  Deny,
  Resume,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Notice {
  Prompt,
  Switch,
  Confirm(Revision, Receipt),
  Denied,
  Unchanged,
}

impl Saving {
  pub(super) const NEW: Self = Self::Ready(Save::NEW);

  pub(super) fn phase(&self) -> Result<Phase, Never> {
    match self {
      Self::Ready(machine) | Self::Waiting(machine, _) => machine.phase(),
    }
  }

  pub(super) fn pending(&self) -> Result<Option<()>, Never> {
    let Ok(phase) = self.phase();

    match phase {
      Phase::Pending(_) => Ok(Some(())),
      Phase::Editing | Phase::Review(_) => Ok(None),
    }
  }

  #[must_use = "run against the editor's approved document capability"]
  pub(super) fn dispatch<D: Documents>(&mut self, input: Input) -> impl Effect<Notice, Error, D> {
    move |documents: &mut D| match (*self, input) {
      (Self::Waiting(machine, reply), Input::Resume) => {
        let late = delivery(machine, reply)?;
        self.advance(machine, late, documents)
      }
      (Self::Waiting(..), _) => Ok(Notice::Unchanged),
      (Self::Ready(machine), request) => self.ready(machine, request, documents),
    }
  }

  fn ready(
    &mut self,
    machine: Save,
    input: Input,
    disk: &mut impl Documents,
  ) -> Result<Notice, Error> {
    let event = match input {
      Input::Resume => return resume(machine),
      Input::Request(edit) => Event::Request(edit),
      Input::Approve => Event::AllowOnce,
      Input::Deny => Event::Deny,
    };
    self.advance(machine, event, disk)
  }

  fn advance(
    &mut self,
    machine: Save,
    event: Event,
    disk: &mut impl Documents,
  ) -> Result<Notice, Error> {
    let Ok(next) = Save::handle(machine, event);
    *self = Self::Ready(next.state);

    match next.effect {
      Some(Action::Write(attempt)) => {
        *self = Self::Waiting(next.state, disk.save(attempt.edit));
        Ok(Notice::Switch)
      }
      Some(action) => notice(action),
      None => Ok(Notice::Unchanged),
    }
  }

  #[must_use = "provide storage replacement and the fresh document service"]
  pub(super) fn restart<D: Documents>(
    &mut self,
    replace: impl Effect<(), Error, D>,
  ) -> impl Effect<(), Error, D> {
    move |disk: &mut D| {
      let (machine, reply) = match *self {
        Self::Ready(_) => return Ok(()),
        Self::Waiting(machine, reply) => (machine, reply),
      };
      let late = delivery(machine, reply)?;
      replace.run(disk)?;
      let Ok(reset) = Save::handle(machine, Event::Restart);
      *self = Self::Ready(reset.state);
      reject_stale(reset.state, late)?;
      disk.reopen().map(|_| ())
    }
  }
}

fn delivery(machine: Save, reply: Result<Receipt, Error>) -> Result<Event, Error> {
  let Ok(phase) = machine.phase();

  match phase {
    Phase::Pending(attempt) => Ok(Event::Reply(attempt, reply)),
    Phase::Review(_) | Phase::Editing => Err(Error::InvalidData),
  }
}

fn reject_stale(machine: Save, late: Event) -> Result<(), Error> {
  let Ok(delivered) = Save::handle(machine, late);
  ((delivered.state, delivered.effect) == (machine, None))
    .then_some(())
    .ok_or(Error::InvalidData)
}

fn resume(machine: Save) -> Result<Notice, Error> {
  let Ok(phase) = machine.phase();

  match phase {
    Phase::Review(_) => Ok(Notice::Prompt),
    Phase::Editing | Phase::Pending(_) => Ok(Notice::Unchanged),
  }
}

fn notice(action: Action) -> Result<Notice, Error> {
  match action {
    Action::Prompt => Ok(Notice::Prompt),
    Action::Confirm(edit, receipt) => Ok(Notice::Confirm(edit, receipt)),
    Action::Denied => Ok(Notice::Denied),
    Action::Failed(fault) => Err(fault),
    Action::Write(_) => Err(Error::InvalidData),
  }
}
