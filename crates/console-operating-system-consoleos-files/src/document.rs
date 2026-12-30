//! A single-writer document. The sequence in the checksummed sector is
//! also the logical save ID. The sole outstanding operation may be retried
//! until another replacement is published, even across a service restart.

use super::{BlockSynchronization, BlockWriting, Configuration, Error, File};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Revision {
  pub number: u64,
  pub text: [u8; 64],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Receipt {
  Published,
  Recovered,
}

pub trait DocumentReading {
  fn reopen(&mut self) -> Result<Option<Revision>, Error>;
}

pub trait DocumentWriting {
  fn save(&mut self, edit: Revision) -> Result<Receipt, Error>;
}

impl Revision {
  fn checked(number: u64, text: [u8; 64]) -> Result<Self, Error> {
    let revision = Self { number, text };
    let _valid = revision.contents()?;
    Ok(revision)
  }

  pub fn contents(&self) -> Result<&str, Error> {
    let field = core::str::from_utf8(&self.text).map_err(|_| Error::InvalidData)?;
    let text = field.trim_end_matches('\0');

    for byte in text.bytes() {
      match byte {
        b'\n' | b' '..=b'~' => {}
        _ => return Err(Error::InvalidData),
      }
    }

    Ok(text)
  }

  fn decide(self, base: Option<Self>) -> Result<Receipt, Error> {
    let _valid = self.contents()?;
    let previous = base.map_or(0, |revision| revision.number);

    match (
      base == Some(self),
      previous.checked_add(1) == Some(self.number),
    ) {
      (true, _) => Ok(Receipt::Recovered),
      (false, true) => Ok(Receipt::Published),
      (false, false) => Err(Error::InvalidData),
    }
  }
}

impl<D> DocumentReading for Configuration<D> {
  fn reopen(&mut self) -> Result<Option<Revision>, Error> {
    let sequence = self.revision()?;
    let stored = self.confirmed()?;

    match (sequence, stored) {
      (Some(number), Some(text)) => Revision::checked(number, text).map(Some),
      (None, None) => Ok(None),
      (None, Some(_)) | (Some(_), None) => Err(Error::InvalidData),
    }
  }
}

impl<D: BlockWriting + BlockSynchronization> DocumentWriting for Configuration<D> {
  fn save(&mut self, edit: Revision) -> Result<Receipt, Error> {
    let base = self.reopen()?;
    let outcome = edit.decide(base)?;

    match outcome {
      Receipt::Published => self.replace(&edit.text)?,
      Receipt::Recovered => {}
    }

    Ok(outcome)
  }
}

use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Attempt {
  pub edit: Revision,
  token: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
  Editing,
  Review(Revision),
  Pending(Attempt),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Save {
  phase: Phase,
  last_token: u64,
}

impl Save {
  pub const NEW: Self = Self {
    phase: Phase::Editing,
    last_token: 0,
  };

  pub fn phase(self) -> Result<Phase, Never> {
    Ok(self.phase)
  }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Event {
  Request(Revision),
  AllowOnce,
  Deny,
  Restart,
  Reply(Attempt, Result<Receipt, Error>),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
  Prompt,
  Write(Attempt),
  Confirm(Revision, Receipt),
  Failed(Error),
  Denied,
}

impl EffectDependencies for Action {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Write(_) => &[Service::BlockDevice],
      Self::Prompt => &[Service::Authority, Service::Display],
      Self::Confirm(..) | Self::Failed(_) | Self::Denied => &[Service::Display],
    })
  }
}

#[doc = "Owner = The document session owns the edit and one pending write attempt."]
#[doc = "Lifetime = 1 prompt through denial, restart or settlement of its write"]
#[doc = "Cost = 1 pending edit and at most one action per event"]
#[doc = "Failure = A failed write or exhausted attempt counter reports failure without confirming the edit."]
#[doc = "Recovery = Restarting a write requests fresh consent before another attempt."]
#[doc = "Late events = Only a reply for the current attempt can settle the write."]
#[doc = "Authorize Initialize by document session -> none"]
#[doc = "Authorize Request by editor -> Prompt"]
#[doc = "Authorize AllowOnce by prompted user -> Write, Failed"]
#[doc = "Authorize Deny by prompted user -> Denied"]
#[doc = "Authorize Restart by storage supervisor -> Prompt"]
#[doc = "Authorize Reply by write attempt -> Confirm, Failed"]
impl SingleEffectMachine for Save {
  type Input = ();
  type State = Self;
  type Request = Event;
  type Effect = Action;

