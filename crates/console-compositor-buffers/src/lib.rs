//! Read shared-memory buffers with positioned reads. A pool may be destroyed
//! independently of its buffers, and a client can truncate its own file.

#![forbid(unsafe_code)]

use console_core_arithmetic::{
  SignedValue, WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract,
};
use console_core_atomic_writes::{filesystem, run_shared};
use console_core_computer_concepts::Equality;
use console_core_geometry::{Bounds, PixelRegions, Point, Rectangle, Size};
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_number_conversion::{index, indices};
use console_core_pixel_buffers::RowLayout;
use std::fs::File;
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
#[cfg(test)]
use std::os::unix::fs::FileExt;
use std::os::unix::fs::MetadataExt;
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

#[doc = "Pin the inode so its number cannot be recycled while a snapshot is held."]
#[doc = "Only packed, whole-file sRGB subsurfaces participate in this cache."]
pub struct SealedSource {
  _pin: File,
  device: u64,
  inode: u64,
  size: Size<u32>,
  format: PixelFormat,
}

impl SealedSource {
  pub fn identify(buffer: &Buffer) -> Result<Option<Self>, Never> {
    const LIMIT: u64 = 16 * 1024 * 1024;
    let bytes = u64::from(buffer.stride).within_limits_multiply(u64::from(buffer.size.height));

    let packed = buffer.size.width.within_limits_multiply(PIXEL_BYTES);

    match (buffer.offset, buffer.stride == packed, bytes) {
      (0, true, ..=LIMIT) => {}
      _ => return Ok(None),
    }

    use console_operating_system_descriptors::memory::{self, Protection};

    match memory::protection(&buffer.file) {
      Ok(Protection::Immutable) => Self::identify_extent(buffer, bytes),
      Ok(Protection::Resizable | Protection::WritableFixedSize | Protection::NoNewWriters) => {
        Ok(None)
      }
      Err(_protection_unknown) => Ok(None),
    }
  }

  fn identify_extent(buffer: &Buffer, bytes: u64) -> Result<Option<Self>, Never> {
    let metadata = match run_shared(filesystem::file_metadata(), &buffer.file) {
      Ok(info) => info,
      Err(_unknown_extent) => return Ok(None),
    };

    match Equality::from(metadata.len() == bytes) {
      Equality::Unequal => return Ok(None),
      Equality::Equal => {}
    }

    Self::identify_with_metadata(buffer, &metadata)
  }

  fn identify_with_metadata(
    buffer: &Buffer,
    metadata: &std::fs::Metadata,
  ) -> Result<Option<Self>, Never> {
    match run_shared(filesystem::read_exact_at(0, &mut [0]), &buffer.file) {
      Ok(()) => {}
      Err(_unreadable_descriptor) => return Ok(None),
    }

    let pin = match buffer.file.try_clone() {
      Ok(file) => file,
      Err(_cannot_pin_inode) => return Ok(None),
    };

    Ok(Some(Self {
      _pin: pin,
      device: metadata.dev(),
      inode: metadata.ino(),
      size: buffer.size,
      format: buffer.format,
    }))
  }
}

#[doc = "One retired frame. Mutable updates never replace a reusable opening."]
#[derive(Default)]
pub struct SparePixels(Option<(SealedSource, Frame)>);

impl SparePixels {
  pub fn retire(
    &mut self,
    source: Option<SealedSource>,
    frame: Option<Frame>,
  ) -> Result<(), Never> {
    match (source, frame) {
      (Some(sealed), Some(pixels)) => self.0 = Some((sealed, pixels)),
      (None, _) | (Some(_), None) => {}
    }

    Ok(())
  }

  pub fn take(&mut self, source: &SealedSource) -> Result<Option<Frame>, Never> {
    let matching = self.0.take_if(|(old, _)| {
      (&old.device, &old.inode, &old.size, &old.format)
        == (&source.device, &source.inode, &source.size, &source.format)
    });

    Ok(matching.map(|(_, frame)| frame))
  }
}

