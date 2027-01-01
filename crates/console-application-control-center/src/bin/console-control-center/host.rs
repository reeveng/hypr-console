use std::io;
use std::os::unix::net::UnixDatagram;

use console_compositor::{LocalCompositor, socket::Connection};
use console_device_internal_programs::{InternalPrograms, LocalInternalPrograms};
use console_core_never::Never;
use console_panel_user_interface::ui::surface::{LocalSurfaces, SurfaceProvider};
use console_device_visibility::focus::{Layer, LocalFocus};
use console_operating_system::Effect;
use console_operating_system_palette::LocalPalette;
use console_device_palette::Sources;
use console_program_lifetime::threads::{LocalThreads, ThreadService};

use super::capture;

pub(super) trait Services {
  type Capture: capture::Services + Send + 'static;

  fn palette(&mut self) -> &mut impl Sources;

  fn surfaces(&mut self) -> &mut impl SurfaceProvider;

  fn compositor(&mut self) -> &mut impl Connection;

  fn programs(&mut self) -> &mut impl InternalPrograms;

  fn threads(&mut self) -> &mut impl ThreadService;

  fn listen_for_selection(&mut self) -> io::Result<UnixDatagram>;

  fn request_selection(&mut self) -> io::Result<()>;

  fn capture_worker(&mut self) -> Result<Self::Capture, Never>;

  fn capture_notices(&mut self) -> &mut Self::Capture;
}

pub(super) struct LocalHost {
  palette: LocalPalette,
  surfaces: LocalSurfaces,
  compositor: LocalCompositor,
  programs: LocalInternalPrograms,
  threads: LocalThreads,
  focus: LocalFocus,
  notices: capture::Local,
}

impl Default for LocalHost {
  fn default() -> Self {
    Self {
      palette: LocalPalette,
      surfaces: LocalSurfaces,
      compositor: LocalCompositor::default(),
      programs: LocalInternalPrograms,
      threads: LocalThreads::default(),
      focus: LocalFocus::default(),
      notices: capture::Local::default(),
    }
  }
}

impl Services for LocalHost {
  type Capture = capture::Local;

  fn palette(&mut self) -> &mut impl Sources {
    &mut self.palette
  }

  fn surfaces(&mut self) -> &mut impl SurfaceProvider {
    &mut self.surfaces
  }

  fn compositor(&mut self) -> &mut impl Connection {
    &mut self.compositor
  }

  fn programs(&mut self) -> &mut impl InternalPrograms {
    &mut self.programs
  }

  fn threads(&mut self) -> &mut impl ThreadService {
    &mut self.threads
  }

  fn listen_for_selection(&mut self) -> io::Result<UnixDatagram> {
    Layer::ScreenSelection.listen().run(&mut self.focus)
  }

  fn request_selection(&mut self) -> io::Result<()> {
    Layer::ScreenSelection.take().run(&mut self.focus)
  }

  fn capture_worker(&mut self) -> Result<Self::Capture, Never> {
    Ok(capture::Local::default())
  }

  fn capture_notices(&mut self) -> &mut Self::Capture {
    &mut self.notices
  }
}
