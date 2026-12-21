//! Music Library actions for the named conversion job.

use console_core_never::Never;
use console_notifications::Application;
use console_operating_system_linux::program_runtime::background_job::queue::MUSIC;
use console_panel_user_interface::background_job::{Submission, job_row, scheduled, status};
use console_panel_user_interface::page::{
  ActionOutcome, Aside, Handler, Row, Showing, Subject, YET,
};
use console_panel_user_interface::tasks::STOP;
use console_program_contract::background_job::{Action, Outcome, Pausable, Status, Work};

const MUSIC_LIBRARY: Application = Application("Music Library");

pub(super) fn row() -> Result<Row, Never> {
  let Ok(entries) = console_panel_user_interface::background_job::LocalJobs::run(scheduled());

  match entries
    .iter()
    .find(|entry| entry.work == Work::ConvertMusic)
  {
    Some(entry) => return job_row(entry),
    None => {}
  }

  let Ok(job) =
    console_core_state_machine::portable::Effect::run(status(MUSIC), &mut Default::default());

  match job {
    Status::Idle | Status::Finished { .. } => {
      let aside = match job {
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
      };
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
    Status::Running(id) => {
      let Ok(progress) = Row::text("Converting Music to Opus", Aside(YET));

      progress.offering(move |showing| {
        showing.sure(
          "Stop Converting Music to Opus?",
          Subject(""),
          &[STOP],
          Box::new(move |confirmed, _| {
            let action = match id {
              Some(active) => Action::StopRun {
                job: MUSIC,
                id: active,
              },
              None => Action::Stop(MUSIC),
            };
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

fn start(showing: &dyn Showing) -> Result<(), Never> {
  showing.submit_background_job(Submission {
    action: Action::Pausable(Pausable::Schedule(Work::ConvertMusic)),
    application: MUSIC_LIBRARY,
    failure: "Could not start Music Library conversion",
  })
}
