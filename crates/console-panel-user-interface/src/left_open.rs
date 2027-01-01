//! The panel that was up when the machine went down, so it comes back up.
//!
//! A restart that nobody asked for -- the battery running out, the button held,
//! a deploy restarting the host -- should put back what was on the screen, the
//! way a book comes back at its page. So the host writes which panel it put up
//! and what it was asked with, every time it puts one up, and takes it away
//! when a person puts the panel away: B, a row that closes it, or its own
//! button pressed a second time. Restart and Shut Down are rows that close the
//! panel as they run, so what they leave behind is nothing, and the machine
//! that comes back from them comes back to the desktop rather than to Settings.
//!
//! What is not a person putting it away is left alone. The host being asked to
//! stop and the panel's program being ended are what a machine going down looks
//! like from here, and forgetting then is forgetting the one time it mattered.
//!
//! Put back is the panel's own program started again with the same arguments,
//! which is every road in: it takes the lock, asks the host, and the host draws
//! it as though it had been pressed.
//!
//! The live record is published in the session directory. A single worker
//! copies the newest value to persistent storage so opening or closing never
//! waits for a disk flush. The picker that dismisses a panel from another
//! process uses the same persistence lock and reads the newest record after
//! taking it.

use std::io;
use std::path::PathBuf;

use console_operating_system_workers::{Latest, WorkerStopped};
use console_operating_system_atomic_writes::{Reader, Stored, Writer, open_lock_file, publish};
use console_device_internal_programs::InternalProgram;
use console_core_never::Never;
use console_device_locations::Locations;
use console_operating_system::program_runtime::commands::{Linux, Timing};
use console_program_contract::{Command, Executable};
use console_program_runtime::Effect;
use console_program_runtime::commands::{Launch, Platform, Streams};

pub use crate::notes::LocalNotes;
use crate::notes::{self, Note, PanelStorage};

pub const NOTE: Note<'static> = Note {
  program: "panels",
  called: "left-open",
};

const BETWEEN: char = '\0';

const LIVE_NOTE: &str = "left-open";
const SAVE_LOCK: &str = "left-open.lock";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeftOpen {
  pub who: String,
  pub arguments: Vec<String>,
}

pub fn serialize(open: &LeftOpen) -> Result<String, Never> {
  let words: Vec<&str> = std::iter::once(open.who.as_str())
    .chain(open.arguments.iter().map(String::as_str))
    .collect();

  Ok(words.join(&BETWEEN.to_string()))
}

pub fn read(said: &str) -> Result<Option<LeftOpen>, Never> {
  let mut words = said.split(BETWEEN);

  Ok(match words.next() {
    Some("") | None => None,
    Some(who) => Some(LeftOpen {
      who: who.to_string(),
      arguments: words.map(str::to_string).collect(),
    }),
  })
}

struct LiveNote {
  file: PathBuf,
  lock: PathBuf,
}

impl LiveNote {
  fn find(places: &mut impl Locations) -> Result<Option<Self>, Never> {
    let Ok(runtime) = console_device_locations::application_runtime().run(places);

    Ok(runtime.map(|directory| Self {
      file: directory.join(LIVE_NOTE),
      lock: directory.join(SAVE_LOCK),
    }))
  }

  fn read(&self, files: &mut impl Reader) -> Result<Option<String>, Never> {
    let Ok(record) = console_operating_system_atomic_writes::read(&self.file).run(files);

    Ok(match record {
      Stored::Text(said) => Some(said),
      Stored::Absent => None,
      Stored::Failed(fault) => {
        console_core_logging::warn!("console-panel: reading the live panel record: {fault}");
        None
      }
    })
  }

  fn publish(&self, record: &str, files: &mut impl Writer) -> Result<(), Never> {
    match publish(&self.file, record.as_bytes()).run(files) {
      Ok(()) => {}
      Err(fault) => {
        console_core_logging::warn!("console-panel: publishing the panel record: {fault}")
      }
    }

    Ok(())
  }

