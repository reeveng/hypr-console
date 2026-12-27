//! Durable user requests. A record describes work we know how to restart.
//! Never persist an executable, arbitrary arguments, or a process identity.
//! Controls serialize across processes through the systemd call. The exit
//! helper needs only the short record lock, never held while waiting for it.

use console_core_iteration::reject::*;
use console_core_arithmetic::WithinLimitsSubtract;
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fs::File;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use console_core_atomic_writes::{
  Effect, LocalFiles, filesystem, gone, open_lock_file, read_bounded_text, whole,
};
use console_program_contract::pausable::{Intent, Operation, Request, Scheduler, Task};
use console_core_external_programs::Program;
use console_core_internal_programs::InternalProgram;
use console_core_never::Never;
use console_core_places::{Base, LocalPlaces};
use console_core_randomness::{Randomness, SystemRandomness};
use console_core_state_machine::SingleEffectMachine;
use console_program_contract::background_job::{
  Activity, Control, FileOperation, Id, Key, Media, Outcome, Status, Work,
};
use console_program_contract::{Command, EventGroup, ExitStatus};
use console_program_runtime::commands::{self, Streams};

use console_operating_system_linux_program_runtime::commands::{Linux, Timing};

use super::{Records, ServiceExit, operate, parse_id};

pub use console_program_contract::background_job::MUSIC;
const LIMIT: u32 = 64 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
  pub key: Key,
  pub work: Work,
  pub intent: Intent,
  binding: Option<String>,
}

impl Entry {
  pub fn name(&self) -> Result<String, Never> {
    Ok(match self.work {
      Work::Download(console_program_contract::background_job::DownloadJob::Media { .. }) => format!("download-{:032x}", self.key.0),
      Work::BuiltIn(console_program_contract::background_job::BuiltInJob::ConvertMusic) => MUSIC.0.to_owned(),
      Work::BuiltIn(console_program_contract::background_job::BuiltInJob::AnalyzeMusic) => "music-library-analysis".to_owned(),
      Work::BuiltIn(console_program_contract::background_job::BuiltInJob::DictationModel) => "dictation-model".to_owned(),
      Work::BuiltIn(console_program_contract::background_job::BuiltInJob::DictationEngine) => "dictation-engine".to_owned(),
      Work::Artwork { .. }
      | Work::File { .. }
      | Work::Install { .. }
      | Work::Download(console_program_contract::background_job::DownloadJob::Browser {
        ..
      }) => format!("work-{:032x}", self.key.0),
    })
  }

  pub fn activity(&self) -> io::Result<Activity> {
    match &self.work {
      Work::Download(console_program_contract::background_job::DownloadJob::Browser {
        ..
      }) => {
        let store = Store::open()?;

        let checked_value = store.browser_activity(self.key)?;

        match checked_value {
          Activity::Running => return Ok(Activity::Running),
          Activity::Idle => {}
        }
      }
      Work::BuiltIn(console_program_contract::background_job::BuiltInJob::AnalyzeMusic)
      | Work::Artwork { .. }
      | Work::BuiltIn(console_program_contract::background_job::BuiltInJob::ConvertMusic)
      | Work::Download(console_program_contract::background_job::DownloadJob::Media { .. })
      | Work::Install { .. }
      | Work::File { .. }
      | Work::BuiltIn(console_program_contract::background_job::BuiltInJob::DictationEngine)
      | Work::BuiltIn(console_program_contract::background_job::BuiltInJob::DictationModel) => {}
    }

    let Ok(name) = self.name();
    let records = Records::open(&name)?;

    let status = records.status()?;

    Ok(match status {
      Status::Running(_) => Activity::Running,
      Status::Idle | Status::Finished { .. } => Activity::Idle,
    })
  }

  pub fn command(&self) -> Result<Command, Never> {
    let token = format!("{:032x}", self.key.0);

    match &self.work {
      Work::BuiltIn(console_program_contract::background_job::BuiltInJob::AnalyzeMusic) => Command::internal(InternalProgram::MusicIndex, &["--analyze"]),
      Work::Artwork { lookup, .. } => {
        Command::internal(InternalProgram::MusicIndex, &["--cover", lookup])
      }
      Work::BuiltIn(console_program_contract::background_job::BuiltInJob::DictationModel) => Command::internal(InternalProgram::Dictate, &["--prepare-model"]),
      Work::BuiltIn(console_program_contract::background_job::BuiltInJob::DictationEngine) => Command::internal(InternalProgram::Dictate, &["--prepare-engine"]),
      Work::Install { .. } => {
        Command::internal(InternalProgram::SoftwareStore, &[WORKER, &token])
      }
      Work::Download(console_program_contract::background_job::DownloadJob::Browser { .. }) => {
        Command::internal(InternalProgram::BrowserChromium, &[WORKER, &token])
      }
      Work::File { path, operation } => match operation {
        FileOperation::ConvertFolder => {
          Command::internal(InternalProgram::DownloadsFormat, &[WORKER, path])
        }
        FileOperation::RenderWallpaper => {
          Command::internal(InternalProgram::WallpaperRender, &["--take", path])
        }
        FileOperation::Extract { folder } => {
          Command::internal(InternalProgram::FilesUnzip, &[WORKER, path, folder])
        }
        FileOperation::Copy { .. } | FileOperation::Move { .. } => {
          Command::internal(InternalProgram::Files, &[WORKER, &token])
        }
      },
      Work::BuiltIn(console_program_contract::background_job::BuiltInJob::ConvertMusic) => {
        Command::internal(InternalProgram::DownloadsFormat, &["--music-library"])
      }
      Work::Download(console_program_contract::background_job::DownloadJob::Media {
        media,
        url,
        title,
      }) => {
        let flag = match media {
          Media::Audio => "--audio",
          Media::Video => "--video",
          Media::Book => "--book",
        };

        Command::internal(InternalProgram::DownloadsGet, &[flag, url, title])
      }
    }
  }

