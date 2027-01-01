//! A panel can submit a background job effect and observe its activity after
//! returning to the page or reopening the window.

use console_core_iteration::reject::*;
use console_core_synchronization::nonpoison::Mutex;
use std::io;
use std::path::Path;

use crate::page::{Retained, retained};
use console_core_state_machine::observation::Observation;

use crate::background_work::Pool;
use console_core_never::Never;
use console_core_state_machine::portable::Effect;
use console_device_events_client::again::Worth;
use console_notifications_client::Application;
use console_operating_system::program_runtime::background_job::{
  BackgroundJobs, DirectoryChange, active_names, changed, changes, queue,
};
use console_program_contract::EventGroup;
use console_program_contract::background_job::{
  Action, Activity, Control, FileOperation, Intent, Key, Media, Name, Pausable, Status, Work,
  WorkPolicy,
};
use console_program_contract::pausable::StartDenied;
use console_program_lifetime::{Cause, Defect};
use console_program_runtime::background_job::Platform;

#[derive(Clone, Copy)]
pub struct LocalJobs;

impl LocalJobs {
  pub fn run<Value, Fault>(effect: impl Effect<Value, Fault, Self>) -> Result<Value, Fault> {
    effect.provide(Self).run(&mut ())
  }
}

pub trait JobSource {
  fn active(&self) -> std::io::Result<Vec<String>>;

  fn scheduled(&self, query: Query) -> io::Result<Vec<Job>>;

  fn status(&self, job: Name) -> io::Result<Status>;

  fn queue_changes(&mut self) -> std::io::Result<EventGroup>;

  fn job_changes(&mut self) -> Result<Option<EventGroup>, Never>;
}

fn observe_entry(entry: queue::Entry) -> io::Result<Job> {
  let Ok(name) = entry.name();
  let activity = match entry.intent.permit_start() {
    Ok(()) => entry.activity()?,
    Err(StartDenied::Suspended | StartDenied::RequiresAttention) => Activity::Idle,
  };
  Ok(Job {
    key: entry.key,
    work: entry.work,
    intent: entry.intent,
    name,
    activity,
  })
}

impl JobSource for LocalJobs {
  fn active(&self) -> std::io::Result<Vec<String>> {
    active_names()
  }

  fn scheduled(&self, query: Query) -> io::Result<Vec<Job>> {
    let entries = queue::observed_entries()?;
    entries
      .into_iter()
      .reject(|entry| match query {
        Query::All => false,
        Query::Matching(accepts) => !accepts(&entry.work),
        Query::Named(wanted) => {
          let Ok(name) = entry.name();
          name != wanted.0
        }
      })
      .map(observe_entry)
      .collect()
  }

