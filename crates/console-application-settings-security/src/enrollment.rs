use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, TrySendError, sync_channel};
use std::sync::{Mutex, TryLockError};

use console_core_never::Never;
use console_panel_user_interface::page::{Aside, Handler, Row};
use console_panel_user_interface::tasks::Task;
use console_program_contract::{Answer, ExitStatus};

const ADD: &str = "Add Fingerprint";
const SCANNING: &str = "Scan your right index finger after approval";

#[derive(Clone, Copy)]
enum Status {
  Ready,
  Enrolled,
  Cancelled,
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

  fn label(self) -> Result<&'static str, Never> {
    Ok(match self {
      Self::Ready => "May require your password",
      Self::Enrolled => "Fingerprint added",
      Self::Cancelled => "Canceled",
      Self::Failed => "Could not add fingerprint",
    })
  }
}

struct Feedback {
  replies: Receiver<Status>,
  status: Status,
}

pub(super) struct Enrollment {
  finished: SyncSender<Status>,
  feedback: Mutex<Feedback>,
}

impl Enrollment {
  pub(super) fn new() -> Result<Self, Never> {
    let (finished, replies) = sync_channel(1);
    Ok(Self {
      finished,
      feedback: Mutex::new(Feedback {
        replies,
        status: Status::Ready,
      }),
    })
  }

  pub(super) fn row<P: crate::Security>(&self) -> Result<Row, Never> {
    let command = match P::enroll() {
      Ok(Some(command)) => command,
      Ok(None) => return Row::text(ADD, Aside("Requires fprintd")),
    };
    let Ok(task) = Task::of(command.clone());
    let finished = self.finished.clone();
    let Ok(task_with_feedback) = task.then(move |answer| {
      let Ok(status) = Status::from_answer(answer);

      match finished.try_send(status) {
        Ok(()) => {}
        Err(TrySendError::Disconnected(_)) => return Ok(None),
        Err(TrySendError::Full(_)) => {
          console_core_logging::warn!("fingerprint enrollment feedback was still pending");
        }
      }

      Ok(None)
    });
    let Ok(run) = Handler::and_stay(move |showing| showing.run(task_with_feedback.clone()));
    let Ok(status) = self.status();
    let Ok(aside) = status.label();
    let Ok(row) = Row::new(ADD, Aside(aside), run);
    row.while_running(&command, SCANNING)
  }

  fn status(&self) -> Result<Status, Never> {
    let mut feedback = match self.feedback.try_lock() {
      Ok(held) => held,
      Err(TryLockError::WouldBlock) => return Ok(Status::Ready),
      Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
    };

    match feedback.replies.try_recv() {
      Ok(status) => feedback.status = status,
      Err(TryRecvError::Empty | TryRecvError::Disconnected) => return Ok(feedback.status),
    }

    Ok(feedback.status)
  }
}
