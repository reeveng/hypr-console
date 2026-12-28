//! Music Library actions for the named conversion job.

use console_core_never::Never;
use console_notifications_client::Application;
use console_panel_user_interface::background_job::{Snapshot, Submission, job_row, unavailable};
use console_panel_user_interface::page::{
  ActionOutcome, Aside, Handler, Row, Showing, Subject, YET,
};
use console_panel_user_interface::tasks::STOP;
use console_program_contract::background_job::MUSIC;
use console_program_contract::background_job::{Action, Outcome, Pausable, Status, Work};

const MUSIC_LIBRARY: Application = Application("Music Library");

pub(super) fn row(snapshot: &Snapshot) -> Result<Row, Never> {
  let listing = match snapshot {
    Snapshot::Ready(listing) => listing,
    Snapshot::Empty | Snapshot::Reading(_) | Snapshot::Failed { .. } => {
      return unavailable();
    }
  };

  let job = match (
    listing.entries.iter().find(|entry| {
      entry.work
        == Work::BuiltIn(console_program_contract::background_job::BuiltInJob::ConvertMusic)
    }),
    listing.named,
  ) {
    (Some(entry), _) => return job_row(entry),
    (None, None) => return unavailable(),
    (None, Some(status)) => status,
  };

  conversion_row(job)
}

fn conversion_row(job: Status) -> Result<Row, Never> {
  match job {
    Status::Idle | Status::Finished { .. } => {
      let Ok(aside) = conversion_label(job);
      let Ok(confirm) = Handler::and_stay(|showing| {
        showing.sure(
          "Convert the Music Library to Opus?",
          Subject("Includes album folders. Re-encoding is lossy. Originals go to Trash."),
          &["Convert"],
          Box::new(|confirmed, _| {
            let Ok(()) = start(confirmed);
          }),
        );
      });

      Row::new("Convert Music to Opus", Aside(aside), confirm)
    }
    Status::Running(None) => Row::text("Converting Music to Opus", Aside(YET)),
    Status::Running(Some(id)) => {
      let Ok(progress) = Row::text("Converting Music to Opus", Aside(YET));

      progress.offering(move |showing| {
        showing.sure(
          "Stop Converting Music to Opus?",
          Subject(""),
          &[STOP],
          Box::new(move |confirmed, _| {
            let action = Action::StopRun { job: MUSIC, id };
            let Ok(()) = confirmed.submit_background_job(Submission {
              action,
              application: MUSIC_LIBRARY,
              failure: "Could not stop Music Library conversion",
            });
          }),
        );

        ActionOutcome::Stay
      })
    }
  }
}

fn conversion_label(job: Status) -> Result<&'static str, Never> {
  Ok(match job {
    Status::Idle | Status::Running(_) => "",
    Status::Finished {
      outcome: Outcome::Succeeded,
      ..
    } => "Last conversion finished",
    Status::Finished {
      outcome: Outcome::Failed,
      ..
    } => "Last conversion failed",
    Status::Finished {
      outcome: Outcome::Cancelled,
      ..
    } => "Last conversion cancelled",
  })
}

fn start(showing: &dyn Showing) -> Result<(), Never> {
  showing.submit_background_job(Submission {
    action: Action::Pausable(Pausable::Schedule(Work::BuiltIn(
      console_program_contract::background_job::BuiltInJob::ConvertMusic,
    ))),
    application: MUSIC_LIBRARY,
    failure: "Could not start Music Library conversion",
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_panel_user_interface::background_job::Listing;

  #[test]
  fn a_named_conversion_requires_a_run_id_before_offering_stop() {
    let Ok(unidentified) = conversion_row(Status::Running(None));
    let Ok(id) = console_program_contract::background_job::Id::from_bits(1);
    let Ok(active) = conversion_row(Status::Running(Some(id)));
    assert!(unidentified.more.is_none());
    assert!(active.more.is_some());
  }

  #[test]
  fn an_unconfirmed_conversion_never_offers_to_start_or_stop() {
    let Ok(listing) = Listing {
      entries: Vec::new(),
      active: Vec::new(),
      named: Some(Status::Idle),
    }
    .retain();
    let current = Snapshot::Ready(listing);
    let Ok(idle) = row(&current);
    assert!(idle.does.is_some());
    let mut state = current;
    let Ok(()) = state.begin();
    let Ok(()) = state.resolve(Err(std::io::ErrorKind::PermissionDenied));
    let Ok(unknown) = row(&state);
    assert!(matches!((&unknown.does, &unknown.more), (None, None)));
  }
}
