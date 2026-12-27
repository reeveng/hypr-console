//! Check the production save machine through its public interface. The store
//! owns durable writes and authenticates receipts. These laws concern only
//! the machine's decisions given a reply, including a stale or malformed one.

use crate::replication::{File, Operation, Version};
use crate::save::{Action, Edit, Event, Notice, Reason, Save, State};
use console_core_state_machine::SingleEffectMachine;

fn version() -> Version {
  Version {
    file: File {
      namespace: kani::any(),
      identity: kani::any(),
    },
    revision: kani::any(),
  }
}

fn edit() -> Edit {
  Edit {
    operation: Operation(kani::any()),
    base: version(),
    revision: kani::any(),
  }
}

fn pending(head: Version, edit: Edit) -> State {
  if kani::any() {
    State::Saving { head, edit }
  } else {
    State::Checking { head, edit }
  }
}

fn reason() -> Reason {
  match kani::any::<u8>() {
    0 => Reason::Stale,
    1 => Reason::Full,
    2 => Reason::Denied,
    3 => Reason::Mismatch,
    _ => Reason::Unrecorded,
  }
}

#[kani::proof]
fn only_an_edit_based_on_the_current_head_can_start_a_commit() {
  let head = version();
  let edit = edit();
  let open = State::Open {
    head,
    notice: Notice::Quiet,
  };
  let Ok(turn) = Save::handle(open, Event::Save(edit));

  if edit.base == head {
    assert_eq!(turn.effect, Some(Action::Commit(edit)));
    assert_eq!(turn.state, State::Saving { head, edit });
    kani::cover!(true, "commit admitted");
  } else {
    assert_eq!(turn.effect, None);
    assert_eq!(
      turn.state,
      State::Held {
        head,
        edit,
        reason: Reason::Stale
      }
    );
    kani::cover!(true, "stale base");
  }
}

#[kani::proof]
fn a_new_request_cannot_replace_a_pending_edit() {
  let state = pending(version(), edit());
  let Ok(turn) = Save::handle(state, Event::Save(edit()));
  assert_eq!(turn.state, state);
  assert_eq!(turn.effect, None);
}

#[kani::proof]
fn unrelated_replies_leave_pending_work_untouched() {
  let edit = edit();
  let state = pending(version(), edit);
  let other = Operation(kani::any());
  kani::assume(other != edit.operation);
  let event = match kani::any::<u8>() {
    0 => Event::Lost(other),
    1 => Event::Refused(other, reason()),
    2 => Event::Committed(other, version()),
    3 => Event::Receipt(other, None),
    _ => Event::Receipt(other, Some(version())),
  };

  let Ok(turn) = Save::handle(state, event);
  assert_eq!(turn.state, state);
  assert_eq!(turn.effect, None);
  kani::cover!(matches!(state, State::Saving { .. }));
  kani::cover!(matches!(state, State::Checking { .. }));
}

#[kani::proof]
fn a_lost_reply_or_restart_checks_the_original_receipt_before_writing() {
  let head = version();
  let edit = edit();
  let state = pending(head, edit);
  let observed = Version {
    file: head.file,
    revision: kani::any(),
  };
  let Ok(restarted) = Save::initialize(&observed, Some(state));
  let Ok(lost) = Save::handle(state, Event::Lost(edit.operation));

  assert_eq!(lost.state, State::Checking { head, edit });
  assert_eq!(lost.effect, Some(Action::Lookup(edit.operation)));
  assert_eq!(restarted, lost);
  kani::cover!(observed != head);
}

#[kani::proof]
fn refusals_and_missing_receipts_preserve_the_draft() {
  let head = version();
  let edit = edit();
  let state = pending(head, edit);
  let reason = reason();
  let Ok(refused) = Save::handle(state, Event::Refused(edit.operation, reason));
  assert_eq!(refused.state, State::Held { head, edit, reason });
  assert_eq!(refused.effect, None);

  let Ok(missing) = Save::handle(state, Event::Receipt(edit.operation, None));
  assert_eq!(
    missing.state,
    State::Held {
      head,
      edit,
      reason: Reason::Unrecorded
    }
  );
  assert_eq!(missing.effect, None);
}

#[kani::proof]
fn a_confirmation_must_name_the_pending_file_and_revision() {
  let head = version();
  let edit = edit();
  let state = pending(head, edit);
  let reply = version();
  let event = if kani::any() {
    Event::Committed(edit.operation, reply)
  } else {
    Event::Receipt(edit.operation, Some(reply))
  };
  let Ok(turn) = Save::handle(state, event);
  assert_eq!(turn.effect, None);

  let expected = Version {
    file: edit.base.file,
    revision: edit.revision,
  };
  if reply == expected {
    assert_eq!(
      turn.state,
      State::Open {
        head: expected,
        notice: Notice::Saved(expected)
      }
    );
    kani::cover!(matches!(event, Event::Committed(..)));
    kani::cover!(matches!(event, Event::Receipt(..)));
  } else {
    assert_eq!(
      turn.state,
      State::Held {
        head,
        edit,
        reason: Reason::Mismatch
      }
    );
    kani::cover!(reply.file != expected.file && reply.revision == expected.revision);
    kani::cover!(reply.file == expected.file && reply.revision != expected.revision);
  }
}