  fn encode(&self) -> io::Result<String> {
    let state = match self.intent {
      Intent::Ready => "ready",
      Intent::Retry => "retry",
      Intent::LastAttempt => "last",
      Intent::Failed => "failed",
      Intent::Paused => "paused",
      Intent::Removed => return Err(io::Error::from(INVALID)),
    };
    let record = match &self.work {
      Work::BuiltIn(console_program_contract::background_job::BuiltInJob::AnalyzeMusic) => format!("{state}\0analyze"),
      Work::Artwork { album, lookup } => format!("{state}\0cover\0{album}\0{lookup}"),
      Work::BuiltIn(console_program_contract::background_job::BuiltInJob::DictationModel) => format!("{state}\0model"),
      Work::BuiltIn(console_program_contract::background_job::BuiltInJob::DictationEngine) => format!("{state}\0engine"),
      Work::Install { package, title } => format!("{state}\0install\0{package}\0{title}"),
      Work::Download(console_program_contract::background_job::DownloadJob::Browser {
        id,
        address,
        filename,
      }) => format!("{state}\0browser\0{id}\0{address}\0{filename}"),
      Work::File { path, operation } => {
        let binding = self.binding.as_ref().ok_or(INVALID)?;
        let (tag, other) = match operation {
          FileOperation::ConvertFolder => ("convert", ""),
          FileOperation::RenderWallpaper => ("wallpaper", ""),
          FileOperation::Extract { folder } => ("extract", folder.as_str()),
          FileOperation::Copy { into } => ("copy", into.as_str()),
          FileOperation::Move { into } => ("move", into.as_str()),
        };
        format!("{state}\0file\0{tag}\0{binding}\0{path}\0{other}")
      }
      Work::BuiltIn(console_program_contract::background_job::BuiltInJob::ConvertMusic) => format!("{state}\0music"),
      Work::Download(console_program_contract::background_job::DownloadJob::Media { media, url, title }) => {
        let kind = match media {
          Media::Audio => "audio",
          Media::Video => "video",
          Media::Book => "book",
        };

        format!("{state}\0{kind}\0{url}\0{title}")
      }
    };
    let size = u32::try_from(record.len()).map_err(|_| io::Error::from(INVALID))?;
    (size <= LIMIT).then_some(()).ok_or(INVALID)?;
    let checked = Self::decode(self.key, &record)?;
    (checked == *self)
      .then_some(record)
      .ok_or_else(|| io::Error::from(INVALID))
  }

  fn decode(key: Key, record: &str) -> io::Result<Self> {
    let (state, payload) = record.split_once('\0').ok_or(INVALID)?;
    let intent = match state {
      "ready" => Intent::Ready,
      "retry" => Intent::Retry,
      "last" => Intent::LastAttempt,
      "failed" => Intent::Failed,
      "paused" => Intent::Paused,
      _ => return Err(io::Error::from(INVALID)),
    };
    let mut binding = None;
    let fields: Vec<_> = payload.split('\0').collect();
    let work = match fields.as_slice() {
      ["music"] => Work::BuiltIn(console_program_contract::background_job::BuiltInJob::ConvertMusic),
      ["analyze"] => Work::BuiltIn(console_program_contract::background_job::BuiltInJob::AnalyzeMusic),
      ["cover", album, lookup] => Work::Artwork {
        album: (*album).to_owned(),
        lookup: (*lookup).to_owned(),
      },
      ["model"] => Work::BuiltIn(console_program_contract::background_job::BuiltInJob::DictationModel),
      ["engine"] => Work::BuiltIn(console_program_contract::background_job::BuiltInJob::DictationEngine),
      ["install", package, title] => Work::Install {
        package: (*package).to_owned(),
        title: (*title).to_owned(),
      },
      ["browser", id, address, filename] => Work::Download(console_program_contract::background_job::DownloadJob::Browser {
        id: (*id).to_owned(),
        address: (*address).to_owned(),
        filename: (*filename).to_owned(),
      }),
      ["file", tag, stamp, path, other] => {
        let operation = match (*tag, *other) {
          ("convert", "") => FileOperation::ConvertFolder,
          ("wallpaper", "") => FileOperation::RenderWallpaper,
          ("extract", folder) => {
            (Path::new(folder).parent() == Path::new(path).parent())
              .then_some(())
              .ok_or(INVALID)?;
            FileOperation::Extract {
              folder: folder.to_owned(),
            }
          }
          ("copy", into) => {
            Path::new(into).is_absolute().then_some(()).ok_or(INVALID)?;
            FileOperation::Copy {
              into: into.to_owned(),
            }
          }
          ("move", into) => {
            Path::new(into).is_absolute().then_some(()).ok_or(INVALID)?;
            FileOperation::Move {
              into: into.to_owned(),
            }
          }
          _ => return Err(io::Error::from(INVALID)),
        };
        (Path::new(path).is_absolute() && !stamp.is_empty())
          .then_some(())
          .ok_or(INVALID)?;
        binding = Some((*stamp).to_owned());
        Work::File {
          path: (*path).to_owned(),
          operation,
        }
      }
      [kind, url, title] => {
        let media = match *kind {
          "audio" => Media::Audio,
          "video" => Media::Video,
          "book" => Media::Book,
          _ => return Err(io::Error::from(INVALID)),
        };
        (!url.is_empty() && !url.starts_with('-'))
          .then_some(())
          .ok_or(INVALID)?;
        Work::Download(console_program_contract::background_job::DownloadJob::Media {
          media,
          url: (*url).to_owned(),
          title: (*title).to_owned(),
        })
      }
      _ => return Err(io::Error::from(INVALID)),
    };

    Ok(Self {
      key,
      work,
      intent,
      binding,
    })
  }
}

