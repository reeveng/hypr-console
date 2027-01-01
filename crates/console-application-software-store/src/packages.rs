//! The Software Store catalogue, profile location, and application launch policy.

use console_core_schema::{Equivalence, Identity, Schema};
use std::convert::Infallible;
use std::ffi::OsStr;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use console_device_applications::service::{self, Availability, Launcher};
use console_operating_system_workers::{HostWorkers, Workers};
use console_operating_system_atomic_writes::filesystem::{self, FileSystem};
use console_device_external_programs::ExternalCommand as _;
pub use console_device_external_programs::LocalPrograms;
use console_device_external_programs::{
  Effect, Installed, Program, Programs, installed, path_entries,
};
pub use console_device_locations::LocalPlaces;
use console_device_locations::{Base, Locations};
use console_operating_system::gio::Gio;
use console_operating_system::program_runtime::commands::check_output;
use console_package_manager::catalogue::{
  DesktopVisibility, PackageServices, Problem, desktop_fields, listed,
};
use console_package_manager::flatpak::Reference;
use console_package_manager::user::{Activation, Profile, ProfileEntry};

use crate::catalogue::{self, Package, Source};

pub mod sources;

pub trait ApplicationLauncher: Programs {
  fn desktop_launcher(
    &mut self,
  ) -> impl Launcher<Application = Path, Options = OsStr, Error = io::Error>;

  fn start_flatpak(&mut self, command: Command, title: String) -> io::Result<()>;
}

impl ApplicationLauncher for LocalPrograms {
  fn desktop_launcher(
    &mut self,
  ) -> impl Launcher<Application = Path, Options = OsStr, Error = io::Error> {
    Gio(LocalPrograms)
  }

  fn start_flatpak(&mut self, mut command: Command, title: String) -> io::Result<()> {
    let worker =
      HostWorkers::default().start("open Flatpak from the store".to_owned(), move || {
        let response = console_program_lifetime::Effect::run(
          console_program_lifetime::capture_output(),
          &mut command,
        );

        match response.and_then(check_output) {
          Ok(()) => {}
          Err(fault) => {
            let summary = format!("{title} could not be opened.");
            let Ok(()) = crate::notify(
              &mut crate::StoreNotifications::default(),
              &summary,
              Some(&fault.to_string()),
            );
          }
        }
      })?;
    drop(worker);

    Ok(())
  }
}

