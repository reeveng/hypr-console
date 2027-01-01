use std::collections::BTreeMap;
use std::io;
use std::os::fd::OwnedFd;
use std::path::Path;
use console_operating_system_waiting::clock::Instant;

use console_device_applications::found::{DiscoveryServices, LocalDiscovery};
use console_compositor::LocalCompositor;
use console_compositor::socket::Connection;
use console_operating_system_workers::{HostWorkers, Workers};
use console_operating_system_atomic_writes::{LocalFiles, Reader, Writer, filesystem::FileSystem};
use console_core_color::palette::WearingError;
use console_core_geometry::Size;
use console_core_never::Never;
use console_device_locations::{LocalPlaces, Locations};
use console_panel_user_interface::ui::shapes::{Font, Pixels};
use console_core_time::MonotonicClock;
use console_panel_user_interface::ui::painting::Run;
use console_panel_user_interface::ui::surface::{LocalSurfaces, SurfaceProvider};
use console_device_events_client::subscription::{CallbackService, LocalSubscriptions};
use console_operating_system::descriptor_wait::{LocalPolling, Polling};
use console_operating_system::latch::{LocalWakeups, Wakeups};
use console_operating_system::unix_datagram::{Datagrams, LocalDatagrams};
use console_panel_user_interface::pictures::{self, Side};
use console_panel_user_interface::running;
use console_panel_user_interface::ui::theme::{LocalPalette, spent};
use console_operating_system_waiting::clock::SystemMonotonicClock;

pub(super) trait Services {
  type Places: Locations;
  type Files: FileSystem + Reader + Writer;
  type Compositor: Connection;
  type Surfaces: SurfaceProvider;
  type Sockets: Datagrams;
  type Events: CallbackService;
  type Wakeups: Wakeups;
  type Polling: Polling;
  type Workers: Workers<StartError = io::Error>;
  type Discovery: DiscoveryServices + Send + 'static;
  type Clock: MonotonicClock<Instant = Instant>;

  fn storage(&mut self) -> &mut (Self::Places, Self::Files);

  fn compositor(&mut self) -> &mut Self::Compositor;

  fn surfaces(&mut self) -> &mut Self::Surfaces;

  fn sockets(&mut self) -> &mut Self::Sockets;

  fn events(&mut self) -> &mut Self::Events;

  fn wakeups(&mut self) -> &mut Self::Wakeups;

  fn polling(&mut self) -> &mut Self::Polling;

  fn workers(&mut self) -> &mut Self::Workers;

  fn discovery(&mut self) -> &mut Self::Discovery;

  fn search_resources(&mut self) -> Result<Self::Discovery, Never>;

  fn clock(&self) -> &Self::Clock;

  fn stopping(&mut self) -> Result<Option<OwnedFd>, Never>;

  fn palette(&mut self) -> Result<BTreeMap<String, String>, WearingError>;

  fn launch(&mut self, arguments: &[String]) -> Result<(), Never>;

  fn icon(&mut self, at: &Path, side: Side) -> Result<Option<Pixels>, Never>;

  fn request_icons(&mut self, wanted: &[String], side: Side) -> Result<(), Never>;

  fn measure(&self, run: Run<'_>, font: &Font) -> Result<Size<u32>, Never>;
}

pub(super) struct LocalHost {
  storage: (LocalPlaces, LocalFiles),
  compositor: LocalCompositor,
  surfaces: LocalSurfaces,
  sockets: LocalDatagrams,
  events: LocalSubscriptions,
  wakeups: LocalWakeups,
  polling: LocalPolling,
  workers: HostWorkers,
  discovery: LocalDiscovery,
  clock: SystemMonotonicClock,
}

impl Default for LocalHost {
  fn default() -> Self {
    Self {
      storage: (LocalPlaces, LocalFiles),
      compositor: LocalCompositor::default(),
      surfaces: LocalSurfaces,
      sockets: LocalDatagrams,
      events: LocalSubscriptions,
      wakeups: LocalWakeups,
      polling: LocalPolling,
      workers: HostWorkers::default(),
      discovery: LocalDiscovery::default(),
      clock: SystemMonotonicClock,
    }
  }
}

impl Services for LocalHost {
  type Places = LocalPlaces;
  type Files = LocalFiles;
  type Compositor = LocalCompositor;
  type Surfaces = LocalSurfaces;
  type Sockets = LocalDatagrams;
  type Events = LocalSubscriptions;
  type Wakeups = LocalWakeups;
  type Polling = LocalPolling;
  type Workers = HostWorkers;
  type Discovery = LocalDiscovery;
  type Clock = SystemMonotonicClock;

  fn storage(&mut self) -> &mut (Self::Places, Self::Files) {
    &mut self.storage
  }

  fn compositor(&mut self) -> &mut Self::Compositor {
    &mut self.compositor
  }

  fn surfaces(&mut self) -> &mut Self::Surfaces {
    &mut self.surfaces
  }

  fn sockets(&mut self) -> &mut Self::Sockets {
    &mut self.sockets
  }

  fn events(&mut self) -> &mut Self::Events {
    &mut self.events
  }

  fn wakeups(&mut self) -> &mut Self::Wakeups {
    &mut self.wakeups
  }

  fn polling(&mut self) -> &mut Self::Polling {
    &mut self.polling
  }

  fn workers(&mut self) -> &mut Self::Workers {
    &mut self.workers
  }

  fn discovery(&mut self) -> &mut Self::Discovery {
    &mut self.discovery
  }

  fn search_resources(&mut self) -> Result<Self::Discovery, Never> {
    Ok(LocalDiscovery::default())
  }

  fn clock(&self) -> &Self::Clock {
    &self.clock
  }

  fn stopping(&mut self) -> Result<Option<OwnedFd>, Never> {
    console_panel_user_interface::asked::signal_pipe()
  }

  fn palette(&mut self) -> Result<BTreeMap<String, String>, WearingError> {
    LocalPalette::run(spent())
  }

  fn launch(&mut self, arguments: &[String]) -> Result<(), Never> {
    running::open_application(arguments)
  }

  fn icon(&mut self, at: &Path, side: Side) -> Result<Option<Pixels>, Never> {
    pictures::pixels_at(at, side)
  }

  fn request_icons(&mut self, wanted: &[String], side: Side) -> Result<(), Never> {
    pictures::make_at(wanted, side)
  }

  fn measure(&self, run: Run<'_>, font: &Font) -> Result<Size<u32>, Never> {
    console_panel_user_interface::ui::painting::measure_text(run, font)
  }
}