pub const WORKER: &str = "--background-job";

fn identity(path: &str) -> io::Result<String> {
  let metadata = LocalFiles::run(filesystem::link_metadata(path))?;
  let mut stamp = format!("{}:{}", metadata.dev(), metadata.ino());

  let revision = (!metadata.is_dir()).then(|| {
    format!(
      ":{}:{}:{}",
      metadata.len(),
      metadata.mtime(),
      metadata.mtime_nsec()
    )
  });

  match revision {
    Some(details) => stamp.push_str(&details),
    None => {}
  }

  Ok(stamp)
}

fn binding(work: &Work) -> io::Result<Option<String>> {
  match work {
    Work::File { path, operation } => {
      let mut source = identity(path)?;

      match operation {
        FileOperation::Copy { into } | FileOperation::Move { into } => {
          let target = identity(into)?;
          source.push_str(&format!("/{target}"));
        }
        FileOperation::Extract { .. }
        | FileOperation::RenderWallpaper
        | FileOperation::ConvertFolder => {}
      }

      Ok(Some(source))
    }
    Work::BuiltIn(console_program_contract::background_job::BuiltInJob::ConvertMusic)
    | Work::BuiltIn(console_program_contract::background_job::BuiltInJob::AnalyzeMusic)
    | Work::Artwork { .. }
    | Work::Download(console_program_contract::background_job::DownloadJob::Media { .. })
    | Work::BuiltIn(console_program_contract::background_job::BuiltInJob::DictationModel)
    | Work::BuiltIn(console_program_contract::background_job::BuiltInJob::DictationEngine)
    | Work::Install { .. }
    | Work::Download(console_program_contract::background_job::DownloadJob::Browser { .. }) => Ok(None),
  }
}

impl Entry {
  pub fn capture(work: Work) -> io::Result<Self> {
    let mut bytes = [0; 16];
    SystemRandomness.fill(&mut bytes)?;
    let binding = binding(&work)?;
    Ok(Self {
      key: Key(u128::from_le_bytes(bytes)),
      binding,
      work,
      intent: Intent::Ready,
    })
  }

  pub fn verify(&self) -> io::Result<()> {
    let current = binding(&self.work)?;
    (self.binding == current)
      .then_some(())
      .ok_or_else(|| io::Error::other("job input changed since submission"))
  }
}

pub fn worker(token: &str) -> io::Result<Entry> {
  let Id(value) = parse_id(token)?;
  let store = Store::open()?;
  let candidate = store.read(Key(value))?;
  let entry = candidate.ok_or(io::ErrorKind::NotFound)?;

  match entry.intent {
    Intent::Ready | Intent::Retry | Intent::LastAttempt => entry.verify()?,
    Intent::Paused | Intent::Failed | Intent::Removed => {
      return Err(io::Error::from(io::ErrorKind::Interrupted));
    }
  }

  Ok(entry)
}

const INVALID: io::ErrorKind = io::ErrorKind::InvalidData;

struct Store(PathBuf);

enum Lock {
  Control,
  Records,
}

impl Store {
  fn open() -> io::Result<Self> {
    let Ok(root) = LocalPlaces::run(Base::State.ours());
    let state = root.ok_or_else(|| io::Error::other("background jobs need a state directory"))?;
    let folder = state.join("jobs");
    LocalFiles::run(filesystem::create_private_folders(&folder))?;

    Ok(Self(folder))
  }

