//! An editor owns one stream of input method changes. A focus change or a
//! different editor retires the stream, including its unfinished composition.

use console_core_computer_concepts::Equality;
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

use super::{Composition, TextFocus, TextInputChange, TextInputState};

#[derive(Default)]
pub(super) struct Editor {
  session: Session,
  serial: u32,
  received: Vec<TextInputChange>,
}

enum Session {
  Unfocused(Option<TextInputState>),
  Disabled,
  Enabled(Active),
}

impl Default for Session {
  fn default() -> Self {
    Self::Unfocused(None)
  }
}

struct Active {
  published: TextInputState,
  deferred: Option<TextInputState>,
  changes: Changes,
}

#[derive(Clone, Copy, Default)]
enum CommitStatus {
  #[default]
  Current,
  AwaitingLatest,
}

pub(super) enum Request {
  Focus(TextFocus),
  Set(Option<TextInputState>),
  Change(Change),
}

pub(crate) enum Change {
  Preedit(Option<Composition>),
  Commit(Option<String>),
  Delete { before: u32, after: u32 },
  Done(u32),
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Work {
  Enable(TextInputState),
  Edit(TextInputState),
  Disable,
}

impl EffectDependencies for Work {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Enable(_) | Self::Edit(_) | Self::Disable => &[Service::Compositor],
    })
  }
}

type Turn = SingleTransition<Editor, Work>;

#[doc = "Authorize Initialize by the text input owner -> none"]
#[doc = "Authorize Focus by the compositor seat -> Enable"]
#[doc = "Authorize Set by the application editor -> Enable, Edit, Disable"]
#[doc = "Authorize Change by the enabled input method -> none"]
#[doc = "Owner = One text input object holds the desired editor and its received changes."]
#[doc = "Lifetime = 1 focus session until leave, disable or editor replacement."]
#[doc = "Cost = 1 compositor command or received change per input event."]
#[doc = "Failure = An unfocused editor retains its desired state without publishing it."]
#[doc = "Recovery = A fresh enter can enable the most recent desired state."]
#[doc = "Late events = Focus loss discards the old composition and ignores changes while unfocused."]
impl SingleEffectMachine for Editor {
  type State = Self;
  type Input = ();
  type Request = Request;
  type Effect = Work;

  fn initialize(_: &(), _: Option<Self>) -> Result<Turn, Never> {
    Ok(Turn {
      state: Self::default(),
      effect: None,
    })
  }

  fn handle(mut state: Self, request: Request) -> Result<Turn, Never> {
    let Ok(effect) = match request {
      Request::Focus(focus) => state.focus(focus),
      Request::Set(desired) => state.set(desired),
      Request::Change(change) => {
        let Ok(()) = state.change(change);
        Ok(None)
      }
    };
    Ok(Turn { state, effect })
  }
}

impl Editor {
  pub(super) fn take(&mut self) -> Result<Vec<TextInputChange>, Never> {
    Ok(std::mem::take(&mut self.received))
  }

  fn focus(&mut self, focus: TextFocus) -> Result<Option<Work>, Never> {
    self.received.clear();
    let desired = match std::mem::take(&mut self.session) {
      Session::Unfocused(desired) => desired,
      Session::Disabled => None,
      Session::Enabled(active) => active.deferred.or(Some(active.published)),
    };

    match focus {
      TextFocus::Entered => {
        self.session = Session::Disabled;
        self.set(desired)
      }
      TextFocus::Left => {
        self.session = Session::Unfocused(desired);
        self.received.push(TextInputChange::default());
        Ok(None)
      }
    }
  }

  fn set(&mut self, desired: Option<TextInputState>) -> Result<Option<Work>, Never> {
    match (&mut self.session, desired) {
      (Session::Unfocused(saved), next) => {
        *saved = next;
        Ok(None)
      }
      (Session::Disabled, None) => Ok(None),
      (Session::Disabled, Some(editor)) => self.enable(editor, CommitStatus::Current),
      (Session::Enabled(_), None) => {
        self.received.clear();
        self.session = Session::Disabled;
        self.serial = self.serial.wrapping_add(1);
        Ok(Some(Work::Disable))
      }
      (Session::Enabled(active), Some(editor)) => {
        let Ok(update) = active.update(editor);
        self.publish(update)
      }
    }
  }

  fn publish(&mut self, update: Update) -> Result<Option<Work>, Never> {
    match update {
      Update::Restart(editor, commit) => self.enable(editor, commit),
      Update::Stay => Ok(None),
      Update::Edit(editor) => {
        self.serial = self.serial.wrapping_add(1);
        Ok(Some(Work::Edit(editor)))
      }
    }
  }

