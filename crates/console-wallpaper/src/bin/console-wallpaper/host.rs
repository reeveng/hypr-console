//! Host providers for scheduling wallpapers and launching enrolled scenes.

use console_operating_system_waiting::clock::Instant;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use console_compositor::LocalCompositor;
use console_compositor::socket::Connection;
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::{
  Effect, LocalPrograms, Program, Programs, command_for, replace_process,
};
use console_core_never::Never;
use console_core_time::Duration;
use console_device_geolocation::Coordinates;
use console_device_geolocation::timezone::{CachedLocation, LocalTimezone};
use console_operating_system::program_runtime::commands::{CaptureBudget, capture_command};
use console_operating_system::wall_clock::SystemWallClock;
use console_operating_system_wall_clock::WallClock;
use console_wallpaper_client::{LocalWallpaper, WallpaperServices};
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

#[doc = "Signal only the live scene's processes. Freezing the systemd unit itself blocks stop and restart jobs during a compositor switch."]
fn scene_arguments(action: SceneAction) -> Result<&'static [&'static str], Never> {
  Ok(match action {
    SceneAction::Start => &["start"],
    SceneAction::Restart => &["restart"],
    SceneAction::Stop => &["stop"],
    SceneAction::Pause => &["kill", "--kill-whom=all", "--signal=SIGSTOP"],
    SceneAction::Resume => &["kill", "--kill-whom=all", "--signal=SIGCONT"],
  })
}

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
    let Ok(arguments) = scene_arguments(action);
    let Ok(mut systemctl) = Program::Systemctl.command();

    systemctl
      .arg("--user")
      .args(arguments)
      .arg("console-wallpaper-live.service")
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
    let Ok(runtime) = console_device_locations::application_runtime().run(self.storage.places());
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

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn pausing_keeps_stop_and_restart_available_to_the_session() {
    for (action, signal) in [
      (SceneAction::Pause, "--signal=SIGSTOP"),
      (SceneAction::Resume, "--signal=SIGCONT"),
    ] {
      let Ok(arguments) = scene_arguments(action);
      assert_eq!(arguments, ["kill", "--kill-whom=all", signal]);
    }

    assert_eq!(scene_arguments(SceneAction::Stop), Ok(["stop"].as_slice()));
    assert_eq!(
      scene_arguments(SceneAction::Restart),
      Ok(["restart"].as_slice())
    );
  }
}
