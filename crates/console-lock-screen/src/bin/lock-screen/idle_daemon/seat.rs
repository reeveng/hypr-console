use console_operating_system::wayland::client::{
  EventResult, HandleEvent, QueueEvents, RegistryEvents, delegate_dispatch,
};
use std::io;
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;

use console_compositor::native::{self, Protection, WorkspaceUpdate};
use console_core_never::Never;
use console_lock_screen::idle::policy::{Request, Session, Timer};
use console_operating_system::unix_stream::LocalSocket;
use console_operating_system::wayland::client::globals::{GlobalList, GlobalListContents};
use console_operating_system::wayland::client::protocol::{wl_registry, wl_seat};
use console_operating_system::wayland::client::{
  Connection, EventQueue, QueueHandle, delegate_noop,
};
use console_operating_system::wayland::lock_notify::{
  hyprland_lock_notification_v1, hyprland_lock_notifier_v1,
};
use console_operating_system::wayland::protocols::ext::idle_notify::v1::client::{
  ext_idle_notification_v1, ext_idle_notifier_v1,
};
use console_operating_system::wayland::{Connections, Effect, registry, waiting};

use super::{Failure, Result};

pub struct Seat {
  connection: Connection,
  queue: EventQueue<Events>,
  events: Events,
  seat: wl_seat::WlSeat,
  manager: ext_idle_notifier_v1::ExtIdleNotifierV1,
  notifications: Vec<ext_idle_notification_v1::ExtIdleNotificationV1>,
  lock_events: LockEvents,
}

enum LockEvents {
  Hyprland,
  Console {
    control: PathBuf,
    stream: UnixStream,
    previous: Option<Protection>,
  },
}

impl LockEvents {
  fn subscribe(
    globals: &GlobalList,
    handle: &QueueHandle<Events>,
    control: Option<PathBuf>,
  ) -> Result<Self> {
    Ok(match control {
      Some(control_path) => {
        let stream = console_compositor::native::Effect::run(
          native::subscribe(&control_path),
          &mut LocalSocket,
        )?;
        LockEvents::Console {
          control: control_path,
          stream,
          previous: None,
        }
      }
      None => {
        let lock_manager: hyprland_lock_notifier_v1::HyprlandLockNotifierV1 =
          globals.bind(handle, 1..=1, ())?;
        let _lock_notification = lock_manager.get_lock_notification(handle, ());
        lock_manager.destroy();

        LockEvents::Hyprland
      }
    })
  }
}

impl Seat {
  #[must_use = "this effect does nothing until it is run"]
  pub fn connect<Dependency: Connections>(
    control: Option<PathBuf>,
  ) -> impl Effect<Self, Failure, Dependency> {
    move |connections: &mut Dependency| Self::connect_with(connections, control)
  }

  fn connect_with(connections: &mut impl Connections, control: Option<PathBuf>) -> Result<Self> {
    let connection = console_operating_system::wayland::connect().run(connections)?;
    let (globals, queue) = registry::queue::<Events>(&connection)?;

    Self::bind(connection, globals, queue, control)
  }

  fn bind(
    connection: Connection,
    globals: GlobalList,
    mut queue: EventQueue<Events>,
    control: Option<PathBuf>,
  ) -> Result<Self> {
    let handle = queue.handle();
    let seat = registry::seat(&globals, &handle, 1..=1)?;
    let manager = globals.bind(&handle, 1..=1, ())?;
    let lock_events = LockEvents::subscribe(&globals, &handle, control)?;
    let mut events = Events::default();
    let _initial = queue.roundtrip(&mut events)?;

    Self {
      connection,
      queue,
      events,
      seat,
      manager,
      notifications: Vec::new(),
      lock_events,
    }
    .initialized()
  }

  fn initialized(mut self) -> Result<Self> {
    self.read_protection()?;
    Ok(self)
  }

  pub fn reset(&mut self, timers: &[(Timer, u32)]) -> Result<()> {
    let handle = self.queue.handle();
    let next = self
      .events
      .generation
      .checked_add(1)
      .ok_or_else(|| io::Error::other("idle timer generation exhausted"))?;

    for old in self.notifications.drain(..) {
      old.destroy();
    }

    self.events.generation = next;
    self
      .events
      .requests
      .retain(|request| matches!(request, Request::Session(_)));
    self.notifications.extend(timers.iter().map(|&(timer, ms)| {
      self.manager.get_idle_notification(
        ms,
        &self.seat,
        &handle,
        TimerData {
          timer,
          generation: self.events.generation,
        },
      )
    }));
    let _registered =
      console_operating_system::wayland::run_shared(waiting::flush(), &self.connection)?;

    Ok(())
  }

