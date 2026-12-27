//! The WPE adapter speaks the same frame and input protocol as the other renderers.
//! A 2048-pixel square RGBA viewport fits the 16 MiB frame budget.

#![deny(unsafe_op_in_unsafe_fn)]

use console_core_arithmetic::{WithinLimitsMultiply, WithinLimitsSubtract};
use std::cell::RefCell;
use std::ffi::CString;
use std::io;
use std::os::fd::{AsFd, BorrowedFd};
use std::process::ExitCode;

use console_browser_renderer::{Instruction, LocalRenderer, MAX_SIDE, invalid};
use console_core_geometry::Size;
use console_core_never::Never;
use console_core_number_conversion::{fitted, index};
use console_core_pixel_buffers::RowLayout;
use console_core_web_engine::{Event, FrameLayout, Request, encoded_event};
mod wpe;

#[derive(Clone, Copy, Default)]
enum FrameQueue {
  #[default]
  Idle,
  Ready(Size<u32>),
  AwaitingRelease,
  AwaitingReleaseWithFrame(Size<u32>),
}

#[derive(Default)]
struct Frames {
  queue: FrameQueue,
  pixels: Vec<u8>,
}

struct Session<'a> {
  socket: BorrowedFd<'a>,
  frames: RefCell<Frames>,
}

impl Session<'_> {
  fn send(&self, event: Event) -> io::Result<()> {
    let Ok(line) = encoded_event(&event);
    console_browser_renderer::LocalRenderer::run(console_browser_renderer::send(
      self.socket,
      &line,
      None,
    ))
  }

  fn frame(&self, format: FrameRows, argb: &[u8]) -> io::Result<()> {
    let size = format.layout.size;
    let mut frames = self
      .frames
      .try_borrow_mut()
      .map_err(|_| io::Error::other("WebKit frame callback reentered"))?;
    format.pack(argb, &mut frames.pixels)?;
    frames.queue = match frames.queue {
      FrameQueue::Idle | FrameQueue::Ready(_) => FrameQueue::Ready(size),
      FrameQueue::AwaitingRelease | FrameQueue::AwaitingReleaseWithFrame(_) => {
        FrameQueue::AwaitingReleaseWithFrame(size)
      }
    };
    self.publish(&mut frames)
  }

  fn publish(&self, frames: &mut Frames) -> io::Result<()> {
    let size = match frames.queue {
      FrameQueue::Ready(size) => size,
      FrameQueue::Idle
      | FrameQueue::AwaitingRelease
      | FrameQueue::AwaitingReleaseWithFrame(_) => {
        return Ok(());
      }
    };
    let memory = console_browser_renderer::LocalRenderer::run(console_browser_renderer::sealed(
      &frames.pixels,
    ))?;
    let Ok(line) = encoded_event(&Event::Frame(size));
    console_browser_renderer::LocalRenderer::run(console_browser_renderer::send(
      self.socket,
      &line,
      Some(&memory),
    ))?;
    frames.queue = FrameQueue::AwaitingRelease;
    Ok(())
  }

  fn release(&self) -> io::Result<()> {
    let mut frames = self
      .frames
      .try_borrow_mut()
      .map_err(|_| io::Error::other("WebKit frame release reentered"))?;
    frames.queue = match frames.queue {
      FrameQueue::AwaitingRelease => FrameQueue::Idle,
      FrameQueue::AwaitingReleaseWithFrame(size) => FrameQueue::Ready(size),
      FrameQueue::Idle => FrameQueue::Idle,
      FrameQueue::Ready(size) => FrameQueue::Ready(size),
    };
    self.publish(&mut frames)
  }
}

fn validate_size(size: Size<u32>) -> io::Result<()> {
  [size.width, size.height]
    .into_iter()
    .all(|side| (1..=MAX_SIDE).contains(&side))
    .then_some(())
    .ok_or_else(|| invalid("invalid WPE viewport size"))
}

struct FrameRows {
  layout: FrameLayout,
  rows: RowLayout,
}

impl FrameRows {
  fn new(size: Size<u32>, stride: u64) -> io::Result<Self> {
    validate_size(size)?;
    let layout = FrameLayout::rgba(size).map_err(|_empty| invalid("empty WebKit frame"))?;
    let row_extent = Size {
      width: layout.stride,
      height: u64::from(size.height),
    };
    let step = i64::try_from(stride).map_err(io::Error::other)?;
    let rows = RowLayout::new(row_extent, 0, step)
      .map_err(|_storage| invalid("WebKit frame has invalid row storage"))?;

    Ok(Self { layout, rows })
  }

