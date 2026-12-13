//! Read shared-memory buffers with positioned reads. A pool may be destroyed
//! independently of its buffers, and a client can truncate its own file.

use console_core_atomic_writes::{filesystem, run_shared};
use console_core_computer_concepts::Equality;
use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_core_number_conversion::{index, indices};
use console_core_pixel_buffers::RowLayout;
use console_wayland::server::{WEnum, protocol::wl_shm};
use std::fs::File;
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::fs::FileExt;
use std::sync::atomic::{AtomicU64, Ordering};

pub const MAX_SIDE: u32 = 4096;
pub const PIXEL_BYTES: u32 = 4;

pub struct Pool {
  file: File,
  size: AtomicU64,
}

pub struct Buffer {
  file: File,
  offset: u64,
  stride: u32,
  size: Size<u32>,
  format: PixelFormat,
}

pub struct Frame {
  pub size: Size<u32>,
  pub pixels: Vec<u8>,
  pub format: PixelFormat,
}

#[derive(Debug)]
pub enum CaptureConstraint {
  Format,
  Size,
  Stride,
}

#[derive(Clone, Copy)]
pub enum PixelFormat {
  Opaque,
  Premultiplied,
}

pub struct BufferSpec {
  pub offset: i32,
  pub width: i32,
  pub height: i32,
  pub stride: i32,
  pub format: WEnum<wl_shm::Format>,
}

#[derive(Debug)]
pub enum BufferError {
  Format,
  Bounds,
  File(io::Error),
}

impl Pool {
  pub fn new(fd: OwnedFd, size: i32) -> Result<Self, BufferError> {
    let file = File::from(fd);
    let length = checked_length(&file, size)?;

    Ok(Self {
      file,
      size: AtomicU64::new(length),
    })
  }

  pub fn resize(&self, size: i32) -> Result<(), BufferError> {
    let length = checked_length(&self.file, size)?;
    let previous = self.size.load(Ordering::SeqCst);
    (length >= previous)
      .then_some(())
      .ok_or(BufferError::Bounds)?;
    self.size.store(length, Ordering::SeqCst);

    Ok(())
  }

  pub fn buffer(&self, spec: BufferSpec) -> Result<Buffer, BufferError> {
    let format = match spec.format {
      WEnum::Value(wl_shm::Format::Argb8888) => PixelFormat::Premultiplied,
      WEnum::Value(wl_shm::Format::Xrgb8888) => PixelFormat::Opaque,
      WEnum::Value(_) | WEnum::Unknown(_) => return Err(BufferError::Format),
    };

    let width = positive_side(spec.width)?;
    let height = positive_side(spec.height)?;
    let size = Size { width, height };
    let stride = u32::try_from(spec.stride).map_err(|_| BufferError::Bounds)?;
    let offset = u64::try_from(spec.offset).map_err(|_| BufferError::Bounds)?;
    let Ok(bytes) = byte_size(size);
    let rows =
      RowLayout::new(bytes, offset, i64::from(stride)).map_err(|_| BufferError::Bounds)?;
    let Ok(span) = rows.span();
    (span.end <= self.size.load(Ordering::SeqCst))
      .then_some(())
      .ok_or(BufferError::Bounds)?;
    let file = self.file.try_clone().map_err(BufferError::File)?;

    Ok(Buffer {
      file,
      offset,
      stride,
      size,
      format,
    })
  }
}

impl Buffer {
  #[must_use]
  pub const fn size(&self) -> core::result::Result<Size<u32>, console_core_never::Never> {
    Ok(self.size)
  }

  pub fn check_capture(&self, size: Size<u32>) -> Result<(), CaptureConstraint> {
    match self.format {
      PixelFormat::Opaque => {}
      PixelFormat::Premultiplied => return Err(CaptureConstraint::Format),
    }

    (self.size == size)
      .then_some(())
      .ok_or(CaptureConstraint::Size)
  }

  pub fn check_packed_capture(&self, size: Size<u32>) -> Result<(), CaptureConstraint> {
    self.check_capture(size)?;

    (self.stride == size.width.saturating_mul(PIXEL_BYTES))
      .then_some(())
      .ok_or(CaptureConstraint::Stride)
  }

  pub fn write_capture(&self, pixels: &[u8], pitch: u32, at: Point<u32>) -> io::Result<()> {
    let Ok(size) = byte_size(self.size);
    let left_byte = u64::from(at.x).saturating_mul(u64::from(PIXEL_BYTES));
    let right_byte = left_byte.saturating_add(size.width);

    match right_byte.cmp(&u64::from(pitch)) {
      std::cmp::Ordering::Greater => return Err(io::Error::other(CAPTURE_BOUNDS)),
      std::cmp::Ordering::Less | std::cmp::Ordering::Equal => {}
    }

    let start = u64::from(at.y)
      .saturating_mul(u64::from(pitch))
      .saturating_add(left_byte);
    let rows = RowLayout::new(size, start, i64::from(pitch))
      .map_err(|_| io::Error::other(CAPTURE_BOUNDS))?;

    match (
      u64::from(pitch).cmp(&size.width),
      u64::from(self.stride).cmp(&size.width),
    ) {
      (std::cmp::Ordering::Equal, std::cmp::Ordering::Equal) => {
        let Ok(span) = rows.span();
        let Ok(range) = indices(span);
        let scene = pixels
          .get(range)
          .ok_or_else(|| io::Error::other(CAPTURE_BOUNDS))?;

        return self.file.write_all_at(scene, self.offset);
      }
      (std::cmp::Ordering::Less | std::cmp::Ordering::Greater, _)
      | (std::cmp::Ordering::Equal, std::cmp::Ordering::Less | std::cmp::Ordering::Greater) => {}
    }

    let source_rows = rows
      .rows(pixels)
      .map_err(|_| io::Error::other(CAPTURE_BOUNDS))?;
    let mut offset = self.offset;

    for source in source_rows {
      self.file.write_all_at(source, offset)?;
      offset = offset.saturating_add(u64::from(self.stride));
    }

    Ok(())
  }