#[derive(Debug)]
pub enum CaptureConstraint {
  Format,
  Size,
  Stride,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PixelFormat {
  Opaque,
  Premultiplied,
}

pub struct BufferSpec {
  pub offset: i32,
  pub width: i32,
  pub height: i32,
  pub stride: i32,
  pub format: PixelFormat,
}

#[derive(Debug)]
pub enum BufferError {
  Format,
  Bounds,
  File(io::Error),
}

impl Frame {
  #[doc = "An XRGB source with all padding bytes set is also valid opaque ARGB."]
  pub fn opaque_pixels(&self) -> Result<Option<&[u8]>, Never> {
    let opaque = self.pixels.chunks(4096).all(|block| {
      let mask = block
        .as_chunks::<4>()
        .0
        .iter()
        .fold(u32::MAX, |mask, pixel| mask & u32::from_le_bytes(*pixel));

      mask & 0xff00_0000 == 0xff00_0000
    });

    Ok(opaque.then_some(self.pixels.as_slice()))
  }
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
    let format = spec.format;
    let width = positive_side(spec.width)?;
    let height = positive_side(spec.height)?;
    let size = Size { width, height };
    let stride = u32::try_from(spec.stride).map_err(|_| BufferError::Bounds)?;
    let offset = u64::try_from(spec.offset).map_err(|_| BufferError::Bounds)?;
    let Ok(bytes) = byte_size(size);
    let file = self.buffer_file(stride, offset, bytes)?;

    Ok(Buffer {
      file,
      offset,
      stride,
      size,
      format,
    })
  }

  fn buffer_file(&self, stride: u32, offset: u64, bytes: Size<u64>) -> Result<File, BufferError> {
    let rows =
      RowLayout::new(bytes, offset, i64::from(stride)).map_err(|_| BufferError::Bounds)?;
    let Ok(span) = rows.span();
    (span.end <= self.size.load(Ordering::SeqCst))
      .then_some(())
      .ok_or(BufferError::Bounds)?;
    self.file.try_clone().map_err(BufferError::File)
  }
}

impl Buffer {
  #[must_use]
  pub const fn size(&self) -> core::result::Result<Size<u32>, console_core_never::Never> {
    Ok(self.size)
  }

  pub fn packed_opaque(&self, extent: Size<u32>) -> Result<Option<(BorrowedFd<'_>, u64)>, Never> {
    Ok(match self.check_packed_capture(extent) {
      Ok(()) => Some((self.file.as_fd(), self.offset)),
      Err(CaptureConstraint::Format | CaptureConstraint::Size | CaptureConstraint::Stride) => {
        None
      }
    })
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

    (self.stride == size.width.within_limits_multiply(PIXEL_BYTES))
      .then_some(())
      .ok_or(CaptureConstraint::Stride)
  }

  #[doc = "Normalize unused X bytes before sharing pixels with another client."]
  #[doc = "Stream packed output in bounded blocks, even for a 64 MiB image."]
  pub fn write_opaque_frame(&self, frame: &Frame) -> io::Result<()> {
    let pitch = self.write_pitch(frame)?;

    let Ok(normalized) = frame.opaque_pixels();

    match normalized {
      Some(pixels) => return self.write_capture(pixels, pitch, Point::default()),
      None => {}
    }

    let mut block = [[0_u8; 4]; 8192];
    let (pixels, _) = frame.pixels.as_chunks::<4>();
    let Ok(capacity) = console_core_number_conversion::fixed_index(block.len());
    let Ok((columns, step)) = self.write_columns(pitch, capacity);
    let Ok(span) = index(columns);
    let mut offset = self.offset;

    for source in pixels.chunks(span.max(1)) {
      self.write_chunks(&mut block, offset, source)?;
      offset = offset.within_limits_add(step);
    }

    Ok(())
  }

  fn write_pitch(&self, frame: &Frame) -> io::Result<u32> {
    let pitch = self.size.width.within_limits_multiply(PIXEL_BYTES);
    let Ok(length) = index(u64::from(pitch).within_limits_multiply(u64::from(self.size.height)));

    match Equality::from(
      (&self.size, &frame.format, &frame.pixels.len())
        == (&frame.size, &PixelFormat::Opaque, &length),
    ) {
      Equality::Equal => {}
      Equality::Unequal => return Err(io::Error::other(CAPTURE_BOUNDS)),
    }

    Ok(pitch)
  }

  fn write_columns(&self, pitch: u32, capacity: u64) -> core::result::Result<(u64, u64), Never> {
    Ok(match Equality::from(pitch == self.stride) {
      Equality::Equal => (
        capacity,
        capacity.within_limits_multiply(u64::from(PIXEL_BYTES)),
      ),
      Equality::Unequal => (u64::from(self.size.width), u64::from(self.stride)),
    })
  }