  #[cfg_attr(
    dylint_lib = "explicit086_no_climbing_join",
    expect(
      explicit086_no_climbing_join,
      reason = "the only variable component is a u128 formatted as hexadecimal"
    )
  )]
  fn path(&self, Key(key): Key) -> Result<PathBuf, Never> {
    Ok(self.0.join(format!("{key:032x}.job")))
  }

  fn read(&self, key: Key) -> io::Result<Option<Entry>> {
    let Ok(path) = self.path(key);

    match LocalFiles::run(read_bounded_text(&path, LIMIT)) {
      Ok(record) => Entry::decode(key, &record).map(Some),
      Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
        Ordering::Equal => Ok(None),
        Ordering::Less | Ordering::Greater => Err(fault),
      },
    }
  }

  fn save(&self, entry: &Entry) -> io::Result<()> {
    let Ok(path) = self.path(entry.key);

    match entry.intent {
      Intent::Removed => {
        LocalFiles::run(gone(&path)).map_err(io::Error::other)?;
        LocalFiles::run(console_core_atomic_writes::sync_parent_directory(&path))
          .map_err(io::Error::other)
      }
      Intent::Ready | Intent::Paused | Intent::Retry | Intent::LastAttempt | Intent::Failed => {
        let record = entry.encode()?;

        LocalFiles::run(whole(&path, record.as_bytes())).map_err(io::Error::other)
      }
    }
  }

  fn observed_entries(&self) -> io::Result<Vec<Entry>> {
    self.list(|_, fault| Err(fault))
  }

  fn entries(&self) -> io::Result<Vec<Entry>> {
    self.list(|name, fault| {
      console_core_logging::warn!("reading background job {name:?}: {fault}");
      Ok(())
    })
  }

  fn list(
    &self,
    on_fault: impl Fn(&std::ffi::OsStr, io::Error) -> io::Result<()>,
  ) -> io::Result<Vec<Entry>> {
    let files = LocalFiles::run(filesystem::read_directory(&self.0))?;
    let mut entries = Vec::new();

    for listing in files {
      let file = listing?;
      let name = file.file_name();
      let entry = self.read_listing(&name, &on_fault)?;
      entries.extend(entry);
    }

    entries.sort_by_key(|entry| entry.key.0);
    Ok(entries)
  }

  fn read_listing(
    &self,
    name: &std::ffi::OsStr,
    on_fault: &impl Fn(&std::ffi::OsStr, io::Error) -> io::Result<()>,
  ) -> io::Result<Option<Entry>> {
    let stem = match name.to_str().and_then(|text| text.strip_suffix(".job")) {
        Some(stem) => stem,
        None => return Ok(None),
      };

      match parse_id(stem).and_then(|Id(key)| self.read(Key(key))) {
        Ok(entry) => Ok(entry),
        Err(fault) => on_fault(name, fault).map(|()| None),
      }
  }

  fn lock(&self, lock: Lock) -> io::Result<File> {
    let path = match lock {
      Lock::Control => self.0.join("control.lock"),
      Lock::Records => self.0.join("records.lock"),
    };
    let file = LocalFiles::run(open_lock_file(&path))?;
    filesystem::lock().run(&mut &file)?;

    Ok(file)
  }

  fn browser_activity(&self, key: Key) -> io::Result<Activity> {
    let Ok(path) = self.path(key);
    let file = match LocalFiles::run(filesystem::open_read_only(&path)) {
      Ok(file) => file,
      Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
        Ordering::Equal => return Ok(Activity::Idle),
        Ordering::Less | Ordering::Greater => return Err(fault),
      },
    };

    match filesystem::try_lock_shared().run(&mut &file) {
      Ok(()) => Ok(Activity::Idle),
      Err(std::fs::TryLockError::WouldBlock) => Ok(Activity::Running),
      Err(std::fs::TryLockError::Error(fault)) => Err(fault),
    }
  }

  fn check_input(&self, entry: &mut Entry) -> io::Result<()> {
    match entry.verify() {
      Ok(()) => Ok(()),
      Err(fault) => {
        match fault.kind().cmp(&io::ErrorKind::NotFound) {
          Ordering::Equal => {}
          Ordering::Less | Ordering::Greater => {
            let Ok(rejected) = Task::handle(entry.intent, Request::RequiresAttention);
            entry.intent = rejected.state;
            self.save(entry)?;
          }
        }

        Err(fault)
      }
    }
  }

  fn transition(&self, key: Key, request: Request) -> io::Result<Option<(Entry, Operation)>> {
    let _writing = self.lock(Lock::Records)?;
    let saved = self.read(key)?;
    let mut entry = match saved {
      Some(entry) => entry,
      None => return Ok(None),
    };

    match (&entry.work, &request) {
      (Work::Install { .. }, Request::Manage(_)) => {
        let activity = entry.activity()?;

        match activity {
          Activity::Running => return Err(io::Error::other("installation is in progress")),
          Activity::Idle => {}
        }
      }
      _ => {}
    }

    let Ok(turn) = Task::handle(entry.intent, request);

    match entry.intent.cmp(&turn.state) {
      Ordering::Less | Ordering::Greater => {
        entry.intent = turn.state;
        self.save(&entry)?;
      }
      Ordering::Equal => {}
    }

    Ok(turn.effect.map(|operation| (entry, operation)))
  }

  fn change(&self, key: Key, request: Request) -> io::Result<()> {
    let pending = self.transition(key, request)?;

    match pending {
      Some((entry, operation)) => self.perform(entry, operation),
      None => Ok(()),
    }
  }

  fn perform(&self, mut entry: Entry, operation: Operation) -> io::Result<()> {
    let Ok(name) = entry.name();

    match operation {
      Operation::Start => {
        self.check_input(&mut entry)?;
        let Ok(command) = entry.command();

        operate(&name, super::Operation::Start(&command, Some(entry.key)))
      }
      Operation::Stop => operate(&name, super::Operation::Stop(None)),
    }
  }
}

#[doc = "The original renderer holds the record lock. Replacement on pause invalidates that attempt even after a rapid resume."]
pub struct BrowserTransfer {
  key: Key,
  record: File,
}

