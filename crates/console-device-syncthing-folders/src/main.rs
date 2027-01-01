//! Offers the shared Documents and Pictures to the devices paired with Syncthing.

use console_core_arithmetic::WithinLimitsAdd;
use console_core_iteration::reject::*;
use console_device_locations::LocalPlaces;
use console_core_time::Duration;
use std::collections::HashSet;
use std::io::{self, Error};
use std::path::Path;
use std::process::{Command, ExitStatus, Output, Stdio};

use console_operating_system_atomic_writes::{LocalFiles, filesystem};
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::Program;
use console_core_never::Never;
use console_program_lifetime::{Effect, capture_output, wait_for_exit};
use console_operating_system_waiting::clock::{Clock, LiveClock};
use console_operating_system_waiting::{Schedule, until_some_handed_result};

type Failure = Box<dyn std::error::Error>;

#[derive(Clone, Copy, Debug)]
enum SharedFolder {
  Documents,
  Pictures,
}

enum Configuration {
  Applied,
  Incomplete,
}

trait SyncthingServices {
  type Clock: Clock;

  fn create_folders(&mut self, at: &Path) -> io::Result<()>;

  fn wait(&mut self, command: &mut Command) -> io::Result<ExitStatus>;

  fn capture(&mut self, command: &mut Command) -> io::Result<Output>;

  fn clock(&mut self) -> Result<Self::Clock, Never>;
}

struct LocalSyncthing;

impl SyncthingServices for LocalSyncthing {
  type Clock = LiveClock;

  fn create_folders(&mut self, at: &Path) -> io::Result<()> {
    LocalFiles::run(filesystem::create_folders(at))
  }

  fn wait(&mut self, command: &mut Command) -> io::Result<ExitStatus> {
    wait_for_exit().run(command)
  }

  fn capture(&mut self, command: &mut Command) -> io::Result<Output> {
    capture_output().run(command)
  }

  fn clock(&mut self) -> Result<Self::Clock, Never> {
    LiveClock::started()
  }
}

fn cli(arguments: &[&str]) -> Result<Command, Never> {
  let Ok(mut command) = Program::Syncthing.command();
  command.args(["cli", "config"]).args(arguments);

  Ok(command)
}

fn apply(command: &mut Command, services: &mut impl SyncthingServices) -> io::Result<()> {
  let status = services.wait(command)?;

  match status.code() {
    Some(0) => Ok(()),
    Some(_) | None => Err(Error::other(format!("Syncthing exited with {status}"))),
  }
}

fn list(
  arguments: &[&str],
  services: &mut impl SyncthingServices,
) -> Result<Vec<String>, Failure> {
  let Ok(mut command) = cli(arguments);
  let output = services.capture(command.stderr(Stdio::inherit()))?;

  match output.status.code() {
    Some(0) => {}
    Some(_) | None => {
      return Err(Failure::from(format!(
        "Syncthing could not list {} ({})",
        arguments.join(" "),
        output.status
      )));
    }
  }

  let printed = String::from_utf8(output.stdout)?;
  Ok(printed.lines().map(str::to_owned).collect())
}

fn wait_for_syncthing(services: &mut impl SyncthingServices) -> Result<(), Failure> {
  let Ok(mut clock) = services.clock();
  let Ok(schedule) = Schedule::asking_every(Duration::from_secs(60), Duration::from_secs(1));
  let Ok(mut probe) = Program::Syncthing.command();
  probe
    .args(["cli", "show", "system"])
    .stdout(Stdio::null())
    .stderr(Stdio::null());
  let ready = console_operating_system_waiting::Effect::run(
    until_some_handed_result(schedule, &mut (probe, services), |(command, services_2)| {
      let status = services_2.wait(command)?;

      Ok::<_, io::Error>(status.success().then_some(()))
    }),
    &mut clock,
  )?;

  ready.ok_or_else(|| Failure::from("Syncthing did not become ready"))
}

enum Sharing {
  Configured,
  Needed,
}