  fn write_chunks(
    &self,
    block: &mut [[u8; 4]; 8192],
    offset: u64,
    source: &[[u8; 4]],
  ) -> io::Result<()> {
    let target = block
      .get_mut(..source.len())
      .ok_or_else(|| io::Error::other(CAPTURE_BOUNDS))?;

    for (pixel, sample) in target.iter_mut().zip(source) {
      *pixel = (u32::from_le_bytes(*sample) | 0xff00_0000).to_le_bytes();
    }

    run_shared(
      filesystem::write_all_at(offset, target.as_flattened()),
      &self.file,
    )?;
    Ok(())
  }

  #[doc = "Scale into cache-sized bands with a common sampling origin. Every"]
  #[doc = "write starts at a complete row, including the final short band."]
  pub fn write_scaled_frame(&self, frame: &Frame) -> io::Result<()> {
    use console_core_geometry::Bounds;
    use console_core_picture_scaling::{CompositeSource, SourceAlpha, composite_nearest};
    use console_core_pixel_buffers::PixelTarget;
    use console_core_screen_orientation::PictureTransform;

    let Size { width, height } = self.size;
    let (stride, rows, mut scratch) = self.scaling_buffer(frame)?;

    let image = CompositeSource {
      pixels: &frame.pixels,
      size: frame.size,
      transform: PictureTransform::NORMAL,
      crop: None,
      alpha: SourceAlpha::Opaque,
    };
    let Ok(step) = index(rows);

    for top in (0..height).step_by(step.max(1)) {
      let count = rows.min(height.within_limits_subtract(top));
      let Ok(length) = index(stride.within_limits_multiply(count));
      let band = scratch
        .get_mut(..length)
        .ok_or_else(|| io::Error::other(CAPTURE_BOUNDS))?;
      let destination = PixelTarget {
        bytes: band,
        size: Size {
          width,
          height: count,
        },
        stride,
      };
      let placement = Bounds {
        x0: 0,
        y0: i64::from(top).within_limits_reverse_sign(),
        x1: i64::from(width),
        y1: i64::from(height.within_limits_subtract(top)),
      };
      let clip = Bounds {
        x0: 0,
        y0: 0,
        x1: width,
        y1: count,
      };
      composite_nearest(image, destination, placement, clip)
        .map_err(|_| io::Error::other(CAPTURE_BOUNDS))?;
      let offset = self
        .offset
        .within_limits_add(u64::from(stride).within_limits_multiply(u64::from(top)));
      run_shared(filesystem::write_all_at(offset, band), &self.file)?;
    }

    Ok(())
  }

  fn scaling_buffer(&self, frame: &Frame) -> io::Result<(u32, u32, Vec<u8>)> {
    let Size { width, height } = self.size;
    let stride = self.write_stride(frame, width)?;
    let rows = 131_072_u32.wrapping_div(stride.max(1)).max(1).min(height);
    let scratch = frame_pixels(Size {
      width,
      height: rows,
    })?;
    Ok((stride, rows, scratch))
  }

  fn write_stride(&self, frame: &Frame, width: u32) -> io::Result<u32> {
    let stride = width.within_limits_multiply(PIXEL_BYTES);
    let valid =
      (&self.stride, &frame.format, stride > 0) == (&stride, &PixelFormat::Opaque, true);

    match Equality::from(valid) {
      Equality::Equal => {}
      Equality::Unequal => return Err(io::Error::other(CAPTURE_BOUNDS)),
    }

    Ok(stride)
  }

