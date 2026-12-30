#[path = "../src/userspace/scheduled/desktop/draft.rs"]
mod draft;
#[path = "../src/generation/workspace/saving.rs"]
mod saving;

use console_core_state_machine::portable::Effect;
use console_operating_system_consoleos::files::document::{
  Phase,
  Receipt::{self, Published, Recovered},
  Revision,
};
use console_program_contract::configuration::Error::{
  self, DurabilityUnknown, InvalidData, Unavailable,
};
use draft::{DocumentReading, DocumentWriting, Submission};
use saving::{
  Input::{Approve, Deny, FinishTurn, Request, Resume},
  Notice::{Confirm, Denied, Prompt, Switch, Unchanged},
  Saving,
};

const EDIT: Revision = Revision {
  number: 7,
  text: [b'a'; 64],
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Call {
  Offer(u64),
  Stage(Revision),
  Publish(Revision),
  Acknowledge(u64),
  Replace,
  Open,
  Read,
  Deliver([u8; 64]),
}

use Call::{Acknowledge, Deliver, Offer, Open, Publish, Read, Replace, Stage};

struct Host {
  calls: Vec<Call>,
  offered: Revision,
  staged: Revision,
  loaded: Result<Option<Revision>, Error>,
  delivered: Option<[u8; 64]>,
  published: Result<Receipt, Error>,
  acknowledged: Result<(), Error>,
  replacement: Result<(), Error>,
}

impl Default for Host {
  fn default() -> Self {
    Self {
      calls: Vec::new(),
      offered: EDIT,
      staged: EDIT,
      loaded: Ok(Some(EDIT)),
      delivered: None,
      published: Ok(Published),
      acknowledged: Ok(()),
      replacement: Ok(()),
    }
  }
}

impl draft::WriteSession for Host {
  fn editor(&mut self, number: u64) -> Result<Revision, Error> {
    self.calls.push(Offer(number));
    Ok(self.offered)
  }

  fn stage(&mut self, edit: Revision) -> Result<Revision, Error> {
    self.calls.push(Stage(edit));
    Ok(self.staged)
  }

  fn publish(&mut self, edit: Revision) -> Result<Submission, Error> {
    self.calls.push(Publish(edit));
    self.published.map(Submission::Ready)
  }

  fn acknowledge(&mut self, number: u64) -> Result<(), Error> {
    self.calls.push(Acknowledge(number));
    self.acknowledged
  }
}

impl draft::ReadSession for Host {
  fn request_read(&mut self) -> Result<(), Error> {
    self.calls.push(Open);
    Ok(())
  }

  fn load(&mut self) -> Result<Option<Revision>, Error> {
    self.calls.push(Read);
    self.loaded
  }

  fn deliver(&mut self, text: [u8; 64]) -> Result<[u8; 64], Error> {
    self.calls.push(Deliver(text));
    Ok(match self.delivered {
      Some(substitute) => substitute,
      None => text,
    })
  }
}

impl Host {
  fn replace(&mut self) -> Result<(), Error> {
    self.calls.push(Replace);
    self.replacement
  }
}

impl DocumentWriting for Host {
  fn save(&mut self, edit: Revision) -> Result<Submission, Error> {
    draft::write(edit).run(self)
  }
}

impl DocumentReading for Host {
  fn reopen(&mut self) -> Result<Option<Revision>, Error> {
    draft::read().run(self)
  }
}

#[test]
fn neither_process_can_substitute_an_unreviewed_draft() {
  for altered in [
    Revision { number: 8, ..EDIT },
    Revision {
      text: [b'b'; 64],
      ..EDIT
    },
  ] {
    let mut editor = Host {
      offered: altered,
      ..Host::default()
    };
    assert_eq!(editor.save(EDIT), Err(InvalidData));
    assert_eq!(editor.calls, [Offer(7)]);
    let mut storage = Host {
      staged: altered,
      ..Host::default()
    };
    assert_eq!(storage.save(EDIT), Err(InvalidData));
    assert_eq!(storage.calls, [Offer(7), Stage(EDIT)]);
  }
}

#[test]
fn storage_always_gets_its_completion_even_on_file_failure() {
  for result in [Ok(None), Err(Unavailable)] {
    let mut host = Host {
      loaded: result,
      ..Host::default()
    };
    assert_eq!(host.reopen(), result);
    assert_eq!(host.calls, [Open, Read, Deliver([0; 64])]);
  }

  let mut host = Host {
    delivered: Some([b'b'; 64]),
    ..Host::default()
  };
  assert_eq!(host.reopen(), Err(InvalidData));
  assert_eq!(host.calls, [Open, Read, Deliver(EDIT.text)]);
}

#[test]
fn the_receipt_is_consumed_once_on_focus_and_never_earlier() {
  for (published, acknowledged, expected) in [
    (Ok(Published), Ok(()), Ok(Confirm(EDIT, Published))),
    (Ok(Recovered), Ok(()), Ok(Confirm(EDIT, Recovered))),
    (Err(Unavailable), Ok(()), Err(Unavailable)),
    (
      Ok(Published),
      Err(DurabilityUnknown),
      Err(DurabilityUnknown),
    ),
  ] {
    let mut host = Host {
      published,
      acknowledged,
      ..Host::default()
    };
    let mut saving = Saving::NEW;
    assert_eq!(saving.dispatch(Request(EDIT)).run(&mut host), Ok(Prompt));
    assert_eq!(saving.dispatch(Deny).run(&mut host), Ok(Denied));
    assert_eq!(saving.dispatch(Approve).run(&mut host), Ok(Unchanged));
    assert_eq!(saving.dispatch(Request(EDIT)).run(&mut host), Ok(Prompt));
    let write = saving.dispatch(Approve);
    assert!(host.calls.is_empty());
    assert_eq!(write.run(&mut host), Ok(Switch));
    assert_eq!(saving.pending(), Ok(Some(())));
    assert!(host.calls.is_empty());
    assert_eq!(saving.dispatch(Resume).run(&mut host), Ok(Unchanged));
    assert_eq!(saving.dispatch(FinishTurn).run(&mut host), Ok(Unchanged));
    assert_eq!(saving.dispatch(FinishTurn).run(&mut host), Ok(Unchanged));

    for input in [Approve, Deny, Request(EDIT)] {
      assert_eq!(saving.dispatch(input).run(&mut host), Ok(Unchanged));
    }

    assert_eq!(saving.dispatch(Resume).run(&mut host), expected);
    assert_eq!(saving.phase(), Ok(Phase::Editing));
    assert_eq!(saving.dispatch(Resume).run(&mut host), Ok(Unchanged));
    assert_eq!(
      host.calls,
      [Offer(7), Stage(EDIT), Publish(EDIT), Acknowledge(7)]
    );
  }
}

#[test]
fn failed_replacement_keeps_the_receipt_for_the_editor() {
  let mut host = Host {
    replacement: Err(Unavailable),
    ..Host::default()
  };
  let mut saving = Saving::NEW;
  assert_eq!(saving.restart(Host::replace).run(&mut host), Ok(()));
  assert!(host.calls.is_empty());
  assert_eq!(saving.dispatch(Request(EDIT)).run(&mut host), Ok(Prompt));
  assert_eq!(saving.dispatch(Approve).run(&mut host), Ok(Switch));
  assert_eq!(saving.dispatch(FinishTurn).run(&mut host), Ok(Unchanged));
  host.calls.clear();
  assert_eq!(
    saving.restart(Host::replace).run(&mut host),
    Err(Unavailable)
  );
  assert_eq!(saving.pending(), Ok(Some(())));
  assert_eq!(
    saving.dispatch(Resume).run(&mut host),
    Ok(Confirm(EDIT, Published))
  );
  assert_eq!(host.calls, [Replace]);
}

#[test]
fn replacement_requires_new_approval_even_if_reopen_fails() {
  for (loaded, text) in [(Ok(Some(EDIT)), EDIT.text), (Err(Unavailable), [0; 64])] {
    let mut host = Host {
      loaded,
      ..Host::default()
    };
    let mut saving = Saving::NEW;
    assert_eq!(saving.dispatch(Request(EDIT)).run(&mut host), Ok(Prompt));
    assert_eq!(saving.dispatch(Approve).run(&mut host), Ok(Switch));
    assert_eq!(saving.dispatch(FinishTurn).run(&mut host), Ok(Unchanged));
    host.calls.clear();
    assert_eq!(
      saving.restart(Host::replace).run(&mut host),
      loaded.map(|_| ())
    );
    assert_eq!(saving.pending(), Ok(None));
    assert_eq!(saving.phase(), Ok(Phase::Review(EDIT)));
    assert_eq!(saving.dispatch(Resume).run(&mut host), Ok(Prompt));
    assert_eq!(host.calls, [Replace, Open, Read, Deliver(text)]);
    host.published = Ok(Recovered);
    assert_eq!(saving.dispatch(Approve).run(&mut host), Ok(Switch));
    assert_eq!(saving.dispatch(FinishTurn).run(&mut host), Ok(Unchanged));
    assert_eq!(
      saving.dispatch(Resume).run(&mut host),
      Ok(Confirm(EDIT, Recovered))
    );
  }
}

#[test]
fn an_early_resume_cannot_confirm_a_queued_write() -> Result<(), &'static str> {
  struct Queue;

  impl DocumentWriting for Queue {
    fn save(&mut self, edit: Revision) -> Result<Submission, Error> {
      assert_eq!(edit, EDIT);
      Ok(Submission::Pending)
    }
  }

  for outcome in [Ok(()), Err(DurabilityUnknown)] {
    let mut saving = Saving::NEW;
    assert_eq!(saving.dispatch(Request(EDIT)).run(&mut Queue), Ok(Prompt));
    assert_eq!(saving.dispatch(Approve).run(&mut Queue), Ok(Switch));
    assert_eq!(saving.dispatch(FinishTurn).run(&mut Queue), Ok(Unchanged));
    let attempt = match saving {
      Saving::Writing(_, pending) => pending,
      Saving::Approved(..) | Saving::Ready(_) | Saving::Waiting(..) => {
        return Err("missing pending attempt");
      }
    };
    let mut stale = attempt;
    stale.edit.number = 8;
    let Ok(()) = saving.complete(stale, Ok(()));
    assert_eq!(saving.dispatch(Resume).run(&mut Queue), Ok(Unchanged));
    let Ok(()) = saving.complete(attempt, outcome);
    let Ok(()) = saving.complete(attempt, Ok(()));
    assert_eq!(
      saving.dispatch(Resume).run(&mut Queue),
      outcome.map(|()| Confirm(EDIT, Published))
    );
    assert_eq!(saving.dispatch(Resume).run(&mut Queue), Ok(Unchanged));
  }

  Ok(())
}

#[test]
fn the_read_session_does_not_require_editor_or_publication_access() {
  struct Reader;

  impl draft::ReadSession for Reader {
    fn request_read(&mut self) -> Result<(), Error> {
      Ok(())
    }

    fn load(&mut self) -> Result<Option<Revision>, Error> {
      Ok(Some(EDIT))
    }

    fn deliver(&mut self, text: [u8; 64]) -> Result<[u8; 64], Error> {
      Ok(text)
    }
  }

  assert_eq!(draft::read().run(&mut Reader), Ok(Some(EDIT)));
}
