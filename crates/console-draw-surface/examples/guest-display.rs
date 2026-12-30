//! Host window for headless QEMU. Only fixed-size pixel frames and window
//! input cross this boundary. The guest has no access to the Wayland socket.
#![forbid(unsafe_code)]

use console_core_arithmetic::WithinLimitsMultiply;
use console_core_atomic_writes::{LocalFiles, filesystem};
use console_core_geometry::Size;
use console_core_iteration::{Step, iterate};
use console_core_never::Never;
use console_core_number_conversion::{fixed_index, index, toward_zero_u32};
use console_core_time::{Duration, ElapsedTime};
use console_draw_surface::standing::{AnimationFrame, OpaqueUpload};
use console_draw_surface::{Closed, PointerEvent, Scale, Surface, Window, WindowCloseRequest};
use console_operating_system::program_lifetime::{SystemMonotonicClock, TimedReader};
use std::cmp::Ordering;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::AsFd;

type Instant = <SystemMonotonicClock as console_core_time::MonotonicClock>::Instant;

const WIDTH: u32 = 1280;
const HEIGHT: u32 = 800;
const BGRX: u64 = 1280 * 800 * 4;

type Failure = Box<dyn std::error::Error>;

enum PixelFormat {
  Rgb,
  Bgrx,
}

impl PixelFormat {
  fn prepare(self, frame: &mut Vec<u8>) -> Result<(), Never> {
    match self {
      Self::Rgb => frame.resize(const { 1280 * 800 * 3 }, 0),
      Self::Bgrx => frame.resize(const { 1280 * 800 * 4 }, 0),
    }

    Ok(())
  }
}

#[derive(Clone, Copy)]
enum Geometry {
  Current,
  Changed,
}

impl From<bool> for Geometry {
  fn from(current: bool) -> Self {
    match current {
      true => Self::Current,
      false => Self::Changed,
    }
  }
}

