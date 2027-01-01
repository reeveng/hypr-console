//! A result's picture, fetched to a file beside where it will be kept.
//!
//! What a site sends back with a refusal is a page about the refusal, and
//! sometimes a picture of one: a placeholder a CDN serves with its 404. Kept,
//! that is a cover nobody chose, drawn beside a row as though it were the
//! thing found. So a status curl calls a failure is no picture at all, which is
//! `--fail`, and the body that came with it is never written.
//!
//! What arrives is then drawn down to the size a row shows it at and kept as a
//! JPEG, by the same readers every other picture on this desktop goes through
//! and the encoder the viewer writes its copies with. That used to be ffmpeg,
//! started once per result for a picture a hundred and twenty-eight pixels
//! wide.

use std::io;
use std::path::Path;
use std::process::{Command, ExitStatus};

use console_operating_system_workers::Cores;
use console_operating_system_atomic_writes::{LocalFiles, Unwritten};
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::Program;
use console_core_geometry::Size;
use console_core_joint_photographic_experts_group_files::{JpegError, Quality};
use console_core_never::Never;
use console_operating_system::processor_budget::{SystemProcessorBudget, cores};
use console_media_pictures::{LocalPictureSources, PictureError, PictureSources};
use console_program_lifetime::{Effect, wait_for_exit};

pub const SIDE: u32 = 128;

const QUALITY: u8 = 85;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Fetched {
  Arrived,
  Failed,
}

pub trait CoverServices {
  type Pictures: PictureSources;

  fn wait(&mut self, command: &mut Command) -> io::Result<ExitStatus>;

  fn remove_if_present(&mut self, at: &Path) -> io::Result<()>;

  fn cores(&mut self) -> Result<Cores, Never>;

  fn pictures(&mut self) -> &mut Self::Pictures;

  fn write(&mut self, at: &Path, bytes: &[u8]) -> Result<(), Unwritten>;
}

pub struct LocalCovers(LocalPictureSources);

impl LocalCovers {
  pub fn run<Value, Error>(effect: impl Effect<Value, Error, Self>) -> Result<Value, Error> {
    effect.provide_with(Self::acquire()).run(&mut ())
  }

  #[must_use = "acquire the local provider when the program runs"]
  pub fn acquire<Error>() -> impl Effect<Self, Error, ()> {
    |_: &mut ()| Ok(Self(LocalPictureSources))
  }
}

impl CoverServices for LocalCovers {
  type Pictures = LocalPictureSources;

  fn wait(&mut self, command: &mut Command) -> io::Result<ExitStatus> {
    wait_for_exit().run(command)
  }

  fn remove_if_present(&mut self, at: &Path) -> io::Result<()> {
    crate::store::remove_if_present(at)
  }

  fn cores(&mut self) -> Result<Cores, Never> {
    SystemProcessorBudget::run(cores())
  }

  fn pictures(&mut self) -> &mut Self::Pictures {
    &mut self.0
  }

  fn write(&mut self, at: &Path, bytes: &[u8]) -> Result<(), Unwritten> {
    LocalFiles::run(console_operating_system_atomic_writes::whole(at, bytes))
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn fetched<'a, Dependency: CoverServices>(
  from: &'a str,
  into: &'a Path,
) -> impl Effect<Fetched, Never, Dependency> + 'a {
  move |services: &mut Dependency| fetch_with(from, into, services)
}

fn fetch_with(
  from: &str,
  into: &Path,
  services: &mut impl CoverServices,
) -> Result<Fetched, Never> {
  let Ok(mut curl) = Program::Curl.command();

  curl
    .args([
      "--silent",
      "--fail",
      "--location",
      "--max-time",
      "20",
      "--output",
    ])
    .arg(into)
    .arg("--")
    .arg(from);
  let done = services.wait(&mut curl);

  match done.map(|status| status.code()) {
    Ok(Some(0)) => return Ok(Fetched::Arrived),
    Ok(code) => console_core_logging::debug!("downloads: cover command stopped with {code:?}"),
    Err(fault) => console_core_logging::warn!("downloads: starting the cover command: {fault}"),
  }

  match services.remove_if_present(into) {
    Ok(()) => {}
    Err(fault) => {
      console_core_logging::warn!("downloads: clearing {}: {fault}", into.display());
    }
  }

  Ok(Fetched::Failed)
}

