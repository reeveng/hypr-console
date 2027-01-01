use std::collections::BTreeMap;
use std::os::fd::BorrowedFd;
use console_operating_system_waiting::clock::Instant;

use console_operating_system_workers::HostWorkers;
use console_operating_system_atomic_writes::{LocalFiles, Reader, Writer, filesystem::FileSystem};
use console_core_color::palette::WearingError;
use console_core_interprocess_communication::shared_memory::SealedMemoryProvider;
use console_core_never::Never;
use console_device_locations::{LocalPlaces, Locations};
use console_core_time::{Effect, MonotonicClock};
use console_device_default_applications::keyboard::{LocalDefaults, Store};
use console_draw_painting::text::LocalFontEnvironment;
use console_input_focus::{CONTROLLER, Claim, ClaimError, DeviceKind, Received, Spans};
use console_input_keyboard_service::configuration::Configuration;
use console_operating_system::shared_memory::LocalMemory;
use console_operating_system::unix_datagram::{Datagrams, LocalDatagrams};
use console_operating_system::wayland::{Connections, LocalWayland};
use console_operating_system_palette::LocalPalette;
use console_program_response_times::{LocalTiming, TimingSources, writing::Journal};
use console_operating_system_waiting::clock::SystemMonotonicClock;

use super::{KeyboardState, preparing::Opening};

pub(super) trait Services {
  type Places: Locations;
  type Files: FileSystem + Reader + Writer;
  type Defaults: Store;
  type Timing: TimingSources + Journal;
  type Sockets: Datagrams;
  type Wayland: Connections;
  type Pad: Controller;
  type Clock: MonotonicClock<Instant = Instant>;
  type Memory: SealedMemoryProvider;

  fn places(&mut self) -> &mut Self::Places;

  fn files(&mut self) -> &mut Self::Files;

  fn layout_storage(&mut self) -> (&mut Self::Files, &mut Self::Defaults);

  fn timing(&mut self) -> &mut Self::Timing;

  fn sockets(&mut self) -> &mut Self::Sockets;

  fn wayland(&mut self) -> &mut Self::Wayland;

  fn palette(&mut self) -> Result<BTreeMap<String, String>, WearingError>;

  fn display(&mut self) -> Result<Option<console_device_screen::Screen>, Never>;

  fn claim(&mut self) -> Result<Self::Pad, ClaimError>;

  fn typing(&mut self) -> Result<(Self::Clock, Self::Memory), Never>;

  fn prepare(
    &mut self,
    configuration: &Configuration,
    frame: KeyboardState,
  ) -> Result<Opening, Never>;
}

pub(super) trait Controller {
  fn devices(&self) -> Result<Vec<(DeviceKind, &str)>, Never>;

  fn descriptors(&self) -> Result<Vec<BorrowedFd<'_>>, Never>;

  fn spans(&self, which: DeviceKind) -> Result<Spans, ClaimError>;

  fn receive(&mut self) -> Result<Received, Never>;
}

impl Controller for Claim {
  fn devices(&self) -> Result<Vec<(DeviceKind, &str)>, Never> {
    Claim::devices(self)
  }

  fn descriptors(&self) -> Result<Vec<BorrowedFd<'_>>, Never> {
    Claim::descriptors(self)
  }

  fn spans(&self, which: DeviceKind) -> Result<Spans, ClaimError> {
    Claim::spans(self, which)
  }

  fn receive(&mut self) -> Result<Received, Never> {
    Claim::receive(self)
  }
}

pub(super) struct LocalHost {
  places: LocalPlaces,
  files: LocalFiles,
  defaults: LocalDefaults,
  timing: LocalTiming,
  sockets: LocalDatagrams,
  wayland: LocalWayland,
  workers: HostWorkers,
}

impl Default for LocalHost {
  fn default() -> Self {
    Self {
      places: LocalPlaces,
      files: LocalFiles,
      defaults: LocalDefaults,
      timing: LocalTiming,
      sockets: LocalDatagrams,
      wayland: LocalWayland,
      workers: HostWorkers::default(),
    }
  }
}

impl Services for LocalHost {
  type Places = LocalPlaces;
  type Files = LocalFiles;
  type Defaults = LocalDefaults;
  type Timing = LocalTiming;
  type Sockets = LocalDatagrams;
  type Wayland = LocalWayland;
  type Pad = Claim;
  type Clock = SystemMonotonicClock;
  type Memory = LocalMemory;

  fn places(&mut self) -> &mut Self::Places {
    &mut self.places
  }

  fn files(&mut self) -> &mut Self::Files {
    &mut self.files
  }

  fn layout_storage(&mut self) -> (&mut Self::Files, &mut Self::Defaults) {
    (&mut self.files, &mut self.defaults)
  }

  fn timing(&mut self) -> &mut Self::Timing {
    &mut self.timing
  }

  fn sockets(&mut self) -> &mut Self::Sockets {
    &mut self.sockets
  }

  fn wayland(&mut self) -> &mut Self::Wayland {
    &mut self.wayland
  }

  fn palette(&mut self) -> Result<BTreeMap<String, String>, WearingError> {
    let Ok(settings) = LocalPalette::run(console_device_palette::current_settings());

    match LocalPalette::run(console_device_palette::spent_with(&settings)) {
      Ok(colors) => Ok(colors),
      Err(fault) => {
        console_core_logging::warn!(
          "keyboard: using bundled colors with the current theme: {fault}"
        );
        console_device_palette::bundled_with(&settings)
      }
    }
  }

  fn display(&mut self) -> Result<Option<console_device_screen::Screen>, Never> {
    Ok(
      match console_device_screen::LocalCompositor::run(console_device_screen::here()) {
        Ok(screen) => screen,
        Err(fault) => {
          eprintln!("console-keyboard: which way up the screen stands: {fault}");

          None
        }
      },
    )
  }

  fn claim(&mut self) -> Result<Self::Pad, ClaimError> {
    Claim::of(&CONTROLLER)
  }

  fn typing(&mut self) -> Result<(Self::Clock, Self::Memory), Never> {
    Ok((SystemMonotonicClock, LocalMemory))
  }

  fn prepare(
    &mut self,
    configuration: &Configuration,
    frame: KeyboardState,
  ) -> Result<Opening, Never> {
    Opening::start(configuration, frame, |work| {
      LocalFontEnvironment::run(work.paint())
    })
    .run(&mut self.workers)
  }
}