  fn initialize(_: &(), _: Option<Self>) -> Result<SingleTransition<Self, Action>, Never> {
    Ok(SingleTransition {
      state: Self::NEW,
      effect: None,
    })
  }

  fn handle(mut state: Self, event: Event) -> Result<SingleTransition<Self, Action>, Never> {
    let Ok(next) = state.transition(event);
    Ok(SingleTransition {
      state,
      effect: next,
    })
  }
}

impl Save {
  fn transition(&mut self, event: Event) -> Result<Option<Action>, Never> {
    match self.phase {
      Phase::Editing => match event {
        Event::Request(edit) => self.prompt(edit),
        Event::AllowOnce | Event::Deny | Event::Restart | Event::Reply(..) => Ok(None),
      },
      Phase::Review(edit) => self.review(edit, event),
      Phase::Pending(current) => self.pending(current, event),
    }
  }

  fn prompt(&mut self, edit: Revision) -> Result<Option<Action>, Never> {
    self.phase = Phase::Review(edit);
    Ok(Some(Action::Prompt))
  }

  fn review(&mut self, edit: Revision, event: Event) -> Result<Option<Action>, Never> {
    match event {
      Event::AllowOnce => self.authorize(edit),
      Event::Deny => {
        self.phase = Phase::Editing;
        Ok(Some(Action::Denied))
      }
      Event::Request(_) | Event::Restart | Event::Reply(..) => Ok(None),
    }
  }

  fn pending(&mut self, current: Attempt, event: Event) -> Result<Option<Action>, Never> {
    match event {
      Event::Restart => self.prompt(current.edit),
      Event::Reply(attempt, result) => self.complete(current, attempt, result),
      Event::Request(_) | Event::AllowOnce | Event::Deny => Ok(None),
    }
  }

  fn complete(
    &mut self,
    current: Attempt,
    attempt: Attempt,
    result: Result<Receipt, Error>,
  ) -> Result<Option<Action>, Never> {
    let action = match (current == attempt, result) {
      (false, _) => return Ok(None),
      (true, Ok(receipt)) => Action::Confirm(current.edit, receipt),
      (true, Err(error)) => Action::Failed(error),
    };
    self.phase = Phase::Editing;
    Ok(Some(action))
  }

