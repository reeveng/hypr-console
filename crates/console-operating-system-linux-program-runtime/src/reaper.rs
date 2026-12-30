//! One process-local worker reaps detached children as they become ready.

use console_core_time::Duration;
use std::fs::File;
use std::io;
use std::os::fd::OwnedFd;
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TrySendError, sync_channel};
use std::thread::Builder;

use console_core_effect::synchronized_reference::Mutex;
use console_core_iteration::{Step, iterate};
use console_core_never::Never;
use console_program_lifetime::threads::{LocalThreads, let_go, spawn};
use console_program_lifetime::{Detached, LocalChildren};
use console_waiting::{Outcome, Ready, Schedule, clock::LiveClock, until_handed, until_some};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::{Errno, retry_on_intr, write};
use rustix::process::{Pid, PidfdFlags, pidfd_open};

use console_operating_system_linux_interprocess_communication::latch::{self, LocalWakeups};

struct Reaper {
  register: SyncSender<Detached>,
  wake: File,
}

struct WatchedChild {
  handle: Detached,
  ready: Option<OwnedFd>,
}

#[cfg_attr(
  dylint_lib = "explicit044_no_ambient_value",
  expect(
    explicit044_no_ambient_value,
    reason = "the process owns a shared submission endpoint for detached children, whose handles are owned by the reaping worker"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit068_no_global_mutable_state",
  expect(
    explicit068_no_global_mutable_state,
    reason = "detached children outlive their launching providers, so only this process-wide endpoint owns their registration and replaces a stopped reaping worker"
  )
)]
static REAPER: Mutex<Option<Reaper>> = Mutex::new(None);
const CHECK_WITHOUT_PIDFD: Timespec = Timespec {
  tv_sec: 0,
  tv_nsec: 100_000_000,
};

#[must_use = "this effect does nothing until it is run"]
pub(super) fn reap(
  child: Detached,
) -> impl console_core_effect::portable::Effect<(), Never, LocalReaper> {
  move |reaper: &mut LocalReaper| reaper.register(child)
}

pub(super) struct LocalReaper;

impl LocalReaper {
  fn register(&mut self, child: Detached) -> Result<(), Never> {
    let Ok(remaining) = register_with_worker(child);

    match remaining {
      Some(mut remaining_child) => match LocalChildren::run(remaining_child.wait()) {
        Ok(_) => {}
        Err(fault) => console_core_logging::warn!("could not reap a detached child: {fault}"),
      },
      None => {}
    }

    Ok(())
  }
}

fn register_with_worker(child: Detached) -> Result<Option<Detached>, Never> {
  let Ok(patience) = Schedule::asking_every(Duration::from_secs(2), Duration::from_millis(10));
  let Ok(available) = LiveClock::run(until_some(patience, || Ok(REAPER.try_lock())));
  let mut held = match available {
    Some(acquired) => acquired,
    None => return Ok(Some(child)),
  };
  let worker = match &mut *held {
    Some(reaper) => reaper,
    empty @ None => match Reaper::start() {
      Ok(started) => empty.insert(started),
      Err(fault) => {
        console_core_logging::warn!("could not start child reaper: {fault}");

        return Ok(Some(child));
      }
    },
  };
  let Ok(sent) = worker.submit(child);

  Ok(match sent {
    Registration::Queued => None,
    Registration::Busy(unregistered) => Some(unregistered),
    Registration::Stopped(unregistered) => {
      *held = None;

      Some(unregistered)
    }
  })
}

enum Registration {
  Queued,
  Busy(Detached),
  Stopped(Detached),
}

impl Reaper {
  fn start() -> io::Result<Self> {
    let wake = LocalWakeups::run(latch::pipe())?;
    let (register, children) = sync_channel(64);
    let worker = LocalThreads::run(spawn(
      Builder::new().name(String::from("detached child reaper")),
      move || {
        let Ok(()) = serve(&children, &wake.waiting);
      },
    ))?;
    let Ok(()) = let_go(worker);

    Ok(Self {
      register,
      wake: wake.saying,
    })
  }

