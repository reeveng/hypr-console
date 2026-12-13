//! Software presentation of the nested output. The host can scale the outer
//! window. The client layout stays in the output's logical coordinates.

use crate::buffers::{Frame, PIXEL_BYTES, PixelFormat};
use crate::desktop::{Border, CursorImage, Desktop, OUTPUT, output::Display};
use crate::nested_input::{deliver, project_position};
use console_compositor_core::output::AxisProjection;
use console_compositor_core::rendering::{Draw, Image, Renderer, Target};
use console_core_computer_concepts::Equality;
use console_core_geometry::{Bounds, Containment, Point, Rectangle, Size};
use console_core_never::Never;
use console_core_number_conversion::{checked_index, fitted, index};
use console_core_picture_scaling::{CompositeSource, SourceAlpha, composite_nearest};
use console_core_pixel_buffers::{PixelTarget, RowLayoutError};
use console_core_screen_orientation::{PictureTransform, Transform};
use console_wayland::server::backend::ObjectId;
use console_wayland::surface::standing::drawing_notifications;
use console_wayland::surface::{
  Closed, Drawing, PresentationFeedback, RelativePointerSupport, Surface, SurfaceError, Visible,
  Window,
};
use console_wayland::{Connections, Effect};
use std::cmp::Ordering;
use std::io;
use std::ops::Range;
use std::os::fd::BorrowedFd;
use std::sync::mpsc::{Receiver, TryRecvError};

mod cursor_background;
#[cfg(feature = "vulkan")]
pub(crate) mod accelerated;
mod nested_scene;
#[cfg(feature = "kms")]
pub mod retained;

pub struct Nested {
  surface: Surface,
  relative_pointer: RelativePointerSupport,
  frame: NestedFrame,
}

enum NestedFrame {
  Scene(nested_scene::Scene),
  Lock(LockFrame),
}

impl Default for NestedFrame {
  fn default() -> Self {
    Self::Scene(nested_scene::Scene::default())
  }
}

struct LockFrame {
  lock: ObjectId,
  feedback: Receiver<Drawing>,
}

pub enum LockPresentation {
  Pending,
  Presented(ObjectId),
  Retry,
}

impl Nested {
  #[must_use]
  pub fn open<Dependency: Connections>()
  -> core::result::Result<impl Effect<Self, SurfaceError, Dependency>, console_core_never::Never>
  {
    Ok(|wayland: &mut Dependency| Self::open_with(wayland))
  }

  fn open_with(wayland: &mut impl Connections) -> Result<Self, SurfaceError> {
    let mut surface = Surface::connect().run(wayland)?;
    let Ok(relative_pointer) = surface.capture_seat_events();
    let window = Window {
      app_id: "console-compositor-service".to_owned(),
      title: "Console compositor".to_owned(),
    };
    surface.perform(Surface::show_window_sized(&window, OUTPUT.size))?;

    Ok(Self {
      surface,
      relative_pointer,
      frame: NestedFrame::default(),
    })
  }

