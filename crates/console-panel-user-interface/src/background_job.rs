//! A panel can submit a background job effect and observe its activity after
//! returning to the page or reopening the window.

use std::path::Path;

use console_core_effect::{Exit, Runtime};
use console_core_never::Never;
use console_events::again::Worth;
use console_notifications::Application;
use console_operating_system_linux::program_runtime::background_job::{
  BackgroundJobs, DirectoryChange, changed, changes,
};
use console_program_contract::background_job::{Action, Activity, Name, Status};
use console_program_runtime::background_job;

use crate::frames::{Notice, tell};
use crate::page::Page;

pub struct Submission {
  pub action: Action,
  pub application: Application,
  pub failure: &'static str,
}

pub fn watch(page: Page) -> Result<Page, Never> {
  let Ok(subscription) = changes();

  match subscription {
    Some(group) => page.with_subscription(group, refresh),
    None => Ok(page),
  }
}

pub fn activity(job: Name) -> Result<Activity, Never> {
  let effect = background_job::activity(job);

  Ok(match Runtime::default().run(effect, BackgroundJobs) {
    Exit::Success(activity) => activity,
    Exit::Failure(fault) => {
      console_core_logging::warn!("checking background job {job:?}: {fault}");

      Activity::Idle
    }
  })
}

pub fn status(job: Name) -> Result<Status, Never> {
  let effect = background_job::status(job);

  Ok(match Runtime::default().run(effect, BackgroundJobs) {
    Exit::Success(status) => status,
    Exit::Failure(fault) => {
      console_core_logging::warn!("reading background job outcome {job:?}: {fault}");
      Status::Idle
    }
  })
}

fn refresh(line: &str) -> Result<Worth, Never> {
  let Ok(observed) = changed(Path::new(line));

  Ok(match observed {
    DirectoryChange::Runtime | DirectoryChange::Job(_) => Worth::Querying,
    DirectoryChange::Unrelated => Worth::Ignoring,
  })
}

pub(crate) fn submit(submission: Submission) -> Result<(), Never> {
  let Submission {
    action: request,
    application,
    failure,
  } = submission;
  let effect = background_job::action(request);
  let started = crate::background_work::PROCESS_JOBS
    .background
    .submit(move || {
      match Runtime::default().run(effect, BackgroundJobs) {
        Exit::Success(()) => {}
        Exit::Failure(fault) => {
          let Ok(()) = report(application, failure, &fault);
        }
      }

      let Ok(()) = tell(Notice::Rows);
    });

  match started {
    Ok(()) => Ok(()),
    Err(fault) => report(application, failure, &fault),
  }
}

fn report(
  application: Application,
  failure: &str,
  fault: &impl std::fmt::Display,
) -> Result<(), Never> {
  console_core_logging::warn!("{failure}: {fault}");

  console_notifications::LocalNotifications::run(console_notifications::notify(
    application,
    failure,
    None,
  ))
}