  pub fn write_capture(&self, pixels: &[u8], pitch: u32, at: Point<u32>) -> io::Result<()> {
    let Ok(size) = byte_size(self.size);
    let left_byte = Self::write_left_byte(pitch, at, size)?;

    let start = u64::from(at.y)
      .within_limits_multiply(u64::from(pitch))
      .within_limits_add(left_byte);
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

        return run_shared(filesystem::write_all_at(self.offset, scene), &self.file);
      }
      (std::cmp::Ordering::Less | std::cmp::Ordering::Greater, _)
      | (std::cmp::Ordering::Equal, std::cmp::Ordering::Less | std::cmp::Ordering::Greater) => {}
    }

    self.write_rows(pixels, &rows)
  }

  fn write_left_byte(pitch: u32, at: Point<u32>, size: Size<u64>) -> io::Result<u64> {
    let left_byte = u64::from(at.x).within_limits_multiply(u64::from(PIXEL_BYTES));
    let right_byte = left_byte.within_limits_add(size.width);

    match right_byte.cmp(&u64::from(pitch)) {
      std::cmp::Ordering::Greater => return Err(io::Error::other(CAPTURE_BOUNDS)),
      std::cmp::Ordering::Less | std::cmp::Ordering::Equal => {}
    }

    Ok(left_byte)
  }

  fn write_rows(&self, pixels: &[u8], rows: &RowLayout) -> io::Result<()> {
    let source_rows = rows
      .rows(pixels)
      .map_err(|_| io::Error::other(CAPTURE_BOUNDS))?;
    let mut offset = self.offset;

    for source in source_rows {
      run_shared(filesystem::write_all_at(offset, source), &self.file)?;
      offset = offset.within_limits_add(u64::from(self.stride));
    }

    Ok(())
  }

  pub fn read(&self) -> Result<Frame, io::Error> {
    let mut pixels = frame_pixels(self.size)?;
    self.read_full_into(&mut pixels)?;

    Ok(Frame {
      size: self.size,
      pixels,
      format: self.format,
    })
  }

  /// A failed in-place read can leave a partial image. Drop that image so
  /// neither presentation nor a later repair can reuse incomplete pixels.
  pub fn read_into(
    &self,
    slot: &mut Option<Frame>,
    damage: Option<PixelRegions>,
  ) -> Result<Option<PixelRegions>, io::Error> {
    let row_bytes = self.size.width.within_limits_multiply(PIXEL_BYTES);
    let expected = u64::from(row_bytes).within_limits_multiply(u64::from(self.size.height));
    let Ok(reusable) = self.read_reusable(slot, expected);

    match reusable {
      Equality::Unequal => {
        let frame = self.read()?;
        *slot = Some(frame);
        Ok(None)
      }
      Equality::Equal => {
        let mut target = slot
          .take()
          .ok_or_else(|| io::Error::other(CAPTURE_BOUNDS))?;
        let Ok(clipped) = damage
          .reject(|_| target.format != self.format)
          .map(|regions| clip_damage(regions, self.size))
          .transpose()
          .map(Option::flatten);

        self.read_clipped(&mut target, clipped)?;
        *slot = Some(target);
        Ok(clipped)
      }
    }
  }

  fn read_reusable(
    &self,
    slot: &mut Option<Frame>,
    expected: u64,
  ) -> core::result::Result<Equality, Never> {
    let Ok(expected_len) = index(expected);
    Ok(match slot.as_ref() {
      Some(existing) => {
        Equality::from((&existing.size, &existing.pixels.len()) == (&self.size, &expected_len))
      }
      None => Equality::Unequal,
    })
  }

  fn read_clipped(&self, target: &mut Frame, clipped: Option<PixelRegions>) -> io::Result<()> {
    match clipped {
      Some(regions) => {
        let Ok(parts) = regions.parts();
        for bounds in parts {
          let Ok(origin) = bounds.top_left();
          let Ok(size) = bounds.size();
          self.read_region_into(&mut target.pixels, Rectangle { origin, size })?;
        }
      }
      None => {
        self.read_full_into(&mut target.pixels)?;
        target.format = self.format;
      }
    }
    Ok(())
  }

  fn read_full_into(&self, pixels: &mut [u8]) -> Result<(), io::Error> {
    let row_bytes = self.size.width.within_limits_multiply(PIXEL_BYTES);

    match Equality::from(self.stride == row_bytes) {
      Equality::Equal => run_shared(filesystem::read_exact_at(self.offset, pixels), &self.file)?,
      Equality::Unequal => {
        let Ok(row_length) = index(row_bytes);
        let mut offset = self.offset;

        for row in pixels.chunks_exact_mut(row_length.max(1)) {
          run_shared(filesystem::read_exact_at(offset, row), &self.file)?;
          offset = offset.within_limits_add(u64::from(self.stride));
        }
      }
    }

    Ok(())
  }

  fn read_region_into(&self, pixels: &mut [u8], rect: Rectangle<u32>) -> Result<(), io::Error> {
    let row_bytes = self.size.width.within_limits_multiply(PIXEL_BYTES);
    let span_bytes = rect.size.width.within_limits_multiply(PIXEL_BYTES);

    match Equality::from((self.stride, span_bytes) == (row_bytes, row_bytes)) {
      Equality::Equal => self.read_row_bytes(pixels, rect, row_bytes),
      Equality::Unequal => {
        let x_bytes = u64::from(rect.origin.x).within_limits_multiply(u64::from(PIXEL_BYTES));
        let span_u64 = u64::from(span_bytes);
        let row_u64 = u64::from(row_bytes);
        let stride_u64 = u64::from(self.stride);
        let mut dst_row = u64::from(rect.origin.y).within_limits_multiply(row_u64);
        let mut src_row = self
          .offset
          .within_limits_add(u64::from(rect.origin.y).within_limits_multiply(stride_u64));

        for _ in 0..rect.size.height {
          let dst_start = dst_row.within_limits_add(x_bytes);
          let dst_end = dst_start.within_limits_add(span_u64);
          let Ok(start) = index(dst_start);
          let Ok(end) = index(dst_end);
          let slice = pixels
            .get_mut(start..end)
            .ok_or_else(|| io::Error::other(CAPTURE_BOUNDS))?;
          let src_offset = src_row.within_limits_add(x_bytes);
          run_shared(filesystem::read_exact_at(src_offset, slice), &self.file)?;
          dst_row = dst_row.within_limits_add(row_u64);
          src_row = src_row.within_limits_add(stride_u64);
        }

        Ok(())
      }
    }
  }

  fn read_row_bytes(
    &self,
    pixels: &mut [u8],
    rect: Rectangle<u32>,
    row_bytes: u32,
  ) -> Result<(), io::Error> {
    let band_start = u64::from(rect.origin.y).within_limits_multiply(u64::from(row_bytes));
    let band_len = u64::from(rect.size.height).within_limits_multiply(u64::from(row_bytes));
    let band_end = band_start.within_limits_add(band_len);
    let Ok(start) = index(band_start);
    let Ok(end) = index(band_end);
    let slice = pixels
      .get_mut(start..end)
      .ok_or_else(|| io::Error::other(CAPTURE_BOUNDS))?;
    let file_offset = self.offset.within_limits_add(band_start);
    run_shared(filesystem::read_exact_at(file_offset, slice), &self.file)?;

    Ok(())
  }
}