  pub fn wait(&mut self, other: &[BorrowedFd<'_>]) -> Result<()> {
    let mut descriptors = other.to_vec();

    match &self.lock_events {
      LockEvents::Console { stream, .. } => descriptors.push(stream.as_fd()),
      LockEvents::Hyprland => {}
    }

    let worked = console_operating_system::wayland::Effect::run(
      waiting::wait(&descriptors, None),
      &mut waiting::EventDispatch {
        connection: &self.connection,
        queue: &mut self.queue,
        state: &mut self.events,
      },
    );
    worked.map_err(std::io::Error::from)?;
    self.read_protection()
  }

  fn read_protection(&mut self) -> Result<()> {
    let (control, stream, previous) = match &mut self.lock_events {
      LockEvents::Console {
        control,
        stream,
        previous,
      } => (control, stream, previous),
      LockEvents::Hyprland => return Ok(()),
    };
    let observed = Self::observe_protection(control, stream, *previous)?;

    match observed {
      Some(now) => {
        *previous = Some(now);
        self.events.requests.push(Request::Session(now));
      }
      None => {}
    }

    Ok(())
  }

  fn observe_protection(
    control: &std::path::Path,
    stream: &UnixStream,
    previous: Option<Protection>,
  ) -> Result<Option<Protection>> {
    let update = console_compositor::native::run_shared(native::read_update(), stream)?;

    match (update, previous) {
      (WorkspaceUpdate::Disconnected, _) => {
        return Err(Failure::from(io::Error::from(io::ErrorKind::BrokenPipe)));
      }
      (WorkspaceUpdate::Pending, Some(_)) => return Ok(None),
      (WorkspaceUpdate::Modified, _) | (WorkspaceUpdate::Pending, None) => {}
    }

    let now =
      console_compositor::native::LocalDatagrams::run(native::session_protection(control))?;

    Ok((previous != Some(now)).then_some(now))
  }

  pub fn take(&mut self) -> core::result::Result<Vec<Request>, Never> {
    Ok(std::mem::take(&mut self.events.requests))
  }
}

struct TimerData {
  timer: Timer,
  generation: u64,
}

#[derive(Default)]
struct Events {
  generation: u64,
  requests: Vec<Request>,
}

delegate_dispatch!(Events: [ext_idle_notification_v1::ExtIdleNotificationV1: TimerData] => QueueEvents);

impl HandleEvent<ext_idle_notification_v1::ExtIdleNotificationV1, TimerData> for Events {
  fn event(
    state: &mut Self,
    _: &ext_idle_notification_v1::ExtIdleNotificationV1,
    event: ext_idle_notification_v1::Event,
    data: &TimerData,
    _: &QueueHandle<Self>,
  ) -> EventResult {
    match (state.generation == data.generation, event.opcode()) {
      (true, ext_idle_notification_v1::EVT_IDLED_OPCODE) => {
        state.requests.push(Request::Idled(data.timer))
      }
      (true, ext_idle_notification_v1::EVT_RESUMED_OPCODE) => {
        state.requests.push(Request::Activity)
      }
      (false, _) | (true, _) => {}
    }

    Ok(())
  }
}

delegate_dispatch!(Events: [hyprland_lock_notification_v1::HyprlandLockNotificationV1: ()] => QueueEvents);

impl HandleEvent<hyprland_lock_notification_v1::HyprlandLockNotificationV1, ()> for Events {
  fn event(
    state: &mut Self,
    _: &hyprland_lock_notification_v1::HyprlandLockNotificationV1,
    event: hyprland_lock_notification_v1::Event,
    _: &(),
    _: &QueueHandle<Self>,
  ) -> EventResult {
    match event.opcode() {
      hyprland_lock_notification_v1::EVT_LOCKED_OPCODE => {
        state.requests.push(Request::Session(Session::Locked))
      }
      hyprland_lock_notification_v1::EVT_UNLOCKED_OPCODE => {
        state.requests.push(Request::Session(Session::Unlocked))
      }
      _unknown => {}
    }

    Ok(())
  }
}

delegate_dispatch!(Events: [wl_registry::WlRegistry: GlobalListContents] => RegistryEvents);

delegate_noop!(Events: ignore wl_seat::WlSeat);
delegate_noop!(Events: ignore ext_idle_notifier_v1::ExtIdleNotifierV1);
delegate_noop!(Events: ignore hyprland_lock_notifier_v1::HyprlandLockNotifierV1);