impl BrowserTransfer {
  pub fn track(work: Work) -> io::Result<Self> {
    matches!(&work, Work::Download(console_program_contract::background_job::DownloadJob::Browser { .. }))
      .then_some(())
      .ok_or(INVALID)?;
    let store = Store::open()?;
    let _control = store.lock(Lock::Control)?;
    Self::attach(&store, work)
  }

  fn attach(store: &Store, work: Work) -> io::Result<Self> {
    let entry = Entry::capture(work)?;
    store.save(&entry)?;
    let Ok(path) = store.path(entry.key);
    let record = LocalFiles::run(filesystem::open_read_only(path))?;
    filesystem::lock().run(&mut &record)?;
    Ok(Self {
      key: entry.key,
      record,
    })
  }

  pub fn activity(&self) -> io::Result<Activity> {
    let metadata = filesystem::file_metadata().run(&mut &self.record)?;
    Ok(match metadata.nlink() {
      0 => Activity::Idle,
      _ => Activity::Running,
    })
  }

  pub fn publish(&self, save: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
    let store = Store::open()?;
    let _control = store.lock(Lock::Control)?;

    let checked_value = self.activity()?;

    match checked_value {
      Activity::Running => {
        save()?;
        store.change(self.key, Request::Succeeded)
      }
      Activity::Idle => Err(io::Error::from(io::ErrorKind::Interrupted)),
    }
  }
}

pub fn changes() -> io::Result<EventGroup> {
  let store = Store::open()?;

  Ok(EventGroup::Path(store.0))
}

#[doc = "A partial listing cannot establish that a job is absent."]
pub fn observed_entries() -> io::Result<Vec<Entry>> {
  let store = Store::open()?;
  store.observed_entries()
}

pub fn entries() -> io::Result<Vec<Entry>> {
  let store = Store::open()?;

  store.entries()
}

impl Scheduler<Work> for super::BackgroundJobs {
  type Error = io::Error;

  fn recover(&mut self) -> io::Result<()> {
    let store = Store::open()?;
    let entries = store.entries()?;

    let mut network = None;
    let mut files = Vec::new();

    for entry in entries {
      match (&entry.work, entry.intent) {
        (_, Intent::Paused | Intent::Failed | Intent::Removed) => continue,
        (
          Work::Download(console_program_contract::background_job::DownloadJob::Media { .. })
          | Work::Artwork { .. }
          | Work::BuiltIn(console_program_contract::background_job::BuiltInJob::DictationModel)
          | Work::BuiltIn(console_program_contract::background_job::BuiltInJob::DictationEngine)
          | Work::Install { .. }
          | Work::Download(console_program_contract::background_job::DownloadJob::Browser {
            ..
          }),
          Intent::Ready | Intent::Retry | Intent::LastAttempt,
        ) => {
          match entry.activity() {
            Ok(Activity::Running) => continue,
            Ok(Activity::Idle) => {}
            Err(fault) => {
              console_core_logging::warn!("checking job activity: {fault}");
              continue;
            }
          }

          let observed = network.get_or_insert_with(|| {
            let Ok(status) = connectivity();

            status
          });

          match observed {
            Connectivity::Offline => continue,
            Connectivity::Try => {}
          }
        }
        (
          Work::BuiltIn(console_program_contract::background_job::BuiltInJob::ConvertMusic)
          | Work::BuiltIn(console_program_contract::background_job::BuiltInJob::AnalyzeMusic),
          Intent::Ready | Intent::Retry | Intent::LastAttempt,
        ) => {}
        (Work::File { .. }, Intent::Ready | Intent::Retry | Intent::LastAttempt) => {
          files.push(entry);
          continue;
        }
      }

      let _control = store.lock(Lock::Control)?;

      match recover(&store, &entry) {
        Ok(()) => {}
        Err(fault) => {
          console_core_logging::warn!("resuming background job {:?}: {fault}", entry.key)
        }
      }
    }

    match files.as_slice() {
      [] => Ok(()),
      [_, ..] => {
        let _control = store.lock(Lock::Control)?;

        dispatch_files(&store, &files)
      }
    }
  }

  fn schedule(&mut self, work: &Work) -> io::Result<()> {
    batch(std::slice::from_ref(work))
  }

  fn manage(&mut self, key: Key, control: Control) -> io::Result<()> {
    let store = Store::open()?;
    let _control = store.lock(Lock::Control)?;

    let pending = store.transition(key, Request::Manage(control))?;

    match pending {
      Some((
        Entry {
          work: Work::File { .. },
          ..
        },
        Operation::Start,
      )) => {
        let entries = store.entries()?;

        dispatch_files(&store, &entries)
      }
      Some((entry, operation)) => store.perform(entry, operation),
      None => Ok(()),
    }
  }
}