fn clip_damage(damage: PixelRegions, size: Size<u32>) -> Result<Option<PixelRegions>, Never> {
  let Ok(frame) = Bounds::new(0, 0, size.width, size.height);
  damage.clipped(frame)
}

const CAPTURE_BOUNDS: &str = "capture exceeds the output bounds";

fn byte_size(size: Size<u32>) -> Result<Size<u64>, Never> {
  Ok(Size {
    width: u64::from(size.width).wrapping_mul(u64::from(PIXEL_BYTES)),
    height: u64::from(size.height),
  })
}

pub fn frame_pixels(size: Size<u32>) -> io::Result<Vec<u8>> {
  let checked = matches!((size.width, size.height), (..=MAX_SIDE, ..=MAX_SIDE))
    .then_some(size)
    .ok_or_else(|| io::Error::other("the frame exceeds the pixel budget"))?;
  let row_bytes = checked.width.within_limits_multiply(PIXEL_BYTES);
  let required = u64::from(row_bytes.within_limits_multiply(checked.height));
  let limit = 64_u64
    .within_limits_multiply(1024)
    .within_limits_multiply(1024);

  match required.cmp(&limit) {
    std::cmp::Ordering::Greater => {
      return Err(io::Error::other("the frame exceeds the byte budget"));
    }
    std::cmp::Ordering::Less | std::cmp::Ordering::Equal => {}
  }

  let Ok(length) = index(required);
  let mut pixels = Vec::new();
  pixels
    .try_reserve_exact(
      length.min(
        64_usize
          .within_limits_multiply(1024)
          .within_limits_multiply(1024),
      ),
    )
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

  let valid = matches!(
    (
      description.is_file(),
      (1..=description.len()).contains(&length)
    ),
    (true, true)
  );
  valid.then_some(length).ok_or(BufferError::Bounds)
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply};

  #[test]
  fn only_the_same_immutable_pixels_and_layout_can_reuse_a_snapshot() -> io::Result<()> {
    let descriptor = console_operating_system_descriptors::memory::sealable("panel")?;
    let mut buffer = Buffer {
      file: File::from(descriptor),
      offset: 0,
      stride: 4,
      size: Size {
        width: 1,
        height: 2,
      },
      format: PixelFormat::Premultiplied,
    };
    let (source, frame) = prepare_frame(&buffer)?;
    let allocation = frame.pixels.as_ptr();
    let mut spare = SparePixels::default();
    let Ok(()) = spare.retire(source, Some(frame));
    let second = console_operating_system_descriptors::memory::sealable("other")?;
    let original = core::mem::replace(&mut buffer.file, File::from(second));
    buffer.file.write_all_at(&[9; 8], 0)?;
    console_operating_system_descriptors::memory::freeze(&buffer.file)?;
    check_original(&mut buffer, allocation, &mut spare, &original)
  }

  #[cfg(test)]
  fn prepare_frame(buffer: &Buffer) -> io::Result<(Option<SealedSource>, Frame)> {
    buffer.file.write_all_at(&[1, 2, 3, 4, 5, 6, 7, 8], 0)?;
    console_operating_system_descriptors::memory::fix_size(&buffer.file)?;
    let Ok(unsealed) = SealedSource::identify(buffer);
    assert!(unsealed.is_none());
    console_operating_system_descriptors::memory::freeze(&buffer.file)?;
    let Ok(source) = SealedSource::identify(buffer);
    let frame = buffer.read()?;
    Ok((source, frame))
  }

  #[cfg(test)]
  fn check_original(
    buffer: &mut Buffer,
    allocation: *const u8,
    spare: &mut SparePixels,
    original: &File,
  ) -> io::Result<()> {
    let Ok(other) = SealedSource::identify(buffer);
    let second_source = other.ok_or_else(|| io::Error::other("sealed second file"))?;
    let Ok(different_file) = spare.take(&second_source);
    assert!(different_file.is_none());
    let duplicate = original.try_clone()?;
    buffer.file = duplicate;
    buffer.offset = 1;
    let Ok(offset) = SealedSource::identify(buffer);
    assert!(offset.is_none());
    buffer.offset = 0;
    buffer.stride = 8;
    let Ok(padded) = SealedSource::identify(buffer);
    assert!(padded.is_none());
    buffer.stride = 4;
    buffer.format = PixelFormat::Opaque;
    let Ok(changed) = SealedSource::identify(buffer);
    let opaque = changed.ok_or_else(|| io::Error::other("sealed opaque view"))?;
    let Ok(different_format) = spare.take(&opaque);
    assert!(different_format.is_none());
    buffer.format = PixelFormat::Premultiplied;
    let Ok(same) = SealedSource::identify(buffer);
    let matching = same.ok_or_else(|| io::Error::other("sealed duplicate"))?;
    let Ok(hit) = spare.take(&matching);
    let reused = hit.ok_or_else(|| io::Error::other("matching immutable buffer"))?;
    assert_eq!(reused.pixels.as_ptr(), allocation);
    assert_eq!(reused.pixels, [1, 2, 3, 4, 5, 6, 7, 8]);
    Ok(())
  }

  fn reuse(buffer: &Buffer, spare: &mut SparePixels) -> io::Result<()> {
    let Ok(identified) = SealedSource::identify(buffer);
    let source = identified.ok_or_else(|| io::Error::other("expected sealed source"))?;
    let Ok(hit) = spare.take(&source);
    let frame = hit.ok_or_else(|| io::Error::other("expected matching frame"))?;
    let Ok(()) = spare.retire(Some(source), Some(std::hint::black_box(frame)));

    Ok(())
  }

  fn record_sample<T>(
    sample: io::Result<T>,
    failure: &std::cell::Cell<Option<io::Error>>,
  ) -> Result<(), Never> {
    match sample {
      Ok(value) => drop(std::hint::black_box(value)),
      Err(fault) => failure.set(Some(fault)),
    }

    Ok(())
  }

  #[test]
  #[ignore = "opt-in Criterion benchmark of first-frame shared memory imports"]
  #[cfg_attr(
    dylint_lib = "explicit047_no_captured_permission",
    expect(
      explicit047_no_captured_permission,
      reason = "Criterion owns the iteration callback and supplies no argument for the retained allocation"
    )
  )]
  fn benchmark_panel_buffer() -> io::Result<()> {
    use console_core_time::Duration;
    use criterion::{BenchmarkId, Criterion};
    use std::hint::black_box;

    let mut runner = Criterion::default()
      .without_plots()
      .sample_size(30)
      .warm_up_time(Duration::from_millis(300))
      .measurement_time(Duration::from_secs(2));
    let mut group = runner.benchmark_group("panel_buffer");

    for (name, width, height) in [("headless", 744_u32, 352), ("handheld", 2380, 1200)] {
      let fd = console_operating_system_descriptors::memory::sealable("panel-benchmark")?;
      let buffer = Buffer {
        file: File::from(fd),
        offset: 0,
        stride: width.within_limits_multiply(PIXEL_BYTES),
        size: Size { width, height },
        format: PixelFormat::Premultiplied,
      };
      let mut spare = benchmark_panel_buffer_for_height(&buffer)?;
      let failure = std::cell::Cell::new(None);
      let _fresh = group.bench_function(BenchmarkId::new("fresh", name), |bench| {
        bench.iter(|| {
          let Ok(()) = record_sample(buffer.read(), &failure);
        })
      });
      let _sealed = group.bench_function(BenchmarkId::new("sealed", name), |bench| {
        bench.iter(|| {
          let Ok(()) = record_sample(reuse(black_box(&buffer), &mut spare), &failure);
        })
      });

      match failure.take() {
        Some(fault) => return Err(fault),
        None => {}
      }
    }

    group.finish();
    Ok(())
  }

  #[cfg(test)]
  fn benchmark_panel_buffer_for_height(buffer: &Buffer) -> io::Result<SparePixels> {
    let pixels = frame_pixels(buffer.size)?;
    buffer.file.write_all_at(&pixels, 0)?;
    let mut spare = SparePixels::default();
    console_operating_system_descriptors::memory::freeze(&buffer.file)?;
    let Ok(source) = SealedSource::identify(buffer);
    let initial = buffer.read()?;
    let Ok(()) = spare.retire(source, Some(initial));
    Ok(spare)
  }

  #[test]
  fn scaling_across_bands_preserves_the_sample_origin_and_file_offset() -> io::Result<()> {
    let descriptor = console_operating_system_descriptors::memory::anonymous("scaled-capture")?;
    let buffer = Buffer {
      file: File::from(descriptor),
      offset: 7,
      stride: 2048,
      size: Size {
        width: 512,
        height: 131,
      },
      format: PixelFormat::Opaque,
    };
    let frame = Frame {
      size: Size {
        width: 3,
        height: 7,
      },
      format: PixelFormat::Opaque,
      pixels: (0_u8..21).flat_map(|sample| [sample, 2, 3, 0]).collect(),
    };
    buffer.write_scaled_frame(&frame)?;
    let actual = buffer.read()?;

    for (y, row) in (0_u32..).zip(actual.pixels.chunks_exact(2048)) {
      for (x, &[blue, green, red, alpha]) in (0_u32..).zip(row.as_chunks::<4>().0) {
        let expected = y
          .within_limits_multiply(7)
          .wrapping_div(131)
          .within_limits_multiply(3)
          .within_limits_add(x.within_limits_multiply(3).wrapping_div(512));
        assert_eq!(u32::from(blue), expected);
        assert_eq!([green, red, alpha], [2, 3, 255]);
      }
    }

    Ok(())
  }

  #[test]
  fn opaque_capture_normalizes_padding_and_preserves_the_destination_stride() -> io::Result<()> {
    for (stride, padding) in [(12, 255), (15, 255), (12, 0), (15, 0x55)] {
      let descriptor = console_operating_system_descriptors::memory::anonymous("opaque-capture")?;
      let buffer = Buffer {
        file: File::from(descriptor),
        offset: 2,
        stride,
        size: Size {
          width: 3,
          height: 2731,
        },
        format: PixelFormat::Opaque,
      };
      let mut expected = vec![0x76; 41_000];
      let mut frame = check_write_all_at(stride, padding, &buffer, &mut expected)?;

      buffer.write_opaque_frame(&frame)?;
      let mut actual = vec![0; 41_000];
      buffer.file.read_exact_at(&mut actual, 0)?;
      assert_eq!(actual, expected);
      let _last = frame.pixels.pop();
      assert!(matches!(buffer.write_opaque_frame(&frame), Err(_short)));
    }

    Ok(())
  }

  #[cfg(test)]
  fn check_write_all_at(
    stride: u32,
    padding: u8,
    buffer: &Buffer,
    expected: &mut Vec<u8>,
  ) -> io::Result<Frame> {
    buffer.file.write_all_at(expected, 0)?;
    let mut frame = Frame {
      size: buffer.size,
      format: PixelFormat::Opaque,
      pixels: [1, 2, 3, 255].repeat(8193),
    };
    let last = frame
      .pixels
      .last_mut()
      .ok_or_else(|| io::Error::other("no pixels"))?;
    *last = padding;
    let Ok(normalized) = frame.opaque_pixels();
    assert_eq!(normalized.is_some(), padding == 255);
    let Ok(pitch) = index(stride);
    let rows = expected
      .get_mut(2..)
      .ok_or_else(|| io::Error::other("no rows"))?;

    for row in rows.chunks_mut(pitch.max(1)).take(2731) {
      for pixel in row.as_chunks_mut::<4>().0.iter_mut().take(3) {
        *pixel = [1, 2, 3, 255];
      }
    }

    Ok(frame)
  }

  #[test]
  fn two_clipped_columns_leave_the_middle_pixels_intact() -> io::Result<()> {
    let descriptor = console_operating_system_descriptors::memory::anonymous("console-columns")?;
    let buffer = Buffer {
      file: File::from(descriptor),
      offset: 0,
      stride: 16,
      size: Size {
        width: 4,
        height: 2,
      },
      format: PixelFormat::Opaque,
    };
    buffer.file.write_all_at(&[9; 32], 0)?;
    let mut slot = Some(Frame {
      size: buffer.size,
      pixels: vec![1; 32],
      format: buffer.format,
    });
    let Ok(left) = Bounds::new(0, 0, 1, 2);
    let Ok(right) = Bounds::new(3, 0, u32::MAX, u32::MAX);
    let damage = PixelRegions::Pair([left, right]);
    let applied = buffer.read_into(&mut slot, Some(damage))?;
    let Ok(clipped) = Bounds::new(3, 0, 4, 2);
    assert_eq!(applied, Some(PixelRegions::Pair([left, clipped])));
    let frame = slot.ok_or_else(|| io::Error::other("missing updated frame"))?;
    assert_eq!(
      frame.pixels,
      [[9; 4], [1; 4], [1; 4], [9; 4]].repeat(2).concat()
    );
    Ok(())
  }

  #[test]
  fn short_second_read_invalidates_the_partial_frame_until_full_recovery() -> io::Result<()> {
    let descriptor =
      console_operating_system_descriptors::memory::anonymous("console-short-read")?;
    let buffer = Buffer {
      file: File::from(descriptor),
      offset: 0,
      stride: 4,
      size: Size {
        width: 1,
        height: 3,
      },
      format: PixelFormat::Opaque,
    };
    buffer.file.write_all_at(&[1; 12], 0)?;
    let mut slot = Some(buffer.read()?);
    buffer.file.set_len(4)?;
    buffer.file.write_all_at(&[2; 4], 0)?;
    let Ok(first) = Bounds::new(0, 0, 1, 1);
    let Ok(last) = Bounds::new(0, 2, 1, 3);
    let damage = Some(PixelRegions::Pair([first, last]));
    assert!(buffer.read_into(&mut slot, damage).is_err());
    assert!(slot.is_none());

    buffer.file.write_all_at(&[3; 12], 0)?;
    let applied = buffer.read_into(&mut slot, damage)?;
    assert_eq!(applied, None);
    let frame = slot.ok_or_else(|| io::Error::other("missing recovered frame"))?;
    assert_eq!(frame.pixels, [3; 12]);
    Ok(())
  }

  #[test]
  fn changing_pixel_format_refreshes_pixels_outside_partial_damage() -> io::Result<()> {
    let descriptor =
      console_operating_system_descriptors::memory::anonymous("console-format-change")?;
    let buffer = Buffer {
      file: File::from(descriptor),
      offset: 0,
      stride: 8,
      size: Size {
        width: 2,
        height: 2,
      },
      format: PixelFormat::Premultiplied,
    };
    let pixels = [0x33, 0x66, 0xaa, 0xff].repeat(4);
    buffer.file.write_all_at(&pixels, 0)?;
    let mut slot = Some(Frame {
      size: buffer.size,
      pixels: [0x33, 0x66, 0xaa, 0x00].repeat(4),
      format: PixelFormat::Opaque,
    });
    let damage = Rectangle {
      origin: Point { x: 0, y: 0 },
      size: Size {
        width: 1,
        height: 1,
      },
    };

    let Ok(bounds) = damage.bounds();
    let refreshed_damage = buffer.read_into(&mut slot, Some(PixelRegions::One(bounds)))?;
    assert_eq!(refreshed_damage, None);
    let frame = slot.ok_or_else(|| io::Error::other("missing refreshed frame"))?;
    assert!(matches!(frame.format, PixelFormat::Premultiplied));
    assert_eq!(frame.pixels, pixels);

    Ok(())
  }

  #[test]
  fn capture_requires_all_source_rows_before_writing() -> io::Result<()> {
    let descriptor =
      console_operating_system_descriptors::memory::anonymous("console-capture-test")?;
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
    let mut observed = prepare_observed(&buffer, initial)?;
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

  #[cfg(test)]
  fn prepare_observed(buffer: &Buffer, initial: [u8; 20]) -> io::Result<[u8; 20]> {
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
    Ok(observed)
  }

  #[test]
  fn frame_storage_reserves_only_the_checked_extent() -> io::Result<()> {
    let pixels = frame_pixels(Size {
      width: 3,
      height: 2,
    })?;
    let oversized = Size {
      width: MAX_SIDE.within_limits_add(1),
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