  pub fn read(&self) -> Result<Frame, io::Error> {
    let row_bytes = self.size.width.saturating_mul(PIXEL_BYTES);
    let mut pixels = frame_pixels(self.size)?;

    match Equality::from(self.stride == row_bytes) {
      Equality::Equal => self.file.read_exact_at(&mut pixels, self.offset)?,
      Equality::Unequal => {
        let Ok(row_length) = index(row_bytes);
        let mut offset = self.offset;

        for row in pixels.chunks_exact_mut(row_length.max(1)) {
          self.file.read_exact_at(row, offset)?;
          offset = offset.saturating_add(u64::from(self.stride));
        }
      }
    }

    Ok(Frame {
      size: self.size,
      pixels,
      format: self.format,
    })
  }
}

const CAPTURE_BOUNDS: &str = "capture exceeds the output bounds";

fn byte_size(size: Size<u32>) -> Result<Size<u64>, Never> {
  Ok(Size {
    width: u64::from(size.width).wrapping_mul(u64::from(PIXEL_BYTES)),
    height: u64::from(size.height),
  })
}

pub fn frame_pixels(size: Size<u32>) -> io::Result<Vec<u8>> {
  let checked = (size.width <= MAX_SIDE && size.height <= MAX_SIDE)
    .then_some(size)
    .ok_or_else(|| io::Error::other("the frame exceeds the pixel budget"))?;
  let row_bytes = checked.width.saturating_mul(PIXEL_BYTES);
  let required = u64::from(row_bytes.saturating_mul(checked.height));
  let limit = 64_u64.saturating_mul(1024).saturating_mul(1024);

  match required.cmp(&limit) {
    std::cmp::Ordering::Greater => {
      return Err(io::Error::other("the frame exceeds the byte budget"));
    }
    std::cmp::Ordering::Less | std::cmp::Ordering::Equal => {}
  }

  let Ok(length) = index(required);
  let mut pixels = Vec::new();
  pixels
    .try_reserve_exact(length.min(64_usize.saturating_mul(1024).saturating_mul(1024)))
    .map_err(io::Error::other)?;
  pixels.resize(length.min(pixels.capacity()), 0);

  Ok(pixels)
}

fn positive_side(raw: i32) -> Result<u32, BufferError> {
  let side = u32::try_from(raw).map_err(|_| BufferError::Bounds)?;
  (1..=MAX_SIDE)
    .contains(&side)
    .then_some(side)
    .ok_or(BufferError::Bounds)
}

fn checked_length(file: &File, raw_size: i32) -> Result<u64, BufferError> {
  let length = u64::try_from(raw_size).map_err(|_| BufferError::Bounds)?;
  let description = run_shared(filesystem::file_metadata(), file).map_err(BufferError::File)?;

  let valid = description.is_file() && (1..=description.len()).contains(&length);
  valid.then_some(length).ok_or(BufferError::Bounds)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn capture_requires_all_source_rows_before_writing() -> io::Result<()> {
    let descriptor =
      rustix::fs::memfd_create("console-capture-test", rustix::fs::MemfdFlags::CLOEXEC)?;
    let buffer = Buffer {
      file: File::from(descriptor),
      offset: 4,
      stride: 8,
      size: Size {
        width: 2,
        height: 2,
      },
      format: PixelFormat::Opaque,
    };
    let initial = [9; 20];
    buffer.file.write_all_at(&initial, 0)?;

    let copied = buffer.write_capture(&[1; 8], 8, Point::default());
    assert!(matches!(copied, Err(_incomplete)));
    let mut observed = [0; 20];
    buffer.file.read_exact_at(&mut observed, 0)?;
    assert_eq!(observed, initial);

    let source = [
      0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2,
    ];
    buffer.write_capture(&source, 8, Point { x: 0, y: 1 })?;
    buffer.file.read_exact_at(&mut observed, 0)?;
    assert_eq!(
      observed,
      [9, 9, 9, 9, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2]
    );

    let cropped = [[0; 4], [3; 4], [3; 4], [0; 4], [0; 4], [4; 4], [4; 4]];
    buffer.write_capture(cropped.as_flattened(), 16, Point { x: 1, y: 0 })?;
    buffer.file.read_exact_at(&mut observed, 0)?;
    assert_eq!(
      observed,
      [9, 9, 9, 9, 3, 3, 3, 3, 3, 3, 3, 3, 4, 4, 4, 4, 4, 4, 4, 4]
    );

    Ok(())
  }

  #[test]
  fn frame_storage_reserves_only_the_checked_extent() -> io::Result<()> {
    let pixels = frame_pixels(Size {
      width: 3,
      height: 2,
    })?;
    let oversized = Size {
      width: MAX_SIDE.saturating_add(1),
      height: 1,
    };

    assert_eq!(pixels, vec![0; 24]);
    let fault = match frame_pixels(oversized) {
      Err(fault) => fault,
      Ok(_pixels) => {
        return Err(io::Error::other(
          "accepted a frame exceeding the pixel budget",
        ));
      }
    };
    assert_eq!(fault.to_string(), "the frame exceeds the pixel budget");

    Ok(())
  }
}