  pub fn wait(&mut self, sources: &[BorrowedFd<'_>]) -> Result<Closed, SurfaceError> {
    self.surface.perform(Surface::wait(sources, None))?;
    let Ok(closed) = self.surface.closed();

    Ok(closed)
  }

  pub fn publish_input(&mut self, desktop: &mut Desktop, now: u32) -> Result<(), Never> {
    let Ok(host) = self.surface.logical();
    let Ok(events) = self.surface.seat_events();

    let logical = match host {
      Some(configured) => configured,
      None => OUTPUT.size,
    };

    for event in events {
      let Ok(()) = deliver(event, logical, desktop, now);
    }

    Ok(())
  }

  pub fn presentation_feedback(&self) -> Result<PresentationFeedback, Never> {
    self.surface.presentation_feedback()
  }

  pub fn relative_pointer(&self) -> Result<RelativePointerSupport, Never> {
    Ok(self.relative_pointer)
  }

  pub fn lock_feedback(
    &mut self,
  ) -> core::result::Result<LockPresentation, console_core_never::Never> {
    let frame = match &self.frame {
      NestedFrame::Lock(submitted) => submitted,
      NestedFrame::Scene(_) => return Ok(LockPresentation::Pending),
    };

    Ok(match frame.feedback.try_recv() {
      Ok(Drawing::Presented) => {
        let lock = frame.lock.clone();
        self.frame = NestedFrame::default();
        LockPresentation::Presented(lock)
      }
      Err(TryRecvError::Empty) => LockPresentation::Pending,
      Ok(Drawing::Discarded | Drawing::Cancelled | Drawing::Unavailable)
      | Err(TryRecvError::Disconnected) => {
        self.frame = NestedFrame::default();
        LockPresentation::Retry
      }
    })
  }

  pub fn draw(
    &mut self,
    desktop: &Desktop,
    paint: crate::desktop::Paint,
  ) -> Result<Visible, SurfaceError> {
    let Ok(capture) = desktop.pointer_capture();
    let Ok(()) = self.surface.pointer_capture(capture);
    let Ok(size) = self.surface.logical();
    let Ok(scale) = self.surface.scale();
    let logical = match size {
      Some(configured) => configured,
      None => return Ok(Visible::NotYet),
    };
    let Ok(lock_frame) = desktop.lock_frame();

    match lock_frame {
      Some(lock) => {
        self.draw_lock(desktop, lock)?;
        return Ok(Visible::Yes);
      }
      None => {}
    }

    match &mut self.frame {
      NestedFrame::Scene(scene) => {
        scene.draw(&mut self.surface, desktop, (logical, scale), paint)
      }
      NestedFrame::Lock(_) => {
        let mut scene = nested_scene::Scene::default();
        let drawn = scene.draw(&mut self.surface, desktop, (logical, scale), paint);
        self.frame = NestedFrame::Scene(scene);

        drawn
      }
    }
  }

  fn draw_lock(&mut self, desktop: &Desktop, lock: ObjectId) -> Result<(), SurfaceError> {
    match &self.frame {
      NestedFrame::Lock(submitted) => match Equality::from(submitted.lock == lock) {
        Equality::Equal => return Ok(()),
        Equality::Unequal => {}
      },
      NestedFrame::Scene(_) => {}
    }

    let Ok((notice, feedback)) = drawing_notifications();
    self
      .surface
      .perform(Surface::redraw_notifying(notice, |pixels, extent, _| {
        paint_desktop(
          desktop,
          pixels,
          FrameLayout {
            extent,
            pitch: extent.width.saturating_mul(PIXEL_BYTES),
          },
        )
      }))?;
    self.frame = NestedFrame::Lock(LockFrame { lock, feedback });

    Ok(())
  }
}

#[derive(Clone, Copy)]
pub struct FrameLayout {
  pub extent: Size<u32>,
  pub pitch: u32,
}

struct Scanout<'buffer> {
  layout: FrameLayout,
  bytes: &'buffer mut [u8],
}

const INVALID_SCANOUT: &str = "scanout buffer does not match the display mode";

impl<'buffer> Scanout<'buffer> {
  fn from_buffer(layout: FrameLayout, bytes: &'buffer mut [u8]) -> io::Result<Self> {
    let rows = layout.extent.height;
    let columns = layout.extent.width;
    let row_bytes = u64::from(columns).saturating_mul(u64::from(PIXEL_BYTES));

    match (columns, rows, u64::from(layout.pitch).cmp(&row_bytes)) {
      (0, _, _) | (_, 0, _) | (_, _, Ordering::Less) => {
        return Err(io::Error::other(INVALID_SCANOUT));
      }
      (_, _, Ordering::Equal | Ordering::Greater) => {}
    }

    let length = checked_index(u64::from(rows).saturating_mul(u64::from(layout.pitch)))
      .map_err(|_| io::Error::other(INVALID_SCANOUT))?;
    let frame = bytes
      .get_mut(..length)
      .ok_or_else(|| io::Error::other(INVALID_SCANOUT))?;

    Ok(Self {
      layout,
      bytes: frame,
    })
  }

