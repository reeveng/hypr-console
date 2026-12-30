use console_core_never::Never;
use console_panel_user_interface::page::{Aside, Handler, Row};
use console_panel_user_interface::tasks::TaskFeedback;
use console_program_contract::{Answer, ExitStatus};

const ADD: &str = "Add Fingerprint";
const SCANNING: &str = "Scan your right index finger after approval";

#[derive(Clone, Copy, console_core_words::Words)]
enum Status {
  #[words(label = "May require your password")]
  Ready,
  #[words(label = "Fingerprint added")]
  Enrolled,
  #[words(label = "Canceled")]
  Cancelled,
  #[words(label = "Could not add fingerprint")]
  Failed,
}

impl Status {
  fn from_answer(answer: &Answer) -> Result<Self, Never> {
    Ok(match answer.status {
      ExitStatus::Success => Status::Enrolled,
      ExitStatus::Interrupt => Status::Cancelled,
      ExitStatus::Failure(_) => {
        console_core_logging::debug!(
          "fingerprint enrollment failed: {} {}",
          answer.output.trim(),
          answer.error_output.trim()
        );
        Status::Failed
      }
    })
  }
}

pub(super) struct Enrollment(TaskFeedback<Status>);

impl Enrollment {
  pub(super) fn new() -> Result<Self, Never> {
    TaskFeedback::new(Status::from_answer).map(Self)
  }

  pub(super) fn row<P: crate::Security>(&self) -> Result<Row, Never> {
    let command = match P::enroll() {
      Ok(Some(command)) => command,
      Ok(None) => return Row::text(ADD, Aside("Requires fprintd")),
    };
    let Ok(task) = self.0.task(command.clone());
    let Ok(run) = Handler::and_stay(move |showing| showing.run(task.clone()));
    let Ok(latest) = self.0.status();
    let Ok(aside) = latest
      .map_or(Status::Ready, core::convert::identity)
      .label();
    let Ok(row) = Row::new(ADD, Aside(aside), run);
    row.while_running(&command, SCANNING)
  }
}
