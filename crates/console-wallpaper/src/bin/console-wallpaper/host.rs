//! Host providers for scheduling wallpapers and launching enrolled scenes.

use console_waiting::clock::Instant;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use console_compositor::LocalCompositor;
use console_compositor::socket::Connection;
use console_core_external_programs::{
  Effect, LocalPrograms, Program, Programs, command_for, replace_process,
};
use console_core_never::Never;
use console_core_time::Duration;
use console_location::Coordinates;
use console_location::timezone::{CachedLocation, LocalTimezone};
use console_operating_system::program_runtime::commands::{CaptureBudget, capture_command};
use console_operating_system::wall_clock::SystemWallClock;
use console_operating_system_wall_clock::WallClock;
use console_paper_client::{LocalWallpaper, WallpaperServices};
use console_repository::WorkingDirectory;
use console_wallpaper::keeping::SceneAction;
use console_wallpaper::place::{LocalWallpaperFiles, WallpaperFiles};
use console_wallpaper::scene::Feed;

pub(super) trait Host {
  type Storage: WallpaperFiles<Files: WorkingDirectory>;
  type Compositor: Connection;
  type Renderer: WallpaperServices;
  type Calendar: WallClock;

  fn storage(&mut self) -> &mut Self::Storage;

  fn compositor(&mut self) -> &mut Self::Compositor;

  fn renderer(&mut self) -> &mut Self::Renderer;

  fn calendar(&self) -> &Self::Calendar;

  fn coordinates(
    &mut self,
    location: &mut CachedLocation,
    now: Instant,
  ) -> Result<Coordinates, Never>;

  fn absolute(&mut self, at: &Path) -> io::Result<PathBuf>;

  fn change_scene(&mut self, action: SceneAction) -> io::Result<()>;

  fn replace_with_scene(&mut self, path: &Path) -> Result<Never, io::Error>;
}

pub(super) struct LocalHost {
  storage: LocalWallpaperFiles,
  compositor: LocalCompositor,
  renderer: LocalWallpaper,
  clock: SystemWallClock,
  programs: LocalPrograms,
}

impl Default for LocalHost {
  fn default() -> Self {
    let Ok(renderer) = LocalWallpaper::new();

    Self {
      storage: LocalWallpaperFiles::default(),
      compositor: LocalCompositor::default(),
      renderer,
      clock: SystemWallClock,
      programs: LocalPrograms,
    }
  }
}

const SCENE_SERVICE_BUDGET: CaptureBudget = CaptureBudget {
  time: Duration::from_secs(30),
  stdout_bytes: 64 * 1024,
  stderr_bytes: 64 * 1024,
};

impl Host for LocalHost {
  type Storage = LocalWallpaperFiles;
  type Compositor = LocalCompositor;
  type Renderer = LocalWallpaper;
  type Calendar = SystemWallClock;

  fn storage(&mut self) -> &mut Self::Storage {
    &mut self.storage
  }

  fn compositor(&mut self) -> &mut Self::Compositor {
    &mut self.compositor
  }

  fn renderer(&mut self) -> &mut Self::Renderer {
    &mut self.renderer
  }

  fn calendar(&self) -> &Self::Calendar {
    &self.clock
  }

  fn coordinates(
    &mut self,
    location: &mut CachedLocation,
    now: Instant,
  ) -> Result<Coordinates, Never> {
    LocalTimezone::run(location.here(now))
  }

  fn absolute(&mut self, at: &Path) -> io::Result<PathBuf> {
    self.programs.absolute(at)
  }

  fn change_scene(&mut self, action: SceneAction) -> io::Result<()> {
    let Ok(action_word) = action.argument();
    let Ok(mut systemctl) = Program::Systemctl.command();
    systemctl
      .args(["--user", action_word, "console-wallpaper-live.service"])
      .stdin(Stdio::null());
    let output = capture_command(SCENE_SERVICE_BUDGET).run(&mut systemctl)?;

    match output.status.code() {
      Some(0) => Ok(()),
      Some(_) | None => {
        let Ok(error) = console_wallpaper::diagnostic(&output.stderr);
        Err(io::Error::other(error))
      }
    }
  }

  fn replace_with_scene(&mut self, path: &Path) -> Result<Never, io::Error> {
    let Ok(mut command) = command_for(path);
    command.env("CONSOLE_LIVE_WALLPAPER", "1");
    command.env("CONSOLE_WALLPAPER_PROTOCOL", "1");
    let Ok(runtime) = console_core_places::application_runtime().run(self.storage.places());
    for feed in Feed::ALL {
      let Ok(variable) = feed.variable();
      match &runtime {
        Some(directory) => {
          let Ok(path) = feed.path(directory);
          command.env(variable, path);
        }
        None => {
          command.env_remove(variable);
        }
      }
    }

    replace_process().run(&mut command)
  }
}
