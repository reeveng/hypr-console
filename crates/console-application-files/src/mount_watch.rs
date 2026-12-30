//! One local mount-table watch, with a slot for the latest removable mounts.

use console_core_synchronization::nonpoison::try_guard;
use std::fs::File;
use std::io;
use std::os::fd::AsFd;
use std::path::Path;
use std::sync::{Arc, Mutex};

use console_core_atomic_writes::{LocalFiles, read_bounded_bytes};
use console_core_iteration::{Step, iterate};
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
    Ok(try_guard(self.0.try_lock()).and_then(|mut latest| latest.take()))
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
      match watch(|work| perform(&table, &stop.waiting, &latest, work)) {
        Ok(()) => Exit::Success(()),
        Err(fault) => Exit::Failure(Cause::Fail(fault)),
      }
    })
    .run(threads)?;

    Ok((updates, worker))
  }
}

fn watch(perform: impl FnMut(Work) -> io::Result<Observation>) -> io::Result<()> {
  let Ok(start) = Monitor::initialize(&(), None);
  iterate((start, perform), |(turn, mut run)| {
    let work = match turn.effect {
      Some(work) => work,
      None => return Ok(Step::Halt(Ok(()))),
    };

    Ok(match run(work) {
      Ok(reply) => {
        let Ok(next) = Monitor::handle(turn.state, reply);
        Step::Again((next, run))
      }
      Err(fault) => Step::Halt(Err(fault)),
    })
  })
  .map_err(io::Error::other)
  .flatten()
}

fn read_snapshot() -> Result<Observation, Never> {
  Ok(match LocalFiles::run(read()) {
    Ok(mounted) => Observation::Read(mounted),
    Err(fault) => {
      console_core_logging::warn!("Files: reading the mount table: {fault}");
      Observation::Failed
    }
  })
}

fn perform(
  table: &File,
  stopped: &impl AsFd,
  latest: &Mutex<Option<Vec<Mount>>>,
  work: Work,
) -> io::Result<Observation> {
  match work {
    Work::Read => {
      let Ok(observation) = read_snapshot();
      return Ok(observation);
    }
    Work::PublishAndWait(mounted) => {
      publish(latest, mounted)?;
      let Ok(()) = frames::tell(Notice::Card);
    }
    Work::Wait => {}
  }

  mounts::wait(stopped.as_fd(), table)
    .run(&mut LocalPolling)
    .map(Observation::Woke)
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

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn an_unchanged_snapshot_waits_without_publishing_again() -> io::Result<()> {
    let mut replies = [
      Observation::Read(Vec::new()),
      Observation::Woke(Change::Mounts),
      Observation::Read(Vec::new()),
      Observation::Woke(Change::Stopped),
    ]
    .into_iter();
    let mut work = Vec::new();
    let history = &mut work;
    let script = &mut replies;
    watch(move |effect| {
      history.push(effect);
      script
        .next()
        .ok_or_else(|| io::Error::from(io::ErrorKind::UnexpectedEof))
    })?;
    assert!(matches!(
      work.as_slice(),
      [Work::Read, Work::PublishAndWait(_), Work::Read, Work::Wait]
    ));
    Ok(())
  }

  #[test]
  fn a_failed_read_waits_but_a_failed_wait_ends_the_watch() {
    let result = watch(|effect| match effect {
      Work::Read => Ok(Observation::Failed),
      Work::Wait => Err(io::Error::from(io::ErrorKind::BrokenPipe)),
      Work::PublishAndWait(_) => Err(io::Error::from(io::ErrorKind::InvalidData)),
    });
    assert_eq!(
      result.map_err(|fault| fault.kind()),
      Err(io::ErrorKind::BrokenPipe)
    );
  }
}