  fn prepare_scratch(&self, layout: FrameLayout, scratch: &mut Vec<u8>) -> io::Result<()> {
    let length =
      checked_index(u64::from(layout.pitch).saturating_mul(u64::from(layout.extent.height)))
        .map_err(|_| io::Error::other(INVALID_SCANOUT))?;
    let available = self
      .bytes
      .get(..length)
      .ok_or_else(|| io::Error::other(INVALID_SCANOUT))?;
    scratch
      .try_reserve_exact(available.len().saturating_sub(scratch.len()))
      .map_err(io::Error::other)?;
    scratch.resize(available.len(), 0);

    Ok(())
  }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Cursor {
  Visible,
  Hidden,
}

pub fn paint_desktop(
  desktop: &Desktop,
  output: &mut [u8],
  layout: FrameLayout,
) -> Result<(), Never> {
  let Ok(display) = desktop.primary_display();
  paint_scene(desktop, display, output, layout, Cursor::Visible)
}

pub fn paint_scene(
  desktop: &Desktop,
  display: Display,
  output: &mut [u8],
  layout: FrameLayout,
  cursor_mode: Cursor,
) -> Result<(), Never> {
  let Ok(()) = paint_scene_clipped(desktop, display, output, layout, None);

  match cursor_mode {
    Cursor::Visible => {
      let Ok(image) = desktop.cursor_image_on(display);
      paint_cursor(output, layout, display.geometry.logical, image)
    }
    Cursor::Hidden => Ok(()),
  }
}

fn paint_scene_clipped(
  desktop: &Desktop,
  display: Display,
  output: &mut [u8],
  layout: FrameLayout,
  clip: Option<Bounds<u32>>,
) -> Result<(), Never> {
  let Ok(mut commands) = desktop.render_commands(display);
  let target = Target {
    logical: display.geometry.logical,
    pixels: layout.extent,
    clip,
  };
  let mut renderer = SoftwareRenderer {
    bytes: output,
    pitch: layout.pitch,
  };

  match renderer.render(target, &mut commands) {
    Ok(()) => {}
    Err(fault) => {
      console_core_logging::warn!("compositor: could not repaint the damaged rows: {fault:?}")
    }
  }

  Ok(())
}

struct SoftwareRenderer<'pixels> {
  bytes: &'pixels mut [u8],
  pitch: u32,
}

impl SoftwareRenderer<'_> {
  fn draw(
    &mut self,
    projection: Projection,
    clip: Option<Bounds<u32>>,
    command: Draw<&Frame>,
  ) -> Result<(), RowLayoutError> {
    match command {
      Draw::Clear(color) => self.clear(projection.layout, clip, color),
      Draw::Image(Image { resource, area, transform, crop }) => {
        let Ok(()) = paint_window(self.bytes, projection, area, resource, transform, crop);

        Ok(())
      }
      Draw::Border(border) => {
        let Ok(()) = paint_border(self.bytes, projection, border);

        Ok(())
      }
    }
  }

  fn clear(
    &mut self,
    layout: FrameLayout,
    clip: Option<Bounds<u32>>,
    [red, green, blue]: [u8; 3],
  ) -> Result<(), RowLayoutError> {
    let fill = [blue, green, red, 0xff];

    match clip {
      Some(bounds) => {
        let Ok(origin) = bounds.top_left();
        let Ok(size) = bounds.size();
        let rows = cursor_background::picture_rows(self.bytes, layout, Rectangle { origin, size })?;

        for row in rows {
          row.as_chunks_mut::<4>().0.fill(fill);
        }
      }
      None => self.bytes.as_chunks_mut::<4>().0.fill(fill),
    }

    Ok(())
  }
}

impl<'image> Renderer<&'image Frame> for SoftwareRenderer<'_> {
  type Error = RowLayoutError;
  type Submission = ();

  fn render(
    &mut self,
    target: Target,
    commands: &mut dyn Iterator<Item = Draw<&'image Frame>>,
  ) -> Result<Self::Submission, Self::Error> {
    let layout = FrameLayout {
      extent: target.pixels,
      pitch: self.pitch,
    };
    let Ok(full) = Projection::full(layout, target.logical);
    let projection = match target.clip {
      Some(clip) => Projection { clip, ..full },
      None => full,
    };

    for command in commands {
      self.draw(projection, target.clip, command)?;
    }

    Ok(())
  }
}

