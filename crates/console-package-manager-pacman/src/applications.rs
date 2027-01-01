//! Local package ownership, repository catalogues, and interactive transactions.

use console_core_iteration::reject::*;
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::{Installed, Program, Programs, installed};
use console_core_never::Never;

use crate::{Effect, PacmanService};

const SYSTEM_BIN: &str = "/usr/bin";

pub fn interactive_aur_install(package: &str) -> Result<Command, Never> {
  let Ok(mut yay) = Program::Yay.command_from(Path::new(SYSTEM_BIN));
  yay.args(["-S", "--aur", "--needed", "--", package]);
  Ok(yay)
}

#[must_use = "this effect does nothing until it is run"]
pub fn availability<Packages: PacmanService>() -> impl Effect<Installed, Never, Packages> {
  move |manager: &mut Packages| {
    let Ok(pacman) = Program::Pacman.command_from(Path::new(SYSTEM_BIN));
    let Ok(binary) = regular_file(Path::new(pacman.get_program()), manager.programs());
    let Ok(config) = regular_file(Path::new("/etc/pacman.conf"), manager.programs());

    Ok(match (binary, config) {
      (Installed::Yes, Installed::Yes) => Installed::Yes,
      (Installed::No, _) | (_, Installed::No) => Installed::No,
    })
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn can_change<Packages: PacmanService>() -> impl Effect<Installed, Never, Packages> {
  move |manager: &mut Packages| {
    let Ok(pacman) = availability().run(manager);

    match pacman {
      Installed::Yes => {
        let Ok(pkexec) = Program::Pkexec.command_from(Path::new(SYSTEM_BIN));

        regular_file(Path::new(pkexec.get_program()), manager.programs())
      }
      Installed::No => Ok(Installed::No),
    }
  }
}

fn regular_file(path: &Path, programs: &mut impl Programs) -> Result<Installed, Never> {
  let metadata = match programs.metadata(path) {
    Ok(metadata) => metadata,
    Err(_unavailable) => return Ok(Installed::No),
  };

  Ok(Installed::from(metadata.is_file()))
}

fn query(arguments: &[&str], manager: &mut impl PacmanService) -> io::Result<String> {
  let Ok(mut pacman) = Program::Pacman.command_from(Path::new(SYSTEM_BIN));
  let output = manager.query_output(pacman.env("LC_ALL", "C").args(arguments))?;
  checked(output)
}

pub struct PackageSizes {
  pub installed: String,
  pub download: Option<String>,
}

#[must_use = "this effect does nothing until it is run"]
pub fn estimate<Packages: PacmanService>(
  package: &str,
) -> impl Effect<PackageSizes, io::Error, Packages> {
  move |manager: &mut Packages| {
    let text = query(&["-Si", "--", package], manager)?;
    let installed = size_field(&text, SizeField::Installed)?;
    let download = size_field(&text, SizeField::Download)?;
    Ok(PackageSizes {
      installed,
      download: Some(download),
    })
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn installed_size<Packages: PacmanService>(
  package: &str,
) -> impl Effect<String, io::Error, Packages> {
  move |manager: &mut Packages| {
    let text = query(&["-Qi", "--", package], manager)?;
    size_field(&text, SizeField::Installed)
  }
}

enum SizeField {
  Installed,
  Download,
}

fn size_field(text: &str, field: SizeField) -> io::Result<String> {
  let label = match field {
    SizeField::Installed => "Installed Size",
    SizeField::Download => "Download Size",
  };
  text
    .lines()
    .flat_map(|line| line.split_once(':'))
    .find_map(|(key, value)| (key.trim_end() == label).then_some(value.trim()))
    .reject(|value| value.is_empty())
    .map(str::to_owned)
    .ok_or_else(|| io::Error::other(format!("Pacman did not report {label}")))
}

#[must_use = "this effect does nothing until it is run"]
pub fn installed_versions<Packages: PacmanService>()
-> impl Effect<BTreeMap<String, String>, io::Error, Packages> {
  move |manager: &mut Packages| {
    let text = query(&["-Q"], manager)?;

    Ok(
      text
        .lines()
        .flat_map(|line| {
          let (name, version) = line.split_once(' ')?;

          Some((name.to_owned(), version.to_owned()))
        })
        .collect(),
    )
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn desktop_entries<Packages: PacmanService>()
-> impl Effect<Vec<(String, PathBuf)>, io::Error, Packages> {
  move |manager: &mut Packages| {
    let files = query(&["-Ql"], manager)?;

    Ok(
      files
        .lines()
        .flat_map(|line| {
          let (package, filename) = line.split_once(' ')?;
          Some((package, Path::new(filename)))
        })
        .reject(|(_, path)| {
          !matches!(
            (
              path.starts_with("/usr/share/applications"),
              path
                .extension()
                .is_some_and(|extension| extension == "desktop")
            ),
            (true, true)
          )
        })
        .map(|(package, path)| (package.to_owned(), path.to_owned()))
        .collect(),
    )
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn repository_versions<Packages: PacmanService>()
-> impl Effect<BTreeMap<String, String>, io::Error, Packages> {
  move |manager: &mut Packages| {
    let text = query(&["-Sl"], manager)?;
    let mut packages = BTreeMap::new();

    for line in text.lines() {
      let mut columns = line.split_whitespace();

      match (columns.next(), columns.next(), columns.next()) {
        (Some(_repository), Some(name), Some(version)) => {
          packages
            .entry(name.to_owned())
            .or_insert_with(|| version.to_owned());
        }
        _ => {}
      }
    }

    Ok(packages)
  }
}

#[derive(Clone, Copy)]
pub enum Change {
  Install,
  Remove,
}

#[must_use = "this effect does nothing until it is run"]
pub fn change<Packages: PacmanService>(
  package: &str,
  operation: Change,
) -> impl Effect<(), io::Error, Packages> {
  move |manager: &mut Packages| apply_change(package, operation, manager)
}

#[must_use = "this effect does nothing until it is run"]
pub fn aur_search<Packages: PacmanService>(
  words: &[&str],
) -> impl Effect<Vec<String>, io::Error, Packages> {
  move |manager: &mut Packages| search_aur(words, manager)
}

#[must_use = "this effect does nothing until it is run"]
pub fn aur_availability<Packages: PacmanService>() -> impl Effect<Installed, Never, Packages> {
  move |manager: &mut Packages| {
    let Ok(pacman) = availability().run(manager);

    match pacman {
      Installed::Yes => {
        let Ok(name) = Program::Yay.name();

        installed(name).run(manager.programs())
      }
      Installed::No => Ok(Installed::No),
    }
  }
}

#[doc = "Install from the AUR in a terminal so the caller can review the build and authenticate."]
#[must_use = "this effect does nothing until it is run"]
pub fn aur_install<Packages: PacmanService>(
  package: &str,
  mut terminal: Command,
) -> impl Effect<(), io::Error, Packages> {
  move |manager: &mut Packages| install_aur(package, &mut terminal, manager)
}

fn apply_change<Packages: PacmanService>(
  package: &str,
  operation: Change,
  manager: &mut Packages,
) -> Result<(), io::Error> {
  let output = captured_change(package, operation, manager)?;

  change_result(output)
}

fn captured_change<Packages: PacmanService>(
  package: &str,
  operation: Change,
  manager: &mut Packages,
) -> io::Result<Output> {
  let Ok(pacman) = Program::Pacman.command_from(Path::new(SYSTEM_BIN));
  let Ok(mut pkexec) = Program::Pkexec.command_from(Path::new(SYSTEM_BIN));
  let options: &[&str] = match operation {
    Change::Install => &["-S", "--needed", "--noconfirm", "--"],
    Change::Remove => &["-R", "--noconfirm", "--"],
  };

  manager.programs().capture(
    pkexec
      .arg("--disable-internal-agent")
      .arg(pacman.get_program())
      .args(options)
      .arg(package)
      .stdin(Stdio::null()),
  )
}

fn change_result(output: Output) -> io::Result<()> {
  match output.status.code() {
    Some(126) => Err(io::Error::new(
      io::ErrorKind::Interrupted,
      "Authentication was canceled.",
    )),
    Some(_) | None => accepted(output),
  }
}

fn accepted(output: Output) -> io::Result<()> {
  let _diagnostics = checked(output)?;

  Ok(())
}

fn search_aur<Packages: PacmanService>(
  words: &[&str],
  manager: &mut Packages,
) -> io::Result<Vec<String>> {
  let mut yay = Program::Yay.provide().run(manager.programs())?;
  let response = manager.query_output(
    yay
      .env("LC_ALL", "C")
      .args(["-Ssaq", "--color", "never", "--"])
      .args(words),
  )?;
  let problem = std::str::from_utf8(&response.stderr).map_err(io::Error::other)?;
  let _clear = aur_search_clear(&problem)?;

  aur_listing(response)
}

fn aur_search_clear(problem: &str) -> io::Result<()> {
  match AurFault::from(problem.contains("Error during AUR search")) {
    AurFault::Reported => Err(io::Error::other(problem.trim().to_owned())),
    AurFault::Clear => Ok(()),
  }
}

fn aur_listing(response: Output) -> io::Result<Vec<String>> {
  match (
    response.status.code(),
    response.stdout.is_empty(),
    response.stderr.is_empty(),
  ) {
    (Some(1), true, true) => Ok(Vec::new()),
    _ => named_packages(response),
  }
}

fn named_packages(response: Output) -> io::Result<Vec<String>> {
  let listing = checked(response)?;

  Ok(
    listing
      .lines()
      .reject(|name| {
        name.as_bytes().first().is_none_or(|_| {
          name.bytes().any(
            |byte| !matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'@' | b'.' | b'_' | b'+' | b'-'),
          )
        })
      })
      .map(str::to_owned)
      .collect(),
  )
}

fn install_aur<Packages: PacmanService>(
  package: &str,
  terminal: &mut Command,
  manager: &mut Packages,
) -> io::Result<()> {
  let yay = Program::Yay.provide().run(manager.programs())?;
  let output = manager.programs().capture(
    terminal
      .arg(yay.get_program())
      .args(["-S", "--aur", "--needed", "--"])
      .arg(package),
  )?;
  let _diagnostics = checked(output)?;

  confirm_installed(package, manager)
}

fn confirm_installed<Packages: PacmanService>(
  package: &str,
  manager: &mut Packages,
) -> io::Result<()> {
  let installed = installed_versions().run(manager)?;

  installed
    .get(package)
    .map(|_| ())
    .ok_or_else(|| io::Error::other("The AUR install ended without installing the package."))
}

fn checked(output: Output) -> io::Result<String> {
  console_device_external_programs::checked_text("Package command", output)
}

enum AurFault {
  Reported,
  Clear,
}

impl From<bool> for AurFault {
  fn from(reported: bool) -> Self {
    match reported {
      true => Self::Reported,
      false => Self::Clear,
    }
  }
}
