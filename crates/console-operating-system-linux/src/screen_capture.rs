//! Captures the desktop through the installed Linux compositor and saves pictures.

use console_core_time::Duration;
use std::ffi::OsStr;
use std::io::{self, Seek, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;

use console_core_atomic_writes::LocalFiles;
use console_core_atomic_writes::{Unwritten, whole_without_overwriting};
use console_core_external_programs::Program;
use console_core_geometry::Rectangle;
use console_core_internal_programs::LocalInternalPrograms;
use console_core_internal_programs::{CLIPBOARD_COPY_PNG, InternalProgram};
use console_core_places::Folder;
use console_core_places::LocalPlaces;
use console_program_lifetime::Detached;

use crate::program_runtime::commands::{CaptureBudget, capture_command, command_status};
use crate::{Effect, calendar};

const SCREENSHOT_COMMAND_TIMEOUT: Duration = Duration::from_secs(20);
const SCREENSHOT_CAPTURE: CaptureBudget = CaptureBudget {
  time: SCREENSHOT_COMMAND_TIMEOUT,
  stdout_bytes: 128 * 1024 * 1024,
  stderr_bytes: 64 * 1024,
};

pub struct Screenshot {
  pub path: PathBuf,
  pub clipboard: io::Result<()>,
}

pub trait Service {
  fn stream(&mut self, region: Rectangle<i64>) -> io::Result<Detached>;

  fn png(&mut self, region: Option<Rectangle<i64>>) -> io::Result<Vec<u8>>;

  fn save(&mut self, kind: PictureKind, png: &[u8]) -> io::Result<PathBuf>;

  fn copy(&mut self, png: &[u8]) -> io::Result<()>;

  fn announce(&mut self, shot: &Screenshot) -> io::Result<()>;
}

pub struct Local;

impl Screenshot {
  #[must_use = "this effect does nothing until it is run"]
  pub fn announce<ServiceProvider: Service>(
    &self,
  ) -> impl Effect<(), io::Error, ServiceProvider> {
    move |service: &mut ServiceProvider| service.announce(self)
  }
}

impl Service for Local {
  fn stream(&mut self, region: Rectangle<i64>) -> io::Result<Detached> {
    let Ok(mut grabbing) = command(Some(region));
    grabbing.stdout(Stdio::piped());

    console_program_lifetime::Effect::run(console_program_lifetime::let_go(), &mut grabbing)
  }

  fn png(&mut self, region: Option<Rectangle<i64>>) -> io::Result<Vec<u8>> {
    capture_png(region)
  }

  fn save(&mut self, kind: PictureKind, png: &[u8]) -> io::Result<PathBuf> {
    save(kind, png)
  }

  fn copy(&mut self, png: &[u8]) -> io::Result<()> {
    copy_png(png)
  }

  fn announce(&mut self, shot: &Screenshot) -> io::Result<()> {
    let word = match &shot.clipboard {
      Ok(()) => "--notice-copied",
      Err(fault) => {
        console_core_logging::warn!("couldn’t copy screenshot to clipboard: {fault}");
        "--notice-saved"
      }
    };
    let Ok(screenshot) = InternalProgram::Screenshot.path();
    let Ok(mut service) = Program::SystemdRun.command();
    service
      .args([
        "--user",
        "--quiet",
        "--collect",
        "--expand-environment=no",
        "--property=RuntimeMaxSec=20s",
        "--",
        screenshot,
        word,
      ])
      .arg(&shot.path)
      .stdin(Stdio::null());
    let status = command_status(SCREENSHOT_COMMAND_TIMEOUT).run(&mut service)?;

    match status.code() {
      Some(0) => Ok(()),
      Some(_) | None => Err(io::Error::other(format!(
        "screenshot notification exited with {status}"
      ))),
    }
  }
}

fn command(
  region: Option<Rectangle<i64>>,
) -> Result<std::process::Command, console_core_never::Never> {
  let Ok(mut grabbing) = Program::Grim.command();

  match region {
    Some(selected) => {
      let geometry = format!(
        "{},{} {}x{}",
        selected.origin.x, selected.origin.y, selected.size.width, selected.size.height
      );
      grabbing.args(["-g", &geometry]);
    }
    None => {}
  }

  grabbing.arg("-").stdin(Stdio::null());

  Ok(grabbing)
}

#[must_use = "this effect does nothing until it is run"]
pub fn stream<ServiceProvider: Service>(
  region: Rectangle<i64>,
) -> impl Effect<Detached, io::Error, ServiceProvider> {
  move |service: &mut ServiceProvider| service.stream(region)
}

#[must_use = "this effect does nothing until it is run"]
pub fn png<ServiceProvider: Service>(
  region: Option<Rectangle<i64>>,
) -> impl Effect<Vec<u8>, io::Error, ServiceProvider> {
  move |service: &mut ServiceProvider| service.png(region)
}

fn capture_png(region: Option<Rectangle<i64>>) -> io::Result<Vec<u8>> {
  let Ok(mut grabbing) = command(region);
  let grabbed = capture_command(SCREENSHOT_CAPTURE).run(&mut grabbing)?;

  match (grabbed.status.success(), grabbed.stdout.as_slice()) {
    (true, [_, ..]) => Ok(grabbed.stdout),
    (false, _) | (true, []) => {
      let said = match std::str::from_utf8(&grabbed.stderr) {
        Ok(message) => message.trim().to_owned(),
        Err(fault) => format!("invalid UTF-8 in the capture error: {fault}"),
      };

      Err(io::Error::other(format!(
        "grim exited with {}: {said}",
        grabbed.status
      )))
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn screenshot<ServiceProvider: Service>(
  region: Option<Rectangle<i64>>,
) -> impl Effect<Screenshot, io::Error, ServiceProvider> {
  move |service: &mut ServiceProvider| {
    let captured = png(region).run(service)?;
    let path = save_picture(PictureKind::Screenshot, &captured).run(service)?;
    let clipboard = service.copy(&captured);

    Ok(Screenshot { path, clipboard })
  }
}

fn copy_png(png: &[u8]) -> io::Result<()> {
  let Ok(mut copying) = LocalInternalPrograms::run(InternalProgram::Clipboard.command());
  let descriptor = rustix::fs::memfd_create(
    "console-screenshot-clipboard",
    rustix::fs::MemfdFlags::CLOEXEC,
  )?;
  let mut input = std::fs::File::from(descriptor);
  input.write_all(png)?;
  input.rewind()?;
  copying
    .arg(CLIPBOARD_COPY_PNG.spelling)
    .stdin(Stdio::from(input))
    .stdout(Stdio::null());
  let status = command_status(SCREENSHOT_COMMAND_TIMEOUT).run(&mut copying)?;

  match status.code() {
    Some(0) => Ok(()),
    Some(_) | None => Err(io::Error::other(format!(
      "clipboard copy exited with {status}"
    ))),
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PictureKind {
  Photo,
  Screenshot,
}

#[must_use = "this effect does nothing until it is run"]
pub fn save_picture<ServiceProvider: Service>(
  kind: PictureKind,
  png: &[u8],
) -> impl Effect<PathBuf, io::Error, ServiceProvider> {
  move |service: &mut ServiceProvider| service.save(kind, png)
}

fn save(kind: PictureKind, png: &[u8]) -> io::Result<PathBuf> {
  let prefix = match kind {
    PictureKind::Photo => "photo",
    PictureKind::Screenshot => "screenshot",
  };
  let Ok(home) = LocalPlaces::run(console_core_places::home());
  let home_2 = home.ok_or_else(|| io::Error::other("no home directory for Pictures"))?;
  let Ok(pictures) = LocalPlaces::run(Folder::Pictures.under(&home_2));
  LocalFiles::run(console_core_atomic_writes::filesystem::create_folders(
    &pictures,
  ))?;

  let timestamp = calendar::formatted("%Y-%m-%d-%H%M%S").run(&mut calendar::Local)?;
  let trimmed = timestamp.trim();
  let valid = !trimmed.is_empty()
    && trimmed
      .bytes()
      .all(|byte| byte.is_ascii_digit() || byte == b'-');
  let when = valid
    .then_some(trimmed)
    .ok_or_else(|| io::Error::other("date did not produce a picture timestamp"))?;

  save_in(&pictures, &format!("{prefix}-{when}"), png)
}

struct PictureName(String);

impl PictureName {
  fn new(name: String) -> io::Result<Self> {
    let whole_name = Path::new(&name).file_name() == Some(OsStr::new(&name));

    match (whole_name, name.contains('\0')) {
      (true, false) => Ok(Self(name)),
      _ => Err(io::Error::new(
        io::ErrorKind::InvalidInput,
        "picture name must be a single filename",
      )),
    }
  }
}

impl AsRef<Path> for PictureName {
  fn as_ref(&self) -> &Path {
    Path::new(&self.0)
  }
}

fn save_in(folder: &Path, stem: &str, png: &[u8]) -> io::Result<PathBuf> {
  let directory = LocalFiles::run(console_core_atomic_writes::filesystem::canonicalize(
    &folder,
  ))?;

  for number in 1..=1000 {
    let name = PictureName::new(match number {
      1 => format!("{stem}.png"),
      _ => format!("{stem}-{number}.png"),
    })?;
    let path = directory.join(&name);

    match LocalFiles::run(whole_without_overwriting(&path, png)) {
      Ok(()) => return Ok(folder.join(name)),
      Err(Unwritten::Moving(temporary, fault)) => {
        match fault.kind().cmp(&io::ErrorKind::AlreadyExists) {
          std::cmp::Ordering::Equal => continue,
          std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
            return Err(io::Error::other(Unwritten::Moving(temporary, fault)));
          }
        }
      }
      Err(fault) => return Err(io::Error::other(fault)),
    }
  }

  Err(io::Error::new(
    io::ErrorKind::AlreadyExists,
    "no unused picture name",
  ))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn two_captures_can_share_a_timestamp() -> Result<(), Box<dyn std::error::Error>> {
    let folder = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh("capture"),
    )?;
    let stem = "screenshot-2026-08-31-142309";
    let first = save_in(&folder, stem, b"first")?;
    let second = save_in(&folder, stem, b"second")?;
    assert_eq!(first, folder.join("screenshot-2026-08-31-142309.png"));
    assert_eq!(second, folder.join("screenshot-2026-08-31-142309-2.png"));
    let first_contents = console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read(first),
    )?;
    let second_contents = console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read(second),
    )?;
    assert_eq!(first_contents, b"first");
    assert_eq!(second_contents, b"second");
    Ok(())
  }

  #[test]
  fn picture_names_stay_in_the_pictures_folder() {
    let kind = |fault: io::Error| fault.kind();
    assert_eq!(
      PictureName::new("../outside.png".to_owned())
        .map(|_name| ())
        .map_err(kind),
      Err(io::ErrorKind::InvalidInput)
    );
  }
}