#[derive(Debug)]
pub enum Unshrunk {
  Unread(PictureError),
  NotAPicture,
  Unwritable(JpegError),
  Unwritten(console_operating_system_atomic_writes::Unwritten),
}

impl std::fmt::Display for Unshrunk {
  fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Unshrunk::Unread(fault) => write!(formatter, "reading the picture: {fault}"),
      Unshrunk::NotAPicture => write!(formatter, "it is not a picture this desktop reads"),
      Unshrunk::Unwritable(fault) => write!(formatter, "making it a JPEG: {fault}"),
      Unshrunk::Unwritten(fault) => write!(formatter, "writing it down: {fault}"),
    }
  }
}

impl std::error::Error for Unshrunk {}

#[must_use = "this effect does nothing until it is run"]
pub fn shrunk<'a, Dependency: CoverServices>(
  from: &'a Path,
  to: &'a Path,
) -> impl Effect<(), Unshrunk, Dependency> + 'a {
  move |services: &mut Dependency| shrink_with(from, to, services)
}

fn shrink_with(
  from: &Path,
  to: &Path,
  services: &mut impl CoverServices,
) -> Result<(), Unshrunk> {
  let Ok(cores) = services.cores();
  let read = console_media_pictures::decoded(
    cores,
    from,
    Size {
      width: SIDE,
      height: SIDE,
    },
  )
  .run(services.pictures())
  .map_err(Unshrunk::Unread)?;
  let pixels = read.ok_or(Unshrunk::NotAPicture)?;
  let Ok(size) = pixels.size();
  let picture = console_core_joint_photographic_experts_group_files::Picture {
    size,
    bytes: pixels.bytes,
  };
  let Ok(quality) = Quality::percent(QUALITY);
  let jpeg = console_core_joint_photographic_experts_group_files::encoded(&picture, quality)
    .map_err(Unshrunk::Unwritable)?;

  services.write(to, &jpeg).map_err(Unshrunk::Unwritten)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_wide_picture_is_kept_as_a_jpeg_no_wider_than_a_row_and_as_wide_as_it_was()
  -> Result<(), Box<dyn std::error::Error>> {
    let to = prepare_to()?;

    let jpeg = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read(&to),
    )?;
    let measured = console_core_joint_photographic_experts_group_files::measured(&jpeg)?;

    assert_eq!(
      measured,
      Size {
        width: 128,
        height: 85
      }
    );

    Ok(())
  }

  #[cfg(test)]
  fn prepare_to() -> Result<std::path::PathBuf, Box<dyn std::error::Error>> {
    let folder = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("downloads-covers"),
    )?;
    let from = folder.join("cover.part");
    let to = folder.join("cover.jpg");
    let size = Size {
      width: 300,
      height: 200,
    };
    let rgba = vec![200_u8; 240_000];
    let png = console_core_portable_network_graphics_files::encoded(
      &console_core_portable_network_graphics_files::Picture { size, bytes: rgba },
    )?;

    LocalFiles::run(console_operating_system_atomic_writes::whole(&from, &png))?;
    LocalCovers::run(shrunk(&from, &to))?;
    Ok(to)
  }

  #[test]
  fn what_is_not_a_picture_is_said_so_and_nothing_is_written()
  -> Result<(), Box<dyn std::error::Error>> {
    let folder = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("downloads-covers-not"),
    )?;
    let from = folder.join("cover.part");
    let to = folder.join("cover.jpg");

    LocalFiles::run(console_operating_system_atomic_writes::whole(
      &from,
      b"<html>not found</html>",
    ))?;

    assert!(matches!(
      LocalCovers::run(shrunk(&from, &to)),
      Err(Unshrunk::NotAPicture)
    ));

    match console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read(&to),
    ) {
      Ok(_) => return Err(Box::from("the invalid picture was written")),
      Err(fault) => assert_eq!(fault.kind(), std::io::ErrorKind::NotFound),
    }

    Ok(())
  }
}
