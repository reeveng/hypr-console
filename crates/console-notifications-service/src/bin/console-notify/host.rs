//! Host providers supplied to the notification daemon when it starts.

use console_operating_system_waiting::clock::Instant;
use std::io;
use std::os::unix::net::UnixDatagram;

use console_operating_system_atomic_writes::Unwritten;
use console_core_never::Never;
use console_core_time::monotonic_time;
use console_notifications_client::reading::Inbox;
use console_notifications_service::serving;
use console_device_visibility::focus::{Layer, LocalFocus};
use console_operating_system::latch::{LocalWakeups, Wakeups};
use console_operating_system::{Effect, run_shared};
use console_operating_system_waiting::clock::SystemMonotonicClock;

pub(super) struct Services<Session, Palette, Display, Executor, System> {
  pub(super) bus: Session,
  pub(super) colors: Palette,
  pub(super) surfaces: Display,
  pub(super) workers: Executor,
  pub(super) desktop: System,
}

pub(super) trait Desktop {
  fn wakeups(&mut self) -> &mut impl Wakeups;

  fn now(&self) -> Result<Instant, Never>;

  fn listen_for_focus(&mut self) -> io::Result<UnixDatagram>;

  fn release_peer(&mut self) -> io::Result<()>;

  fn save_inbox(&mut self, inbox: &Inbox) -> Result<(), Unwritten>;
}

pub(super) struct LocalDesktop {
  focus: LocalFocus,
  wakeups: LocalWakeups,
  clock: SystemMonotonicClock,
}

impl Default for LocalDesktop {
  fn default() -> Self {
    Self {
      focus: LocalFocus::default(),
      wakeups: LocalWakeups,
      clock: SystemMonotonicClock,
    }
  }
}

impl Desktop for LocalDesktop {
  fn wakeups(&mut self) -> &mut impl Wakeups {
    &mut self.wakeups
  }

  fn now(&self) -> Result<Instant, Never> {
    run_shared(monotonic_time(), &self.clock)
  }

  fn listen_for_focus(&mut self) -> io::Result<UnixDatagram> {
    Layer::Popups.listen().run(&mut self.focus)
  }

  fn release_peer(&mut self) -> io::Result<()> {
    Layer::Popups.release_peer().run(&mut self.focus)
  }

  fn save_inbox(&mut self, inbox: &Inbox) -> Result<(), Unwritten> {
    serving::save_inbox(inbox).run(&mut self.focus.storage)
  }
}
