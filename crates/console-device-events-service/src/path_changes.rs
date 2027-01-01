//! Relay filesystem changes and rescan notices to path subscribers.

use console_core_time::Duration;
use std::io;
use std::os::fd::{AsFd, BorrowedFd};
use std::path::{Path, PathBuf};
use std::sync::mpsc::TrySendError;

use console_core_effect_hosted::reconnect::Round;
use console_core_effect_hosted::{Cause, LiveClock};
use console_core_iteration::{Endless, Step, iterate};
use console_operating_system::file_changes::{TreeWatch, WatchControl, WatchRound};
use console_operating_system::files::file_paths;
use console_operating_system::latch::{Ready, wait};
use console_operating_system_file_watching::FileInvalidation;
use console_program_contract::{Change, EventGroup};

use crate::serving::Publisher;
use crate::sources::{self, Worker};

const PUBLICATION_RETRY: Duration = Duration::from_millis(10);

#[must_use = "this effect does nothing until it is run"]
pub(crate) fn watch<Dependency: console_operating_system::latch::Wakeups>(
  clock: LiveClock,
  folder: PathBuf,
  say: Publisher,
) -> impl console_operating_system::Effect<Worker, io::Error, Dependency> {
  let Ok(path) = file_paths::encode(&folder);
  let event_group = EventGroup::Path(path);

  watching(clock, folder, say, move |path| {
    vec![Change {
      event_group: event_group.clone(),
      text: path.display().to_string(),
    }]
  })
}

#[must_use = "register a directory watch and project invalidations onto event groups"]
pub(crate) fn watching<Dependency: console_operating_system::latch::Wakeups>(
  clock: LiveClock,
  folder: PathBuf,
  say: Publisher,
  mut changes: impl FnMut(&Path) -> Vec<Change> + Send + 'static,
) -> impl console_operating_system::Effect<Worker, io::Error, Dependency> {
  let Ok(mut tree) = TreeWatch::new(folder.clone());

  sources::start(clock, move |stop| {
    let mapper = &mut changes;
    let base = &folder;
    let publisher = &say;
    let watch = TreeWatch::watch(stop.as_fd(), move |invalidation| {
      let path: &std::path::Path = match &invalidation {
        FileInvalidation::Modified(changed) => {
          let Ok(decoded) = file_paths::decode(changed);

          decoded
        }
        FileInvalidation::Rescan => base,
      };
      publish_changes(publisher, stop.as_fd(), mapper(path))
    });
    let ended = console_operating_system::Effect::run(watch, &mut tree).map_err(Cause::Fail)?;

    watch_result(ended)
  })
}

fn publish_changes(
  say: &Publisher,
  stopped: BorrowedFd<'_>,
  changes: Vec<Change>,
) -> io::Result<WatchControl> {
  for change in changes {
    let control = publish(say, stopped, change)?;

    match control {
      WatchControl::Continue => {}
      end @ (WatchControl::Stop | WatchControl::Interrupted) => return Ok(end),
    }
  }

  Ok(WatchControl::Continue)
}

fn watch_result(ended: WatchRound) -> Result<Round, Cause<io::Error>> {
  match ended {
    WatchRound::Retry => Ok(Round::Another),
    WatchRound::Finished => Ok(Round::Finished),
    WatchRound::Interrupted => Err(Cause::Interrupt),
  }
}

fn publish(say: &Publisher, stopped: BorrowedFd<'_>, change: Change) -> io::Result<WatchControl> {
  let result = iterate(change, |notification| {
    Ok(match say.try_send(notification) {
      Ok(()) => Step::Halt(Ok(WatchControl::Continue)),
      Err(TrySendError::Disconnected(_change)) => Step::Halt(Ok(WatchControl::Stop)),
      Err(TrySendError::Full(pending)) => {
        let Ok(next) = wait_for_space(stopped, pending);
        next
      }
    })
  });

  match result {
    Ok(listening) => listening,
    Err(Endless) => Err(io::Error::from(io::ErrorKind::TimedOut)),
  }
}

fn wait_for_space(
  stopped: BorrowedFd<'_>,
  pending: Change,
) -> Result<Step<Change, io::Result<WatchControl>>, console_core_never::Never> {
  Ok(
    match console_operating_system::latch::LocalWakeups::run(wait(
      stopped,
      None,
      Some(PUBLICATION_RETRY),
    )) {
      Ok(Ready::Stopped) => Step::Halt(Ok(WatchControl::Interrupted)),
      Ok(Ready::Elapsed | Ready::Readable) => Step::Again(pending),
      Err(fault) => Step::Halt(Err(fault)),
    },
  )
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_full_publication_queue_can_be_interrupted() -> io::Result<()> {
    let wake = console_operating_system::latch::LocalWakeups::run(
      console_operating_system::latch::pipe(),
    )?;
    let stop = console_operating_system::latch::LocalWakeups::run(
      console_operating_system::latch::pipe(),
    )?;
    let Ok((say, _receiver)) = crate::serving::publication_channel(wake.saying);
    let pending = fill_queue(&say)?;
    drop(stop.saying);
    let outcome = publish(&say, stop.waiting.as_fd(), pending)?;
    assert_eq!(outcome, WatchControl::Interrupted);
    Ok(())
  }

  fn fill_queue(say: &Publisher) -> io::Result<Change> {
    let change = Change {
      event_group: EventGroup::Path(console_program_contract::FilePath::from("/watch")),
      text: "/watch".to_owned(),
    };

    for _ in 0..1024 {
      match say.try_send(change.clone()) {
        Ok(()) => {}
        Err(TrySendError::Full(pending)) => return Ok(pending),
        Err(TrySendError::Disconnected(_pending)) => {
          return Err(io::Error::from(io::ErrorKind::BrokenPipe));
        }
      }
    }

    Err(io::Error::other("publication queue did not fill"))
  }
}