  fn submit(&self, child: Detached) -> Result<Registration, Never> {
    let Ok(patience) = Schedule::asking_every(Duration::from_secs(2), Duration::from_millis(10));
    let mut pending = Some(child);
    let Ok(registration) = LiveClock::run(until_handed(patience, &mut pending, |holding| {
      let ready = match holding.take() {
        Some(queued) => queued,
        None => return Ok(Ready::Yes),
      };

      Ok(match self.register.try_send(ready) {
        Ok(()) => {
          let Ok(()) = self.wake();

          Ready::Yes
        }
        Err(TrySendError::Full(unregistered)) => {
          *holding = Some(unregistered);
          let Ok(()) = self.wake();

          Ready::NotYet
        }
        Err(TrySendError::Disconnected(unregistered)) => {
          *holding = Some(unregistered);
          Ready::Yes
        }
      })
    }));

    Self::submit_with_registration(pending, registration)
  }

  fn submit_with_registration(
    pending: Option<Detached>,
    registration: Outcome,
  ) -> Result<Registration, Never> {
    Ok(match (registration, pending) {
      (_, None) => Registration::Queued,
      (Outcome::RanOut, Some(unregistered)) => Registration::Busy(unregistered),
      (Outcome::Happened, Some(unregistered)) => Registration::Stopped(unregistered),
    })
  }

  fn wake(&self) -> Result<(), Never> {
    match retry_on_intr(|| write(&self.wake, &[1])) {
      Ok(_) => {}
      Err(Errno::AGAIN) => return Ok(()),
      Err(fault) => console_core_logging::error!("could not wake child reaper: {fault}"),
    }

    Ok(())
  }
}

fn serve(incoming: &Receiver<Detached>, wake: &OwnedFd) -> Result<(), Never> {
  let waited = iterate(Vec::new(), |mut children| {
    let Ok(()) = LocalWakeups::run(latch::drain(wake));

    for handle in incoming.try_iter() {
      let Ok(child) = WatchedChild::watch(handle);
      children.push(child);
    }

    let Ok(active) = still_running(children, |child| &mut child.handle);

    let mut descriptors = vec![PollFd::new(wake, PollFlags::IN)];
    let mut timeout = None;

    for child in &active {
      match &child.ready {
        Some(ready) => descriptors.push(PollFd::new(ready, PollFlags::IN)),
        None => timeout = Some(&CHECK_WITHOUT_PIDFD),
      }
    }

    let ready = poll(&mut descriptors, timeout).map(drop);
    drop(descriptors);

    Ok(match ready {
      Ok(()) => Step::Again(active),
      Err(Errno::INTR) => Step::Again(active),
      Err(fault) => {
        console_core_logging::warn!("could not poll child reaper: {fault}");
        Step::Halt(active.into_iter().map(|child| child.handle).collect())
      }
    })
  });

  serve_waited(incoming, waited)
}

fn serve_waited(
  incoming: &Receiver<Detached>,
  waited: core::result::Result<Vec<Detached>, console_core_iteration::Endless>,
) -> Result<(), Never> {
  match waited {
    Ok(children) => serve_without_pidfds(incoming, children),
    Err(fault) => {
      console_core_logging::error!("child reaper stopped: {fault}");
      Ok(())
    }
  }
}

fn serve_without_pidfds(
  incoming: &Receiver<Detached>,
  children: Vec<Detached>,
) -> Result<(), Never> {
  let waited = iterate(children, |pending| {
    let Ok(mut active) = still_running(pending, |child| child);

    Ok(match incoming.recv_timeout(Duration::from_millis(100)) {
      Ok(child) => {
        active.push(child);
        Step::Again(active)
      }
      Err(RecvTimeoutError::Timeout) => Step::Again(active),
      Err(RecvTimeoutError::Disconnected) => Step::Halt(()),
    })
  });

  match waited {
    Ok(()) => {}
    Err(fault) => console_core_logging::error!("child reaper stopped: {fault}"),
  }

  Ok(())
}

