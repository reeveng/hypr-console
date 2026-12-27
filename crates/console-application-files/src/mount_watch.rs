//! One local mount-table watch, with a slot for the latest removable mounts.

use std::fs::File;
use std::io;
use std::os::fd::AsFd;
use std::path::Path;
use std::sync::{Arc, Mutex, TryLockError};

use console_core_atomic_writes::{LocalFiles, read_bounded_bytes};
use console_core_never::Never;
use console_operating_system::Effect;
use console_operating_system::descriptor_wait::LocalPolling;
use console_operating_system::latch::{self, LocalWakeups};
use console_operating_system::mounts::{self, Change};
use console_panel_user_interface::frames::{self, Notice};
use console_program_lifetime::threads::{Cause, Exit, Fiber, LocalThreads};

use crate::places::{self, Mount, MountChange};
#[doc = "Uses no services."]
mod monitor;
use console_core_state_machine::SingleEffectMachine;
use monitor::{Monitor, Observation, Work};

const MAX_SNAPSHOT_BYTES: u32 = 8 << 20;

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the card and its joined watcher share one slot for the latest mount snapshot"
  )
)]
pub(crate) struct Updates(Arc<Mutex<Option<Vec<Mount>>>>);

impl Updates {
  pub(crate) fn take(&self) -> Result<Option<Vec<Mount>>, Never> {
    Ok(match self.0.try_lock() {
      Ok(mut latest) => latest.take(),
      Err(TryLockError::WouldBlock) => None,
      Err(TryLockError::Poisoned(fault)) => fault.into_inner().take(),
    })
  }
}

#[must_use = "this effect does nothing until it is run"]
pub(crate) fn read() -> impl Effect<Vec<Mount>, io::Error, LocalFiles> {
  move |files: &mut LocalFiles| {
    let contents = read_bounded_bytes(Path::new(mounts::TABLE), MAX_SNAPSHOT_BYTES).run(files)?;
    let Ok(mounted) = places::mounted(&contents);

    Ok(mounted)
  }
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the returned worker owns the producer endpoint and the card joins it before teardown"
  )
)]
#[must_use = "this effect does nothing until it is run"]
pub(crate) fn start() -> impl Effect<
  (Updates, Fiber<File, (), io::Error>),
  io::Error,
  (LocalFiles, LocalWakeups, LocalThreads),
> {
  move |(files, wakeups, threads): &mut (LocalFiles, LocalWakeups, LocalThreads)| {
    let table = mounts::open().run(files)?;
    let stop = latch::pipe().run(wakeups)?;
    let latest = Arc::new(Mutex::new(None));
    let updates = Updates(latest.clone());
    let worker = Fiber::start(stop.saying, move || {
      match watch(&table, &stop.waiting, &latest) {
        Ok(()) => Exit::Success(()),
        Err(fault) => Exit::Failure(Cause::Fail(fault)),
      }
    })
    .run(threads)?;

    Ok((updates, worker))
  }
}

fn watch(
  table: &File,
  stopped: &impl AsFd,
  latest: &Mutex<Option<Vec<Mount>>>,
) -> io::Result<()> {
  let Ok(mut turn) = Monitor::initialize(&(), None);

  #[cfg_attr(
    dylint_lib = "explicit054_no_loop",
    expect(
      explicit054_no_loop,
      reason = "the mount descriptor sleeps until the kernel reports a change or the owner closes the stop pipe"
    )
  )]
  loop {
    let step = watched(table, stopped, latest, turn.effect)?;

    match step {
      WatchStep::Done => return Ok(()),
      WatchStep::Again(observation) => {
        let Ok(next) = Monitor::handle(turn.state, observation);
        turn = next;
      }
    }
  }
}

enum WatchStep {
  Done,
  Again(Observation),
}

fn watched(
  table: &File,
  stopped: &impl AsFd,
  latest: &Mutex<Option<Vec<Mount>>>,
  effect: Option<Work>,
) -> io::Result<WatchStep> {
  match effect {
    Some(Work::Read) => read_table(),
    Some(Work::PublishAndWait(mounted)) => published(table, stopped, latest, mounted),
    Some(Work::Wait) => waited(table, stopped),
    None => Ok(WatchStep::Done),
  }
}

fn read_table() -> io::Result<WatchStep> {
  let observation = match LocalFiles::run(read()) {
    Ok(mounted) => Observation::Read(mounted),
    Err(fault) => {
      console_core_logging::warn!("Files: reading the mount table: {fault}");
      Observation::Failed
    }
  };

  Ok(WatchStep::Again(observation))
}

fn published(
  table: &File,
  stopped: &impl AsFd,
  latest: &Mutex<Option<Vec<Mount>>>,
  mounted: Vec<Mount>,
) -> io::Result<WatchStep> {
  publish(latest, mounted)?;
  let Ok(()) = frames::tell(Notice::Card);
  let change = mounts::wait(stopped.as_fd(), table).run(&mut LocalPolling)?;

  Ok(WatchStep::Again(Observation::Woke(change)))
}

fn waited(table: &File, stopped: &impl AsFd) -> io::Result<WatchStep> {
  let change = mounts::wait(stopped.as_fd(), table).run(&mut LocalPolling)?;

  Ok(WatchStep::Again(Observation::Woke(change)))
}

#[cfg_attr(
  dylint_lib = "explicit057_no_unbounded_wait",
  expect(
    explicit057_no_unbounded_wait,
    reason = "the card only takes one snapshot while holding the guard and processes it after releasing the guard"
  )
)]
fn publish(latest: &Mutex<Option<Vec<Mount>>>, mounted: Vec<Mount>) -> io::Result<()> {
  let replaced = {
    let mut slot = latest
      .lock()
      .map_err(|_| io::Error::other("mount update slot is unavailable"))?;
    slot.replace(mounted)
  };
  drop(replaced);
  Ok(())
}