#[derive(Clone, Debug)]
pub struct Local {
  pub package: Package,
  entry: Option<ProfileEntry>,
  launcher: Option<PathBuf>,
  executable: Option<PathBuf>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Removal {
  Optional,
  Required,
}

enum LaunchRoute<'a> {
  Flatpak(&'a Reference),
  Desktop(&'a Path),
  Terminal(&'a Path),
}

impl Local {
  pub fn footprint(&self) -> Result<crate::footprint::Query, Infallible> {
    Ok(match &self.entry {
      Some(entry) => crate::footprint::Query::NixOutputs(entry.outputs.clone()),
      None => crate::footprint::Query::Installed(self.package.source.clone()),
    })
  }

  pub fn packaged(package: Package, launcher: Option<PathBuf>) -> Result<Self, Infallible> {
    Ok(Self {
      package,
      entry: None,
      launcher,
      executable: None,
    })
  }

  pub fn removable(&self) -> Result<Removal, Infallible> {
    Ok(match &self.package.source {
      Source::Pacman(name) => match name.as_str() {
        "nix" | "pacman" => Removal::Required,
        _ => Removal::Optional,
      },
      Source::Nix(_) | Source::Aur(_) | Source::Flatpak(_) | Source::Mise { .. } => {
        Removal::Optional
      }
    })
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn remove<Dependency: PackageServices>(
    &self,
    profile: &Profile,
  ) -> impl Effect<(), io::Error, Dependency> {
    self.package.source.remove(profile, self.entry.as_ref())
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn launch_label<Dependency: ApplicationLauncher>(
    &self,
  ) -> impl Effect<Option<&'static str>, Infallible, Dependency> {
    move |programs: &mut Dependency| {
      let Ok(route) = self.launch_route(programs);

      Ok(match route {
        Some(LaunchRoute::Desktop(_) | LaunchRoute::Flatpak(_)) => Some("Open"),
        Some(LaunchRoute::Terminal(_)) => Some("Run in terminal"),
        None => None,
      })
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn launch<Dependency: ApplicationLauncher>(
    &self,
  ) -> impl Effect<(), io::Error, Dependency> {
    move |programs: &mut Dependency| self.launch_with(programs)
  }

  fn launch_route(
    &self,
    programs: &mut impl ApplicationLauncher,
  ) -> Result<Option<LaunchRoute<'_>>, Infallible> {
    match &self.package.source {
      Source::Flatpak(reference) => return Ok(Some(LaunchRoute::Flatpak(reference))),
      Source::Nix(_) | Source::Pacman(_) | Source::Aur(_) | Source::Mise { .. } => {}
    }

    let Ok(desktop) = self.desktop_route(programs);

    match desktop {
      Some(route) => Ok(Some(route)),
      None => self.terminal_route(programs),
    }
  }

  fn desktop_route(
    &self,
    programs: &mut impl ApplicationLauncher,
  ) -> Result<Option<LaunchRoute<'_>>, Infallible> {
    match self.launcher.as_deref() {
      Some(launcher) => {
        let Ok(availability) = service::available().run(&mut programs.desktop_launcher());

        match availability {
          Availability::Available => return Ok(Some(LaunchRoute::Desktop(launcher))),
          Availability::Unavailable => {}
        }
      }
      None => {}
    }

    Ok(None)
  }

  fn terminal_route(
    &self,
    programs: &mut impl ApplicationLauncher,
  ) -> Result<Option<LaunchRoute<'_>>, Infallible> {
    Ok(match self.executable.as_deref() {
      Some(executable) => {
        let Ok(available) = has(Program::Alacritty).run(programs);

        match available {
          Installed::Yes => Some(LaunchRoute::Terminal(executable)),
          Installed::No => None,
        }
      }
      None => None,
    })
  }

  fn launch_desktop(
    &self,
    launcher: &Path,
    programs: &mut impl ApplicationLauncher,
  ) -> io::Result<()> {
    let mut bins: Vec<_> = self
      .entry
      .iter()
      .flat_map(|entry| &entry.outputs)
      .map(|path| path.join("bin"))
      .collect();

    let Ok(configured) = path_entries().run(programs);

    match configured {
      Some(directories) => bins.extend(directories),
      None => bins.push(PathBuf::new()),
    }

    let path = std::env::join_paths(bins).map_err(io::Error::other)?;
    service::launch(launcher, Some(path.as_os_str())).run(&mut programs.desktop_launcher())
  }

  fn launch_terminal(
    executable: &Path,
    programs: &mut impl ApplicationLauncher,
  ) -> io::Result<()> {
    let Ok(mut command) = Program::Alacritty.command();
    command.args(["--hold", "-e"]).arg(executable);
    let response = programs.capture(&mut command)?;
    check_output(response)
  }

  fn launch_with(&self, programs: &mut impl ApplicationLauncher) -> io::Result<()> {
    let Ok(route) = self.launch_route(programs);

    match route {
      Some(LaunchRoute::Flatpak(reference)) => {
        let command = reference.launch().run(programs)?;

        programs.start_flatpak(command, self.package.title.clone())
      }
      Some(LaunchRoute::Desktop(launcher)) => self.launch_desktop(launcher, programs),
      Some(LaunchRoute::Terminal(executable)) => Self::launch_terminal(executable, programs),
      None => Err(io::Error::other(
        "This package has no app launcher or runnable command.",
      )),
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn profile<Dependency: Locations>() -> impl Effect<Profile, io::Error, Dependency> {
  |places: &mut Dependency| {
    let Ok(state_home) = Base::State.ours().run(places);
    let state =
      state_home.ok_or_else(|| io::Error::other("Your home folder could not be found."))?;
    let Ok(profile) = Profile::at(state.join("software-store/profile"));
    Ok(profile)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn list<Dependency: PackageServices>(
  profile: &Profile,
) -> impl Effect<Vec<Local>, io::Error, Dependency> {
  move |services: &mut Dependency| {
    let entries = profile.list().run(services.nix())?;
    let Ok(rows) = list_entries(entries, services.files());
    Ok(rows)
  }
}

fn list_entries(
  entries: Vec<ProfileEntry>,
  files: &mut impl FileSystem,
) -> Result<Vec<Local>, Infallible> {
  let mut rows = Vec::with_capacity(entries.len());

  for entry in entries {
    let Ok(raw) = console_package_manager::catalogue::name_in_profile(&entry);
    let Ok(package) = catalogue::present(raw);
    let (launcher, executable) = match entry.activation {
      Activation::Enabled => {
        let Ok(launcher) = desktop(&entry.outputs, &entry.attribute, files);
        let Ok(executable) = binary(&entry.outputs, &entry.attribute, files);
        (launcher, executable)
      }
      Activation::Disabled => (None, None),
    };

    rows.push(Local {
      entry: Some(entry),
      package,
      launcher,
      executable,
    });
  }

  rows.sort_by_cached_key(|row| row.package.title.to_lowercase());
  Ok(rows)
}

#[must_use = "this effect does nothing until it is run"]
pub fn has<Dependency: Programs>(
  program: Program,
) -> impl Effect<Installed, Infallible, Dependency> {
  move |programs: &mut Dependency| {
    let Ok(name) = program.name();
    let Ok(available) = installed(name).run(programs);
    Ok(available)
  }
}

#[must_use]
fn visible_launcher(path: PathBuf, entry: &str) -> Result<Option<PathBuf>, Infallible> {
  let Ok(values) = desktop_fields(entry);
  let Ok(visibility) = listed(&values);
  Ok(match visibility {
    DesktopVisibility::ListedApplication => Some(path),
    DesktopVisibility::HiddenOrUnsupported => None,
  })
}

fn desktop(
  outputs: &[PathBuf],
  attribute: &str,
  files: &mut impl FileSystem,
) -> core::result::Result<Option<PathBuf>, core::convert::Infallible> {
  let Ok(candidates) = files_in(outputs, OutputDirectory::DesktopEntries, files);
  let mut fallback = None;
  let preferred = [
    attribute,
    "libreoffice-startcenter",
    "com.obsproject.Studio",
  ];

  for path in candidates {
    match path.extension().and_then(OsStr::to_str) {
      Some("desktop") => {}
      Some(_) | None => continue,
    }

    let entry = match filesystem::read_text(&path).run(files) {
      Ok(entry) => entry,
      Err(_entry_unreadable) => continue,
    };
    let Ok(launcher) = visible_launcher(path, &entry);
    let candidate = match launcher {
      Some(candidate) => candidate,
      None => continue,
    };
    let stem = candidate.file_stem().and_then(OsStr::to_str);
    let selected = stem.and_then(|name| {
      let Ok(found) = Identity::SCHEMA.first_in(&preferred, &name).run(&mut ());
      found
    });

    match selected {
      Some(_) => return Ok(Some(candidate)),
      None => {
        let _first = fallback.get_or_insert(candidate);
      }
    }
  }

  Ok(fallback)
}

#[must_use]
fn binary(
  outputs: &[PathBuf],
  attribute: &str,
  filesystem: &mut impl FileSystem,
) -> core::result::Result<Option<PathBuf>, core::convert::Infallible> {
  let Ok(candidates) = files_in(outputs, OutputDirectory::Executables, filesystem);
  let mut fallback = None;

  for path in candidates {
    let metadata = match filesystem::metadata(&path).run(filesystem) {
      Ok(metadata) => metadata,
      Err(_file_unavailable) => continue,
    };

    match (metadata.is_file(), metadata.permissions().mode() & 0o111) {
      (true, 1..) => {}
      (false, _) | (_, 0) => continue,
    }

    let Ok(named) = Identity::SCHEMA.equivalent(&path.file_name(), &Some(OsStr::new(attribute)));

    match named {
      Equivalence::Equal => return Ok(Some(path)),
      Equivalence::Different => {
        let _first = fallback.get_or_insert(path);
      }
    }
  }

  Ok(fallback)
}

enum OutputDirectory {
  DesktopEntries,
  Executables,
}

#[must_use]
fn files_in(
  outputs: &[PathBuf],
  subdirectory: OutputDirectory,
  filesystem: &mut impl FileSystem,
) -> core::result::Result<Vec<PathBuf>, core::convert::Infallible> {
  let mut files = Vec::new();

  for output in outputs {
    match output.strip_prefix("/") {
      Ok(_) => {}
      Err(_relative) => continue,
    }

    let directory = match subdirectory {
      OutputDirectory::DesktopEntries => output.join("share/applications"),
      OutputDirectory::Executables => output.join("bin"),
    };
    let Ok(()) = collect_files(&directory, filesystem, &mut files);
  }

  files.sort();
  Ok(files)
}

fn collect_files(
  directory: &Path,
  filesystem: &mut impl FileSystem,
  files: &mut Vec<PathBuf>,
) -> Result<(), Infallible> {
  let entries = match filesystem::read_directory(directory).run(filesystem) {
    Ok(entries) => entries,
    Err(fault) => return report_directory(directory, fault),
  };

  for entry in entries {
    match entry {
      Ok(file) => files.push(file.path()),
      Err(fault) => {
        console_core_logging::warn!(
          "could not read an entry in {}: {fault}",
          directory.display()
        );
      }
    }
  }

  Ok(())
}

fn report_directory(directory: &Path, fault: io::Error) -> Result<(), Infallible> {
  match fault.kind().cmp(&io::ErrorKind::NotFound) {
    std::cmp::Ordering::Equal => {}
    std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
      console_core_logging::warn!("could not read {}: {fault}", directory.display());
    }
  }

  Ok(())
}

#[must_use]
pub fn problem(
  fault: &io::Error,
) -> core::result::Result<Option<&'static str>, core::convert::Infallible> {
  let Ok(cause) = Problem::diagnose(fault);
  Ok(cause.map(|problem| match problem {
    Problem::DaemonDenied => "Access to the Nix daemon socket was denied.",
    Problem::DaemonMissing => "The Nix daemon socket is missing.",
    Problem::DaemonUnavailable => "Could not connect to the Nix daemon.",
    Problem::Full => "The filesystem is out of space.",
    Problem::ReadOnly => "The filesystem the store needs is read-only.",
    Problem::Download => "Nix could not download the required files.",
    Problem::Denied => "The store was denied access.",
    Problem::Missing => "A required program or file is missing.",
  }))
}

#[cfg(test)]
mod tests {
  use console_package_manager::user::Installable;

  use super::*;

  #[test]
  fn package_failures_describe_the_reported_cause() {
    let cases = [
      (
        "error: opening lock file '/nix/var/nix/db/big-lock': Read-only file system",
        Some("The filesystem the store needs is read-only."),
      ),
      (
        "error: opening lock file '/nix/var/nix/db/big-lock': Permission denied",
        Some("The store was denied access."),
      ),
      (
        "error: cannot connect to socket at '/nix/var/nix/daemon-socket/socket': No such file or directory",
        Some("The Nix daemon socket is missing."),
      ),
      (
        "error: cannot connect to socket at '/nix/var/nix/daemon-socket/socket': Permission denied",
        Some("Access to the Nix daemon socket was denied."),
      ),
      (
        "error: cannot connect to socket at '/nix/var/nix/daemon-socket/socket': Operation not permitted",
        Some("Access to the Nix daemon socket was denied."),
      ),
      (
        "error: cannot connect to socket at '/nix/var/nix/daemon-socket/socket': Connection refused",
        Some("Could not connect to the Nix daemon."),
      ),
      (
        "error: unable to download 'https://cache.nixos.org/nix-cache-info': Timeout was reached",
        Some("Nix could not download the required files."),
      ),
      (
        "error: writing to file: No space left on device",
        Some("The filesystem is out of space."),
      ),
      ("error: could not connect to a build helper", None),
    ];

    for (diagnostic, expected) in cases {
      assert_eq!(problem(&io::Error::other(diagnostic)), Ok(expected));
    }

    assert_eq!(
      problem(&io::Error::from(io::ErrorKind::NotFound)),
      Ok(Some("A required program or file is missing."))
    );
  }

  #[test]
  fn curated_presentation_keeps_the_shared_source_and_version() {
    let Ok(source) = Installable::nixpkgs("obs-studio");
    let Ok(presented) = catalogue::present(Package {
      source: Source::Nix(source.clone()),
      title: "obs-studio".to_owned(),
      description: String::new(),
      version: "31".to_owned(),
    });

    assert_eq!(presented.title, "OBS Studio");
    assert_eq!(presented.version, "31");
    assert_eq!(presented.source, Source::Nix(source));
  }
}