#[doc = "Persist the entire selection before launching the first worker."]
pub fn batch(items: &[Work]) -> io::Result<()> {
  let store = Store::open()?;
  let _control = store.lock(Lock::Control)?;
  let entries = store.entries()?;
  let mut known = BTreeMap::new();

  for entry in &entries {
    let Ok(identity) = Identity::of(&entry.work);
    known.insert(identity, entry.clone());
  }

  let mut added = Vec::new();
  let mut ready = Vec::new();
  let mut failure = None;

  for work in items {
    let Ok(identity) = Identity::of(work);

    match known.entry(identity) {
      std::collections::btree_map::Entry::Occupied(slot) => {
        ready.extend((!matches!(work, Work::File { .. })).then(|| slot.get().clone()));
      }
      std::collections::btree_map::Entry::Vacant(slot) => match create(&store, work) {
        Ok(entry) => {
          ready.extend((!matches!(work, Work::File { .. })).then(|| entry.clone()));
          added.push(entry.clone());
          slot.insert(entry);
        }
        Err(fault) => failure = Some(fault),
      },
    }
  }

  for entry in ready {
    match recover(&store, &entry) {
      Ok(()) => {}
      Err(fault) => failure = Some(fault),
    }
  }

  items
    .iter()
    .any(|work| matches!(work, Work::File { .. }))
    .then(|| dispatch_files(&store, entries.iter().chain(&added)))
    .transpose()?;

  match failure {
    Some(fault) => Err(fault),
    None => Ok(()),
  }
}

const FILE_WORKERS: u32 = 2;

fn dispatch_files<'a>(
  store: &Store,
  entries: impl IntoIterator<Item = &'a Entry>,
) -> io::Result<()> {
  let mut available = FILE_WORKERS;
  let mut failure = None;
  let mut waiting = Vec::new();

  for entry in entries
    .into_iter()
    .reject(|entry| !matches!(entry.work, Work::File { .. }))
  {
    match (entry.intent, entry.activity()) {
      (_, Ok(Activity::Running)) => available = available.within_limits_subtract(1),
      (Intent::Ready | Intent::Retry | Intent::LastAttempt, Ok(Activity::Idle)) => {
        waiting.push(entry)
      }
      (Intent::Paused | Intent::Failed | Intent::Removed, Ok(Activity::Idle)) => {}
      (_, Err(fault)) => console_core_logging::warn!("checking file worker: {fault}"),
    }
  }

  for entry in waiting {
    match available {
      0 => break,
      _ => {}
    }

    match recover(store, entry) {
      Ok(()) => available = available.within_limits_subtract(1),
      Err(fault) => {
        console_core_logging::warn!("starting file worker: {fault}");
        failure = Some(fault);
      }
    }
  }

  match failure {
    Some(fault) => Err(fault),
    None => Ok(()),
  }
}

#[doc = "An exit helper must never block on a control operation waiting for systemd to stop this service. The session watch also checks for pending files."]
fn next_files(store: &Store) -> io::Result<()> {
  let gate = LocalFiles::run(open_lock_file(&store.0.join("control.lock")))?;

  match filesystem::try_lock().run(&mut &gate) {
    Ok(()) => {}
    Err(std::fs::TryLockError::WouldBlock) => return Ok(()),
    Err(std::fs::TryLockError::Error(fault)) => return Err(fault),
  }

  let entries = store.entries()?;

  dispatch_files(store, &entries)
}

