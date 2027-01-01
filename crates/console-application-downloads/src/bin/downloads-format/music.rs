//! Music conversion owns its lock through discovery, encoding and publishing.
//! Its driver reads bounded batches and runs one conversion at a time.

use console_operating_system_atomic_writes::LocalFiles;
use std::fs::{File, TryLockError};
use std::io;
use std::path::Path;
use std::process::ExitCode;

use console_core_effect::{Cause, Exit, acquire_release};
use console_core_iteration::{Step, iterate};
use console_core_never::Never;
use console_core_state_machine::{
  EffectDependencies, Service, SingleEffectMachine, SingleTransition,
};
use console_device_locations::Base;
use console_device_locations::LocalPlaces;
use console_operating_system_directory_listing::{Entry, recursive};
use console_operating_system_workers::Cores;

use super::{
  Converted, Made, Purpose, made_one, music_candidate, notify, refresh_music_catalogue,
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

  exit_code(exit)
}

fn exit_code(exit: Exit<(), io::Error>) -> Result<ExitCode, Never> {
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
  let file = open_claim()?;

  match file.try_lock() {
    Ok(()) => Ok(Claim::Acquired(file)),
    Err(TryLockError::WouldBlock) => Ok(Claim::Busy),
    Err(TryLockError::Error(fault)) => Err(fault),
  }
}

fn open_claim() -> io::Result<File> {
  let Ok(configured_cache) = LocalPlaces::run(Base::Cache.ours());
  let cache =
    configured_cache.ok_or_else(|| io::Error::other("Music Library cache is unavailable"))?;
  let directory = cache.join("music");
  LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::create_folders(&directory),
  )?;
  LocalFiles::run(console_operating_system_atomic_writes::open_lock_file(
    &directory.join("conversion.lock"),
  ))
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
      Self::Notify(_) => &[Service::Notifications, Service::Console],
    })
  }
}

type Turn = SingleTransition<State, Effect>;

#[doc = "Owner = Music conversion worker"]
#[doc = "Lifetime = 1 locked conversion run"]
#[doc = "Cost = 1 batch of at most 32 entries per conversion step"]
#[doc = "Failure = Directory entry failures count as skipped tracks. Worker failure ends the run."]
#[doc = "Recovery = The lock is released on exit so the next run can retry."]
#[doc = "Late events = Only responses matching the expected phase advance the conversion."]
#[doc = "Authorize Initialize by conversion driver -> Read"]
#[doc = "Authorize Read by directory walker -> Convert, Notify, Refresh"]
#[doc = "Authorize Converted by batch worker -> Read"]
#[doc = "Authorize Refreshed by catalogue updater -> Notify"]
#[doc = "Authorize Notified by notification driver -> none"]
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
      (State::Reading(converted), Request::Read(batch)) => return Self::read(converted, batch),
      (State::Converting(converted), Request::Converted(batch)) => {
        return Self::converted(converted, batch);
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
  fn read(converted: Converted, batch: Vec<Entry>) -> Result<Turn, Never> {
    match batch.as_slice() {
      [_, ..] => Ok(Turn {
        state: State::Converting(converted),
        effect: Some(Effect::Convert(batch)),
      }),
      [] => Self::handle_made(converted),
    }
  }

  fn converted(mut converted: Converted, batch: Vec<Option<Made>>) -> Result<Turn, Never> {
    for result in batch.into_iter().flatten() {
      let Ok(()) = converted.record(result);
    }

    Ok(Turn {
      state: State::Reading(converted),
      effect: Some(Effect::Read),
    })
  }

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
  let Ok(entries) = console_operating_system_directory_listing::LocalDirectories::run(recursive(
    folder,
    |path| {
      let Ok(descend) = visible_entry(path);

      descend
    },
  ));
  let Ok(turn) = Conversion::initialize(&(), None);

  iterate(
    (turn, entries),
    |(Turn { state, effect }, mut pending_entries)| {
      let action = match effect {
        Some(action) => action,
        None => return Ok(Step::Halt(Ok(()))),
      };
      let request = match perform(action, folder, &mut pending_entries) {
        Ok(reply) => reply,
        Err(fault) => return Ok(Step::Halt(Err(fault))),
      };
      let Ok(next) = Conversion::handle(state, request);

      Ok(Step::Again((next, pending_entries)))
    },
  )
  .map_err(io::Error::other)?
}

fn perform(
  effect: Effect,
  folder: &Path,
  entries: &mut impl Iterator<Item = Entry>,
) -> io::Result<Request> {
  match effect {
    Effect::Read => {
      let Ok(batch_size) = console_core_number_conversion::index(BATCH_SIZE);
      Ok(Request::Read(entries.take(batch_size).collect()))
    }
    Effect::Convert(batch) => convert(&batch),
    Effect::Refresh => {
      let Ok(()) = refresh_music_catalogue();
      Ok(Request::Refreshed)
    }
    Effect::Notify(converted) => {
      let Ok(()) = notify(converted, &[folder.to_path_buf()]);
      Ok(Request::Notified)
    }
  }
}

fn convert(batch: &[Entry]) -> io::Result<Request> {
  let Ok(cores) = Cores::one();
  let converted = cores
    .run(console_operating_system_workers::map(batch, |entry| {
      let Ok(result) = track(entry);
      result
    }))
    .map_err(io::Error::other)?;
  Ok(Request::Converted(converted))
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
  fn a_conversion_refreshes_the_catalogue_before_publishing_the_batch_totals() {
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