fn paint_border(output: &mut [u8], projection: Projection, border: Border) -> Result<(), Never> {
  let Ok(bands) = border.bands();
  let [red, green, blue] = border.color;
  let fill = [blue, green, red, 0xff];
  let Ok(stride) = index(projection.layout.pitch);

  for band in bands {
    let Ok(bounds) = projection.pixel_edges(band.x0..band.x1, band.y0..band.y1);
    let clip = projection.clip;
    let Ok(visible) = bounds.intersect(Bounds {
      x0: i64::from(clip.x0),
      y0: i64::from(clip.y0),
      x1: i64::from(clip.x1),
      y1: i64::from(clip.y1),
    });
    let Ok(size) = visible.size();
    let Ok(first_row) = index(visible.y0);
    let Ok(height) = index(size.height);
    let Ok(first_column) = index(visible.x0);
    let Ok(last_column) = index(visible.x1);

    for row in output
      .chunks_exact_mut(stride.max(1))
      .skip(first_row)
      .take(height)
    {
      let (pixels, _) = row.as_chunks_mut::<4>();

      match pixels.get_mut(first_column..last_column.min(pixels.len())) {
        Some(covered) => covered.fill(fill),
        None => {}
      }
    }
  }

  Ok(())
}

pub fn paint_scanout(
  desktop: &Desktop,
  display: Display,
  scanout: &mut [u8],
  layout: FrameLayout,
  scratch: &mut Vec<u8>,
) -> io::Result<()> {
  match Equality::from(display.panel_size == layout.extent) {
    Equality::Equal => {}
    Equality::Unequal => return Err(io::Error::other("scanout mode does not match the display")),
  }

  let target = Scanout::from_buffer(layout, scanout)?;

  match display.transform {
    Transform::Normal => {
      let Ok(()) = paint_scene(
        desktop,
        display,
        target.bytes,
        target.layout,
        Cursor::Visible,
      );
      Ok(())
    }
    turn @ (Transform::Degrees90 | Transform::Degrees180 | Transform::Degrees270) => {
      let Ok(extent) = turn.picture_size(layout.extent);
      let pitch = extent
        .width
        .checked_mul(PIXEL_BYTES)
        .ok_or_else(|| io::Error::other(INVALID_SCANOUT))?;
      let upright = FrameLayout { extent, pitch };
      target.prepare_scratch(upright, scratch)?;
      let Ok(()) = paint_scene(desktop, display, scratch, upright, Cursor::Visible);

      rotate_scanout(turn, scratch, target)
    }
  }
}

fn rotate_scanout(
  transform: Transform,
  picture: &[u8],
  mut scanout: Scanout<'_>,
) -> io::Result<()> {
  let Ok(size) = transform.picture_size(scanout.layout.extent);

  rotate_region(
    transform,
    picture,
    &mut scanout,
    Rectangle {
      origin: Point::default(),
      size,
    },
  )
}

fn rotate_region(
  transform: Transform,
  picture: &[u8],
  scanout: &mut Scanout<'_>,
  area: Rectangle<u32>,
) -> io::Result<()> {
  let target = console_core_pixel_buffers::PixelTarget {
    bytes: scanout.bytes,
    size: scanout.layout.extent,
    stride: scanout.layout.pitch,
  };

  console_core_pixel_buffers::copy_rotated_region(transform, picture, target, area)
    .map_err(|_| io::Error::other(INVALID_SCANOUT))
}

pub fn paint_toplevel(
  capture: &crate::desktop::foreign_toplevels::Capture<'_>,
  output: &mut [u8],
  layout: FrameLayout,
) -> Result<(), Never> {
  let images = capture.pictures.iter().map(|picture| {
    Draw::Image(Image {
      resource: picture.frame,
      area: picture.area,
      crop: picture.source,
      transform: picture.transform,
    })
  });
  let mut commands = [Draw::Clear([0, 0, 0])].into_iter().chain(images);
  let target = Target {
    logical: capture.logical,
    pixels: layout.extent,
    clip: None,
  };
  let mut renderer = SoftwareRenderer {
    bytes: output,
    pitch: layout.pitch,
  };

  match renderer.render(target, &mut commands) {
    Ok(()) => {}
    Err(fault) => {
      console_core_logging::warn!("compositor: could not draw window capture: {fault:?}")
    }
  }

  paint_cursor(output, layout, capture.logical, capture.cursor)
}

