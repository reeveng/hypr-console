//! The files connecting Habits to the application launcher, systemd and browser extensions.

use std::env;
use std::fs::{self, Permissions};
use std::num::NonZeroU32;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use console_concurrency::Cores;
use console_core_atomic_writes::whole_with_folders_and_permissions;
use console_operating_system_linux::systemd;

use super::quoted;
use crate::{APP_ID, Paths, Result, browser, private_directory, xdg};

const UNIT: &str = "habits.service";

fn write(paths: &Paths) -> Result<()> {
  let exe = env::current_exe()?;
  let packaged = Path::new("usr/local/bin").join(env!("CARGO_BIN_NAME"));
  let local;
  let installed = match exe.ends_with(packaged).then_some(()) {
    Some(()) => &exe,
    None => {
      local = paths.home.join(".local/bin").join(env!("CARGO_BIN_NAME"));
      let read = fs::read(&exe)?;
      whole_with_folders_and_permissions(&local, &read, Permissions::from_mode(0o755))?;

      &local
    }
  };
  let command = quoted(installed)?;
  let Ok(data) = xdg(console_core_places::Base::Share, &paths.home);
  let desktop = format!(
    "[Desktop Entry]\nType=Application\nName=Console Habits\nComment=See foreground app and website usage\nExec={command} open\nIcon=utilities-system-monitor\nTerminal=false\nStartupWMClass={APP_ID}\nCategories=System;Monitor;\n"
  );
  let unit = format!(
    "[Unit]\nDescription=Habits foreground activity recorder\nPartOf=graphical-session.target\nConditionEnvironment=HYPRLAND_INSTANCE_SIGNATURE\n\n[Service]\nExecStart={command} record\nRestart=on-failure\nRestartSec=5s\nUMask=0077\n\n[Install]\nWantedBy=graphical-session.target\n"
  );
  let files = [
    (data.join("applications/console-habits.desktop"), desktop),
    (data.join("systemd/user").join(UNIT), unit),
  ];
  let Ok(cores) = Cores::limited(NonZeroU32::MIN.saturating_add(1));
  let written = console_concurrency::for_each(cores, &files, |(at, contents)| {
    whole_with_folders_and_permissions(at, contents.as_bytes(), Permissions::from_mode(0o644))
  })?;

  for outcome in written {
    outcome?;
  }

  browser::update_installed_launcher(paths, installed, &exe)
}

pub fn install(paths: &Paths) -> Result<()> {
  private_directory(&paths.runtime)?;
  systemd::install_user_service(UNIT, &paths.runtime.join("install.lock"), || write(paths))?;
  println!("Habits is recording. Open Console Habits from the launcher.");

  Ok(())
}