  fn status(&self, job: Name) -> io::Result<Status> {
    BackgroundJobs.status(job)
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
        let Ok(watching) = page.with_subscription(group, console_device_events_client::again::always);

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

#[doc = "A row can inspect this value without access to the queue, runtime or filesystem."]
pub struct Job {
  pub key: Key,
  pub work: Work,
  pub intent: Intent,
  pub name: String,
  pub activity: Activity,
}

#[derive(Clone, Copy)]
pub enum Query {
  Matching(fn(&Work) -> bool),
  All,
  Named(Name),
}

pub struct Listing {
  pub entries: Vec<Job>,
  pub active: Vec<String>,
  pub named: Option<Status>,
}

impl Listing {
  pub fn retain(self) -> Result<Retained<Self>, Never> {
    retained(self)
  }
}

pub type Snapshot = Observation<Retained<Listing>, io::ErrorKind>;

pub struct Unavailable;

pub fn find(
  snapshot: &Snapshot,
  matches: impl Fn(&Work) -> bool,
) -> Result<Option<&Job>, Unavailable> {
  match snapshot {
    Snapshot::Ready(listing) => Ok(listing.entries.iter().find(|job| matches(&job.work))),
    Snapshot::Empty | Snapshot::Reading(_) | Snapshot::Failed { .. } => Err(Unavailable),
  }
}

fn named_status(
  source: &impl JobSource,
  entries: &[Job],
  name: Name,
) -> io::Result<Option<Status>> {
  entries
    .iter()
    .find(|job| job.name == name.0)
    .map_or_else(|| source.status(name).map(Some), |_| Ok(None))
}

fn read(source: &impl JobSource, query: Query) -> io::Result<Listing> {
  let entries = source.scheduled(query)?;
  let listing = Listing {
    entries,
    active: Vec::new(),
    named: None,
  };

  match query {
    Query::Matching(_) => Ok(listing),
    Query::All => source.active().map(|active| Listing { active, ..listing }),
    Query::Named(name) => {
      named_status(source, &listing.entries, name).map(|named| Listing { named, ..listing })
    }
  }
}

#[doc = "One reader per computed page. The panel coalesces invalidations while the row"]
#[doc = "worker is busy. A concurrent preview may borrow the last result but cannot"]
#[doc = "publish a competing read. No guard is held while the provider runs."]
pub fn observer(source: impl JobSource, query: Query) -> Result<impl Fn() -> Snapshot, Never> {
  let last = Mutex::new(Snapshot::Empty);
  Ok(move || {
    {
      let mut state = last.lock();

      match &*state {
        Snapshot::Reading(_) => return state.clone(),
        Snapshot::Empty | Snapshot::Ready(_) | Snapshot::Failed { .. } => {
          let Ok(()) = state.begin();
        }
      }
    }

    let result = match read(&source, query) {
      Ok(listing) => {
        let Ok(value) = listing.retain();
        Ok(value)
      }
      Err(fault) => {
        console_core_logging::warn!("reading background jobs: {fault}");
        Err(fault.kind())
      }
    };
    let mut state = last.lock();
    let Ok(()) = state.resolve(result);
    state.clone()
  })
}

#[doc = "Keep old data visible without authorizing any stale job controls."]
pub fn unavailable() -> Result<Row, Never> {
  Row::placeholder("Background job status unavailable")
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
    let started = crate::background_work::PROCESS_JOBS
      .background
      .submit(move || {
        let Ok(()) = execute(
          &BackgroundJobs,
          &request,
          |fault| report(application, failure, &fault),
          || tell(Notice::Rows),
        );
      })
      .run(workers);

    match started {
      Ok(()) => Ok(()),
      Err(fault) => report(application, failure, &fault),
    }
  }
}

// The worker already owns execution. Catch a provider defect here so it
// follows the same notification and refresh path as a service failure.
fn execute<Jobs: Platform + std::panic::RefUnwindSafe>(
  jobs: &Jobs,
  request: &Action,
  failed: impl FnOnce(Cause<Jobs::Error>) -> Result<(), Never>,
  refresh: impl FnOnce() -> Result<(), Never>,
) -> Result<(), Never> {
  let fault = match std::panic::catch_unwind(|| jobs.apply(request)) {
    Ok(Ok(())) => return refresh(),
    Ok(Err(fault)) => Cause::Fail(fault),
    Err(payload) => Cause::Die(Defect::Panic(payload)),
  };
  let Ok(()) = failed(fault);
  refresh()
}

fn report(
  application: Application,
  failure: &str,
  fault: &impl std::fmt::Display,
) -> Result<(), Never> {
  console_core_logging::warn!("{failure}: {fault}");

  console_notifications_client::LocalNotifications::run(console_notifications_client::notify(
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
pub fn page<Source: JobSource + Clone + Send + Sync + 'static>()
-> impl Effect<Page, Never, Source> {
  move |source: &mut Source| {
    let Ok(read) = observer(source.clone(), Query::All);
    let Ok(rows) = Rows::computed(move || {
      let Ok(rows) = job_rows(&read());
      rows
    });
    let Ok(page) = Page::new("Background Jobs", rows);
    watch(page).run(source)
  }
}

fn job_rows(snapshot: &Snapshot) -> Result<Vec<Row>, Never> {
  let mut rows = Vec::new();

  match snapshot {
    Snapshot::Ready(listing) => {
      let Ok(()) = append_jobs(&mut rows, listing, "Running", job_row);
    }
    Snapshot::Empty | Snapshot::Reading(_) | Snapshot::Failed { .. } => {
      let Ok(row) = unavailable();
      rows.push(row);
      let Ok(previous) = snapshot.snapshot();

      for listing in previous.iter() {
        let Ok(()) = append_jobs(&mut rows, listing, "Last known", stale_row);
      }
    }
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

fn append_jobs(
  rows: &mut Vec<Row>,
  current: &Listing,
  aside: &str,
  render: fn(&Job) -> Result<Row, Never>,
) -> Result<(), Never> {
  let mut names = std::collections::BTreeSet::new();

  for entry in &current.entries {
    let _inserted = names.insert(&entry.name);
    let Ok(row) = render(entry);
    rows.push(row);
  }

  for name in current.active.iter().reject(|name| names.contains(*name)) {
    let Ok(row) = Row::text(&name.replace('-', " "), Aside(aside));
    rows.push(row);
  }

  Ok(())
}

pub fn observed_row(snapshot: &Snapshot, job: &Job) -> Result<Row, Never> {
  match snapshot {
    Snapshot::Ready(_) => job_row(job),
    Snapshot::Empty | Snapshot::Reading(_) | Snapshot::Failed { .. } => stale_row(job),
  }
}

pub fn stale_row(entry: &Job) -> Result<Row, Never> {
  let Ok(title) = title(entry);
  Row::text(&title, Aside("Last known"))
}

use console_program_contract::background_job::{BuiltInJob, DownloadJob};

fn title(entry: &Job) -> Result<String, Never> {
  Ok(match &entry.work {
    Work::BuiltIn(task) => return built_in_title(*task),
    Work::Artwork { album, .. } => format!("Find Album Art for {album}"),
    Work::Install { title, .. } => format!("Install {title}"),
    Work::Download(task) => return download_title(task),
    Work::File { path, operation } => return file_title(path, operation),
  })
}

fn built_in_title(task: BuiltInJob) -> Result<String, Never> {
  Ok(
    match task {
      BuiltInJob::AnalyzeMusic => "Scan Music for Possible Duplicates",
      BuiltInJob::DictationModel => "Download Dictation Model",
      BuiltInJob::DictationEngine => "Set Up Dictation",
      BuiltInJob::ConvertMusic => "Convert Music to Opus",
    }
    .to_owned(),
  )
}

fn file_title(path: &str, operation: &FileOperation) -> Result<String, Never> {
  let verb = match operation {
    FileOperation::ConvertFolder => "Convert All Media",
    FileOperation::RenderWallpaper => "Render Wallpaper",
    FileOperation::Extract { .. } => "Unzip",
    FileOperation::Copy { .. } => "Copy",
    FileOperation::Move { .. } => "Move",
  };

  Ok(format!("{verb} {path}"))
}

fn download_title(task: &DownloadJob) -> Result<String, Never> {
  Ok(match task {
    DownloadJob::Browser { filename, .. } => format!("Browser download ({filename})"),
    DownloadJob::Media { media, title, .. } => {
      let kind = match media {
        Media::Audio => "Audio",
        Media::Video => "Video",
        Media::Book => "Book",
      };

      format!("{kind} — {title}")
    }
  })
}

fn job_controls(entry: &Job) -> Result<(&'static str, Option<Control>), Never> {
  let queued = match entry.intent {
    Intent::Paused => return Ok(("Paused (Resume)", Some(Control::Resume))),
    Intent::Failed => return Ok(("Failed (Retry)", Some(Control::Resume))),
    Intent::Removed => return Ok(("Finished", None)),
    Intent::Retry | Intent::LastAttempt => "Retry pending (Pause)",
    Intent::Ready => "Queued (Pause)",
  };

  active_controls(entry, queued)
}

fn active_controls(
  entry: &Job,
  queued: &'static str,
) -> Result<(&'static str, Option<Control>), Never> {
  let aside = match (entry.activity, WorkPolicy::from(&entry.work)) {
    (Activity::Running, WorkPolicy::Installation) => return Ok(("Installing", None)),
    (Activity::Running, _) => "Running (Pause)",
    (Activity::Idle, _) => queued,
  };
  Ok((aside, Some(Control::Pause)))
}

pub fn job_row(entry: &Job) -> Result<Row, Never> {
  let Ok(title) = title(entry);
  let Ok((aside, action)) = job_controls(entry);
  let primary = match action {
    Some(control) => control,
    None => return Row::text(&title, Aside(aside)),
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

  #[test]
  fn each_worker_result_refreshes_rows_once_after_reporting_any_failure() {
    struct Jobs;
    impl Platform for Jobs {
      type Error = io::ErrorKind;

      fn apply(&self, action: &Action) -> Result<(), Self::Error> {
        match action {
          Action::Stop(Name("success")) => Ok(()),
          Action::Stop(Name("denied")) => Err(io::ErrorKind::PermissionDenied),
          _ => std::panic::resume_unwind(Box::new("provider defect")),
        }
      }

      fn activity(&self, _: Name) -> Result<Activity, Self::Error> {
        Err(io::ErrorKind::Unsupported)
      }
    }

    for (job, expected) in [
      ("success", &["rows"][..]),
      ("denied", &["denied", "rows"][..]),
      ("panic", &["panic", "rows"][..]),
    ] {
      let events = std::cell::RefCell::new(Vec::new());
      let Ok(()) = execute(
        &Jobs,
        &Action::Stop(Name(job)),
        |fault| {
          events.borrow_mut().push(match fault {
            Cause::Fail(io::ErrorKind::PermissionDenied) => "denied",
            Cause::Die(Defect::Panic(_)) => "panic",
            _ => "unexpected",
          });
          Ok(())
        },
        || {
          events.borrow_mut().push("rows");
          Ok(())
        },
      );
      assert_eq!(events.into_inner(), expected);
    }
  }

  #[derive(Clone)]
  struct Recorded {
    reads: std::sync::mpsc::SyncSender<&'static str>,
  }

  impl JobSource for Recorded {
    fn active(&self) -> std::io::Result<Vec<String>> {
      assert_eq!(self.reads.try_send("active"), Ok(()));
      Ok(Vec::new())
    }

    fn status(&self, _: Name) -> io::Result<Status> {
      Err(io::Error::from(io::ErrorKind::PermissionDenied))
    }

    fn scheduled(&self, _: Query) -> io::Result<Vec<Job>> {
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
    let Ok(read) = observer(source, Query::Matching(|_| true));
    assert!(matches!(read(), Snapshot::Ready(listing) if listing.entries.is_empty()));
    assert!(observed.try_iter().eq(["entries"]));
  }

  #[test]
  fn a_failed_named_read_is_never_an_idle_job() {
    let (reads, _seen) = std::sync::mpsc::sync_channel(2);
    let Ok(read) = observer(Recorded { reads }, Query::Named(Name("job")));
    assert!(matches!(
      read(),
      Snapshot::Failed {
        previous: None,
        error: io::ErrorKind::PermissionDenied,
      }
    ));
  }

  #[test]
  fn a_failed_read_preserves_jobs_without_controls_until_an_empty_success() {
    let Ok(key) = Key::from_bits(1);
    let mut snapshot = Snapshot::Empty;
    let Ok(listing) = retained(Listing {
      entries: vec![Job {
        key,
        work: Work::BuiltIn(console_program_contract::background_job::BuiltInJob::ConvertMusic),
        intent: Intent::Ready,
        name: String::from("music"),
        activity: Activity::Running,
      }],
      named: None,
      active: vec![String::from("music")],
    });
    let Ok(()) = snapshot.resolve(Ok(listing));
    let Ok(live) = job_rows(&snapshot);
    assert_eq!(live.len(), 1);
    assert!(live.iter().all(|row| row.does.is_some()));
    let Ok(()) = snapshot.begin();
    let Ok(()) = snapshot.resolve(Err(io::ErrorKind::InvalidData));
    let Ok(stale) = job_rows(&snapshot);
    assert_eq!(stale.len(), 2);
    assert!(stale.iter().any(|row| row.aside == "Last known"));
    assert!(
      stale
        .iter()
        .all(|row| matches!((&row.does, &row.more), (None, None)))
    );
    let Ok(empty) = retained(Listing {
      entries: Vec::new(),
      active: Vec::new(),
      named: None,
    });
    let Ok(()) = snapshot.resolve(Ok(empty));
    let Ok(rows) = job_rows(&snapshot);
    assert!(matches!(rows.as_slice(), [row] if row.says == "No background jobs"));
  }

  #[test]
  fn running_installation_hides_controls_until_the_service_stops() {
    let Ok(key) = Key::from_bits(1);
    let mut entry = Job {
      key,
      name: String::from("install"),
      intent: Intent::Ready,
      activity: Activity::Running,
      work: Work::Install {
        package: "example".to_owned(),
        title: "Example".to_owned(),
      },
    };
    let Ok(row) = job_row(&entry);
    assert_eq!(row.aside, "Installing");
    assert!(row.does.is_none());
    assert!(row.more.is_none());
    entry.activity = Activity::Idle;
    let Ok(queued) = job_row(&entry);
    assert_eq!(queued.aside, "Queued (Pause)");
    assert!(queued.does.is_some());
    assert!(queued.more.is_some());
  }

  #[test]
  fn a_paused_job_offers_resume_and_a_separate_cancellation() -> std::io::Result<()> {
    let Ok(key) = Key::from_bits(1);
    let entry = Job {
      key,
      name: String::from("music"),
      intent: Intent::Paused,
      activity: Activity::Idle,
      work: Work::BuiltIn(console_program_contract::background_job::BuiltInJob::ConvertMusic),
    };
    let Ok(row) = job_row(&entry);
    assert_eq!(row.says, "Convert Music to Opus");
    assert_eq!(row.aside, "Paused (Resume)");
    assert!(row.does.is_some());
    assert!(row.more.is_some());
    Ok(())
  }
}