  fn save<Storage: PanelStorage>(
    &self,
    store: impl FnOnce(&str, &mut Storage) -> Result<(), Never>,
    storage: &mut Storage,
  ) -> io::Result<()> {
    let lock = open_lock_file(&self.lock).run(storage.files())?;
    storage.lock_for_save(&lock)?;

    match self.read(storage.files()) {
      Ok(Some(latest)) => {
        let Ok(()) = store(&latest, storage);
      }
      Ok(None) => {}
    }

    Ok(())
  }

  fn save_reported<Storage: PanelStorage>(
    &self,
    store: impl FnOnce(&str, &mut Storage) -> Result<(), Never>,
    storage: &mut Storage,
  ) -> Result<(), Never> {
    match self.save(store, storage) {
      Ok(()) => {}
      Err(fault) => {
        console_core_logging::warn!("console-panel: saving the panel record: {fault}")
      }
    }

    Ok(())
  }
}

pub struct Journal {
  live: LiveNote,
  worker: Latest,
}

impl Journal {
  #[must_use = "this effect does nothing until it is run"]
  pub fn start<Dependency: PanelStorage>() -> impl Effect<Self, io::Error, Dependency> {
    |storage: &mut Dependency| {
      let Ok(found) = LiveNote::find(storage.places());
      let live = found
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "panel session directory"))?;
      let journal = Self::with_note(live, |record, storage_2| {
        notes::write(NOTE, record).run(storage_2)
      })?;
      let Ok(()) = journal.wake();

      Ok(journal)
    }
  }

  fn with_note(
    live: LiveNote,
    mut store: impl FnMut(&str, &mut LocalNotes) -> Result<(), Never> + Send + 'static,
  ) -> io::Result<Self> {
    let saving = LiveNote {
      file: live.file.clone(),
      lock: live.lock.clone(),
    };
    let worker = crate::background_work::PROCESS_JOBS.run(Latest::start(
      "panel journal".to_owned(),
      move || {
        let Ok(mut storage) = LocalNotes::new();

        saving.save_reported(&mut store, &mut storage)
      },
    ))?;

    Ok(Self { live, worker })
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn remember<Dependency: PanelStorage>(
    &self,
    open: Option<&LeftOpen>,
  ) -> impl Effect<(), Never, Dependency> {
    move |storage: &mut Dependency| {
      let Ok(record) = record(open);
      let Ok(()) = self.live.publish(&record, storage.files());

      self.wake()
    }
  }

  fn wake(&self) -> Result<(), Never> {
    match self.worker.schedule() {
      Ok(()) => {}
      Err(WorkerStopped) => {
        console_core_logging::warn!("console-panel: the panel record worker has stopped");
      }
    }

    Ok(())
  }

  pub fn close(self) -> Result<(), Never> {
    match self.worker.close() {
      Ok(()) => {}
      Err(_panicked) => {
        console_core_logging::warn!("console-panel: the panel record worker stopped unexpectedly")
      }
    }

    Ok(())
  }
}

