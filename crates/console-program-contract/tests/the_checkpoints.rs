use console_core_never::Never;
use console_core_time::Duration;
use console_program_contract::recovery::{
  Action, Change, Coverage, Event, Policy, ProgramCheckpoint, ResultOfWrite, Write,
};

fn turn(
  item: &mut ProgramCheckpoint,
  seconds: u64,
  event: Event,
) -> Result<Option<Action>, Never> {
  item.send(Duration::from_secs(seconds), event)
}

const EDIT: Event = Event::Changed(Change::Edited);

#[test]
fn continuous_edits_do_not_defer_sleep_or_the_first_deadline() {
  let Ok(mut item) = ProgramCheckpoint::new(Policy::Draft);
  assert_eq!(item.due(), Ok(None));

  for moment in 0..8 {
    assert_eq!(turn(&mut item, moment, EDIT), Ok(None));
  }

  assert_eq!(turn(&mut item, 29, Event::Poll), Ok(None));
  assert_eq!(
    turn(&mut item, 30, Event::Poll),
    Ok(Some(Action::Publish(Write {
      operation: 1,
      revision: 8
    })))
  );
  assert_eq!(turn(&mut item, 31, EDIT), Ok(None));
  assert_eq!(turn(&mut item, 32, Event::Prepare), Ok(None));
  let committed = Event::Finished(
    Write {
      operation: 1,
      revision: 8,
    },
    ResultOfWrite::Committed,
  );
  let stale = Event::Finished(
    Write {
      operation: 1,
      revision: 9,
    },
    ResultOfWrite::Committed,
  );
  assert_eq!(turn(&mut item, 33, stale), Ok(None));
  assert_eq!(item.coverage(), Ok(Coverage::Pending));
  assert_eq!(
    turn(&mut item, 33, committed),
    Ok(Some(Action::Publish(Write {
      operation: 2,
      revision: 9
    })))
  );
  assert_eq!(turn(&mut item, 34, committed), Ok(None));
  assert_eq!(item.coverage(), Ok(Coverage::Pending));
  assert_eq!(
    turn(
      &mut item,
      35,
      Event::Finished(
        Write {
          operation: 2,
          revision: 9
        },
        ResultOfWrite::Committed
      )
    ),
    Ok(None)
  );
  assert_eq!(item.coverage(), Ok(Coverage::Current(9)));
  assert_eq!(turn(&mut item, 60, Event::Prepare), Ok(None));
  assert_eq!(item.due(), Ok(None));
}

#[test]
fn uncertain_publication_never_issues_a_second_write_without_a_receipt() {
  let Ok(mut item) = ProgramCheckpoint::new(Policy::Reconcile);
  assert_eq!(turn(&mut item, 0, EDIT), Ok(None));
  let write = Write {
    operation: 1,
    revision: 1,
  };
  let stale = Write {
    operation: 2,
    ..write
  };
  let lookup = Ok(Some(Action::Lookup(write)));
  let unknown = Event::Finished(write, ResultOfWrite::Unknown);
  let uncertain = Event::Receipt(write, ResultOfWrite::Unknown);
  let late = Event::Receipt(stale, ResultOfWrite::Committed);
  let committed = Event::Receipt(write, ResultOfWrite::Committed);

  assert_eq!(
    turn(&mut item, 1, Event::Prepare),
    Ok(Some(Action::Publish(write)))
  );
  assert_eq!(turn(&mut item, 2, unknown), lookup);
  assert_eq!(turn(&mut item, 3, uncertain), Ok(None));
  assert_eq!(item.coverage(), Ok(Coverage::AtRisk));
  assert_eq!(turn(&mut item, 4, Event::Prepare), lookup);
  assert_eq!(turn(&mut item, 5, late), Ok(None));
  assert_eq!(item.coverage(), Ok(Coverage::Pending));
  assert_eq!(turn(&mut item, 6, committed), Ok(None));
  assert_eq!(item.coverage(), Ok(Coverage::Current(1)));
}

#[test]
fn bounded_retries_then_explicit_retry_and_revocation() {
  let Ok(mut item) = ProgramCheckpoint::new(Policy::Reopen);
  assert_eq!(turn(&mut item, 0, EDIT), Ok(None));

  for (operation, at) in [(1, 30), (2, 35), (3, 50)] {
    assert_eq!(
      turn(&mut item, at, Event::Poll),
      Ok(Some(Action::Publish(Write {
        operation,
        revision: 1
      })))
    );
    assert_eq!(
      turn(
        &mut item,
        at,
        Event::Finished(
          Write {
            operation,
            revision: 1
          },
          ResultOfWrite::Transient
        )
      ),
      Ok(None)
    );
  }

  assert_eq!(item.due(), Ok(None));
  assert_eq!(item.coverage(), Ok(Coverage::AtRisk));
  assert_eq!(
    turn(&mut item, 99, Event::Prepare),
    Ok(Some(Action::Publish(Write {
      operation: 4,
      revision: 1
    })))
  );

  for event in [
    Event::Revoke,
    Event::Finished(
      Write {
        operation: 4,
        revision: 1,
      },
      ResultOfWrite::Committed,
    ),
    EDIT,
    Event::Prepare,
  ] {
    assert_eq!(turn(&mut item, 100, event), Ok(None));
    assert_eq!(item.coverage(), Ok(Coverage::AtRisk));
  }
}

#[test]
fn cancelled_prepare_preserves_later_edits_and_a_save_cancels_their_timer() {
  let Ok(mut item) = ProgramCheckpoint::new(Policy::Draft);
  assert_eq!(turn(&mut item, 0, EDIT), Ok(None));
  assert_eq!(
    turn(&mut item, 30, Event::Poll),
    Ok(Some(Action::Publish(Write {
      operation: 1,
      revision: 1
    })))
  );

  for event in [
    EDIT,
    Event::Prepare,
    Event::CancelPrepare,
    Event::Finished(
      Write {
        operation: 1,
        revision: 1,
      },
      ResultOfWrite::Committed,
    ),
  ] {
    assert_eq!(turn(&mut item, 31, event), Ok(None));
  }

  assert_eq!(item.due(), Ok(Some(Duration::from_secs(61))));
  assert_eq!(
    turn(&mut item, 50, Event::Changed(Change::Covered)),
    Ok(None)
  );
  assert_eq!(turn(&mut item, 61, Event::Poll), Ok(None));
  assert_eq!(item.coverage(), Ok(Coverage::Current(2)));
}

#[test]
fn private_items_have_no_timer_or_storage_effects() {
  let Ok(mut item) = ProgramCheckpoint::new(Policy::Ephemeral);

  for event in [EDIT, Event::Poll, Event::Prepare] {
    assert_eq!(turn(&mut item, 100, event), Ok(None));
    assert_eq!(item.due(), Ok(None));
    assert_eq!(item.coverage(), Ok(Coverage::Ephemeral));
  }
}
