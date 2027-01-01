//! The pool stood up on a socket in a temporary directory, with a source a
//! test speaks through.
//!
//! The serving callback owns the channel it hands to the test when it
//! subscribes. Each integration binary uses the part of this fixture it needs.

use console_core_iteration::reject::*;
use console_core_time::{Duration, DurationArithmetic};
use std::os::unix::fs::FileTypeExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, sync_channel};
use std::thread::Builder;

use console_core_iteration::{Endless, Step, iterate};
use console_core_never::Never;
use console_device_events_client::subscription::Received;
use console_device_events_service::serving;
use console_program_contract::{Change, EventGroup};
use console_program_lifetime::threads;
use console_operating_system_waiting::{Outcome, Ready, Schedule};

pub type Failure = Box<dyn std::error::Error>;

pub const BEFORE_LONG: Duration = Duration::from_secs(5);

const EVERY_SO_OFTEN: Duration = Duration::from_millis(5);

pub fn socket(named: &str) -> Result<PathBuf, Failure> {
  let folder = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
    console_operating_system_temporary_directories::fresh(&format!("events-{named}")),
  )?;

  Ok(folder.join("pool.sock"))
}

pub fn serve_at(at: &Path) -> Result<Receiver<serving::Publisher>, Failure> {
  let (handing, handed) = sync_channel(1);

  let serving = at.to_path_buf();
  let relay = threads::LocalThreads::run(threads::spawn(Builder::new(), move || {
    let _the_test_reads_whether_it_came_up =
      serving::LocalRelay::run(serving::serve(&serving, |event_group, say| {
        console_device_events_service::sources::handed_to(
          Some(&handing),
          &EventGroup::Sound,
          event_group,
          say,
        )
      }));
  }))?;
  let Ok(()) = threads::let_go(relay);

  up(at)?;

  Ok(handed)
}

pub fn up(at: &Path) -> Result<(), Failure> {
  let Ok(patience) = Schedule::asking_every(BEFORE_LONG, EVERY_SO_OFTEN);
  let Ok(came_up) =
    console_operating_system_waiting::clock::LiveClock::run(console_operating_system_waiting::until(patience, || {
      let found = match console_operating_system_atomic_writes::LocalFiles::run(
        console_operating_system_atomic_writes::filesystem::link_metadata(at),
      ) {
        Ok(details) => Some(details).reject(|file| !file.file_type().is_socket()),
        Err(_not_ready) => None,
      };

      Ok(found.map_or(Ready::NotYet, |_| Ready::Yes))
    }));

  match came_up {
    Outcome::Happened => Ok(()),
    Outcome::RanOut => Err(Failure::from(format!(
      "nothing came up at {}",
      at.display()
    ))),
  }
}

pub fn change(text: &str) -> Result<Change, Never> {
  Ok(Change {
    event_group: EventGroup::Sound,
    text: text.to_string(),
  })
}

pub fn before_long(heard: &Receiver<Received>) -> Result<Option<Change>, Never> {
  heard_before(heard, BEFORE_LONG, |received| match received {
    Received::Event(change) => Some(change),
    Received::Connected => None,
  })
}

pub fn heard_before<T>(
  heard: &Receiver<Received>,
  patience: Duration,
  accept: impl Fn(Received) -> Option<T>,
) -> Result<Option<T>, Never> {
  let Ok(began) =
    console_operating_system_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time());
  let waited = iterate((), |()| {
    let left = patience.within_limits_subtract({
      let Ok(elapsed) = console_operating_system_waiting::clock::SystemMonotonicClock::elapsed_since(began);
      elapsed
    });

    match left {
      Duration::ZERO => return Ok(Step::Halt(None)),
      _ => {}
    }

    Ok(match heard.recv_timeout(left) {
      Ok(received) => {
        accept(received).map_or(Step::Again(()), |accepted| Step::Halt(Some(accepted)))
      }
      Err(_nothing_before_the_deadline) => Step::Halt(None),
    })
  });

  heard_before_with_waited(waited)
}

fn heard_before_with_waited<T>(waited: Result<Option<T>, Endless>) -> Result<Option<T>, Never> {
  Ok(match waited {
    Ok(accepted) => accepted,
    Err(Endless) => None,
  })
}
