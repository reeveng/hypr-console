//! Shared-memory buffers in the compositor's four-byte pixel formats.

use std::io;

use console_core_geometry::Size;
use console_core_never::Never;

use crate::client::protocol::{wl_buffer, wl_shm, wl_shm_pool};
use crate::client::{Dispatch, QueueHandle};
use crate::memory::Shared;

const PIXEL_BYTES: u32 = 4;

struct Objects {
  buffer: wl_buffer::WlBuffer,
  pool: wl_shm_pool::WlShmPool,
}

impl Drop for Objects {
  fn drop(&mut self) {
    self.buffer.destroy();
    self.pool.destroy();
  }
}

pub struct PreparedFrame {
  size: Size<u32>,
  memory: Shared,
}

impl PreparedFrame {
  pub fn size(&self) -> Result<Size<u32>, Never> {
    Ok(self.size)
  }

  pub fn paint(
    size: Size<u32>,
    paint: impl FnOnce(&mut [u8]) -> Result<(), Never>,
  ) -> io::Result<Self> {
    let dimensions = Dimensions::new(size)?;
    let memory = crate::memory::LocalSharedMemory::run(Shared::of(dimensions.bytes))?;
    let mut pixels = memory.allocate_pixels()?;
    let Ok(()) = paint(&mut pixels);
    crate::memory::LocalSharedMemory::run(memory.write_pixels(&pixels))?;

    Ok(Self { size, memory })
  }
}

struct Dimensions {
  size: Size<u32>,
  stride: u32,
  bytes: u64,
}

impl Dimensions {
  fn new(size: Size<u32>) -> io::Result<Self> {
    let stride = size
      .width
      .checked_mul(PIXEL_BYTES)
      .ok_or(io::ErrorKind::InvalidInput)?;
    Ok(Self {
      size,
      stride,
      bytes: u64::from(stride)
        .saturating_mul(u64::from(size.height))
        .max(u64::from(PIXEL_BYTES)),
    })
  }
}

pub struct ShmBuffer {
  objects: Objects,
  memory: Shared,
  pixels: Option<Vec<u8>>,
  scratch_contents: ScratchContents,
  stride: u32,
}

#[derive(Default)]
pub struct PaintScratch(Vec<u8>);

pub enum PaintStart {
  #[doc = "Begin with transparent pixels without reading the previous frame."]
  Blank,
  #[doc = "Begin with the last pixels painted into this buffer, or transparent pixels for a new buffer."]
  Previous,
}

enum ScratchContents {
  Empty,
  Published,
}

enum ScratchInput<'a> {
  Blank,
  Heap(&'a [u8]),
  Shared,
}

impl PaintScratch {
  fn paint<State>(
    &mut self,
    memory: &Shared,
    input: ScratchInput<'_>,
    state: &mut State,
    paint: impl FnOnce(&mut State, &mut [u8]) -> Result<(), Never>,
  ) -> io::Result<()> {
    memory.resize_pixels(&mut self.0)?;

    match input {
      ScratchInput::Blank => self.0.fill(0),
      ScratchInput::Heap(pixels) => {
        self.0.clear();
        self.0.extend_from_slice(pixels);
      }
      ScratchInput::Shared => {
        crate::memory::LocalSharedMemory::run(memory.read_pixels_at(&mut self.0, 0))?
      }
    }

    let Ok(()) = paint(state, &mut self.0);

    crate::memory::LocalSharedMemory::run(memory.write_pixels(&self.0))
  }
}

impl ShmBuffer {
  pub fn new<State>(
    shm: &wl_shm::WlShm,
    hand: &QueueHandle<State>,
    size: Size<u32>,
    format: wl_shm::Format,
  ) -> io::Result<Self>
  where
    State: Dispatch<wl_shm_pool::WlShmPool, ()> + Dispatch<wl_buffer::WlBuffer, ()> + 'static,
  {
    crate::memory::LocalSharedMemory::run(Self::allocate(shm, hand, size, format))
  }

