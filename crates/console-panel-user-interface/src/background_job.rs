//! A panel can submit a background job effect and observe its activity after
//! returning to the page or reopening the window.

use std::path::Path;

use crate::background_work::Pool;
use console_core_effect::{Exit, Runtime};
use console_core_never::Never;
use console_core_state_machine::portable::Effect;
use console_events::again::Worth;
use console_notifications::Application;
use console_operating_system_linux::program_runtime::background_job::{
  BackgroundJobs, DirectoryChange, active_names, changed, changes, queue,
};
use console_program_contract::EventGroup;
use console_program_contract::background_job::{
  Action, Activity, Control, FileOperation, Media, Name, Status, Work,
};
use console_program_runtime::background_job;

#[derive(Clone, Copy)]
pub struct LocalJobs;

impl LocalJobs {
  pub fn run<Value, Fault>(effect: impl Effect<Value, Fault, Self>) -> Result<Value, Fault> {
    effect.run(&mut Self)
  }
}

pub trait JobSource {
  fn active(&self) -> std::io::Result<Vec<String>>;

  fn scheduled(&self) -> std::io::Result<Vec<queue::Entry>>;

  fn queue_changes(&mut self) -> std::io::Result<EventGroup>;

  fn job_changes(&mut self) -> Result<Option<EventGroup>, Never>;
}

impl JobSource for LocalJobs {
  fn active(&self) -> std::io::Result<Vec<String>> {
    active_names()
  }

  fn scheduled(&self) -> std::io::Result<Vec<queue::Entry>> {
    queue::entries()
  }

  fn queue_changes(&mut self) -> std::io::Result<EventGroup> {
    queue::changes()
  }

  fn job_changes(&mut self) -> Result<Option<EventGroup>, Never> {
    changes()
  }
}

use crate::frames::{Notice, tell};
use crate::page::{ActionOutcome, Aside, Handler, Page, Row, Rows, Showing, Subject};
use console_core_effect::{Pausable, pausable::Intent};

pub struct Submission {
  pub action: Action,
  pub application: Application,
  pub failure: &'static str,
}