fn record(open: Option<&LeftOpen>) -> Result<String, Never> {
  match open {
    Some(value) => serialize(value),
    None => Ok(String::new()),
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn remember_directly<Dependency: PanelStorage>(
  open: Option<&LeftOpen>,
  published: impl FnOnce(),
) -> impl Effect<(), Never, Dependency> {
  move |storage: &mut Dependency| remember_with(open, published, storage)
}

fn remember_with(
  open: Option<&LeftOpen>,
  published: impl FnOnce(),
  storage: &mut impl PanelStorage,
) -> Result<(), Never> {
  let Ok(record) = record(open);
  let Ok(found) = LiveNote::find(storage.places());

  match found {
    Some(live) => {
      let Ok(()) = live.publish(&record, storage.files());
      published();

      live.save_reported(
        |latest, storage_2| notes::write(NOTE, latest).run(storage_2),
        storage,
      )
    }
    None => {
      published();

      notes::write(NOTE, &record).run(storage)
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn load<Dependency: PanelStorage>() -> impl Effect<Option<LeftOpen>, Never, Dependency> {
  |storage: &mut Dependency| load_with(storage)
}

fn load_with(storage: &mut impl PanelStorage) -> Result<Option<LeftOpen>, Never> {
  let Ok(found) = LiveNote::find(storage.places());

  let Ok(record) = match found {
    Some(live) => live.read(storage.files()),
    None => Ok(None),
  };

  match record {
    Some(value) => return read(&value),
    None => {}
  }

  load_saved(storage)
}

fn load_saved(storage: &mut impl PanelStorage) -> Result<Option<LeftOpen>, Never> {
  let Ok(said) = notes::read(NOTE).run(storage);

  match said {
    Some(said_2) => read(&said_2),
    None => Ok(None),
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn started<CommandPlatform: Platform>(
  program: InternalProgram,
  arguments: Vec<String>,
) -> impl Effect<(), CommandPlatform::Error, CommandPlatform> {
  move |platform: &mut CommandPlatform| {
    let command = Command {
      program: Executable::Internal(program),
      arguments,
    };
    console_program_runtime::commands::spawn(&command, Streams::QUIET, Launch::Application)
      .run(platform)
  }
}

pub fn run_launch(effect: impl Effect<(), io::Error, Linux>) -> Result<(), Never> {
  let Ok(mut platform) = Linux::new(Timing::Background);

  match effect.run(&mut platform) {
    Ok(()) => {}
    Err(fault) => console_core_logging::warn!("console-panels: putting a panel back: {fault}"),
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_time::Duration;
  use std::sync::mpsc::sync_channel;

  #[test]
  fn a_panel_and_its_arguments_come_back_as_they_went_in() {
    let open = LeftOpen {
      who: "settings-panel".to_string(),
      arguments: vec!["Sound".to_string(), "two words".to_string(), String::new()],
    };
    let Ok(said) = serialize(&open);

    assert_eq!(read(&said), Ok(Some(open)));
  }

  #[test]
  fn a_panel_put_away_leaves_nothing_to_put_back() {
    assert_eq!(read(""), Ok(None));
  }

  #[test]
  fn a_slow_save_does_not_delay_dismissal_or_put_back_an_older_panel()
  -> Result<(), Box<dyn std::error::Error>> {
    let here = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::private("left-open"),
    )?;

    exercise_dismissal(&here)
  }

  fn pause_first_save(
    record: &str,
    started: &std::sync::mpsc::SyncSender<()>,
    allowed: &std::sync::mpsc::Receiver<()>,
    deadline: Duration,
  ) -> Result<(), Never> {
    match record {
      "first" => {
        assert_eq!(started.try_send(()), Ok(()));
        assert_eq!(allowed.recv_timeout(deadline), Ok(()));
      }
      _ => {}
    }

    Ok(())
  }

  fn saved_revisions(
    observed: std::sync::mpsc::Receiver<String>,
    deadline: Duration,
  ) -> Result<(String, String), std::sync::mpsc::RecvTimeoutError> {
    let first = observed.recv_timeout(deadline)?;
    let last = observed.recv_timeout(deadline)?;
    Ok((first, last))
  }

  fn exercise_dismissal(here: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    let live = LiveNote {
      file: here.join(LIVE_NOTE),
      lock: here.join(SAVE_LOCK),
    };
    let (started, saving) = sync_channel(1);
    let (release, allowed) = sync_channel(1);
    let (saved, observed) = sync_channel(2);
    let deadline = Duration::from_secs(2);
    let journal = Journal::with_note(live, move |record, _storage| {
      let Ok(()) = pause_first_save(record, &started, &allowed, deadline);

      assert_eq!(saved.try_send(record.to_owned()), Ok(()));
      Ok(())
    })?;
    let first = LeftOpen {
      who: "first".to_owned(),
      arguments: Vec::new(),
    };
    let second = LeftOpen {
      who: "second".to_owned(),
      arguments: Vec::new(),
    };
    let Ok(()) = LocalNotes::run(journal.remember(Some(&first)));
    saving.recv_timeout(deadline)?;
    let Ok(()) = LocalNotes::run(journal.remember(Some(&second)));
    let Ok(()) = LocalNotes::run(journal.remember(None));

    assert_eq!(
      LocalNotes::run(|storage: &mut LocalNotes| journal.live.read(storage.files()))
        .map(|current| current.as_deref() == Some("")),
      Ok(true)
    );

    release.try_send(())?;
    let (saved_first, saved_last) = saved_revisions(observed, deadline)?;
    assert_eq!(saved_first, "first");
    assert_eq!(saved_last, "");
    let Ok(()) = journal.close();

    Ok(())
  }
}