  #[must_use]
  pub fn allocate<State, Memory: crate::memory::SharedMemory>(
    shm: &wl_shm::WlShm,
    hand: &QueueHandle<State>,
    size: Size<u32>,
    format: wl_shm::Format,
  ) -> impl crate::Effect<Self, io::Error, Memory>
  where
    State: Dispatch<wl_shm_pool::WlShmPool, ()> + Dispatch<wl_buffer::WlBuffer, ()> + 'static,
  {
    move |memory: &mut Memory| {
      let dimensions = Dimensions::new(size)?;
      let _length = i32::try_from(dimensions.bytes).map_err(|_| io::ErrorKind::InvalidInput)?;
      let shared = crate::Effect::run(Shared::of(dimensions.bytes), memory)?;

      Self::from_memory(shm, hand, dimensions, format, shared)
    }
  }

  pub(crate) fn prepared<State>(
    shm: &wl_shm::WlShm,
    hand: &QueueHandle<State>,
    prepared: &PreparedFrame,
  ) -> io::Result<Self>
  where
    State: Dispatch<wl_shm_pool::WlShmPool, ()> + Dispatch<wl_buffer::WlBuffer, ()> + 'static,
  {
    let dimensions = Dimensions::new(prepared.size)?;
    let memory = crate::memory::LocalSharedMemory::run(prepared.memory.duplicate())?;

    Self::from_memory(shm, hand, dimensions, wl_shm::Format::Argb8888, memory)
  }

  pub fn import_prepared<State>(
    shm: &wl_shm::WlShm,
    hand: &QueueHandle<State>,
    prepared: PreparedFrame,
  ) -> io::Result<Self>
  where
    State: Dispatch<wl_shm_pool::WlShmPool, ()> + Dispatch<wl_buffer::WlBuffer, ()> + 'static,
  {
    let dimensions = Dimensions::new(prepared.size)?;

    Self::from_memory(
      shm,
      hand,
      dimensions,
      wl_shm::Format::Argb8888,
      prepared.memory,
    )
  }

  fn from_memory<State>(
    shm: &wl_shm::WlShm,
    hand: &QueueHandle<State>,
    dimensions: Dimensions,
    format: wl_shm::Format,
    memory: Shared,
  ) -> io::Result<Self>
  where
    State: Dispatch<wl_shm_pool::WlShmPool, ()> + Dispatch<wl_buffer::WlBuffer, ()> + 'static,
  {
    let Dimensions {
      size,
      stride,
      bytes,
    } = dimensions;
    let length = i32::try_from(bytes).map_err(|_| io::ErrorKind::InvalidInput)?;
    let width = i32::try_from(size.width).map_err(|_| io::ErrorKind::InvalidInput)?;
    let height = i32::try_from(size.height).map_err(|_| io::ErrorKind::InvalidInput)?;
    let row = i32::try_from(stride).map_err(|_| io::ErrorKind::InvalidInput)?;
    let Ok(descriptor) = memory.descriptor();
    let pool = shm.create_pool(descriptor, length, hand, ());
    let buffer = pool.create_buffer(0, width, height, row, format, hand, ());

    Ok(Self {
      objects: Objects { buffer, pool },
      memory,
      pixels: None,
      scratch_contents: ScratchContents::Empty,
      stride,
    })
  }

  pub(crate) fn keep_painted(&mut self, size: Size<u32>) -> io::Result<PreparedFrame> {
    let memory = crate::memory::LocalSharedMemory::run(self.memory.duplicate())?;
    self.pixels = None;
    self.scratch_contents = ScratchContents::Empty;

    Ok(PreparedFrame { size, memory })
  }

  #[must_use]
  pub fn buffer(&self) -> Result<&wl_buffer::WlBuffer, Never> {
    Ok(&self.objects.buffer)
  }

  pub fn pixels(&mut self) -> io::Result<&mut [u8]> {
    let pixels = match &mut self.pixels {
      Some(pixels) => pixels,
      empty @ None => {
        let mut allocated = self.memory.allocate_pixels()?;

        match self.scratch_contents {
          ScratchContents::Empty => {}
          ScratchContents::Published => {
            crate::memory::LocalSharedMemory::run(self.memory.read_pixels_at(&mut allocated, 0))?
          }
        }

        empty.insert(allocated)
      }
    };
    Ok(pixels)
  }

