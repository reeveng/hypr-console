//! One local mount-table watch, with a slot for the latest removable mounts.

use std::fs::File;
use std::io;
use std::os::fd::AsFd;
use std::path::Path;
use std::sync::{Arc, Mutex, TryLockError};

use console_core_atomic_writes::{LocalFiles, read_bounded_bytes};
use console_core_never::Never;
use console_operating_system_linux::Effect;
use console_operating_system_linux::descriptor_wait::LocalPolling;
use console_operating_system_linux::latch::{self, LocalWakeups};
use console_operating_system_linux::mounts::{self, Change};
use console_panel_user_interface::frames::{self, Notice};
use console_program_lifetime::threads::{Cause, Exit, Fiber, LocalThreads};

use crate::places::{self, Mount, MountChange};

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

pub(crate) fn read() -> io::Result<Vec<Mount>> {
  let contents = LocalFiles::run(read_bounded_bytes(
    Path::new(mounts::TABLE),
    MAX_SNAPSHOT_BYTES,
  ))?;
  let Ok(mounted) = places::mounted(&contents);

  Ok(mounted)
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the returned worker owns the producer endpoint and the card joins it before teardown"
  )
)]
pub(crate) fn start() -> io::Result<(Updates, Fiber<File, (), io::Error>)> {
  let table = LocalFiles::run(mounts::open())?;
  let stop = LocalWakeups::run(latch::pipe())?;
  let latest = Arc::new(Mutex::new(None));
  let updates = Updates(latest.clone());
  let worker = LocalThreads::run(Fiber::start(stop.saying, move || {
    match watch(&table, &stop.waiting, &latest) {
      Ok(()) => Exit::Success(()),
      Err(fault) => Exit::Failure(Cause::Fail(fault)),
    }
  }))?;

  Ok((updates, worker))
}

fn watch(
  table: &File,
  stopped: &impl AsFd,
  latest: &Mutex<Option<Vec<Mount>>>,
) -> io::Result<()> {
  let mut previous = None;

  #[cfg_attr(
    dylint_lib = "explicit054_no_loop",
    expect(
      explicit054_no_loop,
      reason = "the mount descriptor sleeps until the kernel reports a change or the owner closes the stop pipe"
    )
  )]
  loop {
    match read() {
      Ok(mounted) => match MountChange::from(previous.as_ref() != Some(&mounted)) {
        MountChange::Unchanged => {}
        MountChange::Changed => {
          previous = Some(mounted.clone());
          publish(latest, mounted)?;
          let Ok(()) = frames::tell(Notice::Card);
        }
      },
      Err(fault) => console_core_logging::warn!("Files: reading the mount table: {fault}"),
    }

    let change = mounts::wait(stopped.as_fd(), table).run(&mut LocalPolling)?;

    match change {
      Change::Stopped => return Ok(()),
      Change::Mounts | Change::Interrupted => {}
    }
  }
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