  fn enable(
    &mut self,
    editor: TextInputState,
    commit: CommitStatus,
  ) -> Result<Option<Work>, Never> {
    self.received.clear();
    self.serial = self.serial.wrapping_add(1);
    self.session = Session::Enabled(Active {
      published: editor.clone(),
      deferred: None,
      changes: Changes {
        enabled_at: self.serial,
        commit,
        pending: TextInputChange::default(),
      },
    });
    Ok(Some(Work::Enable(editor)))
  }

  fn change(&mut self, change: Change) -> Result<(), Never> {
    let active = match &mut self.session {
      Session::Enabled(active) => active,
      Session::Unfocused(_) | Session::Disabled => return Ok(()),
    };
    let Ok(ready) = Changes::apply_to(&mut active.changes, (change, Latest(self.serial)));
    self.received.extend(ready);
    Ok(())
  }
}

enum Update {
  Stay,
  Restart(TextInputState, CommitStatus),
  Edit(TextInputState),
}

impl Active {
  fn update(&mut self, desired: TextInputState) -> Result<Update, Never> {
    let changed = (desired.identity, std::mem::discriminant(&desired.content))
      != (
        self.published.identity,
        std::mem::discriminant(&self.published.content),
      );
    self.deferred = None;
    Ok(
      match (changed, desired == self.published, self.changes.commit) {
        (_, true, _) => Update::Stay,
        (true, false, commit) => Update::Restart(desired, commit),
        (false, false, CommitStatus::AwaitingLatest) => {
          self.deferred = Some(desired);
          Update::Stay
        }
        (false, false, CommitStatus::Current) => {
          self.published = desired.clone();
          Update::Edit(desired)
        }
      },
    )
  }
}

#[derive(Default)]
struct Changes {
  enabled_at: u32,
  commit: CommitStatus,
  pending: TextInputChange,
}

impl EffectDependencies for TextInputChange {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[])
  }
}

struct Latest(u32);

type Incoming = SingleTransition<Changes, TextInputChange>;

#[doc = "Authorize Initialize by the enabling editor -> none"]
#[doc = "Authorize Request by the input method with the current editor serial -> TextInputChange"]
#[doc = "Owner = Each enabled editor owns its pending preedit, commit and deletion."]
#[doc = "Lifetime = 1 change batch ending at done or editor retirement."]
#[doc = "Cost = 1 pending batch and at most one delivered change per request."]
#[doc = "Failure = A done serial preceding enable discards the whole batch."]
#[doc = "Recovery = The next batch starts empty and a matching serial confirms the latest commit."]
#[doc = "Late events = Serial ordering uses the protocol half range across wrap."]
impl SingleEffectMachine for Changes {
  type State = Self;
  type Input = u32;
  type Request = (Change, Latest);
  type Effect = TextInputChange;

  fn initialize(enabled_at: &u32, _: Option<Self>) -> Result<Incoming, Never> {
    Ok(Incoming {
      state: Self {
        enabled_at: *enabled_at,
        ..Self::default()
      },
      effect: None,
    })
  }

  fn handle(mut state: Self, (change, latest): Self::Request) -> Result<Incoming, Never> {
    match change {
      Change::Preedit(preedit) => state.pending.preedit = preedit,
      Change::Commit(text) => state.pending.commit = text,
      Change::Delete { before, after } => {
        state.pending.delete_before = before;
        state.pending.delete_after = after;
      }
      Change::Done(serial) => return state.done(serial, latest),
    }

    Ok(Incoming {
      state,
      effect: None,
    })
  }
}

