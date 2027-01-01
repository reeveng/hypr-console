use console_operating_system_waiting::clock::Instant;

use console_compositor::native::{self, Protection};
use console_compositor::{LocalCompositor, socket::Connection};
use console_core_never::Never;
use console_device_locations::{LocalPlaces, Locations};
use console_core_time::MonotonicClock;
use console_device_lock_configuration::{LocalPreferences, Preferences};
use console_login_greeter::bar::{GreeterBar, LocalBar};
use console_operating_system::wayland::{Connections, LocalWayland};
use console_operating_system_palette::LocalPalette;
use console_device_palette::Sources;
use console_operating_system::systemd::readiness::{LocalServiceManager, ServiceManager};
use console_application_status_bar::clock::{ClockServices, LocalClock};
use console_operating_system_waiting::clock::SystemMonotonicClock;

use super::preparation::{Credentials, LocalCredentials};

pub(super) enum RecoverySocket {
  Inherited,
  Absent,
}

pub(super) trait Services {
  type Preferences: Preferences;
  type Palette: Sources;
  type Wayland: Connections;
  type Manager: ServiceManager;
  type Bar: GreeterBar;
  type Clock: ClockServices;
  type Monotonic: MonotonicClock<Instant = Instant>;
  type Credentials: Credentials;

  fn preferences(&mut self) -> &mut Self::Preferences;

  fn palette(&mut self) -> &mut Self::Palette;

  fn wayland(&mut self) -> &mut Self::Wayland;

  fn recovery_socket(&mut self) -> Result<RecoverySocket, Never>;

  fn manager(&mut self) -> &mut Self::Manager;

  fn protection(&mut self) -> Result<Option<Protection>, Never>;

  fn bar(&mut self) -> &mut Self::Bar;

  fn clock(&mut self) -> &mut Self::Clock;

  fn monotonic(&self) -> &Self::Monotonic;

  fn credentials(&mut self) -> &mut Self::Credentials;
}

pub(super) struct LocalHost {
  preferences: LocalPreferences,
  palette: LocalPalette,
  wayland: LocalWayland,
  manager: LocalServiceManager,
  bar: LocalBar,
  clock: LocalClock,
  monotonic: SystemMonotonicClock,
  credentials: LocalCredentials,
}

impl Default for LocalHost {
  fn default() -> Self {
    Self {
      preferences: LocalPreferences::default(),
      palette: LocalPalette,
      wayland: LocalWayland,
      manager: LocalServiceManager,
      bar: LocalBar,
      clock: LocalClock,
      monotonic: SystemMonotonicClock,
      credentials: LocalCredentials,
    }
  }
}

impl Services for LocalHost {
  type Preferences = LocalPreferences;
  type Palette = LocalPalette;
  type Wayland = LocalWayland;
  type Manager = LocalServiceManager;
  type Bar = LocalBar;
  type Clock = LocalClock;
  type Monotonic = SystemMonotonicClock;
  type Credentials = LocalCredentials;

  fn preferences(&mut self) -> &mut Self::Preferences {
    &mut self.preferences
  }

  fn palette(&mut self) -> &mut Self::Palette {
    &mut self.palette
  }

  fn wayland(&mut self) -> &mut Self::Wayland {
    &mut self.wayland
  }

  fn recovery_socket(&mut self) -> Result<RecoverySocket, Never> {
    let Ok(inherited) = LocalPlaces.variable("WAYLAND_SOCKET");

    Ok(match inherited {
      Some(_descriptor) => RecoverySocket::Inherited,
      None => RecoverySocket::Absent,
    })
  }

  fn manager(&mut self) -> &mut Self::Manager {
    &mut self.manager
  }

  fn protection(&mut self) -> Result<Option<Protection>, Never> {
    let Ok(endpoint) = LocalCompositor::default().native_control();
    let at = match endpoint {
      Some(at) => at,
      None => return Ok(None),
    };

    Ok(
      match console_compositor::native::LocalDatagrams::run(native::session_protection(&at)) {
        Ok(protection) => Some(protection),
        Err(fault) => {
          console_core_logging::debug!("could not observe existing session protection: {fault}");
          None
        }
      },
    )
  }

  fn bar(&mut self) -> &mut Self::Bar {
    &mut self.bar
  }

  fn clock(&mut self) -> &mut Self::Clock {
    &mut self.clock
  }

  fn monotonic(&self) -> &Self::Monotonic {
    &self.monotonic
  }

  fn credentials(&mut self) -> &mut Self::Credentials {
    &mut self.credentials
  }
}
