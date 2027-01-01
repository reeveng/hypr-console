//! The files connecting Habits to the application launcher, systemd and browser extensions.

use console_core_arithmetic::WithinLimitsAdd;
use std::fs::Permissions;
use std::num::NonZeroU32;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use console_operating_system::{Effect, systemd};
use console_operating_system_atomic_writes::LocalFiles;
use console_operating_system_atomic_writes::filesystem;
use console_operating_system_atomic_writes::whole_with_folders_and_permissions;
use console_operating_system_workers::Cores;

use super::{LocalLauncher, executable, quoted};
use crate::{APP_ID, Paths, Result, browser, xdg};

const UNIT: &str = "habits.service";

fn write(paths: &Paths) -> Result<()> {
  let exe = executable().run(&mut LocalLauncher)?;
  let packaged = Path::new("usr/local/bin").join(env!("CARGO_BIN_NAME"));
  let local;
  let installed = match SuffixMatch::from(exe.ends_with(packaged)) {
    SuffixMatch::Found => &exe,
    SuffixMatch::NotFound => {
      local = paths.home.join(".local/bin").join(env!("CARGO_BIN_NAME"));
      let read = LocalFiles::run(console_operating_system_atomic_writes::filesystem::read(
        &exe,
      ))?;
      LocalFiles::run(whole_with_folders_and_permissions(
        &local,
        &read,
        Permissions::from_mode(0o755),
      ))?;

      &local
    }
  };
  write_installed(paths, &exe, installed)
}

fn write_installed(
  paths: &Paths,
  exe: &std::path::PathBuf,
  installed: &std::path::PathBuf,
) -> Result<()> {
  let command = quoted(installed)?;
  let Ok(data) = xdg(console_device_locations::Base::Share, &paths.home);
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
  let Ok(cores) = Cores::limited(NonZeroU32::MIN.within_limits_add(1));
  let written = cores.run(console_operating_system_workers::for_each(
    &files,
    |(at, contents)| {
      LocalFiles::run(whole_with_folders_and_permissions(
        at,
        contents.as_bytes(),
        Permissions::from_mode(0o644),
      ))
    },
  ))?;

  for outcome in written {
    outcome?;
  }

  browser::update_installed_launcher(paths, installed, exe)
}

pub fn install(paths: &Paths) -> Result<()> {
  LocalFiles::run(filesystem::create_private_folders(&paths.runtime))?;
  let lock = paths.runtime.join("install.lock");
  systemd::install_user_service(UNIT, &lock, || write(paths)).run(&mut systemd::UserSystemd)?;
  println!("Habits is recording. Open Console Habits from the launcher.");

  Ok(())
}

enum SuffixMatch {
  Found,
  NotFound,
}

impl ::core::convert::From<bool> for SuffixMatch {
  fn from(suffix_matches: bool) -> Self {
    match suffix_matches {
      true => Self::Found,
      false => Self::NotFound,
    }
  }
}
