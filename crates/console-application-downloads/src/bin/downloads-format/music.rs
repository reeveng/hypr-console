//! Music conversion owns its lock through discovery, encoding and publishing.
//! Its driver reads bounded batches and runs one conversion at a time.

use console_core_atomic_writes::LocalFiles;
use std::fs::{File, TryLockError};
use std::io;
use std::path::Path;
use std::process::ExitCode;

use console_concurrency::Cores;
use console_core_directory_listing::{Entry, recursive};
use console_core_effect::{Cause, Exit, acquire_release};
use console_core_iteration::{Step, iterate};
use console_core_never::Never;
use console_core_places::Base;
use console_core_places::LocalPlaces;
use console_core_state_machine::{
  EffectDependencies, Service, SingleEffectMachine, SingleTransition,
};

use super::{
  Converted, Made, Purpose, made_one, music_candidate, notify, refresh_music_catalog,
  visible_entry,
};

const BATCH_SIZE: u32 = 32;
const APPLICATION: console_notifications_client::Application =
  console_notifications_client::Application("Music Library");

pub(super) fn format(folder: &Path) -> Result<ExitCode, Never> {
  let Ok(lock) = acquire_release(claim, release);
  let exit = lock.scoped(&mut (), |(), claim| match claim {
    Claim::Acquired(_) => match drive(folder) {
      Ok(()) => Exit::Success(()),
      Err(fault) => Exit::Failure(Cause::Fail(fault)),
    },
    Claim::Busy => {
      let Ok(()) = console_notifications_client::LocalNotifications::run(
        console_notifications_client::notify(
          APPLICATION,
          "Music Library conversion is already running",
          None,
        ),
      );

      Exit::Success(())
    }
  });

  Ok(match exit {
    Exit::Success(()) => ExitCode::SUCCESS,
    Exit::Failure(fault) => {
      console_core_logging::warn!("Music Library conversion could not finish: {fault}");
      let Ok(()) = console_notifications_client::LocalNotifications::run(
        console_notifications_client::notify(
          APPLICATION,
          "Music Library conversion could not finish",
          None,
        ),
      );

      ExitCode::FAILURE
    }
  })
}

enum Claim {
  Acquired(File),
  Busy,
}

fn claim((): &mut ()) -> io::Result<Claim> {
  let Ok(configured_cache) = LocalPlaces::run(Base::Cache.ours());
  let cache =
    configured_cache.ok_or_else(|| io::Error::other("Music Library cache is unavailable"))?;
  let directory = cache.join("music");
  LocalFiles::run(console_core_atomic_writes::filesystem::create_folders(
    &directory,
  ))?;
  let file = LocalFiles::run(console_core_atomic_writes::open_lock_file(
    &directory.join("conversion.lock"),
  ))?;

  match file.try_lock() {
    Ok(()) => Ok(Claim::Acquired(file)),
    Err(TryLockError::WouldBlock) => Ok(Claim::Busy),
    Err(TryLockError::Error(fault)) => Err(fault),
  }
}

fn release(claim: Claim, _exit: &Exit<(), io::Error>) -> io::Result<()> {
  match claim {
    Claim::Acquired(file) => file.unlock(),
    Claim::Busy => Ok(()),
  }
}

struct Conversion;

enum State {
  Reading(Converted),
  Converting(Converted),
  Refreshing(Converted),
  Notifying,
  Finished,
}

enum Request {
  Read(Vec<Entry>),
  Converted(Vec<Option<Made>>),
  Refreshed,
  Notified,
}

enum Effect {
  Read,
  Convert(Vec<Entry>),
  Refresh,
  Notify(Converted),
}

impl EffectDependencies for Effect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Read => &[Service::FileSystem],
      Self::Convert(_) | Self::Refresh => &[Service::FileSystem, Service::Process],
      Self::Notify(_) => &[Service::Notifications],
    })
  }
}

type Turn = SingleTransition<State, Effect>;

impl SingleEffectMachine for Conversion {
  type Input = ();
  type State = State;
  type Request = Request;
  type Effect = Effect;

  fn initialize(_input: &(), _previous: Option<State>) -> Result<Turn, Never> {
    Ok(Turn {
      state: State::Reading(Converted::default()),
      effect: Some(Effect::Read),
    })
  }