fn paint_cursor(
  output: &mut [u8],
  layout: FrameLayout,
  logical: Size<u32>,
  image: CursorImage<'_>,
) -> Result<(), Never> {
  let at = match image {
    CursorImage::Hidden => return Ok(()),
    CursorImage::Default(at) => at,
    CursorImage::Surface(picture) => {
      return place_window(
        output,
        layout,
        logical,
        picture.area,
        picture.frame,
        picture.transform,
        picture.source,
      );
    }
  };

  let Ok(position) = default_cursor_position(logical, layout.extent, at);

  match position {
    Some(scaled) => cursor(output, layout, scaled),
    None => Ok(()),
  }
}

fn default_cursor_position(
  logical: Size<u32>,
  pixels: Size<u32>,
  at: Point<i32>,
) -> Result<Option<Point<u32>>, Never> {
  let viewport = Rectangle {
    origin: Point { x: 0, y: 0 },
    size: Size {
      width: i64::from(logical.width),
      height: i64::from(logical.height),
    },
  };
  let Ok(containment) = viewport.contains(Point {
    x: i64::from(at.x),
    y: i64::from(at.y),
  });

  match containment {
    Containment::Inside => {
      let Ok(scaled) = project_position(
        Point {
          x: f64::from(at.x),
          y: f64::from(at.y),
        },
        logical,
        pixels,
      );
      let Ok(x) = fitted::<i32, u32>(scaled.x);
      let Ok(y) = fitted::<i32, u32>(scaled.y);

      Ok(Some(Point { x, y }))
    }
    Containment::Outside => Ok(None),
  }
}

const DEFAULT_CURSOR_SIZE: Size<u32> = Size {
  width: 9,
  height: 13,
};

fn cursor(
  output: &mut [u8],
  layout: FrameLayout,
  Point { x, y }: Point<u32>,
) -> Result<(), Never> {
  let Ok(stride) = index(layout.pitch);
  let Ok(top) = index(y);
  let Ok(start) = index(x);

  let height = DEFAULT_CURSOR_SIZE
    .height
    .min(layout.extent.height.saturating_sub(y));

  for (row, pixels) in (0..height).zip(output.chunks_exact_mut(stride.max(1)).skip(top)) {
    let (columns, _) = pixels.as_chunks_mut::<4>();
    let width = match row {
      0..=8 => row.saturating_add(1),
      9..=12 => 4,
      _ => 0,
    };
    let visible = width.min(layout.extent.width.saturating_sub(x));

    for (column, pixel) in (0..visible).zip(columns.iter_mut().skip(start)) {
      let right = column.saturating_add(1).cmp(&width);
      *pixel = match (row, column, right) {
        (_, 0, _) | (0 | 12, _, _) | (_, _, Ordering::Equal) => [0x10, 0x10, 0x10, 0xff],
        _ => [0xf8, 0xf8, 0xf8, 0xff],
      };
    }
  }

  Ok(())
}

#[derive(Clone, Copy)]
struct Projection {
  layout: FrameLayout,
  logical: Size<u32>,
  clip: Bounds<u32>,
}

impl Projection {
  fn full(layout: FrameLayout, logical: Size<u32>) -> Result<Self, Never> {
    let clip = Bounds {
      x0: 0,
      y0: 0,
      x1: layout.extent.width,
      y1: layout.extent.height,
    };

    Ok(Self {
      layout,
      logical,
      clip,
    })
  }

  fn pixel_edges(self, x: Range<i32>, y: Range<i32>) -> Result<Bounds<i64>, Never> {
    let horizontal = AxisProjection {
      pixels: self.layout.extent.width,
      logical: self.logical.width,
    };
    let vertical = AxisProjection {
      pixels: self.layout.extent.height,
      logical: self.logical.height,
    };
    let Ok(left) = horizontal.edge(x.start);
    let Ok(right) = horizontal.edge(x.end);
    let Ok(top) = vertical.edge(y.start);
    let Ok(bottom) = vertical.edge(y.end);

    Ok(Bounds {
      x0: left,
      y0: top,
      x1: right,
      y1: bottom,
    })
  }
}