fn start(work: &Work) -> io::Result<Entry> {
  let store = Store::open()?;
  let _control = store.lock(Lock::Control)?;
  let entries = store.entries()?;
  let Ok(identity) = Identity::of(work);
  let entry = match entries.into_iter().find(|entry| {
    let Ok(other) = Identity::of(&entry.work);

    matches!(other.cmp(&identity), Ordering::Equal)
  }) {
    Some(entry) => entry,
    None => create(&store, work)?,
  };
  recover(&store, &entry)?;
  Ok(entry)
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Identity<'a> {
  Download(Media, &'a str),
  Install(&'a str),
  Extract(&'a str),
  Exact(&'a Work),
}

impl<'a> Identity<'a> {
  fn of(work: &'a Work) -> Result<Self, Never> {
    Ok(match work {
      Work::Install { package, .. } => Self::Install(package),
      Work::File {
        path,
        operation: FileOperation::Extract { .. },
      } => Self::Extract(path),
      Work::Download(console_program_contract::background_job::DownloadJob::Media {
        media,
        url,
        ..
      }) => Self::Download(*media, url),
      Work::File { .. }
      | Work::BuiltIn(console_program_contract::background_job::BuiltInJob::AnalyzeMusic)
      | Work::BuiltIn(console_program_contract::background_job::BuiltInJob::ConvertMusic)
      | Work::Artwork { .. }
      | Work::Download(console_program_contract::background_job::DownloadJob::Browser {
        ..
      })
      | Work::BuiltIn(console_program_contract::background_job::BuiltInJob::DictationModel)
      | Work::BuiltIn(console_program_contract::background_job::BuiltInJob::DictationEngine) => Self::Exact(work),
    })
  }
}

fn create(store: &Store, work: &Work) -> io::Result<Entry> {
  let entry = Entry::capture(work.clone())?;
  store.save(&entry)?;
  Ok(entry)
}

#[doc = "Wait for one attempt. Dropping the caller leaves the service and recovery independent."]
pub fn run_and_wait(work: &Work) -> io::Result<()> {
  use console_core_time::Duration;
  use console_waiting::{Schedule, clock::LiveClock, until_some_handed_result};
  let entry = start(work)?;

  match entry.intent {
    Intent::Paused | Intent::Removed => return Err(io::Error::from(io::ErrorKind::Interrupted)),
    Intent::Failed => return Err(io::Error::other("retry the job in Background Jobs")),
    Intent::Ready | Intent::Retry | Intent::LastAttempt => {}
  }

  let Ok(name) = entry.name();
  let mut records = Records::open(&name)?;
  let Ok(schedule) =
    Schedule::asking_every(Duration::from_secs(86400), Duration::from_millis(500));
  let outcome = LiveClock::run(until_some_handed_result(schedule, &mut records, |job| {
    let checked_value = job.status()?;
    Ok::<_, io::Error>(match checked_value {
      Status::Running(_) => None,
      Status::Idle => Some(Outcome::Cancelled),
      Status::Finished { outcome, .. } => Some(outcome),
    })
  }))?;

  match outcome {
    Some(Outcome::Succeeded) => Ok(()),
    Some(Outcome::Failed) => Err(io::Error::other("background job failed")),
    Some(Outcome::Cancelled) => Err(io::Error::from(io::ErrorKind::Interrupted)),
    None => Err(io::Error::from(io::ErrorKind::TimedOut)),
  }
}

#[derive(Clone, Copy)]
enum Connectivity {
  Try,
  Offline,
}

fn connectivity() -> Result<Connectivity, Never> {
  let Ok(mut platform) = Linux::new(Timing::Background);
  let Ok(query) = Command::external(Program::Nmcli, &["-t", "-f", "CONNECTIVITY", "general"]);

  Ok(
    match commands::run(&query, Streams::COLLECT).run(&mut platform) {
      Ok(answer) => match (answer.status, answer.output.trim()) {
        (ExitStatus::Success, "none" | "portal") => Connectivity::Offline,
        (ExitStatus::Success | ExitStatus::Failure(_) | ExitStatus::Interrupt, _) => {
          Connectivity::Try
        }
      },
      Err(fault) => {
        console_core_logging::debug!("could not check download connectivity: {fault}");
        Connectivity::Try
      }
    },
  )
}

fn recover(store: &Store, entry: &Entry) -> io::Result<()> {
  let activity = entry.activity()?;

  store.change(entry.key, Request::Recover(activity))
}

pub fn finished(name: &str, key: Key, invocation: Id, exit: ServiceExit) -> io::Result<()> {
  let store = Store::open()?;
  let saved = store.read(key)?;
  let entry = match saved {
    Some(entry) => entry,
    None => return Ok(()),
  };
  let Ok(expected) = entry.name();
  let records = Records::open(&expected)?;
  let current = records.active_id()?;

  match (expected.as_str(), current).cmp(&(name, Some(invocation))) {
    Ordering::Equal => {}
    Ordering::Less | Ordering::Greater => return Ok(()),
  }

  let request = match exit {
    ServiceExit::Succeeded => Request::Succeeded,
    ServiceExit::Killed => Request::Interrupted,
    ServiceExit::Failed => match entry.work {
      Work::Install { .. } | Work::File { .. } => Request::RequiresAttention,
      Work::BuiltIn(console_program_contract::background_job::BuiltInJob::AnalyzeMusic)
      | Work::Artwork { .. }
      | Work::BuiltIn(console_program_contract::background_job::BuiltInJob::ConvertMusic)
      | Work::Download(console_program_contract::background_job::DownloadJob::Media { .. })
      | Work::Download(console_program_contract::background_job::DownloadJob::Browser {
        ..
      })
      | Work::BuiltIn(console_program_contract::background_job::BuiltInJob::DictationEngine)
      | Work::BuiltIn(console_program_contract::background_job::BuiltInJob::DictationModel) => Request::Failed,
    },
  };

  store.change(key, request)?;

  match (entry.work, exit) {
    (Work::File { .. }, ServiceExit::Succeeded | ServiceExit::Failed) => {
      match next_files(&store) {
        Ok(()) => {}
        Err(fault) => console_core_logging::warn!("continuing file jobs: {fault}"),
      }

      Ok(())
    }
    _ => Ok(()),
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_atomic_writes::filesystem::TemporaryPath;
  use console_core_temporary_directories::{LocalTemporaryDirectories, private};

  #[test]
  fn recovery_keeps_exact_arguments_and_paused_work_until_completion()
  -> Result<(), Box<dyn std::error::Error>> {
    let path = LocalTemporaryDirectories::run(private("job-recovery"))?;
    let Ok(owner) = TemporaryPath::directory(path.clone(), |_, fault| {
      console_core_logging::warn!("cleaning up job recovery test: {fault}")
    });
    let store = Store(path);
    let work = Work::Download(console_program_contract::background_job::DownloadJob::Media {
      media: Media::Audio,
      url: "https://example.invalid/watch?v=abc&part=1".to_owned(),
      title: "--A title\nwith a second line".to_owned(),
    });
    let entry = Entry {
      key: Key(7),
      binding: None,
      work,
      intent: Intent::Ready,
    };
    store.save(&entry)?;
    store.change(entry.key, Request::Interrupted)?;
    let reopened = Store(owner.to_path_buf());
    let read = reopened.read(entry.key)?;
    let saved = read.ok_or("lost a download")?;
    assert_eq!(saved, entry);
    let Ok(command) = saved.command();
    assert_eq!(
      command.arguments,
      [
        "--audio",
        "https://example.invalid/watch?v=abc&part=1",
        "--A title\nwith a second line"
      ]
    );
    let paused = Entry {
      key: Key(9),
      binding: None,
      work: Work::BuiltIn(console_program_contract::background_job::BuiltInJob::ConvertMusic),
      intent: Intent::Paused,
    };
    reopened.save(&paused)?;
    reopened.change(paused.key, Request::Recover(Activity::Idle))?;
    reopened.change(entry.key, Request::Succeeded)?;
    reopened.change(entry.key, Request::Failed)?;
    let remaining = reopened.entries()?;
    assert_eq!(remaining, [paused]);
    owner.remove()?;

    Ok(())
  }

  #[test]
  fn every_restartable_job_round_trips_and_keeps_private_arguments_off_the_command_line()
  -> Result<(), Box<dyn std::error::Error>> {
    let path = LocalTemporaryDirectories::run(private("typed-jobs"))?;
    let Ok(owner) = TemporaryPath::directory(path.clone(), |_, fault| {
      console_core_logging::warn!("cleaning up job records: {fault}")
    });
    let text = path.to_str().ok_or("test needs a text path")?;
    let store = Store(path.clone());
    let mut jobs = vec![
      Work::BuiltIn(console_program_contract::background_job::BuiltInJob::AnalyzeMusic),
      Work::BuiltIn(console_program_contract::background_job::BuiltInJob::DictationModel),
      Work::BuiltIn(console_program_contract::background_job::BuiltInJob::DictationEngine),
      Work::Artwork {
        album: "two\nlines".to_owned(),
        lookup: "{}".to_owned(),
      },
      Work::Install {
        package: "nix\tfirefox".to_owned(),
        title: "Firefox".to_owned(),
      },
      Work::Download(console_program_contract::background_job::DownloadJob::Browser {
        id: "original".to_owned(),
        address: "https://example.org/a?secret".to_owned(),
        filename: "a.zip".to_owned(),
      }),
    ];

    for operation in [
      FileOperation::ConvertFolder,
      FileOperation::RenderWallpaper,
      FileOperation::Extract {
        folder: format!("{text}-destination"),
      },
      FileOperation::Copy {
        into: text.to_owned(),
      },
      FileOperation::Move {
        into: text.to_owned(),
      },
    ] {
      jobs.push(Work::File {
        path: text.to_owned(),
        operation,
      });
    }

    for work in jobs {
      let entry = Entry::capture(work)?;
      store.save(&entry)?;
      let saved = store.read(entry.key)?;
      let restored = saved.ok_or("missing request")?;
      assert_eq!(restored, entry);
      let Ok(command) = restored.command();
      assert!(command.arguments.iter().all(|arg| !arg.contains("secret")));
    }

    owner.remove()?;
    Ok(())
  }

  #[test]
  fn a_renderer_lease_ends_on_exit_or_record_replacement()
  -> Result<(), Box<dyn std::error::Error>> {
    let path = LocalTemporaryDirectories::run(private("browser-lease"))?;
    let Ok(owner) = TemporaryPath::directory(path.clone(), |_, fault| {
      console_core_logging::warn!("cleaning up browser transfer test: {fault}")
    });
    let store = Store(path);
    let work = Work::Download(console_program_contract::background_job::DownloadJob::Browser {
      id: "test".to_owned(),
      address: "https://example.org/a".to_owned(),
      filename: "a".to_owned(),
    });
    let first = BrowserTransfer::attach(&store, work.clone())?;
    let key = first.key;
    let active = store.browser_activity(key)?;
    assert_eq!(active, Activity::Running);
    drop(first);
    let available = store.browser_activity(key)?;
    assert_eq!(available, Activity::Idle);
    let second = BrowserTransfer::attach(&store, work)?;
    let saved = store.read(second.key)?;
    let mut entry = saved.ok_or("missing job")?;
    entry.intent = Intent::Paused;
    store.save(&entry)?;
    entry.intent = Intent::Ready;
    store.save(&entry)?;
    let expired = second.activity()?;
    assert_eq!(expired, Activity::Idle);
    drop(second);
    owner.remove()?;
    Ok(())
  }

  #[test]
  fn a_broken_record_invalidates_observation_but_does_not_block_recovery()
  -> Result<(), Box<dyn std::error::Error>> {
    let path = LocalTemporaryDirectories::run(private("job-observation"))?;
    let Ok(owner) = TemporaryPath::directory(path.clone(), |_, fault| {
      console_core_logging::warn!("cleaning up job observation test: {fault}")
    });
    let store = Store(path);
    let valid = Entry::capture(Work::BuiltIn(
      console_program_contract::background_job::BuiltInJob::ConvertMusic,
    ))?;
    store.save(&valid)?;
    let Ok(broken) = store.path(Key(1));
    LocalFiles::run(whole(&broken, b"broken")).map_err(io::Error::other)?;

    assert!(matches!(store.observed_entries(), Err(fault) if fault.kind() == INVALID));
    let recovered = store.entries()?;
    assert_eq!(recovered, [valid]);
    owner.remove().map_err(Into::into)
  }

  #[test]
  fn a_saved_record_cannot_choose_a_program_or_add_arguments() {
    for record in [
      "ready\0shell\0cmd",
      "ready\0audio\0--flag\0title",
      "ready\0book\0url\0title\0extra",
      "unknown\0music",
    ] {
      assert!(matches!(Entry::decode(Key(10), record), Err(fault) if fault.kind() == INVALID));
    }
  }
}
