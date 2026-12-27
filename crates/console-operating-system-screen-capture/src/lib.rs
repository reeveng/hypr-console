//! Ask a provider to capture a desktop region and keep the picture.

#![forbid(unsafe_code)]

use std::io;
use std::path::PathBuf;

use console_core_effect::portable::Effect;
use console_core_geometry::Rectangle;
use console_program_lifetime::Detached;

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

impl Screenshot {
  #[must_use = "this effect does nothing until it is run"]
  pub fn announce<ServiceProvider: Service>(
    &self,
  ) -> impl Effect<(), io::Error, ServiceProvider> {
    move |service: &mut ServiceProvider| service.announce(self)
  }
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
