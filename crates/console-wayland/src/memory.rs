//! A size-sealed file shared with the compositor. Painters write pixels before
//! attaching a buffer, and capture clients read pixels after capture completes.
//! A Wayland shared-memory pool length must fit in a signed 32-bit value.

use std::fs::File;
use std::io;
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::fs::FileExt;

use console_core_never::Never;
use console_core_number_conversion::{checked_offset, index};

use crate::Effect;

pub trait SharedMemory {
  fn allocate(&mut self, length: u64) -> io::Result<File>;

  fn duplicate(&mut self, frame: &File) -> io::Result<File>;

  fn read(&mut self, frame: &File, pixels: &mut [u8], offset: u64) -> io::Result<()>;

  fn write(&mut self, frame: &File, pixels: &[u8], offset: u64) -> io::Result<()>;
}

pub struct LocalSharedMemory;

impl LocalSharedMemory {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide_service(Self).run(&mut ())
  }
}

impl SharedMemory for LocalSharedMemory {
  fn allocate(&mut self, length: u64) -> io::Result<File> {
    let held =
      console_operating_system_descriptors::memory::fixed_size("console-draw-surface", length)?;
    Ok(File::from(held))
  }

  fn duplicate(&mut self, frame: &File) -> io::Result<File> {
    frame.try_clone()
  }

  fn read(&mut self, frame: &File, pixels: &mut [u8], offset: u64) -> io::Result<()> {
    frame.read_exact_at(pixels, offset)
  }

  fn write(&mut self, frame: &File, pixels: &[u8], offset: u64) -> io::Result<()> {
    frame.write_all_at(pixels, offset)
  }
}

pub struct Shared {
  held: File,
  length: u64,
}

impl Shared {
  #[must_use = "this effect does nothing until it is run"]
  pub fn of<Dependency: SharedMemory>(length: u64) -> impl Effect<Self, io::Error, Dependency> {
    move |memory: &mut Dependency| {
      match length {
        0 => {
          return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a shared frame is empty",
          ));
        }
        1.. => {}
      }

      checked_offset(length)
        .map_err(|fault| io::Error::new(io::ErrorKind::InvalidInput, fault))?;
      let held = memory.allocate(length)?;

      Ok(Self { held, length })
    }
  }

  pub fn descriptor(&self) -> Result<BorrowedFd<'_>, Never> {
    Ok(self.held.as_fd())
  }

  #[must_use = "this effect does nothing until it is run"]
  #[cfg(any(feature = "surface", test))]
  pub(crate) fn duplicate<Dependency: SharedMemory>(
    &self,
  ) -> impl Effect<Self, io::Error, Dependency> {
    move |memory: &mut Dependency| {
      let held = memory.duplicate(&self.held)?;

      Ok(Self {
        held,
        length: self.length,
      })
    }
  }

  pub(crate) fn allocate_pixels(&self) -> io::Result<Vec<u8>> {
    let mut pixels = Vec::new();
    self.resize_pixels(&mut pixels)?;

    Ok(pixels)
  }

  pub(crate) fn resize_pixels(&self, pixels: &mut Vec<u8>) -> io::Result<()> {
    match self.length {
      0..=2_147_483_647 => {}
      _ => {
        return Err(io::Error::new(
          io::ErrorKind::InvalidInput,
          "pixel buffer exceeds the Wayland pool limit",
        ));
      }
    }

    let Ok(bytes) = index(self.length);
    pixels.truncate(bytes);
    #[cfg_attr(
      dylint_lib = "explicit088_no_arriving_length",
      expect(
        explicit088_no_arriving_length,
        reason = "the range check above caps the allocation at the signed Wayland pool length"
      )
    )]
    let reservation = pixels
      .try_reserve_exact(bytes.abs_diff(pixels.len()))
      .map_err(io::Error::other);
    reservation?;
    pixels.resize(pixels.capacity().min(bytes), 0);

    Ok(())
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn read_pixels_at<Dependency: SharedMemory>(
    &self,
    pixels: &mut [u8],
    offset: u64,
  ) -> impl Effect<(), io::Error, Dependency> {
    move |memory: &mut Dependency| memory.read(&self.held, pixels, offset)
  }

  #[must_use = "this effect does nothing until it is run"]
  pub(crate) fn write_pixels_at<Dependency: SharedMemory>(
    &self,
    pixels: &[u8],
    offset: u64,
  ) -> impl Effect<(), io::Error, Dependency> {
    move |memory: &mut Dependency| memory.write(&self.held, pixels, offset)
  }

  #[must_use = "this effect does nothing until it is run"]
  pub(crate) fn write_pixels<Dependency: SharedMemory>(
    &self,
    pixels: &[u8],
  ) -> impl Effect<(), io::Error, Dependency> {
    move |memory: &mut Dependency| {
      let Ok(length) = index(self.length);

      match ::core::cmp::PartialOrd::partial_cmp(&(pixels.len()), &(length)) {
        Some(::core::cmp::Ordering::Equal) => self.write_pixels_at(pixels, 0).run(memory),
        Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater) | None => {
          Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the pixels must fill the shared frame",
          ))
        }
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn what_is_written_is_what_is_read_back() -> io::Result<()> {
    let shared = LocalSharedMemory::run(Shared::of(64))?;
    let mut pixels = [0; 64];
    LocalSharedMemory::run(shared.write_pixels(&[0xab; 64]))?;
    LocalSharedMemory::run(shared.read_pixels_at(&mut pixels, 0))?;

    assert_eq!(pixels, [0xab; 64]);

    LocalSharedMemory::run(shared.write_pixels(&[0xcd; 64]))?;
    LocalSharedMemory::run(shared.read_pixels_at(&mut pixels, 0))?;

    assert_eq!(pixels, [0xcd; 64]);

    Ok(())
  }

  #[test]
  fn resizing_keeps_the_prefix_and_zeroes_regrown_pixels() -> io::Result<()> {
    let small = LocalSharedMemory::run(Shared::of(2))?;
    let large = LocalSharedMemory::run(Shared::of(6))?;
    let mut pixels = vec![1, 2, 3, 4];
    small.resize_pixels(&mut pixels)?;
    assert_eq!(pixels, [1, 2]);
    large.resize_pixels(&mut pixels)?;
    assert_eq!(pixels, [1, 2, 0, 0, 0, 0]);
    Ok(())
  }

  #[test]
  fn the_buffer_is_as_long_as_it_was_asked_for() -> io::Result<()> {
    let shared = LocalSharedMemory::run(Shared::of(4096))?;
    let mut byte = [0; 1];
    LocalSharedMemory::run(shared.read_pixels_at(&mut byte, 4095))?;
    let end = LocalSharedMemory::run(shared.read_pixels_at(&mut byte, 4096));

    assert!(matches!(end, Err(fault) if fault.kind() == io::ErrorKind::UnexpectedEof));

    Ok(())
  }

  #[test]
  fn a_buffer_must_fit_in_a_nonempty_rust_slice() {
    for length in [0, u64::MAX] {
      assert!(
        matches!(LocalSharedMemory::run(Shared::of(length)), Err(fault) if fault.kind() == io::ErrorKind::InvalidInput)
      );
    }
  }
}