impl From<bool> for Sharing {
  fn from(configured: bool) -> Self {
    match configured {
      true => Self::Configured,
      false => Self::Needed,
    }
  }
}

fn offer_folder(
  shared: &Path,
  choice: SharedFolder,
  devices: &[String],
  services: &mut impl SyncthingServices,
) -> Result<(), Failure> {
  let (id, label, folder) = match choice {
    SharedFolder::Documents => ("shared-documents", "Documents", shared.join("Documents")),
    SharedFolder::Pictures => ("shared-pictures", "Pictures", shared.join("Pictures")),
  };
  services.create_folders(&folder)?;
  let folders = list(&["folders", "list"], services)?;

  match Sharing::from(folders.iter().any(|existing| existing.as_str() == id)) {
    Sharing::Configured => {}
    Sharing::Needed => {
      let Ok(mut add) = cli(&["folders", "add", "--id", id, "--label", label, "--path"]);
      apply(add.arg(&folder), services)?;
    }
  }

  let paired = list(&["folders", id, "devices", "list"], services)?;
  let paired_devices: HashSet<_> = paired.into_iter().collect();
  let mut failures = 0u32;

  for device in devices {
    match Sharing::from(paired_devices.contains(device)) {
      Sharing::Configured => {}
      Sharing::Needed => {
        let Ok(mut share) = cli(&["folders", id, "devices", "add", "--device-id", device]);

        match apply(&mut share, services) {
          Err(fault) => {
            eprintln!("Could not offer {label} to {device}: {fault}");
            failures = failures.within_limits_add(1);
          }
          Ok(()) => {}
        }
      }
    }
  }

  offer_folder_with_failures(label, failures)
}

fn offer_folder_with_failures(label: &str, failures: u32) -> Result<(), Failure> {
  match failures {
    0 => Ok(()),
    _ => Err(Failure::from(format!(
      "{failures} device(s) could not be offered {label}"
    ))),
  }
}

#[must_use = "this effect does nothing until it is run"]
fn configure<Dependency: SyncthingServices>(
  shared: &Path,
) -> impl Effect<(), Failure, Dependency> {
  move |services: &mut Dependency| run(shared, services)
}

fn run(shared: &Path, services: &mut impl SyncthingServices) -> Result<(), Failure> {
  wait_for_syncthing(services)?;
  let devices = list(&["devices", "list"], services)?;
  let mut configured = Configuration::Applied;

  let Ok(mut default_path) = cli(&["defaults", "folder", "path", "set"]);

  match apply(default_path.arg(shared), services) {
    Err(fault) => {
      eprintln!("Could not set the default folder path: {fault}");
      configured = Configuration::Incomplete;
    }
    Ok(()) => {}
  }

  for device in &devices {
    let Ok(mut accept) = cli(&["devices", device, "auto-accept-folders", "set", "true"]);

    match apply(&mut accept, services) {
      Err(fault) => {
        eprintln!("Could not accept folders from {device}: {fault}");
        configured = Configuration::Incomplete;
      }
      Ok(()) => {}
    }
  }

  for folder in [SharedFolder::Documents, SharedFolder::Pictures] {
    match offer_folder(shared, folder, &devices, services) {
      Err(fault) => {
        eprintln!("Could not configure {folder:?}: {fault}");
        configured = Configuration::Incomplete;
      }
      Ok(()) => {}
    }
  }

  run_configured(configured)
}

fn run_configured(configured: Configuration) -> Result<(), Failure> {
  match configured {
    Configuration::Applied => Ok(()),
    Configuration::Incomplete => Err(Failure::from(
      "some shared-folder settings could not be applied",
    )),
  }
}

fn main() -> Result<(), Failure> {
  let Ok(configured) = LocalPlaces::run(console_device_locations::home());
  let home = configured
    .reject(|path| path.as_os_str().is_empty())
    .ok_or("HOME is required for the shared folders")?;
  configure(&home.join("Shared"))
    .provide(LocalSyncthing)
    .run(&mut ())
}