  fn handle(state: State, request: Request) -> Result<Turn, Never> {
    Ok(match (state, request) {
      (State::Reading(converted), Request::Read(batch)) => match batch.as_slice() {
        [_, ..] => Turn {
          state: State::Converting(converted),
          effect: Some(Effect::Convert(batch)),
        },
        [] => {
          let Ok(single_transition) = Self::handle_made(converted);
          single_transition
        }
      },
      (State::Converting(mut converted), Request::Converted(batch)) => {
        for result in batch.into_iter().flatten() {
          let Ok(()) = converted.record(result);
        }

        Turn {
          state: State::Reading(converted),
          effect: Some(Effect::Read),
        }
      }
      (State::Refreshing(converted), Request::Refreshed) => Turn {
        state: State::Notifying,
        effect: Some(Effect::Notify(converted)),
      },
      (State::Notifying, Request::Notified) => Turn {
        state: State::Finished,
        effect: None,
      },
      (unchanged, _) => Turn {
        state: unchanged,
        effect: None,
      },
    })
  }
}

impl Conversion {
  fn handle_made(converted: Converted) -> Result<SingleTransition<State, Effect>, Never> {
    Ok(match converted.made {
      0 => Turn {
        state: State::Notifying,
        effect: Some(Effect::Notify(converted)),
      },
      _ => Turn {
        state: State::Refreshing(converted),
        effect: Some(Effect::Refresh),
      },
    })
  }
}

fn drive(folder: &Path) -> io::Result<()> {
  let Ok(entries) =
    console_core_directory_listing::LocalDirectories::run(recursive(folder, |path| {
      let Ok(descend) = visible_entry(path);

      descend
    }));
  let Ok(turn) = Conversion::initialize(&(), None);
  let Ok(batch_size) = console_core_number_conversion::index(BATCH_SIZE);
  let Ok(cores) = Cores::one();

  iterate(
    (turn, entries),
    |(Turn { state, effect }, mut pending_entries)| {
      let request = match effect {
        Some(Effect::Read) => Request::Read(pending_entries.by_ref().take(batch_size).collect()),
        Some(Effect::Convert(batch)) => match console_concurrency::map(cores, &batch, |entry| {
          let Ok(result) = track(entry);

          result
        }) {
          Ok(converted) => Request::Converted(converted),
          Err(fault) => return Ok(Step::Halt(Err(io::Error::other(fault)))),
        },
        Some(Effect::Refresh) => {
          let Ok(()) = refresh_music_catalog();

          Request::Refreshed
        }
        Some(Effect::Notify(converted)) => {
          let Ok(()) = notify(converted, &[folder.to_path_buf()]);

          Request::Notified
        }
        None => return Ok(Step::Halt(Ok(()))),
      };
      let Ok(next) = Conversion::handle(state, request);

      Ok(Step::Again((next, pending_entries)))
    },
  )
  .map_err(io::Error::other)?
}

fn track(entry: &Entry) -> Result<Option<Made>, Never> {
  let path = match entry {
    Ok(at) => at,
    Err(fault) => {
      console_core_logging::warn!("listing tracks for conversion: {fault}");

      return Ok(Some(Made::None));
    }
  };

  Ok(match music_candidate(path) {
    Ok(Some(kind)) => {
      let Ok(result) = made_one(path, kind, Purpose::MusicLibrary);

      Some(result)
    }
    Ok(None) => None,
    Err(fault) => {
      console_core_logging::warn!("checking {} for conversion: {fault}", path.display());

      Some(Made::None)
    }
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::path::PathBuf;

  #[test]
  fn a_conversion_refreshes_the_catalog_before_publishing_the_batch_totals() {
    let Ok(open) = Conversion::initialize(&(), None);
    assert!(matches!(open.effect, Some(Effect::Read)));
    let Ok(working) = Conversion::handle(
      open.state,
      Request::Read(vec![Ok(PathBuf::from("track.wav"))]),
    );
    assert!(matches!(working.effect, Some(Effect::Convert(_))));
    let Ok(next) = Conversion::handle(
      working.state,
      Request::Converted(vec![Some(Made::It), Some(Made::None), None]),
    );
    assert!(matches!(next.effect, Some(Effect::Read)));
    let Ok(refresh) = Conversion::handle(next.state, Request::Read(vec![]));
    assert!(matches!(refresh.effect, Some(Effect::Refresh)));
    let Ok(notice) = Conversion::handle(refresh.state, Request::Refreshed);
    assert!(matches!(
      notice.effect,
      Some(Effect::Notify(Converted { made: 1, left: 1 }))
    ));
    let Ok(done) = Conversion::handle(notice.state, Request::Notified);
    assert!(matches!(
      done,
      Turn {
        state: State::Finished,
        effect: None
      }
    ));
  }
}