struct Display {
  surface: Surface,
  frame: Vec<u8>,
  snapshot: Option<File>,
  source: Source,
  refresh: Refresh,
  shown: Option<(Size<u32>, Scale)>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Source {
  Inline,
  Snapshot(Rows),
  Retry(Rows),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum FrameAction {
  Wait,
  Retry(Rows),
  Request,
}

impl Source {
  #[doc = "Requesting another frame acknowledges the snapshot, so retry it first."]
  fn next(self, pacing: AnimationFrame, geometry: Geometry) -> Result<FrameAction, Never> {
    Ok(match (pacing, geometry, self) {
      (AnimationFrame::Waiting, Geometry::Current, _) => FrameAction::Wait,
      (_, Geometry::Changed, Self::Retry(_)) => FrameAction::Retry(Rows::ALL),
      (AnimationFrame::Ready, Geometry::Current, Self::Retry(rows)) => FrameAction::Retry(rows),
      (_, _, Self::Inline | Self::Snapshot(_)) => FrameAction::Request,
    })
  }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Rows {
  first: u32,
  end: u32,
}

impl Rows {
  const ALL: Self = Self {
    first: 0,
    end: HEIGHT,
  };

  fn decode([a, b, c, d]: [u8; 4]) -> io::Result<Self> {
    let first = u32::from(u16::from_le_bytes([a, b]));
    let end = u32::from(u16::from_le_bytes([c, d]));

    match (first.cmp(&end), end.cmp(&HEIGHT)) {
      (Ordering::Less, Ordering::Less | Ordering::Equal) => Ok(Self { first, end }),
      _ => Err(io::Error::from(io::ErrorKind::InvalidData)),
    }
  }
}

fn snapshot(args: &[String]) -> Result<Option<File>, Failure> {
  match args {
    [] => Ok(None),
    [option, fd] => match option.as_str() {
      "--snapshot" => open_snapshot(fd),
      _ => Err(Failure::from("invalid viewer arguments")),
    },
    _ => Err(Failure::from("invalid viewer arguments")),
  }
}

fn open_snapshot(fd: &str) -> Result<Option<File>, Failure> {
  let number = fd.parse::<u32>()?;
  let file = LocalFiles::run(filesystem::open_read_only(format!(
    "/proc/self/fd/{number}"
  )))?;
  Ok(Some(file))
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

  let args: Vec<_> = std::env::args().skip(1).collect();
  let mut frame = Vec::new();
  let Ok(()) = PixelFormat::Rgb.prepare(&mut frame);
  let snapshot = snapshot(&args)?;
  let display = Display {
    surface,
    frame,
    snapshot,
    source: Source::Inline,
    refresh: Refresh::default(),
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
    send_input(&mut self.surface, size, &mut self.refresh)?;
    let Ok(pacing) = self.surface.animation_frame();
    let same_size = Geometry::from(self.shown == Some((size, scale)));
    let Ok(action) = self.source.next(pacing, same_size);

    match action {
      FrameAction::Wait => return Ok(Duration::from_millis(100)),
      FrameAction::Retry(rows) => {
        self.source = Source::Snapshot(rows);
        return self.repaint((size, scale));
      }
      FrameAction::Request => {}
    }

    self.next_frame(same_size, (size, scale))
  }

  fn next_frame(
    &mut self,
    same_size: Geometry,
    geometry: (Size<u32>, Scale),
  ) -> Result<Duration, Failure> {
    self.request()?;
    let command = receive(&mut self.frame)?;
    self.respond(command, same_size, geometry)
  }

  fn request(&self) -> io::Result<()> {
    let request = self.snapshot.as_ref().map_or("frame", |_| "frame bands");
    let mut out = io::stdout().lock();
    writeln!(out, "{request}")?;
    out.flush()
  }

  fn respond(
    &mut self,
    command: Option<Source>,
    same_size: Geometry,
    geometry: (Size<u32>, Scale),
  ) -> Result<Duration, Failure> {
    match (command, same_size, &self.snapshot) {
      (None, Geometry::Current, _) => {
        let Ok(delay) = self.refresh.delay(Duration::from_millis(100));
        return Ok(delay);
      }
      (None, Geometry::Changed, _) => {}
      (Some(Source::Inline), _, _) => self.source = Source::Inline,
      (Some(Source::Snapshot(rows)), _, Some(_)) => self.source = Source::Snapshot(rows),
      (Some(Source::Snapshot(_)), _, None) | (Some(Source::Retry(_)), _, _) => {
        return Err(Failure::from("invalid display response"));
      }
    }

    self.repaint(geometry)
  }

  fn repaint(&mut self, geometry: (Size<u32>, Scale)) -> Result<Duration, Failure> {
    let damage = match (self.source, Geometry::from(self.shown == Some(geometry))) {
      (Source::Snapshot(rows), Geometry::Current) => rows,
      (Source::Snapshot(_), Geometry::Changed) => Rows::ALL,
      (Source::Inline, _) => return self.inline(geometry),
      (Source::Retry(_), _) => return Err(Failure::from("unacknowledged display frame")),
    };
    self.upload(geometry, damage)
  }

  fn upload(&mut self, geometry: (Size<u32>, Scale), damage: Rows) -> Result<Duration, Failure> {
    let file = self.snapshot.as_ref().ok_or("missing snapshot")?;
    let native = Size {
      width: WIDTH,
      height: HEIGHT,
    };

    let upload = self
      .surface
      .perform(Surface::draw_opaque_rows_scaled_paced(
        native,
        file.as_fd(),
        damage.first..damage.end,
      ))?;

    self.uploaded(upload, geometry, damage)
  }

  fn uploaded(
    &mut self,
    upload: OpaqueUpload,
    geometry: (Size<u32>, Scale),
    damage: Rows,
  ) -> Result<Duration, Failure> {
    match upload {
      OpaqueUpload::Submitted(_) => return self.submitted(geometry),
      OpaqueUpload::Waiting => {
        self.source = Source::Retry(damage);
        return Ok(Duration::from_micros(250));
      }
      OpaqueUpload::Unsupported => {
        self.read_snapshot()?;
        self.inline(geometry)
      }
    }
  }

  fn read_snapshot(&mut self) -> Result<(), Failure> {
    let file = self.snapshot.as_ref().ok_or("missing snapshot")?;
    let Ok(()) = PixelFormat::Bgrx.prepare(&mut self.frame);
    console_draw_surface::Effect::run(
      filesystem::read_exact_at(0, &mut self.frame),
      &mut &*file,
    )?;
    self.source = Source::Inline;
    Ok(())
  }

  fn inline(&mut self, geometry: (Size<u32>, Scale)) -> Result<Duration, Failure> {
    self
      .surface
      .perform(Surface::replace(None, |out, device, _| {
        paint(out, device, &self.frame)
      }))?;
    self.surface.perform(Surface::pace_animation())?;
    self.submitted(geometry)
  }

  fn submitted(&mut self, geometry: (Size<u32>, Scale)) -> Result<Duration, Failure> {
    self.shown = Some(geometry);
    let Ok(delay) = self.refresh.delay(Duration::from_millis(70));
    Ok(delay)
  }
}

fn receive(frame: &mut Vec<u8>) -> io::Result<Option<Source>> {
  let descriptor = io::stdin().as_fd().try_clone_to_owned()?;
  let stream = TimedReader::new(descriptor, Duration::from_secs(10))?;
  read_frame(stream, frame)
}

#[cfg_attr(
  dylint_lib = "explicit057_no_unbounded_wait",
  expect(
    explicit057_no_unbounded_wait,
    reason = "The same TimedReader enforces one ten-second deadline for the tag, damage header and frame payload"
  )
)]
fn read_bytes(stream: &mut TimedReader, bytes: &mut [u8]) -> io::Result<()> {
  stream.read_exact(bytes)
}

fn read_frame(mut stream: TimedReader, frame: &mut Vec<u8>) -> io::Result<Option<Source>> {
  let mut command = [0];
  read_bytes(&mut stream, &mut command)?;
  let [tag] = command;

  let format = match tag {
    b'F' => PixelFormat::Rgb,
    b'B' => PixelFormat::Bgrx,
    _ => return notice(tag, &mut stream),
  };
  let Ok(()) = format.prepare(frame);
  read_bytes(&mut stream, frame)?;
  Ok(Some(Source::Inline))
}

fn notice(tag: u8, stream: &mut TimedReader) -> io::Result<Option<Source>> {
  match tag {
    b'=' => Ok(None),
    b'S' => Ok(Some(Source::Snapshot(Rows::ALL))),
    b'D' => {
      let mut bytes = [0; 4];
      read_bytes(stream, &mut bytes)?;
      Rows::decode(bytes).map(|rows| Some(Source::Snapshot(rows)))
    }
    _ => Err(io::Error::from(io::ErrorKind::InvalidData)),
  }
}

#[doc = "Early Wayland wakeups must not exhaust the input polling budget."]
#[derive(Default)]
struct Refresh {
  started: Option<Instant>,
}

impl Refresh {
  fn requested(&mut self) -> Result<(), Never> {
    let Ok(now) = SystemMonotonicClock::observe();
    self.started = Some(now);
    Ok(())
  }

