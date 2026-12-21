//! Seat idle notifications avoid reading individual input events.

use std::io;
use std::net::Shutdown;
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use console_concurrency::{HostWorkers, Workers};
use console_core_iteration::{Step, iterate};
use console_core_never::Never;
use console_core_parallel_execution::Worker;
use console_operating_system_linux::Effect;
use console_wayland::client::globals::GlobalListContents;
use console_wayland::client::protocol::{wl_registry, wl_seat};
use console_wayland::client::{Dispatch, QueueHandle, delegate_noop};
use console_wayland::protocols::ext::idle_notify::v1::client::{
  ext_idle_notification_v1, ext_idle_notifier_v1,
};
use console_wayland::waiting;
use rustix::event::{PollFd, PollFlags, Timespec, poll};

use crate::{Failure, Result};

const IDLE_MILLISECONDS: u32 = 300_000;
const RETRY: Timespec = Timespec {
  tv_sec: 30,
  tv_nsec: 0,
};

#[derive(Clone, Copy)]
pub enum SeatState {
  Unavailable,
  Active,
  Idle,
}

impl SeatState {
  #[must_use]
  fn code(self) -> core::result::Result<u8, Never> {
    Ok(match self {
      Self::Unavailable => 0,
      Self::Active => 1,
      Self::Idle => 2,
    })
  }
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "only the recorder and its idle monitor share the atomic seat state; the recorder shuts down and joins the monitor before releasing it"
  )
)]
pub struct Idle {
  state: Arc<AtomicU8>,
  stop: UnixStream,
  worker: Option<Worker>,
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
    HostWorkers.start("habits-idle".to_owned(), work)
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
    let Ok(initial) = SeatState::Unavailable.code();
    let state = Arc::new(AtomicU8::new(initial));
    let (stop, control) = services.control_pair()?;
    let shared = Arc::clone(&state);
    let worker = services.start(move || {
      let ended = std::panic::catch_unwind(|| {
        let Ok(()) = Watcher::run(&shared, &control);
      });

      match ended {
        Ok(()) => {}
        Err(_panic) => {
          shared.store(initial, Ordering::SeqCst);
          console_core_logging::warn!("Habits idle monitor stopped unexpectedly");
        }
      }
    })?;
    let idle = Idle {
      state,
      stop,
      worker: Some(worker),
    };
    record(&idle)
  }
}

impl Idle {
  #[must_use]
  pub fn status(&self) -> core::result::Result<SeatState, Never> {
    Ok(match self.state.load(Ordering::SeqCst) {
      1 => SeatState::Active,
      2 => SeatState::Idle,
      _unavailable => SeatState::Unavailable,
    })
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

    match self.worker.take().map(Worker::join) {
      Some(Ok(())) | None => {}
      Some(Err(console_core_parallel_execution::Failed)) => {
        console_core_logging::warn!("The Habits idle monitor panicked while shutting down");
      }
    }
  }
}

enum Control {
  Running,
  Stopped,
}

fn control_status(control: &UnixStream, delay: &Timespec) -> io::Result<Control> {
  let mut stopping = [PollFd::new(control, PollFlags::IN)];

  match poll(&mut stopping, Some(delay)) {
    Ok(0) | Err(rustix::io::Errno::INTR) => Ok(Control::Running),
    Ok(_ready) => Ok(Control::Stopped),
    Err(fault) => Err(io::Error::from(fault)),
  }
}

struct Watcher(SeatState);

impl Watcher {
  fn publish(&self, shared: &AtomicU8) -> core::result::Result<(), Never> {
    let Ok(code) = self.0.code();
    shared.store(code, Ordering::SeqCst);
    Ok(())
  }

  fn run(shared: &AtomicU8, control: &UnixStream) -> core::result::Result<(), Never> {
    let ended = iterate((), |()| {
      match Self::listen(shared, control) {
        Ok(()) => return Ok(Step::Halt(())),
        Err(fault) => {
          let Ok(()) = Self(SeatState::Unavailable).publish(shared);
          console_core_logging::warn!("Wayland idle monitor: {fault}");
        }
      }

      Ok(match control_status(control, &RETRY) {
        Ok(Control::Running) => Step::Again(()),
        Ok(Control::Stopped) => Step::Halt(()),
        Err(fault) => {
          console_core_logging::warn!("Waiting to reconnect the Wayland idle monitor: {fault}");
          Step::Halt(())
        }
      })
    });

    match ended {
      Ok(()) => {}
      Err(fault) => {
        console_core_logging::warn!("The Wayland idle monitor lost its event source: {fault}");
      }
    }

    Ok(())
  }

  fn listen(shared: &AtomicU8, control: &UnixStream) -> Result<()> {
    let connection = console_wayland::LocalWayland::run(console_wayland::connect())?;
    let (globals, mut queue) = console_wayland::registry::queue(&connection)?;
    let handle = queue.handle();
    let seat = console_wayland::registry::seat(&globals, &handle, 1..=1)?;
    let manager: ext_idle_notifier_v1::ExtIdleNotifierV1 = globals.bind(&handle, 1..=1, ())?;
    let _subscription = manager.get_idle_notification(IDLE_MILLISECONDS, &seat, &handle, ());
    let mut watch = Self(SeatState::Active);
    let Ok(()) = watch.publish(shared);
    let wake = [control.as_fd()];

    let waited = iterate((&mut watch, &mut queue), |(watcher, events)| {
      match control_status(control, &Timespec::default()) {
        Ok(Control::Running) => {}
        Ok(Control::Stopped) => return Ok(Step::Halt(Ok(()))),
        Err(fault) => return Ok(Step::Halt(Err(fault))),
      }

      Ok(
        match console_wayland::Effect::run(
          waiting::wait(&wake, None),
          &mut waiting::EventDispatch {
            connection: &connection,
            queue: events,
            state: watcher,
          },
        ) {
          Ok(()) => {
            let Ok(()) = watcher.publish(shared);
            Step::Again((watcher, events))
          }
          Err(fault) => Step::Halt(Err(io::Error::from(fault))),
        },
      )
    })?;
    waited.map_err(Box::from)
  }
}

impl Dispatch<ext_idle_notification_v1::ExtIdleNotificationV1, ()> for Watcher {
  fn event(
    state: &mut Self,
    _: &ext_idle_notification_v1::ExtIdleNotificationV1,
    event: ext_idle_notification_v1::Event,
    _: &(),
    _: &console_wayland::client::Connection,
    _: &QueueHandle<Self>,
  ) {
    let seat = match event.opcode() {
      ext_idle_notification_v1::EVT_IDLED_OPCODE => SeatState::Idle,
      ext_idle_notification_v1::EVT_RESUMED_OPCODE => SeatState::Active,
      _unknown_opcode => return,
    };
    state.0 = seat;
  }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Watcher {
  fn event(
    _: &mut Self,
    _: &wl_registry::WlRegistry,
    _: wl_registry::Event,
    _: &GlobalListContents,
    _: &console_wayland::client::Connection,
    _: &QueueHandle<Self>,
  ) {
  }
}

delegate_noop!(Watcher: ignore wl_seat::WlSeat);
delegate_noop!(Watcher: ignore ext_idle_notifier_v1::ExtIdleNotifierV1);