  fn pack(&self, argb: &[u8], pixels: &mut Vec<u8>) -> io::Result<()> {
    const _: () = assert!(MAX_SIDE <= 2048);
    let rows = self
      .rows
      .rows(argb)
      .map_err(|_layout| invalid("WebKit frame is missing rows"))?;
    let Ok(capacity) = index(self.layout.bytes);
    pixels
      .try_reserve_exact(
        capacity
          .within_limits_subtract(pixels.len())
          .min(const { 16_777_216 }),
      )
      .map_err(io::Error::other)?;
    pixels.clear();

    for row in rows {
      let (visible_pixels, _) = row.as_chunks::<4>();

      for pixel in visible_pixels {
        let Ok(rgba) = straight_rgba(*pixel);
        pixels.extend_from_slice(&rgba);
      }
    }

    Ok(())
  }
}

fn straight_rgba(pixel: [u8; 4]) -> Result<[u8; 4], Never> {
  #[cfg(target_endian = "big")]
  let [a, r, g, b] = pixel;
  #[cfg(target_endian = "little")]
  let [b, g, r, a] = pixel;
  let unpremultiply = |channel| match a {
    0 => 0,
    255 => channel,
    _ => {
      let full = u16::from(channel).within_limits_multiply(255);
      let ratio = match full.checked_div(u16::from(a)) {
        Some(color) => color,
        None => return 0,
      };
      let Ok(saturated) = fitted::<_, u8>(ratio);
      saturated
    }
  };

  Ok([unpremultiply(r), unpremultiply(g), unpremultiply(b), a])
}

fn message(session: &Session<'_>) -> io::Result<Option<Request>> {
  let incoming = LocalRenderer::run(console_browser_renderer::instruction(session.socket))?;

  match incoming {
    Some(Instruction::Release) => {
      session.release()?;
      Ok(None)
    }
    Some(Instruction::Command(command)) => Ok(Some(command)),
    None => Ok(None),
  }
}

#[must_use]
fn run<Channel: AsFd>() -> impl console_browser_renderer::Effect<(), io::Error, Channel> {
  move |channel: &mut Channel| {
    let socket = channel.as_fd();
    let session = Session {
      socket,
      frames: RefCell::default(),
    };
    let page = LocalRenderer::run(console_browser_renderer::opening_page(socket))?;
    let address = CString::new(page.address).map_err(io::Error::other)?;

    wpe::run(&session, page.viewport, &address)
  }
}

fn main() -> ExitCode {
  let result = console_browser_renderer::Effect::run(run(), &mut std::io::stdin());
  let Ok(exit) = console_browser_renderer::worker_exit("WebKit", result);
  exit
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn native_argb_becomes_packed_straight_rgba() -> io::Result<()> {
    let mut bytes = Vec::new();
    #[cfg(target_endian = "little")]
    let (opaque, translucent) = ([56, 34, 12, 255], [16, 32, 64, 128]);
    #[cfg(target_endian = "big")]
    let (opaque, translucent) = ([255, 12, 34, 56], [128, 64, 32, 16]);
    bytes.extend_from_slice(&opaque);
    bytes.extend_from_slice(&[77; 4]);
    bytes.extend_from_slice(&translucent);
    let mut packed = Vec::new();
    let format = FrameRows::new(
      Size {
        width: 1,
        height: 2,
      },
      8,
    )?;
    format.pack(&bytes, &mut packed)?;
    assert_eq!(packed, [12, 34, 56, 255, 127, 63, 31, 128]);
    Ok(())
  }

  #[test]
  fn invalid_strided_frame_preserves_the_queued_pixels() {
    let size = Size {
      width: 1,
      height: 2,
    };
    let mut packed = vec![10, 20, 30, 255];
    let short = [0; 11];

    for stride in [0, 8, u64::MAX] {
      let packed_result = match FrameRows::new(size, stride) {
        Ok(format) => format.pack(&short, &mut packed),
        Err(fault) => Err(fault),
      };
      assert!(matches!(packed_result, Err(problem)
        if matches!(problem.kind(), io::ErrorKind::InvalidData | io::ErrorKind::Other)));
      assert_eq!(packed, [10, 20, 30, 255]);
    }
  }
}