  fn delay(&mut self, idle: Duration) -> Result<Duration, Never> {
    let Ok(now) = SystemMonotonicClock::observe();
    self.delay_at(now, idle)
  }

  fn delay_at(&mut self, now: Instant, idle: Duration) -> Result<Duration, Never> {
    match self.started.map(|start| {
      now
        .time_since_or_zero(start)
        .cmp(&Duration::from_millis(50))
    }) {
      Some(Ordering::Less) => Ok(Duration::from_micros(250)),
      Some(Ordering::Equal | Ordering::Greater) | None => {
        self.started = None;
        Ok(idle)
      }
    }
  }
}

fn send_input(surface: &mut Surface, size: Size<u32>, refresh: &mut Refresh) -> io::Result<()> {
  let mut out = io::stdout().lock();
  let Ok(presses) = surface.physical_key_presses();

  for key in presses {
    let Ok(()) = refresh.requested();
    writeln!(
      out,
      "key {} {}",
      key.translated.key.0, key.depressed_modifiers
    )?;
  }

  send_pointers(surface, size, refresh, &mut out)?;
  out.flush()
}

fn send_pointers(
  surface: &mut Surface,
  size: Size<u32>,
  refresh: &mut Refresh,
  out: &mut impl Write,
) -> io::Result<()> {
  let Ok(pointer) = surface.pointer_events();

  for event in pointer {
    match &event {
      PointerEvent::Down { .. } | PointerEvent::Up => {
        let Ok(()) = refresh.requested();
      }
      PointerEvent::Moved { .. }
      | PointerEvent::Left
      | PointerEvent::Cancelled
      | PointerEvent::Scrolled { .. }
      | PointerEvent::Pinched { .. } => {}
    }

    send_pointer(out, size, event)?;
  }

  Ok(())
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
  let Ok(bytes) = fixed_index(frame.len());

  match bytes {
    BGRX => draw(out, size, frame.as_chunks::<4>().0, |[b, g, r, _]| {
      [b, g, r, 255]
    }),
    _ => draw(out, size, frame.as_chunks::<3>().0, |[r, g, b]| {
      [b, g, r, 255]
    }),
  }
}

fn draw<const N: usize>(
  out: &mut [u8],
  size: Size<u32>,
  source: &[[u8; N]],
  colour: impl Fn([u8; N]) -> [u8; 4],
) -> Result<(), Never> {
  let (pixels, _) = out.as_chunks_mut::<4>();

  match (size.width, size.height) {
    (WIDTH, HEIGHT) => {
      for (input, pixel) in source.iter().copied().zip(pixels) {
        *pixel = colour(input);
      }

      Ok(())
    }
    _ => scale_pixels(pixels, size, source, colour),
  }
}

fn scale_pixels<const N: usize>(
  pixels: &mut [[u8; 4]],
  size: Size<u32>,
  source: &[[u8; N]],
  colour: impl Fn([u8; N]) -> [u8; 4],
) -> Result<(), Never> {
  let columns: Vec<_> = (0..size.width)
    .map(|x| {
      let Ok(column) = sample(x, (WIDTH, size.width));
      column
    })
    .collect();
  let (rows, _) = source.as_chunks::<1280>();
  let mut cells = pixels.iter_mut();

  for y in 0..size.height {
    let Ok(row) = sample(y, (HEIGHT, size.height));
    let Ok(offset) = index(row);
    let line = match rows.get(offset) {
      Some(line) => line,
      None => break,
    };

    let Ok(()) = scale_row(line, &columns, &mut cells, &colour);
  }

  Ok(())
}

fn scale_row<'a, const N: usize>(
  line: &[[u8; N]],
  columns: &[u32],
  cells: &mut impl Iterator<Item = &'a mut [u8; 4]>,
  colour: &impl Fn([u8; N]) -> [u8; 4],
) -> Result<(), Never> {
  for (column, pixel) in columns.iter().copied().zip(cells) {
    let Ok(x) = index(column);

    match line.get(x) {
      Some(input) => *pixel = colour(*input),
      None => break,
    }
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_busy_surface_retains_the_snapshot_until_it_can_retry() {
    let rows = Rows { first: 7, end: 9 };
    let pending = Source::Retry(rows);
    assert_eq!(
      pending.next(AnimationFrame::Waiting, Geometry::Current),
      Ok(FrameAction::Wait)
    );
    assert_eq!(
      pending.next(AnimationFrame::Ready, Geometry::Current),
      Ok(FrameAction::Retry(rows))
    );

    for source in [Source::Inline, Source::Snapshot(rows)] {
      assert_eq!(
        source.next(AnimationFrame::Waiting, Geometry::Current),
        Ok(FrameAction::Wait)
      );
      assert_eq!(
        source.next(AnimationFrame::Ready, Geometry::Current),
        Ok(FrameAction::Request)
      );
    }
  }

  #[test]
  fn resizing_retries_the_entire_snapshot_before_requesting_another() {
    let pending = Source::Retry(Rows { first: 7, end: 9 });

    for pacing in [AnimationFrame::Waiting, AnimationFrame::Ready] {
      assert_eq!(
        pending.next(pacing, Geometry::Changed),
        Ok(FrameAction::Retry(Rows::ALL))
      );
      assert_eq!(
        Source::Inline.next(pacing, Geometry::Changed),
        Ok(FrameAction::Request)
      );
    }
  }

  #[test]
  fn damaged_rows_are_bounded_before_upload() -> io::Result<()> {
    let rows = Rows::decode([31, 3, 32, 3])?;
    assert_eq!(
      rows,
      Rows {
        first: 799,
        end: 800
      }
    );

    for bytes in [[0, 0, 0, 0], [0, 0, 33, 3], [4, 0, 3, 0]] {
      assert!(Rows::decode(bytes).is_err());
    }

    Ok(())
  }

  #[test]
  fn a_truncated_damage_header_leaves_the_previous_frame_intact() -> io::Result<()> {
    let (reader, mut writer) = io::pipe()?;
    writer.write_all(&[b'D', 0, 0, 1])?;
    drop(writer);
    let stream = TimedReader::new(std::os::fd::OwnedFd::from(reader), Duration::from_secs(1))?;
    let mut frame = vec![1, 2, 3];
    let result = read_frame(stream, &mut frame);
    assert_eq!(
      result.map_err(|fault| fault.kind()),
      Err(io::ErrorKind::UnexpectedEof)
    );
    assert_eq!(frame, [1, 2, 3]);
    Ok(())
  }

  #[test]
  fn new_input_restarts_fast_polling_and_idle_pacing_returns() -> io::Result<()> {
    let mut refresh = Refresh::default();
    let idle = Duration::from_millis(100);
    let Ok(start) = SystemMonotonicClock::observe();
    assert_eq!(refresh.delay_at(start, idle), Ok(idle));
    refresh.started = Some(start);

    for millis in [0, 0, 1, 2, 4, 20, 49] {
      let now = start
        .checked_add(Duration::from_millis(millis))
        .ok_or(io::ErrorKind::InvalidInput)?;
      assert_eq!(refresh.delay_at(now, idle), Ok(Duration::from_micros(250)));
    }

    let end = start
      .checked_add(Duration::from_millis(50))
      .ok_or(io::ErrorKind::InvalidInput)?;
    assert_eq!(refresh.delay_at(end, idle), Ok(idle));
    assert_eq!(refresh.started, None);
    Ok(())
  }

  #[test]
  fn shared_pixels_keep_channel_order_and_ignore_padding_at_both_sizes() {
    let mut source = Vec::new();
    let Ok(()) = PixelFormat::Bgrx.prepare(&mut source);

    match source.first_chunk_mut::<4>() {
      Some(pixel) => *pixel = [7, 9, 15, 123],
      None => return,
    }

    for size in [
      Size {
        width: WIDTH,
        height: HEIGHT,
      },
      Size {
        width: 2,
        height: 1,
      },
    ] {
      let mut out = [0; 8];
      let Ok(()) = paint(&mut out, size, &source);
      assert_eq!(out, [7, 9, 15, 255, 0, 0, 0, 255]);
    }
  }

  #[test]
  fn native_resolution_preserves_channel_order() {
    let mut out = [0; 8];
    let Ok(()) = paint(
      &mut out,
      Size {
        width: WIDTH,
        height: HEIGHT,
      },
      &[1, 2, 3, 4, 5, 6],
    );
    assert_eq!(out, [3, 2, 1, 255, 6, 5, 4, 255]);
  }

  #[test]
  fn resized_window_preserves_input_edges_and_pixel_channels() {
    assert_eq!(coordinate((-1.0, 800)), Ok(0));
    assert_eq!(coordinate((400.0, 800)), Ok(16384));
    assert_eq!(coordinate((800.0, 800)), Ok(32767));
    let mut source = Vec::new();
    let Ok(()) = PixelFormat::Rgb.prepare(&mut source);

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
