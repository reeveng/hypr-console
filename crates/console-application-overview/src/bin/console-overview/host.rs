use console_compositor::{LocalCompositor, socket::Connection};
use console_operating_system_atomic_writes::{Effect, LocalFiles, filesystem::FileSystem};
use console_core_never::Never;
use console_device_locations::{LocalPlaces, Locations};
use console_panel_user_interface::ui::surface::{LocalSurfaces, SurfaceProvider};
use console_device_events_client::ipc::{LocalEvents, SubscriptionService};
use console_input_configuration::{application::Registry, panel};
use console_operating_system::unix_datagram::{Datagrams, LocalDatagrams};
use console_operating_system_palette::LocalPalette;
use console_application_overview::{CachedMetrics, Measure};
use console_device_palette::Sources;
use console_program_response_times::{LocalTiming, TimingSources, writing::Journal};

pub(super) trait Services {
  type Places: Locations;
  type Files: FileSystem;
  type Sockets: Datagrams;
  type Palette: Sources;
  type Surfaces: SurfaceProvider;
  type Compositor: Connection;
  type Relay: SubscriptionService;
  type Timing: TimingSources + Journal;
  type Text: Measure;

  fn shortcuts(&mut self, application: &str) -> Result<panel::Keys, Never>;

  fn places(&mut self) -> &mut Self::Places;

  fn files(&mut self) -> &mut Self::Files;

  fn sockets(&mut self) -> &mut Self::Sockets;

  fn palette(&mut self) -> &mut Self::Palette;

  fn surfaces(&mut self) -> &mut Self::Surfaces;

  fn compositor(&mut self) -> &mut Self::Compositor;

  fn relay(&mut self) -> &mut Self::Relay;

  fn timing(&mut self) -> &mut Self::Timing;

  fn text(&self) -> &Self::Text;
}

pub(super) struct LocalHost {
  preferences: (LocalPlaces, LocalFiles),
  sockets: LocalDatagrams,
  palette: LocalPalette,
  surfaces: LocalSurfaces,
  compositor: LocalCompositor,
  relay: LocalEvents,
  timing: LocalTiming,
  text: CachedMetrics,
}

impl Default for LocalHost {
  fn default() -> Self {
    Self {
      preferences: (LocalPlaces, LocalFiles),
      sockets: LocalDatagrams,
      palette: LocalPalette,
      surfaces: LocalSurfaces,
      compositor: LocalCompositor::default(),
      relay: LocalEvents::default(),
      timing: LocalTiming,
      text: CachedMetrics::default(),
    }
  }
}

impl Services for LocalHost {
  type Places = LocalPlaces;
  type Files = LocalFiles;
  type Sockets = LocalDatagrams;
  type Palette = LocalPalette;
  type Surfaces = LocalSurfaces;
  type Compositor = LocalCompositor;
  type Relay = LocalEvents;
  type Timing = LocalTiming;
  type Text = CachedMetrics;

  fn shortcuts(&mut self, application: &str) -> Result<panel::Keys, Never> {
    let Ok(mut registry) = Registry::open(application).run(&mut self.preferences);
    let Ok(keys) = panel::configured().run(&mut registry);
    let Ok(()) = registry.publish().run(&mut self.preferences);

    Ok(keys)
  }

  fn places(&mut self) -> &mut Self::Places {
    &mut self.preferences.0
  }

  fn files(&mut self) -> &mut Self::Files {
    &mut self.preferences.1
  }

  fn sockets(&mut self) -> &mut Self::Sockets {
    &mut self.sockets
  }

  fn palette(&mut self) -> &mut Self::Palette {
    &mut self.palette
  }

  fn surfaces(&mut self) -> &mut Self::Surfaces {
    &mut self.surfaces
  }

  fn compositor(&mut self) -> &mut Self::Compositor {
    &mut self.compositor
  }

  fn relay(&mut self) -> &mut Self::Relay {
    &mut self.relay
  }

  fn timing(&mut self) -> &mut Self::Timing {
    &mut self.timing
  }

  fn text(&self) -> &Self::Text {
    &self.text
  }
}