#[must_use = "this effect does nothing until it is run"]
pub fn watch<Source: JobSource>(page: Page) -> impl Effect<Page, Never, Source> {
  move |source: &mut Source| {
    let observing = match source.queue_changes() {
      Ok(group) => {
        let Ok(watching) = page.with_subscription(group, console_events::again::always);

        watching
      }
      Err(fault) => {
        console_core_logging::warn!("watching background jobs: {fault}");
        page
      }
    };
    let Ok(subscription) = source.job_changes();

    match subscription {
      Some(group) => observing.with_subscription(group, refresh),
      None => Ok(observing),
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn activity(job: Name) -> impl Effect<Activity, Never, Runtime> {
  move |runtime: &mut Runtime| {
    let effect = background_job::activity(job);

    Ok(match runtime.run(effect, BackgroundJobs) {
      Exit::Success(activity) => activity,
      Exit::Failure(fault) => {
        console_core_logging::warn!("checking background job {job:?}: {fault}");

        Activity::Idle
      }
    })
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn status(job: Name) -> impl Effect<Status, Never, Runtime> {
  move |runtime: &mut Runtime| {
    let effect = background_job::status(job);

    Ok(match runtime.run(effect, BackgroundJobs) {
      Exit::Success(status) => status,
      Exit::Failure(fault) => {
        console_core_logging::warn!("reading background job outcome {job:?}: {fault}");
        Status::Idle
      }
    })
  }
}

fn refresh(line: &str) -> Result<Worth, Never> {
  let Ok(observed) = changed(Path::new(line));

  Ok(match observed {
    DirectoryChange::Runtime | DirectoryChange::Task(_) => Worth::Querying,
    DirectoryChange::Unrelated => Worth::Ignoring,
  })
}

#[must_use = "this effect does nothing until it is run"]
pub(crate) fn submit(submission: Submission) -> impl Effect<(), Never, Pool> {
  move |workers: &mut Pool| {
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
      })
      .run(workers);

    match started {
      Ok(()) => Ok(()),
      Err(fault) => report(application, failure, &fault),
    }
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

pub fn batch(
  showing: &dyn Showing,
  application: Application,
  items: Vec<Work>,
) -> Result<(), Never> {
  showing.submit_background_job(Submission {
    action: Action::Batch(items),
    application,
    failure: "Could not start all background jobs",
  })
}

pub fn schedule(
  showing: &dyn Showing,
  application: Application,
  work: Work,
) -> Result<(), Never> {
  showing.submit_background_job(Submission {
    action: Action::Pausable(Pausable::Schedule(work)),
    application,
    failure: "Could not start background job",
  })
}

#[must_use = "this effect does nothing until it is run"]
pub fn scheduled<Source: JobSource>() -> impl Effect<Vec<queue::Entry>, Never, Source> {
  move |source: &mut Source| {
    Ok(match source.scheduled() {
      Ok(entries) => entries,
      Err(fault) => {
        console_core_logging::warn!("reading background jobs: {fault}");
        Vec::new()
      }
    })
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn page<Source: JobSource + Clone + Send + Sync + 'static>()
-> impl Effect<Page, Never, Source> {
  move |source: &mut Source| {
    let reader = source.clone();
    let Ok(rows) = Rows::computed(move || match job_rows(&reader) {
      Ok(rows) => rows,
      Err(fault) => {
        console_core_logging::warn!("listing background jobs: {fault}");
        let Ok(row) = Row::text("Could not read background jobs", Aside(""));

        vec![row]
      }
    });
    let Ok(page) = Page::new("Background Jobs", rows);

    watch(page).run(source)
  }
}

fn job_rows(source: &impl JobSource) -> std::io::Result<Vec<Row>> {
  let entries = source.scheduled()?;
  let active = source.active()?;
  let mut scheduled_names = std::collections::BTreeSet::new();
  let mut rows = Vec::new();

  for entry in &entries {
    let Ok(name) = entry.name();
    let _inserted = scheduled_names.insert(name);
    let Ok(row) = job_row(entry);

    rows.push(row);
  }

  for name in active
    .into_iter()
    .filter(|name| !scheduled_names.contains(name))
  {
    let Ok(row) = Row::text(&name.replace('-', " "), Aside("Running"));

    rows.push(row);
  }

  match rows.as_slice() {
    [] => {
      let Ok(empty) = Row::text("No background jobs", Aside(""));

      rows.push(empty);
    }
    [_, ..] => {}
  }

  Ok(rows)
}

pub fn job_row(entry: &queue::Entry) -> Result<Row, Never> {
  let title = match &entry.work {
    Work::AnalyzeMusic => "Scan Music for Possible Duplicates".to_owned(),
    Work::Artwork { album, .. } => format!("Find Album Art · {album}"),
    Work::DictationModel => "Download Dictation Model".to_owned(),
    Work::DictationEngine => "Set Up Dictation".to_owned(),
    Work::Install { title, .. } => format!("Install · {title}"),
    Work::BrowserDownload { filename, .. } => format!("Browser · {filename}"),
    Work::File { path, operation } => {
      let verb = match operation {
        FileOperation::ConvertFolder => "Convert All Media",
        FileOperation::RenderWallpaper => "Render Wallpaper",
        FileOperation::Extract { .. } => "Unzip",
        FileOperation::Copy { .. } => "Copy",
        FileOperation::Move { .. } => "Move",
      };
      format!("{verb} · {path}")
    }
    Work::ConvertMusic => "Convert Music to Opus".to_owned(),
    Work::Download { media, title, .. } => {
      let kind = match media {
        Media::Audio => "Audio",
        Media::Video => "Video",
        Media::Book => "Book",
      };

      format!("{kind} · {title}")
    }
  };
  let (aside, primary) = match entry.intent {
    Intent::Paused => ("Paused · Resume", Control::Resume),
    Intent::Failed => ("Failed · Retry", Control::Resume),
    Intent::Ready | Intent::Retry | Intent::LastAttempt => {
      let aside = match entry.activity() {
        Ok(Activity::Running) if matches!(entry.work, Work::Install { .. }) => {
          return Row::text(&title, Aside("Installing"));
        }
        Ok(Activity::Running) => "Running · Pause",
        Ok(Activity::Idle) => match entry.intent {
          Intent::Retry | Intent::LastAttempt => "Retry pending · Pause",
          Intent::Ready | Intent::Paused | Intent::Failed | Intent::Removed => "Queued · Pause",
        },
        Err(fault) => {
          console_core_logging::warn!("checking background job: {fault}");
          "Status unknown · Pause"
        }
      };

      (aside, Control::Pause)
    }
    Intent::Removed => return Row::text(&title, Aside("Finished")),
  };
  let key = entry.key;
  let manage = move |showing: &dyn Showing, control| {
    let Ok(()) = showing.submit_background_job(Submission {
      action: Action::Pausable(Pausable::Manage { key, control }),
      application: Application("Background Jobs"),
      failure: "Could not update background job",
    });
  };
  let Ok(handler) = Handler::and_stay(move |showing| manage(showing, primary));
  let Ok(row) = Row::new(&title, Aside(aside), handler);

  row.offering(move |showing| {
    showing.sure(
      "Cancel background job?",
      Subject(&title),
      &["Cancel Job"],
      Box::new(move |confirmed, _| manage(confirmed, Control::Cancel)),
    );

    ActionOutcome::Stay
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[derive(Clone)]
  struct Recorded {
    reads: std::sync::mpsc::SyncSender<&'static str>,
  }

  impl JobSource for Recorded {
    fn active(&self) -> std::io::Result<Vec<String>> {
      assert_eq!(self.reads.try_send("active"), Ok(()));
      Ok(Vec::new())
    }

    fn scheduled(&self) -> std::io::Result<Vec<queue::Entry>> {
      assert_eq!(self.reads.try_send("entries"), Ok(()));
      Ok(Vec::new())
    }

    fn queue_changes(&mut self) -> std::io::Result<EventGroup> {
      assert_eq!(self.reads.try_send("queue"), Ok(()));
      Err(std::io::Error::from(std::io::ErrorKind::NotFound))
    }

    fn job_changes(&mut self) -> Result<Option<EventGroup>, Never> {
      assert_eq!(self.reads.try_send("jobs"), Ok(()));
      Ok(None)
    }
  }

  #[test]
  fn an_unavailable_queue_does_not_skip_the_job_subscription() {
    let (reads, observed) = std::sync::mpsc::sync_channel(4);
    let mut source = Recorded { reads };
    let request = page();
    assert!(observed.try_iter().next().is_none());
    let Ok(_page) = request.run(&mut source);
    assert!(observed.try_iter().eq(["queue", "jobs"]));
    let Ok(entries) = scheduled().run(&mut source);
    assert!(entries.is_empty());
    assert!(observed.try_iter().eq(["entries"]));
  }

  #[test]
  fn a_paused_job_offers_resume_and_a_separate_cancellation() -> std::io::Result<()> {
    let mut entry = queue::Entry::capture(Work::ConvertMusic)?;
    entry.intent = Intent::Paused;
    let Ok(row) = job_row(&entry);
    assert_eq!(row.says, "Convert Music to Opus");
    assert_eq!(row.aside, "Paused · Resume");
    assert!(row.does.is_some());
    assert!(row.more.is_some());
    Ok(())
  }
}
