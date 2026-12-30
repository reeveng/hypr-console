//! Own the lifetime of the recorder's idle subscription.

use std::io;
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::sync::Arc;

use console_concurrency::{HostWorkers, Workers};
use console_core_never::Never;
use console_core_parallel_execution::Worker;
use console_operating_system::Effect;
pub use console_operating_system::wayland::idle::SeatState;
use console_operating_system::wayland::idle::{Seat, monitor};

use crate::{Failure, Result};

const IDLE_MILLISECONDS: u32 = 300_000;

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "only the recorder and its idle monitor share the atomic seat state; the recorder shuts down and joins the monitor before releasing it"
  )
)]
pub struct Idle {
  state: Arc<Seat>,
  stop: UnixStream,
  worker: Monitor,
}

#[derive(Default)]
enum Monitor {
  Watching(Worker),
  #[default]
  Stopped,
}

pub trait MonitorServices {
  fn control_pair(&mut self) -> io::Result<(UnixStream, UnixStream)>;

  fn start(&mut self, work: impl FnOnce() + Send + 'static) -> io::Result<Worker>;
}

pub struct LocalMonitor;

impl MonitorServices for LocalMonitor {
  fn control_pair(&mut self) -> io::Result<(UnixStream, UnixStream)> {
    UnixStream::pair()
  }

  fn start(&mut self, work: impl FnOnce() + Send + 'static) -> io::Result<Worker> {
    HostWorkers::default().start("habits-idle".to_owned(), work)
  }
}

#[must_use = "this effect does nothing until it is run"]
#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the window idle watcher publishes seat state to the recorder; the owner closes the stop socket and joins the worker before releasing the state"
  )
)]
pub fn with_monitor<Value, Dependency: MonitorServices>(
  record: impl FnOnce(&Idle) -> Result<Value>,
) -> impl Effect<Value, Failure, Dependency> {
  move |services: &mut Dependency| {
    let state = Arc::new(Seat::default());
    let (stop, control) = services.control_pair()?;
    let shared = Arc::clone(&state);
    let worker = services.start(move || {
      let ended = std::panic::catch_unwind(|| {
        let Ok(()) = monitor(IDLE_MILLISECONDS, &shared).run(&mut &control);
      });

      match ended {
        Ok(()) => {}
        Err(_panic) => {
          let Ok(()) = shared.disconnect();
          console_core_logging::warn!("Habits idle monitor stopped unexpectedly");
        }
      }
    })?;
    let idle = Idle {
      state,
      stop,
      worker: Monitor::Watching(worker),
    };
    record(&idle)
  }
}

impl Idle {
  #[must_use]
  pub fn status(&self) -> core::result::Result<SeatState, Never> {
    self.state.status()
  }
}

impl Drop for Idle {
  fn drop(&mut self) {
    match self.stop.shutdown(Shutdown::Both) {
      Ok(()) => {}
      Err(fault) => {
        console_core_logging::warn!("Closing the Wayland idle monitor control socket: {fault}");
      }
    }

    let Ok(()) = std::mem::take(&mut self.worker).join();
  }
}

impl Monitor {
  fn join(self) -> core::result::Result<(), Never> {
    let worker = match self {
      Monitor::Watching(worker) => worker,
      Monitor::Stopped => return Ok(()),
    };

    match worker.join() {
      Ok(()) => {}
      Err(console_core_parallel_execution::Failed) => {
        console_core_logging::warn!("The Habits idle monitor panicked while shutting down");
      }
    }

    Ok(())
  }
}