enum ChildState {
  Running,
  Reaped,
}

fn still_running<T>(
  children: Vec<T>,
  handle: impl Fn(&mut T) -> &mut Detached,
) -> Result<Vec<T>, Never> {
  Ok(
    children
      .into_iter()
      .flat_map(|mut child| {
        let Ok(state) = running(handle(&mut child));

        match state {
          ChildState::Running => Some(child),
          ChildState::Reaped => None,
        }
      })
      .collect(),
  )
}

fn running(child: &mut Detached) -> Result<ChildState, Never> {
  Ok(match LocalChildren::run(child.try_wait()) {
    Ok(None) => ChildState::Running,
    Ok(Some(_)) => ChildState::Reaped,
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::Interrupted) {
      std::cmp::Ordering::Equal => ChildState::Running,
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
        console_core_logging::warn!("could not reap a detached child: {fault}");
        ChildState::Reaped
      }
    },
  })
}

impl WatchedChild {
  fn watch(handle: Detached) -> Result<Self, Never> {
    let Ok(id) = handle.id();
    let Ok(pid) = Self::watch_pid(id);
    let ready = match pid {
      Some(process) => match pidfd_open(process, PidfdFlags::empty()) {
        Ok(descriptor) => Some(descriptor),
        Err(fault) => {
          console_core_logging::debug!("reaping child {id} without a pidfd: {fault}");
          None
        }
      },
      None => None,
    };

    Ok(Self { handle, ready })
  }

  fn watch_pid(id: u32) -> Result<Option<Pid>, Never> {
    Ok(match i32::try_from(id) {
      Ok(raw) => Pid::from_raw(raw),
      Err(_outside_integer_range) => None,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_effect::portable::Effect;
  use console_core_external_programs::Program;
  use console_waiting::{Outcome, Ready, Schedule, clock::LiveClock, until};
  use rustix::process::{WaitId, WaitIdOptions, waitid};
  use std::process::Stdio;

  #[test]
  fn an_earlier_child_cannot_hold_up_reaping_the_next_one() -> io::Result<()> {
    let Ok(mut slow_command) = Program::Cat.command();
    slow_command.stdin(Stdio::piped()).stdout(Stdio::null());
    let mut slow = console_program_lifetime::let_go().run(&mut slow_command)?;
    let Ok(input) = slow.take_stdin();
    let input_2 = input.ok_or(io::ErrorKind::BrokenPipe)?;
    let Ok(()) = super::super::commands::reap_in_background(slow);

    let Ok(mut quick_command) = Program::True.command();
    let quick = console_program_lifetime::let_go().run(&mut quick_command)?;
    let Ok(id) = quick.id();
    let raw = i32::try_from(id).map_err(io::Error::other)?;
    let pid = Pid::from_raw(raw).ok_or(io::ErrorKind::InvalidData)?;
    let Ok(()) = super::super::commands::reap_in_background(quick);

    let Ok(reaped) = prepare_reaped(pid);
    drop(input_2);

    assert_eq!(reaped, Outcome::Happened);
    Ok(())
  }

  #[cfg(test)]
  fn prepare_reaped(pid: Pid) -> core::result::Result<Outcome, Never> {
    let Ok(patience) = Schedule::of(Duration::from_secs(3));
    LiveClock::run(until(patience, || {
      let state = waitid(
        WaitId::Pid(pid),
        WaitIdOptions::EXITED | WaitIdOptions::NOWAIT | WaitIdOptions::NOHANG,
      );
      Ok(match state {
        Err(Errno::CHILD) => Ready::Yes,
        Ok(_) => Ready::NotYet,
        Err(fault) => {
          console_core_logging::trace!("waiting for the child reaper: {fault}");

          Ready::NotYet
        }
      })
    }))
  }
}