fn place_window(
  output: &mut [u8],
  layout: FrameLayout,
  logical: Size<u32>,
  tile: Rectangle<i32>,
  frame: &Frame,
  transform: PictureTransform,
  crop: Option<Rectangle<f64>>,
) -> Result<(), Never> {
  let target = Target {
    logical,
    pixels: layout.extent,
    clip: None,
  };
  let mut renderer = SoftwareRenderer {
    bytes: output,
    pitch: layout.pitch,
  };
  let mut commands = [Draw::Image(Image {
    resource: frame,
    area: tile,
    crop,
    transform,
  })]
  .into_iter();

  match renderer.render(target, &mut commands) {
    Ok(()) => {}
    Err(fault) => console_core_logging::warn!("compositor: could not draw surface: {fault:?}"),
  }

  Ok(())
}

fn paint_window(
  output: &mut [u8],
  projection: Projection,
  tile: Rectangle<i32>,
  frame: &Frame,
  transform: PictureTransform,
  crop: Option<Rectangle<f64>>,
) -> Result<(), Never> {
  let Ok(end) = tile.end();
  let Ok(placement) = projection.pixel_edges(tile.origin.x..end.x, tile.origin.y..end.y);
  let source = CompositeSource {
    pixels: &frame.pixels,
    size: frame.size,
    transform,
    crop,
    alpha: match frame.format {
      PixelFormat::Opaque => SourceAlpha::Opaque,
      PixelFormat::Premultiplied => SourceAlpha::Premultiplied,
    },
  };
  let target = PixelTarget {
    bytes: output,
    size: projection.layout.extent,
    stride: projection.layout.pitch,
  };

  match composite_nearest(source, target, placement, projection.clip) {
    Ok(()) => {}
    Err(fault) => {
      console_core_logging::warn!("compositor: could not paint window pixels: {fault:?}")
    }
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_geometry::Point;

  #[test]
  #[ignore = "opt-in software scanout rotation benchmark"]
  fn benchmark_handheld_scanout_rotation() -> io::Result<()> {
    use console_waiting::clock::SystemMonotonicClock;
    use std::hint::black_box;

    const FRAMES: u32 = 96;
    let panel = FrameLayout {
      extent: Size {
        width: 1600,
        height: 2560,
      },
      pitch: 6400,
    };
    let mut target = vec![0; const { 6400 * 2560 }];
    let picture = vec![0x33; target.len()];

    for rotation in [Transform::Degrees90, Transform::Degrees270] {
      for _ in 0..8 {
        let scanout = Scanout::from_buffer(panel, black_box(&mut target))?;
        rotate_scanout(rotation, black_box(&picture), scanout)?;
      }

      let Ok(started) = SystemMonotonicClock::observe();

      for _ in 0..FRAMES {
        let scanout = Scanout::from_buffer(panel, black_box(&mut target))?;
        rotate_scanout(rotation, black_box(&picture), scanout)?;
      }

      let Ok(elapsed) = SystemMonotonicClock::elapsed_since(started);
      let milliseconds = elapsed.as_secs_f64() * 1_000.0 / f64::from(FRAMES);
      println!(
        "{rotation:?} scanout rotation, {FRAMES} frames, {milliseconds:.3} milliseconds per frame"
      );
    }

    Ok(())
  }

  #[test]
  fn native_rotation_places_every_pixel_and_preserves_stride_padding() -> io::Result<()> {
    let panel = FrameLayout {
      extent: Size {
        width: 2,
        height: 3,
      },
      pitch: 12,
    };
    let picture = [1, 2, 3, 4, 5, 6].map(|value| [value, 0, 0, 255]);
    let rotations = [
      (Transform::Normal, [1, 2, 3, 4, 5, 6]),
      (Transform::Degrees90, [3, 6, 2, 5, 1, 4]),
      (Transform::Degrees180, [6, 5, 4, 3, 2, 1]),
      (Transform::Degrees270, [4, 1, 5, 2, 6, 3]),
    ];

    for (transform, expected) in rotations {
      let mut target = [0xa5; 36];
      let scanout = Scanout::from_buffer(panel, &mut target)?;
      rotate_scanout(transform, picture.as_flattened(), scanout)?;

      for (row, [left, right]) in target.chunks_exact(12).zip(expected.as_chunks::<2>().0) {
        assert_eq!(
          row,
          [*left, 0, 0, 255, *right, 0, 0, 255, 0xa5, 0xa5, 0xa5, 0xa5]
        );
      }
    }

    Ok(())
  }

  #[test]
  fn quarter_turns_match_panel_coordinates_across_strips_and_odd_padding() -> io::Result<()> {
    let panel = FrameLayout {
      extent: Size {
        width: 35,
        height: 67,
      },
      pitch: 143,
    };
    let count = panel.extent.width.saturating_mul(panel.extent.height);
    let picture: Vec<_> = (0..count).map(u32::to_le_bytes).collect();
    let Ok(pitch) = index(panel.pitch);
    let Ok(packed_width) = index(panel.extent.width.saturating_mul(PIXEL_BYTES));

    for rotation in [Transform::Degrees90, Transform::Degrees270] {
      let mut target = [0xa5; const { 143 * 67 }];
      let scanout = Scanout::from_buffer(panel, &mut target)?;
      rotate_scanout(rotation, picture.as_flattened(), scanout)?;
      let Ok(upright) = rotation.picture_size(panel.extent);

      for (y, row) in (0..panel.extent.height).zip(target.chunks_exact(pitch.max(1))) {
        let visible = row
          .get(..packed_width)
          .ok_or_else(|| io::Error::other(INVALID_SCANOUT))?;
        let padding = row
          .get(packed_width..)
          .ok_or_else(|| io::Error::other(INVALID_SCANOUT))?;
        assert_eq!(padding, [0xa5; 3]);

        for (x, pixel) in (0..panel.extent.width).zip(visible.as_chunks::<4>().0) {
          let Ok(source) = rotation.pixel_on_picture(panel.extent, Point { x, y });
          let position = source
            .y
            .saturating_mul(upright.width)
            .saturating_add(source.x);
          assert_eq!(*pixel, position.to_le_bytes());
        }
      }
    }

    Ok(())
  }

  #[test]
  fn scanout_rejects_truncated_buffers_and_rows_shorter_than_the_mode() -> io::Result<()> {
    let extent = Size {
      width: 2,
      height: 3,
    };
    let Ok(desktop) = Desktop::new(crate::desktop::OutputMode {
      size: extent,
      ..OUTPUT
    });
    let Ok(primary) = desktop.primary_display();

    for transform in [Transform::Normal, Transform::Degrees90] {
      let mut display = primary;
      display.transform = transform;
      let mut truncated = [0xa5; 35];
      let mut scratch = vec![0x5a; 4];

      for pitch in [12, 7] {
        let outcome = paint_scanout(
          &desktop,
          display,
          &mut truncated,
          FrameLayout { extent, pitch },
          &mut scratch,
        );

        match outcome {
          Err(fault) => assert_eq!(fault.to_string(), INVALID_SCANOUT),
          Ok(()) => return Err(io::Error::other("an invalid scanout was accepted")),
        }
      }

      assert_eq!(truncated, [0xa5; 35]);
      assert_eq!(scratch, [0x5a; 4]);
    }

    Ok(())
  }

  #[test]
  fn a_partially_offscreen_child_blends_its_visible_source_pixels() {
    let frame = Frame {
      size: Size {
        width: 3,
        height: 1,
      },
      pixels: vec![5, 0, 0, 255, 0, 0, 120, 128, 0, 0, 0, 0],
      format: PixelFormat::Premultiplied,
    };
    let tile = Rectangle {
      origin: Point { x: -1, y: 0 },
      size: Size {
        width: 3,
        height: 1,
      },
    };
    let extent = Size {
      width: 2,
      height: 1,
    };
    let mut pixels = [0, 80, 0, 255, 0, 80, 0, 255];
    let Ok(()) = place_window(
      &mut pixels,
      FrameLayout { extent, pitch: 8 },
      extent,
      tile,
      &frame,
      PictureTransform::NORMAL,
      None,
    );

    assert_eq!(pixels, [0, 40, 120, 255, 0, 80, 0, 255]);
  }

  #[test]
  fn scaled_opaque_pixels_follow_the_crop_and_preserve_padding() {
    let frame = Frame {
      size: Size {
        width: 3,
        height: 2,
      },
      pixels: [1, 2, 3, 4, 5, 6]
        .map(|blue| [blue, 0, 0, 0])
        .as_flattened()
        .to_vec(),
      format: PixelFormat::Opaque,
    };
    let area = Rectangle {
      origin: Point { x: 0, y: 0 },
      size: Size {
        width: 4,
        height: 2,
      },
    };
    let crop = Rectangle {
      origin: Point { x: 1.0, y: 0.0 },
      size: Size {
        width: 2.0,
        height: 2.0,
      },
    };
    let extent = Size {
      width: 4,
      height: 2,
    };
    let mut pixels = [0xa5; 40];
    let Ok(()) = place_window(
      &mut pixels,
      FrameLayout { extent, pitch: 20 },
      extent,
      area,
      &frame,
      PictureTransform::NORMAL,
      Some(crop),
    );

    let first = [
      [2, 0, 0, 255],
      [2, 0, 0, 255],
      [3, 0, 0, 255],
      [3, 0, 0, 255],
      [0xa5; 4],
    ];
    let second = [
      [5, 0, 0, 255],
      [5, 0, 0, 255],
      [6, 0, 0, 255],
      [6, 0, 0, 255],
      [0xa5; 4],
    ];

    for (row, expected) in pixels.chunks_exact(20).zip([first, second]) {
      assert_eq!(row, expected.as_flattened());
    }
  }

  const CLIPPING_LAYOUT: FrameLayout = FrameLayout {
    extent: Size {
      width: 8,
      height: 6,
    },
    pitch: 36,
  };

  #[test]
  fn clipping_a_scaled_window_and_border_preserves_sampling_and_untouched_pixels() {
    let logical = Size {
      width: 5,
      height: 4,
    };
    let tile = Rectangle {
      origin: Point { x: -1, y: 1 },
      size: Size {
        width: 5,
        height: 3,
      },
    };
    let crop = Rectangle {
      origin: Point { x: 0.5, y: 0.0 },
      size: Size {
        width: 2.5,
        height: 2.0,
      },
    };
    let frame = Frame {
      size: Size {
        width: 4,
        height: 2,
      },
      pixels: [10, 20, 30, 40, 50, 60, 70, 80]
        .map(|blue| [blue, 0, 0, 128])
        .as_flattened()
        .to_vec(),
      format: PixelFormat::Premultiplied,
    };
    let border = Border {
      area: tile,
      width: 1,
      color: [90, 100, 110],
    };
    let Ok(full) = Projection::full(CLIPPING_LAYOUT, logical);
    let clip = Bounds {
      x0: 2,
      y0: 2,
      x1: 7,
      y1: 5,
    };
    let (mut reference, mut partial) = ([0x25; 216], [0x25; 216]);

    for (pixels, projection) in [
      (&mut reference, full),
      (&mut partial, Projection { clip, ..full }),
    ] {
      let Ok(()) = paint_window(
        pixels,
        projection,
        tile,
        &frame,
        PictureTransform::NORMAL,
        Some(crop),
      );
      let Ok(()) = paint_border(pixels, projection, border);
    }

    for (y, (reference_row, observed)) in
      (0..).zip(reference.chunks_exact(36).zip(partial.chunks_exact(36)))
    {
      for (x, (before, after)) in
        (0..).zip(reference_row.chunks_exact(4).zip(observed.chunks_exact(4)))
      {
        let Ok(containment) = clip.contains(Point { x, y });
        let expected = match containment {
          Containment::Inside => before,
          Containment::Outside => &[0x25; 4],
        };

        assert_eq!(after, expected, "pixel {x}, {y}");
      }
    }
  }
}
