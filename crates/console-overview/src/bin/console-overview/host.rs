use console_compositor::{LocalCompositor, socket::Connection};
use console_core_atomic_writes::{LocalFiles, filesystem::FileSystem};
use console_core_fonts::TextStyle;
use console_core_geometry::Size;
use console_core_never::Never;
use console_core_places::{LocalPlaces, Locations};
use console_draw_painting::Run;
use console_draw_surface::{Connections, LocalWayland};
use console_events::ipc::{ConnectionService, LocalEvents};
use console_operating_system_linux::unix_datagram::{Datagrams, LocalDatagrams};
use console_operating_system_palette::LocalPalette;
use console_overview::Measure;
use console_palette::Sources;
use console_response_times::{LocalTiming, TimingSources, writing::Journal};

pub(super) trait Services {
  type Places: Locations;
  type Files: FileSystem;
  type Sockets: Datagrams;
  type Palette: Sources;
  type Wayland: Connections;
  type Compositor: Connection;
  type Relay: ConnectionService;
  type Timing: TimingSources + Journal;
  type Text: Measure;

  fn places(&mut self) -> &mut Self::Places;

  fn files(&mut self) -> &mut Self::Files;

  fn sockets(&mut self) -> &mut Self::Sockets;

  fn palette(&mut self) -> &mut Self::Palette;

  fn wayland(&mut self) -> &mut Self::Wayland;

  fn compositor(&mut self) -> &mut Self::Compositor;

  fn relay(&mut self) -> &mut Self::Relay;

  fn timing(&mut self) -> &mut Self::Timing;

  fn text(&self) -> &Self::Text;
}

pub(super) struct LocalHost {
  places: LocalPlaces,
  files: LocalFiles,
  sockets: LocalDatagrams,
  palette: LocalPalette,
  wayland: LocalWayland,
  compositor: LocalCompositor,
  relay: LocalEvents,
  timing: LocalTiming,
  text: TextMetrics,
}

impl Default for LocalHost {
  fn default() -> Self {
    Self {
      places: LocalPlaces,
      files: LocalFiles,
      sockets: LocalDatagrams,
      palette: LocalPalette,
      wayland: LocalWayland,
      compositor: LocalCompositor::default(),
      relay: LocalEvents::default(),
      timing: LocalTiming,
      text: TextMetrics,
    }
  }
}

impl Services for LocalHost {
  type Places = LocalPlaces;
  type Files = LocalFiles;
  type Sockets = LocalDatagrams;
  type Palette = LocalPalette;
  type Wayland = LocalWayland;
  type Compositor = LocalCompositor;
  type Relay = LocalEvents;
  type Timing = LocalTiming;
  type Text = TextMetrics;

  fn places(&mut self) -> &mut Self::Places {
    &mut self.places
  }

  fn files(&mut self) -> &mut Self::Files {
    &mut self.files
  }

  fn sockets(&mut self) -> &mut Self::Sockets {
    &mut self.sockets
  }

  fn palette(&mut self) -> &mut Self::Palette {
    &mut self.palette
  }

  fn wayland(&mut self) -> &mut Self::Wayland {
    &mut self.wayland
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

pub(super) struct TextMetrics;

impl Measure for TextMetrics {
  fn measure(&self, said: &str, style: TextStyle, width: u32) -> Result<Size<u32>, Never> {
    let Ok(font) = style.font();
    let Ok(weight) = style.weight();

    console_draw_painting::measure_text(
      Run {
        said,
        weight,
        width,
      },
      &font,
    )
  }
}
