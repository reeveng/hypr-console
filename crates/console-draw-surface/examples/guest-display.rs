//! Host window for headless QEMU. Only fixed-size RGB frames and window
//! input cross these pipes. The guest has no access to the Wayland socket.
#![forbid(unsafe_code)]

use console_core_arithmetic::WithinLimitsMultiply;
use console_core_geometry::Size;
use console_core_iteration::{Step, iterate};
use console_core_never::Never;
use console_core_number_conversion::{index, toward_zero_u32};
use console_core_time::Duration;
use console_draw_surface::{Closed, PointerEvent, Scale, Surface, Window, WindowCloseRequest};
use console_operating_system::program_lifetime::TimedReader;
use std::io::{self, Read, Write};
use std::os::fd::AsFd;

const WIDTH: u32 = 1280;
const HEIGHT: u32 = 800;

type Failure = Box<dyn std::error::Error>;

struct Display {
  surface: Surface,
  frame: Vec<u8>,
  shown: Option<(Size<u32>, Scale)>,
}

fn main() -> Result<(), Failure> {
  let mut surface = Surface::run(Surface::connect())?;
  let window = Window {
    app_id: String::from("consoleos-guest"),
    title: String::from("ConsoleOS"),
  };
  surface.perform(Surface::show_window_sized(
    &window,
    Size {
      width: WIDTH,
      height: HEIGHT,
    },
  ))?;

  let display = Display {
    surface,
    frame: vec![0; 3_072_000],
    shown: None,
  };
  iterate(display, Display::turn)?
}

impl Display {
  fn turn(mut self) -> Result<Step<Self, Result<(), Failure>>, Never> {
    let Ok(closed) = self.surface.closed();
    let Ok(close) = self.surface.take_window_close_request();

    match (closed, close) {
      (Closed::Yes, _) | (_, WindowCloseRequest::Pending) => return Ok(Step::Halt(Ok(()))),
      (Closed::No, WindowCloseRequest::Absent) => {}
    }

    Ok(match self.present() {
      Ok(()) => Step::Again(self),
      Err(fault) => Step::Halt(Err(fault)),
    })
  }

  fn present(&mut self) -> Result<(), Failure> {
    let Ok(size) = self.surface.logical();
    let delay = match size {
      Some(logical) => self.update(logical)?,
      None => Duration::from_millis(100),
    };
    self.surface.perform(Surface::wait(&[], Some(delay)))?;
    Ok(())
  }

  fn update(&mut self, size: Size<u32>) -> Result<Duration, Failure> {
    let Ok(scale) = self.surface.scale();
    send_input(&mut self.surface, size)?;
    let command = receive(&mut self.frame)?;

    match (command, self.shown == Some((size, scale))) {
      (b'=', true) => return Ok(Duration::from_millis(100)),
      (b'=', false) | (b'F', _) => {}
      _ => return Err(Failure::from("invalid display response")),
    }

    self.repaint((size, scale))
  }

  fn repaint(&mut self, geometry: (Size<u32>, Scale)) -> Result<Duration, Failure> {
    self
      .surface
      .perform(Surface::replace(None, |out, device, _| {
        paint(out, device, &self.frame)
      }))?;
    self.shown = Some(geometry);
    Ok(Duration::from_millis(70))
  }
}

fn receive(frame: &mut [u8]) -> io::Result<u8> {
  let descriptor = io::stdin().as_fd().try_clone_to_owned()?;
  let stream = TimedReader::new(descriptor, Duration::from_secs(10))?;
  read_frame(stream, frame)
}

#[cfg_attr(
  dylint_lib = "explicit057_no_unbounded_wait",
  expect(
    explicit057_no_unbounded_wait,
    reason = "TimedReader enforces one ten-second deadline for the header and the entire RGB payload"
  )
)]
fn read_frame(mut stream: TimedReader, frame: &mut [u8]) -> io::Result<u8> {
  let mut command = [0];
  stream.read_exact(&mut command)?;
  let [tag] = command;

  match tag {
    b'F' => stream.read_exact(frame)?,
    _ => {}
  }

  Ok(tag)
}