impl Changes {
  fn done(mut self, serial: u32, latest: Latest) -> Result<Incoming, Never> {
    let pending = std::mem::take(&mut self.pending);
    let effect = match serial.wrapping_sub(self.enabled_at) {
      0..=0x7fff_ffff => {
        self.commit = match Equality::from(serial == latest.0) {
          Equality::Equal => CommitStatus::Current,
          Equality::Unequal => CommitStatus::AwaitingLatest,
        };
        Some(pending)
      }
      0x8000_0000.. => None,
    };
    Ok(Incoming {
      state: self,
      effect,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::surface::{InputContent, Surrounding};

  const FIELD: TextInputState = TextInputState {
    content: InputContent::Plain(None),
    cursor: None,
    identity: 8,
  };

  fn draft() -> Result<TextInputState, Never> {
    Ok(TextInputState {
      content: InputContent::Plain(Some(Surrounding {
        text: "draft".to_owned(),
        cursor: 5,
      })),
      ..FIELD
    })
  }

  fn enabled(serial: u32) -> Result<Editor, Never> {
    let mut editor = Editor {
      serial,
      ..Editor::default()
    };
    assert_eq!(
      Editor::apply_to(&mut editor, Request::Set(Some(FIELD))),
      Ok(None)
    );
    assert_eq!(
      Editor::apply_to(&mut editor, Request::Focus(TextFocus::Entered)),
      Ok(Some(Work::Enable(FIELD)))
    );
    Ok(editor)
  }

  fn receive(editor: &mut Editor, change: Change) -> Result<(), Never> {
    assert_eq!(Editor::apply_to(editor, Request::Change(change)), Ok(None));
    Ok(())
  }

  #[test]
  fn waiting_for_a_commit_defers_edits_but_restarts_for_a_new_editor() {
    let Ok(mut editor) = enabled(17);
    let Ok(edited) = draft();
    assert_eq!(
      Editor::apply_to(&mut editor, Request::Set(Some(edited.clone()))),
      Ok(Some(Work::Edit(edited)))
    );
    let Ok(()) = receive(&mut editor, Change::Done(18));
    assert_eq!(
      Editor::apply_to(&mut editor, Request::Set(Some(FIELD))),
      Ok(None)
    );
    assert_eq!(editor.serial, 19);
    let password = TextInputState {
      content: InputContent::Password,
      ..FIELD
    };
    assert_eq!(
      Editor::apply_to(&mut editor, Request::Set(Some(password.clone()))),
      Ok(Some(Work::Enable(password)))
    );
    assert_eq!(editor.serial, 20);
    assert_eq!(editor.take(), Ok(vec![]));
    let Ok(()) = receive(&mut editor, Change::Commit(Some("stale".to_owned())));
    let Ok(()) = receive(&mut editor, Change::Done(19));
    assert_eq!(editor.take(), Ok(vec![]));
    let Ok(()) = receive(&mut editor, Change::Done(20));
    assert_eq!(editor.take(), Ok(vec![TextInputChange::default()]));
  }

  #[test]
  fn a_focus_round_trip_uses_the_latest_deferred_editor_without_inheriting_composition() {
    let Ok(mut editor) = enabled(0);
    let Ok(edited) = draft();
    let Ok(_) = Editor::apply_to(&mut editor, Request::Set(Some(edited)));
    let Ok(()) = receive(&mut editor, Change::Done(1));
    let Ok(()) = receive(&mut editor, Change::Commit(Some("old".to_owned())));
    let Ok(_) = Editor::apply_to(&mut editor, Request::Set(Some(FIELD)));
    assert_eq!(
      Editor::apply_to(&mut editor, Request::Focus(TextFocus::Left)),
      Ok(None)
    );
    let Ok(()) = receive(&mut editor, Change::Done(2));
    assert_eq!(editor.take(), Ok(vec![TextInputChange::default()]));
    assert_eq!(
      Editor::apply_to(&mut editor, Request::Focus(TextFocus::Entered)),
      Ok(Some(Work::Enable(FIELD)))
    );
    let Ok(()) = receive(&mut editor, Change::Done(3));
    assert_eq!(editor.take(), Ok(vec![TextInputChange::default()]));
  }

  #[test]
  fn done_flushes_one_batch_and_disable_drops_unread_and_unfinished_edits() {
    let Ok(mut editor) = enabled(u32::MAX);
    let Ok(()) = receive(&mut editor, Change::Commit(Some("stale".to_owned())));
    let Ok(()) = receive(&mut editor, Change::Done(u32::MAX));
    let preedit = Composition {
      text: "next".to_owned(),
      cursor_begin: 0,
      cursor_end: 4,
    };
    let Ok(()) = receive(&mut editor, Change::Preedit(Some(preedit.clone())));
    let Ok(()) = receive(
      &mut editor,
      Change::Delete {
        before: 2,
        after: 3,
      },
    );
    let Ok(()) = receive(&mut editor, Change::Commit(Some("new".to_owned())));
    assert_eq!(editor.take(), Ok(vec![]));
    let Ok(()) = receive(&mut editor, Change::Done(0));
    assert_eq!(
      editor.take(),
      Ok(vec![TextInputChange {
        preedit: Some(preedit),
        commit: Some("new".to_owned()),
        delete_before: 2,
        delete_after: 3,
      }])
    );
    let Ok(()) = receive(&mut editor, Change::Done(0));
    let Ok(()) = receive(&mut editor, Change::Commit(Some("discard".to_owned())));
    assert_eq!(
      Editor::apply_to(&mut editor, Request::Set(None)),
      Ok(Some(Work::Disable))
    );
    assert_eq!(Editor::apply_to(&mut editor, Request::Set(None)), Ok(None));
    let Ok(()) = receive(&mut editor, Change::Done(1));
    assert_eq!(editor.take(), Ok(vec![]));
  }
}
