//! Relay filesystem changes and rescan notices to path subscribers.

use console_core_time::Duration;
use std::io;
use std::os::fd::{AsFd, BorrowedFd};
use std::path::PathBuf;
use std::sync::mpsc::TrySendError;

use console_core_effect::{Cause, LiveClock};
use console_core_iteration::{Endless, Step, iterate};
use console_core_reconnect::Round;
use console_operating_system_file_watching::FileInvalidation;
use console_operating_system_file_watching_local::{TreeWatch, WatchControl, WatchRound};
use console_operating_system_linux::files::file_paths;
use console_operating_system_linux::latch::{Ready, wait};
use console_program_contract::{Change, EventGroup};

use crate::serving::Publisher;
use crate::sources::{self, Worker};

const PUBLICATION_RETRY: Duration = Duration::from_millis(10);

#[must_use = "this effect does nothing until it is run"]
pub(crate) fn watch<Dependency: console_operating_system_linux::latch::Wakeups>(
  clock: LiveClock,
  folder: PathBuf,
  say: Publisher,
) -> impl console_operating_system_linux::Effect<Worker, io::Error, Dependency> {
  let event_group = EventGroup::Path(folder.clone());

  let Ok(mut tree) = TreeWatch::new(folder.clone());

  sources::start(clock, move |stop| {
    let watch = TreeWatch::watch(stop.as_fd(), |invalidation| {
      let path: &std::path::Path = match &invalidation {
        FileInvalidation::Modified(changed) => {
          let Ok(decoded) = file_paths::decode(changed);

          decoded
        }
        FileInvalidation::Rescan => &folder,
      };
      publish(
        &say,
        stop.as_fd(),
        Change {
          event_group: event_group.clone(),
          text: path.display().to_string(),
        },
      )
    });
    let ended =
      console_operating_system_linux::Effect::run(watch, &mut tree).map_err(Cause::Fail)?;

    match ended {
      WatchRound::Retry => Ok(Round::Another),
      WatchRound::Finished => Ok(Round::Finished),
      WatchRound::Interrupted => Err(Cause::Interrupt),
    }
  })
}

fn publish(say: &Publisher, stopped: BorrowedFd<'_>, change: Change) -> io::Result<WatchControl> {
  let result = iterate(change, |notification| {
    Ok(match say.try_send(notification) {
      Ok(()) => Step::Halt(Ok(WatchControl::Continue)),
      Err(TrySendError::Disconnected(_change)) => Step::Halt(Ok(WatchControl::Stop)),
      Err(TrySendError::Full(pending)) => {
        match console_operating_system_linux::latch::LocalWakeups::run(wait(
          stopped,
          None,
          Some(PUBLICATION_RETRY),
        )) {
          Ok(Ready::Stopped) => Step::Halt(Ok(WatchControl::Interrupted)),
          Ok(Ready::Elapsed | Ready::Readable) => Step::Again(pending),
          Err(fault) => Step::Halt(Err(fault)),
        }
      }
    })
  });

  match result {
    Ok(listening) => listening,
    Err(Endless) => Err(io::Error::from(io::ErrorKind::TimedOut)),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_full_publication_queue_can_be_interrupted() -> io::Result<()> {
    let wake = console_operating_system_linux::latch::LocalWakeups::run(
      console_operating_system_linux::latch::pipe(),
    )?;
    let stop = console_operating_system_linux::latch::LocalWakeups::run(
      console_operating_system_linux::latch::pipe(),
    )?;
    let Ok((say, _receiver)) = crate::serving::publication_channel(wake.saying);
    let change = Change {
      event_group: EventGroup::Path(PathBuf::from("/watch")),
      text: "/watch".to_owned(),
    };

    for _ in 0..1024 {
      match say.try_send(change.clone()) {
        Ok(()) => {}
        Err(TrySendError::Full(pending)) => {
          drop(stop.saying);
          let outcome = publish(&say, stop.waiting.as_fd(), pending)?;
          assert_eq!(outcome, WatchControl::Interrupted);

          return Ok(());
        }
        Err(TrySendError::Disconnected(_pending)) => {
          return Err(io::Error::from(io::ErrorKind::BrokenPipe));
        }
      }
    }

    Err(io::Error::other("publication queue did not fill"))
  }
}
