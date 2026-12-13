//! Music Library actions for the named conversion job.

use console_core_internal_programs::InternalProgram;
use console_core_never::Never;
use console_notifications::Application;
use console_panel_user_interface::background_job::{Submission, status};
use console_panel_user_interface::page::{
  ActionOutcome, Aside, Handler, Row, Showing, Subject, YET,
};
use console_panel_user_interface::tasks::STOP;
use console_program_contract::Command;
use console_program_contract::background_job::{Action, Name, Outcome, Status};

const JOB: Name = Name("music-library-conversion");
const MUSIC_LIBRARY: Application = Application("Music Library");

pub(super) fn row() -> Result<Row, Never> {
  let Ok(job) = status(JOB);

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
                job: JOB,
                id: active,
              },
              None => Action::Stop(JOB),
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
  let Ok(command) = Command::internal(InternalProgram::DownloadsFormat, &["--music-library"]);
  showing.submit_background_job(Submission {
    action: Action::Start { job: JOB, command },
    application: MUSIC_LIBRARY,
    failure: "Could not start Music Library conversion",
  })
}