  fn authorize(&mut self, edit: Revision) -> Result<Option<Action>, Never> {
    let token = match self.last_token.checked_add(1) {
      Some(next) => next,
      None => {
        self.phase = Phase::Editing;
        return Ok(Some(Action::Failed(Error::Full)));
      }
    };
    self.last_token = token;
    let attempt = Attempt { edit, token };
    self.phase = Phase::Pending(attempt);
    Ok(Some(Action::Write(attempt)))
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn write_attempt(effect: Option<Action>) -> Result<Attempt, Error> {
    match effect {
      Some(Action::Write(attempt)) => Ok(attempt),
      None | Some(Action::Prompt | Action::Confirm(..) | Action::Failed(_) | Action::Denied) => {
        Err(Error::Unavailable)
      }
    }
  }

  const EDIT: Revision = Revision {
    number: 1,
    text: [b'x'; 64],
  };
  const CURRENT: Attempt = Attempt {
    edit: EDIT,
    token: 1,
  };
  const NEXT: Attempt = Attempt {
    edit: EDIT,
    token: 2,
  };
  const EDITING: Save = Save {
    phase: Phase::Editing,
    last_token: 1,
  };
  const REVIEW: Save = Save {
    phase: Phase::Review(EDIT),
    ..EDITING
  };
  const PENDING: Save = Save {
    phase: Phase::Pending(CURRENT),
    ..EDITING
  };

  #[test]
  fn only_trailing_zeroes_are_padding_in_a_document() -> Result<(), Error> {
    let mut edit = Revision {
      text: [0; 64],
      ..EDIT
    };
    assert_eq!(edit.contents(), Ok(""));
    let prefix = edit.text.first_chunk_mut::<3>().ok_or(Error::Full)?;
    *prefix = *b" ~\n";
    assert_eq!(edit.contents(), Ok(" ~\n"));

    for invalid in [*b"x\0y", *b"x\ty", *b"x\x7fy", *b"x\xffy", *b"x\xc3\xa9"] {
      let start = edit.text.first_chunk_mut::<3>().ok_or(Error::Full)?;
      *start = invalid;
      assert_eq!(edit.contents(), Err(Error::InvalidData));
    }

    Ok(())
  }

  #[test]
  fn every_phase_accepts_only_its_own_events() {
    let other = Attempt {
      edit: Revision { number: 2, ..EDIT },
      ..CURRENT
    };
    let idle = (EDITING, None);
    let waiting = (REVIEW, None);
    let writing = (PENDING, None);
    let prompt = (REVIEW, Some(Action::Prompt));
    let granted = (
      Save {
        phase: Phase::Pending(NEXT),
        last_token: 2,
      },
      Some(Action::Write(NEXT)),
    );
    let denied = (EDITING, Some(Action::Denied));
    let receipt = Ok(Receipt::Published);
    let failure = Err(Error::Full);
    let confirmed = (EDITING, Some(Action::Confirm(EDIT, Receipt::Published)));
    let failed = (EDITING, Some(Action::Failed(Error::Full)));
    let unchanged = [idle, waiting, writing];

    for (event, outcomes) in [
      (Event::Request(EDIT), [prompt, waiting, writing]),
      (Event::AllowOnce, [idle, granted, writing]),
      (Event::Deny, [idle, denied, writing]),
      (Event::Restart, [idle, waiting, prompt]),
      (Event::Reply(CURRENT, receipt), [idle, waiting, confirmed]),
      (Event::Reply(CURRENT, failure), [idle, waiting, failed]),
      (Event::Reply(NEXT, failure), unchanged),
      (Event::Reply(other, receipt), unchanged),
    ] {
      for (state, expected) in [EDITING, REVIEW, PENDING].into_iter().zip(outcomes) {
        let Ok(step) = Save::handle(state, event);
        assert_eq!(
          (step.state, step.effect),
          expected,
          "{state:?} received {event:?}"
        );
      }
    }
  }

  #[test]
  fn exhausted_grants_never_reuse_an_old_token() {
    let edit = Revision {
      number: 1,
      text: [0; 64],
    };
    let state = Save {
      phase: Phase::Review(edit),
      last_token: u64::MAX,
    };
    let Ok(step) = Save::handle(state, Event::AllowOnce);
    assert_eq!(
      step.state,
      Save {
        phase: Phase::Editing,
        ..state
      }
    );
    assert_eq!(step.effect, Some(Action::Failed(Error::Full)));
  }

  #[test]
  fn replacement_requires_a_new_grant_and_rejects_late_replies() -> Result<(), Error> {
    let edit = Revision {
      number: 2,
      text: [b'x'; 64],
    };
    let Ok(review) = Save::handle(Save::NEW, Event::Request(edit));
    assert_eq!(review.effect, Some(Action::Prompt));
    let Ok(sent) = Save::handle(review.state, Event::AllowOnce);
    let first = write_attempt(sent.effect)?;
    let Ok(retry) = Save::handle(sent.state, Event::Restart);
    assert_eq!(retry.effect, Some(Action::Prompt));
    let Ok(resent) = Save::handle(retry.state, Event::AllowOnce);
    let second = write_attempt(resent.effect)?;
    assert_ne!(first, second);
    assert_eq!(first.edit, second.edit);

    for state in [retry.state, resent.state] {
      for result in [Ok(Receipt::Published), Err(Error::Full)] {
        let Ok(late) = Save::handle(state, Event::Reply(first, result));
        assert_eq!((late.state, late.effect), (state, None));
      }
    }

    let reply = Event::Reply(second, Ok(Receipt::Recovered));
    let Ok(done) = Save::handle(resent.state, reply);
    assert_eq!(done.effect, Some(Action::Confirm(edit, Receipt::Recovered)));
    let Ok(duplicate) = Save::handle(done.state, reply);
    assert_eq!((duplicate.state, duplicate.effect), (done.state, None));
    Ok(())
  }
}
