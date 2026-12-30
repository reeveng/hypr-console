//! Compose the document save machine with delivery to a focused editor.
//! A write runs once after the approved switch is drawn. Its receipt waits while the reader owns
//! focus. Successful replacement invalidates it before reopening the file.
//! A failed replacement leaves the original delivery available.
use super::{DocumentReading, DocumentWriting, Submission};
use console_core_computer_concepts::Equality;
use console_core_state_machine::{Never, SingleEffectMachine, portable::Effect};
use console_operating_system_consoleos::files::document::{
  Action, Attempt, Event, Phase, Receipt, Revision, Save,
};
use console_program_contract::configuration::Error;

#[derive(Clone, Copy)]
pub(super) enum Saving {
  Ready(Save),
  Approved(Save, Attempt),
  Writing(Save, Attempt),
  Waiting(Save, Result<Receipt, Error>),
}

pub(super) enum Input {
  Request(Revision),
  Approve,
  FinishTurn,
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
      Self::Ready(machine)
      | Self::Writing(machine, _)
      | Self::Approved(machine, _)
      | Self::Waiting(machine, _) => machine.phase(),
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
  pub(super) fn dispatch<D: DocumentWriting>(
    &mut self,
    input: Input,
  ) -> impl Effect<Notice, Error, D> {
    move |documents: &mut D| match (*self, input) {
      (Self::Approved(machine, attempt), Input::FinishTurn) => {
        *self = match documents.save(attempt.edit) {
          Ok(Submission::Ready(receipt)) => Self::Waiting(machine, Ok(receipt)),
          Ok(Submission::Pending) => Self::Writing(machine, attempt),
          Err(error) => Self::Waiting(machine, Err(error)),
        };
        Ok(Notice::Unchanged)
      }
      (Self::Writing(..) | Self::Approved(..), _) | (_, Input::FinishTurn) => {
        Ok(Notice::Unchanged)
      }
      (Self::Waiting(machine, reply), Input::Resume) => {
        let late = delivery(machine, reply)?;
        self.advance(machine, late)
      }
      (Self::Waiting(..), _) => Ok(Notice::Unchanged),
      (Self::Ready(machine), request) => self.ready(machine, request),
    }
  }

  pub(super) fn complete(
    &mut self,
    reply: Attempt,
    outcome: Result<(), Error>,
  ) -> Result<(), Never> {
    match *self {
      Self::Writing(machine, current) => match Equality::from(current == reply) {
        Equality::Equal => *self = Self::Waiting(machine, outcome.map(|()| Receipt::Published)),
        Equality::Unequal => {}
      },
      Self::Ready(_) | Self::Approved(..) | Self::Waiting(..) => {}
    }

    Ok(())
  }

  fn ready(&mut self, machine: Save, input: Input) -> Result<Notice, Error> {
    let event = match input {
      Input::FinishTurn => return Ok(Notice::Unchanged),
      Input::Resume => return resume(machine),
      Input::Request(edit) => Event::Request(edit),
      Input::Approve => Event::AllowOnce,
      Input::Deny => Event::Deny,
    };
    self.advance(machine, event)
  }

  fn advance(&mut self, machine: Save, event: Event) -> Result<Notice, Error> {
    let Ok(next) = Save::handle(machine, event);
    *self = Self::Ready(next.state);

    match next.effect {
      Some(Action::Write(attempt)) => {
        *self = Self::Approved(next.state, attempt);
        Ok(Notice::Switch)
      }
      Some(action) => notice(action),
      None => Ok(Notice::Unchanged),
    }
  }

  #[must_use = "provide storage replacement and the fresh document service"]
  pub(super) fn restart<D: DocumentReading>(
    &mut self,
    replace: impl Effect<(), Error, D>,
  ) -> impl Effect<(), Error, D> {
    move |disk: &mut D| {
      let (machine, reply) = match *self {
        Self::Ready(_) => return Ok(()),
        Self::Writing(..) | Self::Approved(..) => return Err(Error::Unavailable),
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
