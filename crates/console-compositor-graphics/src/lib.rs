//! Graphics contract for the compositor. The service owns client leases and
//! presentation. A provider owns its recorder, imports, worker and fences.
#![forbid(unsafe_code)]

use console_core_geometry::{Bounds, PixelRegions, Size};
use console_core_never::Never;
pub use console_core_pixel_buffers::LinearLayout;
use console_core_screen_orientation::{PictureTransform, Transform};
use console_core_time::Duration;
use std::io;
use std::os::fd::{BorrowedFd, OwnedFd};

#[cfg(feature = "vulkan")]
mod vulkan;

pub enum Selection<'card> {
  Hardware,
  Display(BorrowedFd<'card>),
  Any,
}

pub enum PixelOrder {
  BlueFirst,
  RedFirst,
  BlueFirstInverted,
  RedFirstInverted,
}

pub struct Plane<'buffer> {
  pub descriptor: BorrowedFd<'buffer>,
  pub layout: LinearLayout,
  pub order: PixelOrder,
}

pub enum Alpha {
  Opaque,
  Premultiplied,
}

pub struct Image<'pixels> {
  pub pixels: &'pixels [[u8; 4]],
  pub size: Size<u32>,
  pub bounds: Bounds<u32>,
  pub transform: PictureTransform,
  pub columns: &'pixels [u32],
  pub rows: &'pixels [u32],
  pub alpha: Alpha,
}

pub trait Scene {
  fn fill(&mut self, bounds: Bounds<u32>, color: [u8; 3]) -> io::Result<()>;
  fn gains(&mut self, bounds: Bounds<u32>, gains: [u16; 3]) -> io::Result<()>;
  fn image(&mut self, image: Image<'_>) -> io::Result<()>;
  fn imported_image(&mut self, image: Image<'_>, plane: Plane<'_>) -> io::Result<()>;
}

pub enum ImportSupport {
  Import,
  Unavailable,
}

pub trait Device: Send {
  fn render_node(&self) -> Result<Option<u64>, Never>;
  fn graphics_buffer_support(&self) -> Result<ImportSupport, Never>;
  fn check_import(&self, descriptor: BorrowedFd<'_>, layout: LinearLayout) -> io::Result<()>;
  fn snapshot(&mut self, descriptor: BorrowedFd<'_>, layout: LinearLayout)
  -> io::Result<Vec<u8>>;
  fn record(&mut self, clip: Bounds<u32>) -> &mut dyn Scene;
  fn render(&mut self, pixels: &mut [u32]) -> io::Result<()>;
  fn render_bytes(&mut self, pixels: &mut [u8]) -> io::Result<()>;
}

pub struct Target {
  pub descriptor: OwnedFd,
  pub layout: LinearLayout,
  pub transform: Transform,
  pub regions: Option<PixelRegions>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
  Complete,
  Refused,
}

/// One outstanding frame. Keep the sources leased until a successful
/// observation or until the queue has joined its worker on drop.
pub trait DisplayQueue {
  fn wake(&self) -> BorrowedFd<'_>;
  fn record(&mut self, clip: Bounds<u32>) -> io::Result<&mut dyn Scene>;
  fn cancel_recording(&mut self) -> Result<(), Never>;
  fn submit(&mut self, target: Target) -> io::Result<()>;
  fn ready(&mut self) -> io::Result<Outcome>;
  fn finish(&mut self, budget: Duration) -> io::Result<Outcome>;
}

#[cfg(feature = "vulkan")]
pub use vulkan::{open, open_display};

#[cfg(not(feature = "vulkan"))]
pub fn open(_: Selection<'_>) -> io::Result<Option<Box<dyn Device>>> {
  Ok(None)
}

#[cfg(not(feature = "vulkan"))]
pub fn open_display(_: BorrowedFd<'_>) -> io::Result<Option<Box<dyn DisplayQueue>>> {
  Ok(None)
}

#[cfg(all(test, not(feature = "vulkan")))]
mod tests {
  use super::*;
  use std::os::fd::AsFd;

  #[test]
  fn disabled_provider_needs_no_graphics_device() -> io::Result<()> {
    let (reader, _writer) = io::pipe()?;
    assert!(open(Selection::Display(reader.as_fd()))?.is_none());
    assert!(open(Selection::Hardware)?.is_none());
    assert!(open_display(reader.as_fd())?.is_none());
    Ok(())
  }
}