  pub fn paint_using(
    &mut self,
    scratch: &mut PaintScratch,
    start: PaintStart,
    paint: impl FnOnce(&mut [u8]) -> Result<(), Never>,
  ) -> io::Result<&wl_buffer::WlBuffer> {
    self.paint_using_with(scratch, start, &mut (), |(), pixels| paint(pixels))
  }

  pub(crate) fn paint_using_with<State>(
    &mut self,
    scratch: &mut PaintScratch,
    start: PaintStart,
    state: &mut State,
    paint: impl FnOnce(&mut State, &mut [u8]) -> Result<(), Never>,
  ) -> io::Result<&wl_buffer::WlBuffer> {
    let input = match (start, self.pixels.as_deref(), &self.scratch_contents) {
      (PaintStart::Blank, _, _) | (PaintStart::Previous, None, ScratchContents::Empty) => {
        ScratchInput::Blank
      }
      (PaintStart::Previous, Some(pixels), _) => ScratchInput::Heap(pixels),
      (PaintStart::Previous, None, ScratchContents::Published) => ScratchInput::Shared,
    };

    scratch.paint(&self.memory, input, state, paint)?;
    self.pixels = None;
    self.scratch_contents = ScratchContents::Published;
    let Ok(buffer) = self.buffer();

    Ok(buffer)
  }

  #[cfg(feature = "surface")]
  pub(crate) fn take_pixels(&mut self, scratch: &mut PaintScratch) -> io::Result<Vec<u8>> {
    let pixels = match self.pixels.take() {
      Some(pixels) => pixels,
      None => {
        self.memory.resize_pixels(&mut scratch.0)?;
        crate::memory::LocalSharedMemory::run(self.memory.read_pixels_at(&mut scratch.0, 0))?;

        std::mem::take(&mut scratch.0)
      }
    };
    self.scratch_contents = ScratchContents::Empty;

    Ok(pixels)
  }

  #[cfg(feature = "surface")]
  pub(crate) fn retained_memory(&mut self) -> Result<&Shared, Never> {
    self.pixels = None;
    self.scratch_contents = ScratchContents::Empty;

    Ok(&self.memory)
  }

  pub fn painted_buffer(&self) -> io::Result<&wl_buffer::WlBuffer> {
    match self.pixels.as_deref() {
      Some(pixels) => crate::memory::LocalSharedMemory::run(self.memory.write_pixels(pixels))?,
      None => {}
    }

    let Ok(buffer) = self.buffer();
    Ok(buffer)
  }

  pub fn write(&self, pixels: &[u8]) -> io::Result<()> {
    crate::memory::LocalSharedMemory::run(self.write_pixels(pixels))
  }

  #[must_use]
  pub fn write_pixels<Memory: crate::memory::SharedMemory>(
    &self,
    pixels: &[u8],
  ) -> impl crate::Effect<(), io::Error, Memory> {
    self.memory.write_pixels(pixels)
  }

  #[must_use]
  pub fn into_memory(self) -> Result<(Shared, u32), Never> {
    Ok((self.memory, self.stride))
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn one_workspace_paints_separate_buffers_without_mixing_their_pixels() -> io::Result<()> {
    let large = crate::memory::LocalSharedMemory::run(Shared::of(64))?;
    let small = crate::memory::LocalSharedMemory::run(Shared::of(32))?;
    let mut scratch = PaintScratch::default();

    scratch.paint(&large, ScratchInput::Blank, &mut (), |(), pixels| {
      pixels.fill(17);

      Ok(())
    })?;
    let original = scratch.0.as_ptr();
    scratch.paint(&small, ScratchInput::Blank, &mut (), |(), pixels| {
      assert_eq!(pixels, &[0; 32]);
      pixels.fill(35);

      Ok(())
    })?;
    assert_eq!(scratch.0.as_ptr(), original);
    scratch.paint(&large, ScratchInput::Shared, &mut (), |(), pixels| {
      assert_eq!(pixels, &[17; 64]);

      Ok(())
    })?;
    assert_eq!(scratch.0.as_ptr(), original);
    let mut saved = [0; 32];
    crate::memory::LocalSharedMemory::run(small.read_pixels_at(&mut saved, 0))?;
    assert_eq!(saved, [35; 32]);

    Ok(())
  }
}
