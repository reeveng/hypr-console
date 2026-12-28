//! Observe idle transitions until the owner closes the control stream.

use crate::client::{EventResult, HandleEvent, QueueEvents, RegistryEvents, delegate_dispatch};
use console_operating_system_descriptors::{IoCondition, classify_io};
use std::io;
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicU8, Ordering};

use crate::client::globals::GlobalListContents;
use crate::client::protocol::{wl_registry, wl_seat};
use crate::client::{QueueHandle, delegate_noop};
use crate::protocols::ext::idle_notify::v1::client::{
  ext_idle_notification_v1, ext_idle_notifier_v1,
};
use crate::waiting;
use console_core_iteration::{Step, iterate};
use console_core_never::Never;
use console_operating_system_descriptors::{Conditions, WatchSource, wait_sources};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const RETRY: console_core_time::Duration = console_core_time::Duration::new(30, 0);

#[derive(Clone, Copy)]
pub enum SeatState {
  Unavailable,
  Active,
  Idle,
}

#[derive(Default)]
pub struct Seat(AtomicU8);

impl Seat {
  pub fn status(&self) -> core::result::Result<SeatState, Never> {
    Ok(match self.0.load(Ordering::SeqCst) {
      1 => SeatState::Active,
      2 => SeatState::Idle,
      _unavailable => SeatState::Unavailable,
    })
  }

  pub fn disconnect(&self) -> core::result::Result<(), Never> {
    self.0.store(0, Ordering::SeqCst);
    Ok(())
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn monitor(milliseconds: u32, shared: &Seat) -> impl crate::Effect<(), Never, &UnixStream> {
  move |control: &mut &UnixStream| Watcher::run(milliseconds, shared, control)
}

enum Control {
  Running,
  Stopped,
}

fn control_status(
  control: &UnixStream,
  delay: &console_core_time::Duration,
) -> io::Result<Control> {
  let mut stopping = [WatchSource::from((control, Conditions::READABLE))];

  match classify_io(wait_sources(&mut stopping, Some(delay))) {
    Ok(0) => Ok(Control::Running),
    Err((IoCondition::Interrupted, _interrupted)) => Ok(Control::Running),
    Ok(_ready) => Ok(Control::Stopped),
    Err((_condition, fault)) => Err(io::Error::from(fault)),
  }
}

struct Watcher(SeatState);

impl Watcher {
  fn publish(&self, shared: &Seat) -> core::result::Result<(), Never> {
    let code = match self.0 {
      SeatState::Unavailable => return shared.disconnect(),
      SeatState::Active => 1,
      SeatState::Idle => 2,
    };
    shared.0.store(code, Ordering::SeqCst);
    Ok(())
  }

  fn run(
    milliseconds: u32,
    shared: &Seat,
    control: &UnixStream,
  ) -> core::result::Result<(), Never> {
    let ended = iterate((), |()| {
      match Self::listen(milliseconds, shared, control) {
        Ok(()) => return Ok(Step::Halt(())),
        Err(fault) => {
          let Ok(()) = Self(SeatState::Unavailable).publish(shared);
          console_core_logging::warn!("Wayland idle monitor: {fault}");
        }
      }

      Self::retry(control)
    });

    match ended {
      Ok(()) => {}
      Err(fault) => {
        console_core_logging::warn!("The Wayland idle monitor lost its event source: {fault}");
      }
    }

    Ok(())
  }

  fn retry(control: &UnixStream) -> core::result::Result<Step<(), ()>, Never> {
    Ok(match control_status(control, &RETRY) {
      Ok(Control::Running) => Step::Again(()),
      Ok(Control::Stopped) => Step::Halt(()),
      Err(fault) => {
        console_core_logging::warn!("Waiting to reconnect the Wayland idle monitor: {fault}");
        Step::Halt(())
      }
    })
  }

  fn listen(milliseconds: u32, shared: &Seat, control: &UnixStream) -> Result<()> {
    let connection = crate::LocalWayland::run(crate::connect())?;
    let (globals, mut queue) = crate::registry::queue(&connection)?;
    let handle = queue.handle();
    let seat = crate::registry::seat(&globals, &handle, 1..=1)?;
    let manager: ext_idle_notifier_v1::ExtIdleNotifierV1 = globals.bind(&handle, 1..=1, ())?;
    let _subscription = manager.get_idle_notification(milliseconds, &seat, &handle, ());
    Self::monitor(shared, control, &connection, &mut queue)
  }

  fn monitor(
    shared: &Seat,
    control: &UnixStream,
    connection: &crate::client::Connection,
    queue: &mut crate::client::EventQueue<Self>,
  ) -> Result<()> {
    let mut watch = Self(SeatState::Active);
    let Ok(()) = watch.publish(shared);
    let waited = iterate((&mut watch, queue), |(watcher, events)| {
      Ok(match watcher.dispatch(control, connection, events) {
        Ok(Control::Running) => {
          let Ok(()) = watcher.publish(shared);
          Step::Again((watcher, events))
        }
        Ok(Control::Stopped) => Step::Halt(Ok(())),
        Err(fault) => Step::Halt(Err(fault)),
      })
    })?;
    waited.map_err(Box::from)
  }

  fn dispatch(
    &mut self,
    control: &UnixStream,
    connection: &crate::client::Connection,
    queue: &mut crate::client::EventQueue<Self>,
  ) -> io::Result<Control> {
    let state = control_status(control, &console_core_time::Duration::default())?;

    match state {
      Control::Stopped => Ok(Control::Stopped),
      Control::Running => {
        let wake = [control.as_fd()];
        let mut dispatch = waiting::EventDispatch {
          connection,
          queue,
          state: self,
        };
        crate::Effect::run(waiting::wait(&wake, None), &mut dispatch).map_err(io::Error::from)?;
        Ok(Control::Running)
      }
    }
  }
}

delegate_dispatch!(Watcher: [ext_idle_notification_v1::ExtIdleNotificationV1: ()] => QueueEvents);

impl HandleEvent<ext_idle_notification_v1::ExtIdleNotificationV1, ()> for Watcher {
  fn event(
    state: &mut Self,
    _: &ext_idle_notification_v1::ExtIdleNotificationV1,
    event: ext_idle_notification_v1::Event,
    _: &(),
    _: &QueueHandle<Self>,
  ) -> EventResult {
    let seat = match event.opcode() {
      ext_idle_notification_v1::EVT_IDLED_OPCODE => SeatState::Idle,
      ext_idle_notification_v1::EVT_RESUMED_OPCODE => SeatState::Active,
      _unknown_opcode => return Ok(()),
    };
    state.0 = seat;

    Ok(())
  }
}

delegate_dispatch!(Watcher: [wl_registry::WlRegistry: GlobalListContents] => RegistryEvents);

delegate_noop!(Watcher: ignore wl_seat::WlSeat);
delegate_noop!(Watcher: ignore ext_idle_notifier_v1::ExtIdleNotifierV1);
