//! Music Library actions for the named conversion job.

use console_core_internal_programs::InternalProgram;
use console_core_never::Never;
use console_notifications::Application;
use console_panel_user_interface::background_job::{Submission, activity};
use console_panel_user_interface::page::{
  ActionOutcome, Aside, Handler, Row, Showing, Subject, YET,
};
use console_panel_user_interface::tasks::STOP;
use console_program_contract::Command;
use console_program_contract::background_job::{Action, Activity, Name};

const JOB: Name = Name("music-library-conversion");
const MUSIC_LIBRARY: Application = Application("Music Library");

pub(super) fn row() -> Result<Row, Never> {
  let Ok(activity) = activity(JOB);

  match activity {
    Activity::Idle => {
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

      Row::new("Convert Music to Opus", Aside(""), confirm)
    }
    Activity::Running => {
      let Ok(progress) = Row::text("Converting Music to Opus", Aside(YET));

      progress.offering(|showing| {
        showing.sure(
          "Stop Converting Music to Opus?",
          Subject(""),
          &[STOP],
          Box::new(|confirmed, _| {
            let Ok(()) = confirmed.submit_background_job(Submission {
              action: Action::Stop(JOB),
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