fn send_input(surface: &mut Surface, size: Size<u32>) -> io::Result<()> {
  let mut out = io::stdout().lock();
  let Ok(presses) = surface.physical_key_presses();

  for key in presses {
    writeln!(
      out,
      "key {} {}",
      key.translated.key.0, key.depressed_modifiers
    )?;
  }

  let Ok(pointer) = surface.pointer_events();

  for event in pointer {
    send_pointer(&mut out, size, event)?;
  }

  writeln!(out, "frame")?;
  out.flush()
}

fn send_pointer(out: &mut impl Write, size: Size<u32>, event: PointerEvent) -> io::Result<()> {
  let (action, at) = match event {
    PointerEvent::Down { at } => ("down", at),
    PointerEvent::Moved { at } => ("move", at),
    PointerEvent::Up | PointerEvent::Left | PointerEvent::Cancelled => {
      return writeln!(out, "up");
    }
    PointerEvent::Scrolled { .. } | PointerEvent::Pinched { .. } => return Ok(()),
  };
  let Ok(x) = coordinate((at.0, size.width));
  let Ok(y) = coordinate((at.1, size.height));
  writeln!(out, "{action} {x} {y}")
}

fn coordinate((at, length): (f64, u32)) -> Result<u32, Never> {
  let Ok(position) = toward_zero_u32(at);
  let Ok(scaled) = sample(position, (32768, length));
  Ok(scaled.min(32767))
}

fn sample(position: u32, (from, to): (u32, u32)) -> Result<u32, Never> {
  let product = u64::from(position).within_limits_multiply(u64::from(from));

  match product.checked_div(u64::from(to)) {
    Some(offset) => console_core_number_conversion::fitted(offset),
    None => Ok(0),
  }
}

fn paint(out: &mut [u8], size: Size<u32>, frame: &[u8]) -> Result<(), Never> {
  let columns: Vec<_> = (0..size.width)
    .map(|x| {
      let Ok(column) = sample(x, (WIDTH, size.width));
      column
    })
    .collect();
  let (rows, _) = frame.as_chunks::<3840>();
  let (pixels, _) = out.as_chunks_mut::<4>();
  let mut cells = pixels.iter_mut();

  for y in 0..size.height {
    let Ok(row) = sample(y, (HEIGHT, size.height));
    let Ok(offset) = index(row);
    let source = match rows.get(offset) {
      Some(row_data) => row_data,
      None => break,
    };
    let Ok(()) = paint_line(&mut cells, source, &columns);
  }

  Ok(())
}

fn paint_line(
  line: &mut std::slice::IterMut<'_, [u8; 4]>,
  row: &[u8; 3840],
  columns: &[u32],
) -> Result<(), Never> {
  let (source, _) = row.as_chunks::<3>();

  for (column, pixel) in columns.iter().copied().zip(line) {
    let Ok(x) = index(column);
    let [red, green, blue] = match source.get(x) {
      Some(rgb) => *rgb,
      None => break,
    };
    *pixel = [blue, green, red, 255];
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn resized_window_preserves_input_edges_and_pixel_channels() {
    assert_eq!(coordinate((-1.0, 800)), Ok(0));
    assert_eq!(coordinate((400.0, 800)), Ok(16384));
    assert_eq!(coordinate((800.0, 800)), Ok(32767));
    let mut source = vec![0; 3_072_000];

    match source.first_chunk_mut::<3>() {
      Some(pixel) => *pixel = [3, 4, 5],
      None => {}
    }

    let mut out = [0; 8];
    let Ok(()) = paint(
      &mut out,
      Size {
        width: 2,
        height: 1,
      },
      &source,
    );
    assert_eq!(out, [5, 4, 3, 255, 0, 0, 0, 255]);
  }
}
