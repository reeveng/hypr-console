//! Software presentation of the nested output. The host can scale the outer
//! window. The client layout stays in the output's logical coordinates.

use crate::desktop::{Border, CursorImage, Desktop, DisplayList, OUTPUT, output::Display};
use crate::nested_input::{deliver, project_position};
use console_compositor_core::output::{AxisProjection, OutputGeometry};
use console_compositor_core::rendering::{Draw, Image, Renderer, Target};
use console_compositor_wayland_buffers::{Frame, PIXEL_BYTES, PixelFormat};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_computer_concepts::Equality;
use console_core_geometry::{Bounds, Containment, Point, Rectangle, Size};
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_number_conversion::{checked_index, fitted, index};
use console_core_picture_scaling::{CompositeSource, SourceAlpha, composite_nearest};
use console_core_pixel_buffers::{PixelTarget, RowLayoutError};
use console_core_screen_orientation::{PictureTransform, Transform};
use console_operating_system::wayland::server::backend::ObjectId;
use console_operating_system::wayland::surface::standing::drawing_notifications;
use console_operating_system::wayland::surface::{
  Closed, Drawing, PresentationFeedback, RelativePointerSupport, Surface, SurfaceError, Visible,
  Window,
};
use console_operating_system::wayland::{Connections, Effect};
use std::cmp::Ordering;
use std::io;
use std::ops::Range;
use std::os::fd::BorrowedFd;
use std::sync::mpsc::{Receiver, TryRecvError};

#[cfg(feature = "kms")]
pub mod accelerated;
mod cursor_background;
#[cfg(feature = "kms")]
mod mirror;
#[cfg(feature = "kms")]
pub use mirror::mirror;
mod nested_scene;
#[cfg(feature = "kms")]
pub mod retained;

pub struct Nested {
  surface: Surface,
  relative_pointer: RelativePointerSupport,
  frame: NestedFrame,
}

#[allow(
  clippy::large_enum_variant,
  reason = "the compositor reuses the scene in place between frames and only switches variants at session lock"
)]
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

#[derive(Clone, Copy)]
pub enum InputDelivery {
  None,
  Delivered,
}

impl Nested {
  #[must_use = "this effect does nothing until it is run"]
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

  pub fn wait(
    &mut self,
    sources: &[BorrowedFd<'_>],
  ) -> Result<(Closed, console_operating_system::wayland::waiting::Activity), SurfaceError> {
    let source = self
      .surface
      .perform(Surface::wait_with_activity(sources, None))?;
    let Ok(closed) = self.surface.closed();

    Ok((closed, source))
  }

  pub fn publish_input(
    &mut self,
    desktop: &mut Desktop,
    now: u32,
  ) -> Result<InputDelivery, Never> {
    let Ok(host) = self.surface.logical();
    let Ok(events) = self.surface.seat_events();
    let mut delivery = InputDelivery::None;

    let logical = match host {
      Some(configured) => configured,
      None => OUTPUT.size,
    };

    for event in events {
      delivery = InputDelivery::Delivered;
      let Ok(()) = deliver(event, logical, desktop, now);
    }

    Ok(delivery)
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
    desktop: &mut Desktop,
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
        let Ok(()) = desktop.resolve_buffers();
        self.draw_lock(desktop, lock)?;
        return Ok(Visible::Yes);
      }
      None => {}
    }

    self.draw_logical(desktop, paint, scale, logical)
  }

  fn draw_logical(
    &mut self,
    desktop: &mut Desktop,
    paint: crate::desktop::Paint,
    scale: console_operating_system::wayland::scale::Scale,
    logical: Size<u32>,
  ) -> Result<Visible, SurfaceError> {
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
            pitch: extent.width.within_limits_multiply(PIXEL_BYTES),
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
    let row_bytes = u64::from(columns).within_limits_multiply(u64::from(PIXEL_BYTES));

    match (columns, rows, u64::from(layout.pitch).cmp(&row_bytes)) {
      (0, _, _) | (_, 0, _) | (_, _, Ordering::Less) => {
        return Err(io::Error::other(INVALID_SCANOUT));
      }
      (_, _, Ordering::Equal | Ordering::Greater) => {}
    }

    let length = checked_index(u64::from(rows).within_limits_multiply(u64::from(layout.pitch)))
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
    let length = checked_index(
      u64::from(layout.pitch).within_limits_multiply(u64::from(layout.extent.height)),
    )
    .map_err(|_| io::Error::other(INVALID_SCANOUT))?;
    let available = self
      .bytes
      .get(..length)
      .ok_or_else(|| io::Error::other(INVALID_SCANOUT))?;
    scratch
      .try_reserve_exact(available.len().within_limits_subtract(scratch.len()))
      .map_err(io::Error::other)?;
    scratch.resize(available.len(), 0);

    Ok(())
  }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Cursor {
  #[default]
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

#[doc = "A packed, untransformed image can supply an XRGB capture directly. Use"]
#[doc = "the capture command stream so private layers are removed before occlusion."]
pub fn capture_source(
  desktop: &Desktop,
  display: Display,
  cursor: Cursor,
) -> Result<Option<&Frame>, Never> {
  match cursor {
    Cursor::Hidden => {}
    Cursor::Visible => {
      let Ok(image) = desktop.cursor_image_on(display);

      match image {
        CursorImage::Hidden => {}
        CursorImage::Default(_) | CursorImage::Themed(..) | CursorImage::Surface(_) => {
          return Ok(None);
        }
      }
    }
  }

  packed_output(desktop, display, Audience::Capture)
}

fn packed_output(
  desktop: &Desktop,
  display: Display,
  audience: Audience,
) -> Result<Option<&Frame>, Never> {
  let Ok(list) = desktop.display_list(display, audience);
  let Ok(mut commands) = list.commands();

  match (commands.next(), commands.next(), commands.next()) {
    (Some(Draw::Clear(_)), Some(Draw::Image(image)), None) => {
      let Ok(frame) = full_frame(&image, display.geometry.logical);
      Ok(frame.reject(|source| source.format != PixelFormat::Opaque))
    }
    _ => Ok(None),
  }
}

fn full_frame<'a>(
  image: &Image<&'a Frame>,
  logical: Size<u32>,
) -> Result<Option<&'a Frame>, Never> {
  let Ok(width) = fitted(logical.width);
  let Ok(height) = fitted(logical.height);
  let full = (
    image.area.origin,
    image.area.size,
    image.crop.is_none(),
    image.transform,
  ) == (
    Point::default(),
    Size { width, height },
    true,
    PictureTransform::NORMAL,
  );

  Ok(full.then_some(image.resource))
}

pub fn paint_region(
  desktop: &Desktop,
  display: Display,
  output: &mut [u8],
  region: Rectangle<u32>,
  cursor_mode: Cursor,
) -> Result<(), Never> {
  let layout = FrameLayout {
    extent: region.size,
    pitch: region.size.width.within_limits_multiply(PIXEL_BYTES),
  };
  let Ok(projection) = Projection::region(layout, display.geometry, region.origin);
  let Ok(list) = desktop.display_list(display, Audience::Capture);
  let Ok(()) = paint_projected_scene(&list, output, projection);

  match cursor_mode {
    Cursor::Visible => {
      let Ok(image) = desktop.cursor_image_on(display);
      paint_projected_cursor(output, projection, image)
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
  let Ok(list) = desktop.display_list(display, Audience::Display);
  paint_list_clipped(&list, output, layout, clip)
}

fn paint_list_clipped(
  list: &DisplayList<'_>,
  output: &mut [u8],
  layout: FrameLayout,
  clip: Option<Bounds<u32>>,
) -> Result<(), Never> {
  let Ok(full) = Projection::full(layout, list.display.geometry.logical);
  let projection = match clip {
    Some(clip_2) => Projection {
      clip: clip_2,
      ..full
    },
    None => full,
  };

  let Ok(()) = paint_projected_scene(list, output, projection);
  apply_gains_to_damage(output, layout, clip, list.gains)
}

fn apply_gains_to_damage(
  output: &mut [u8],
  layout: FrameLayout,
  clip: Option<Bounds<u32>>,
  [red, green, blue]: [u16; 3],
) -> Result<(), Never> {
  match (red, green, blue, layout.pitch) {
    (256, 256, 256, _) | (_, _, _, 0) => return Ok(()),
    _ => {}
  }

  let Ok(bounds) = apply_bounds(layout, clip);
  let Ok(pitch) = index(layout.pitch);
  let Ok(first) = index(bounds.y0);
  let Ok(rows) = index(bounds.y1.within_limits_subtract(bounds.y0));
  let Ok(left) = index(bounds.x0.within_limits_multiply(PIXEL_BYTES));
  let Ok(right) = index(
    bounds
      .x1
      .min(layout.extent.width)
      .within_limits_multiply(PIXEL_BYTES),
  );

  for row in output.chunks_mut(pitch.max(1)).skip(first).take(rows) {
    let pixels = match row.get_mut(left..right) {
      Some(bytes) => bytes,
      None => continue,
    };

    for [b, g, r, _] in pixels.as_chunks_mut::<4>().0 {
      for (channel, gain) in [(b, blue), (g, green), (r, red)] {
        let product = u32::from(*channel)
          .within_limits_multiply(u32::from(gain))
          .within_limits_add(128);
        let Ok(value) = fitted(product.wrapping_shr(8));
        *channel = value;
      }
    }
  }

  Ok(())
}

fn apply_bounds(layout: FrameLayout, clip: Option<Bounds<u32>>) -> Result<Bounds<u32>, Never> {
  Ok(match clip {
    Some(damage) => damage,
    None => Bounds {
      x0: 0,
      y0: 0,
      x1: layout.extent.width,
      y1: layout.extent.height,
    },
  })
}

pub enum Audience {
  Display,
  Capture,
}

fn paint_projected_scene(
  list: &DisplayList<'_>,
  output: &mut [u8],
  projection: Projection,
) -> Result<(), Never> {
  let Ok(mut commands) = list.commands();
  let mut renderer = SoftwareRenderer {
    bytes: output,
    pitch: projection.layout.pitch,
  };

  match renderer.render_projected(projection, &mut commands) {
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
  fn render_projected(
    &mut self,
    projection: Projection,
    commands: &mut dyn Iterator<Item = Draw<&Frame>>,
  ) -> Result<(), RowLayoutError> {
    let mut background = None;

    for command in commands {
      match command {
        Draw::Clear(color) => {
          background = Some(color);
          continue;
        }
        Draw::Image(_) | Draw::Border(_) => {}
      }

      self.render_command(projection, &mut background, &command)?;

      self.draw(projection, command)?;
    }

    self.render_background(projection, background)
  }

  fn render_command(
    &mut self,
    projection: Projection,
    background: &mut Option<[u8; 3]>,
    command: &Draw<&Frame>,
  ) -> Result<(), RowLayoutError> {
    match background.take() {
      Some(color) => {
        let Ok(coverage) = projection.coverage(command);

        match coverage {
          Coverage::Opaque => {}
          Coverage::NeedsBackground => self.clear(projection, color)?,
        }
      }
      None => {}
    }

    Ok(())
  }

  fn render_background(
    &mut self,
    projection: Projection,
    background: Option<[u8; 3]>,
  ) -> Result<(), RowLayoutError> {
    match background {
      Some(color) => self.clear(projection, color),
      None => Ok(()),
    }
  }

  fn draw(
    &mut self,
    projection: Projection,
    command: Draw<&Frame>,
  ) -> Result<(), RowLayoutError> {
    match command {
      Draw::Clear(color) => self.clear(projection, color),
      Draw::Image(Image {
        resource,
        area,
        transform,
        crop,
      }) => {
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
    projection: Projection,
    [red, green, blue]: [u8; 3],
  ) -> Result<(), RowLayoutError> {
    let fill = [blue, green, red, 0xff];
    let Ok(origin) = projection.clip.top_left();
    let Ok(size) = projection.clip.size();
    let rows =
      cursor_background::picture_rows(self.bytes, projection.layout, Rectangle { origin, size })?;

    for row in rows {
      row.as_chunks_mut::<4>().0.fill(fill);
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

    self.render_projected(projection, commands)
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
  let target = paint_from_buffer(display, scanout, layout)?;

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

fn paint_from_buffer(
  display: Display,
  scanout: &mut [u8],
  layout: FrameLayout,
) -> io::Result<Scanout<'_>> {
  match Equality::from(display.panel_size == layout.extent) {
    Equality::Equal => {}
    Equality::Unequal => return Err(io::Error::other("scanout mode does not match the display")),
  }

  Scanout::from_buffer(layout, scanout)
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
  let Ok(projection) = Projection::full(layout, logical);
  paint_projected_cursor(output, projection, image)
}

fn paint_projected_cursor(
  output: &mut [u8],
  projection: Projection,
  image: CursorImage<'_>,
) -> Result<(), Never> {
  match image {
    CursorImage::Hidden => Ok(()),
    CursorImage::Default(arrow) => paint_builtin_cursor(output, projection, arrow),
    CursorImage::Themed(area, frame) => paint_window(
      output,
      projection,
      area,
      frame,
      PictureTransform::NORMAL,
      None,
    ),
    CursorImage::Surface(picture) => paint_window(
      output,
      projection,
      picture.area,
      picture.frame,
      picture.transform,
      picture.source,
    ),
  }
}

fn paint_builtin_cursor(
  output: &mut [u8],
  projection: Projection,
  arrow: crate::desktop::BuiltinCursor,
) -> Result<(), Never> {
  let geometry = projection.geometry;
  let Ok(position) = default_cursor_position(geometry.logical, geometry.pixels, arrow.at);

  match position {
    Some(scaled) => cursor(
      output,
      projection.layout,
      scaled,
      projection.origin,
      arrow.pixels,
    ),
    None => Ok(()),
  }
}

pub(crate) fn default_cursor_position(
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

pub(crate) const DEFAULT_CURSOR_SIZE: Size<u32> = Size {
  width: 9,
  height: 13,
};

#[cfg(feature = "kms")]
pub fn paint_desktop_pointer(
  desktop: &Desktop,
  output: &mut [u8],
  extent: Size<u32>,
  pitch: u32,
) -> Result<(), Never> {
  paint_pointer_plane(desktop.arrow.as_ref(), output, extent, pitch)
}

#[cfg(any(feature = "kms", test))]
pub(crate) fn paint_pointer_plane(
  arrow: Option<&crate::cursor_theme::Arrow>,
  output: &mut [u8],
  extent: Size<u32>,
  pitch: u32,
) -> Result<(), Never> {
  output.fill(0);
  if let Some(arrow) = arrow {
    let Ok(stride) = index(pitch);
    let Ok(row) = index(arrow.frame.size.width.within_limits_multiply(PIXEL_BYTES));
    for (target, pixels) in output
      .chunks_exact_mut(stride.max(1))
      .zip(arrow.frame.pixels.chunks_exact(row.max(1)))
    {
      if let Some(dest) = target.get_mut(..row) {
        dest.copy_from_slice(pixels);
      }
    }
    return Ok(());
  }
  let origin = Point { x: 0, y: 0 };
  cursor(
    output,
    FrameLayout { extent, pitch },
    origin,
    origin,
    DEFAULT_CURSOR_SIZE,
  )
}

fn cursor(
  output: &mut [u8],
  layout: FrameLayout,
  Point { x, y }: Point<u32>,
  origin: Point<u32>,
  size: Size<u32>,
) -> Result<(), Never> {
  let Ok(stride) = index(layout.pitch);
  let left = x.within_limits_subtract(origin.x);
  let top = y.within_limits_subtract(origin.y);
  let Ok(first_row) = index(top);
  let Ok(first_column) = index(left);
  let skip_rows = origin.y.within_limits_subtract(y);
  let skip_columns = origin.x.within_limits_subtract(x);

  let height = size
    .height
    .within_limits_subtract(skip_rows)
    .min(layout.extent.height.within_limits_subtract(top));

  for (row, pixels) in (skip_rows..skip_rows.within_limits_add(height))
    .zip(output.chunks_exact_mut(stride.max(1)).skip(first_row))
  {
    let (columns, _) = pixels.as_chunks_mut::<4>();
    let source_row = row
      .within_limits_multiply(DEFAULT_CURSOR_SIZE.height)
      .div_euclid(size.height.max(1));
    let Ok(width) = cursor_for_pixels(source_row);
    let visible = size
      .width
      .within_limits_subtract(skip_columns)
      .min(layout.extent.width.within_limits_subtract(left));

    'columns: for (column, pixel) in (skip_columns..skip_columns.within_limits_add(visible))
      .zip(columns.iter_mut().skip(first_column))
    {
      let source_column = column
        .within_limits_multiply(DEFAULT_CURSOR_SIZE.width)
        .div_euclid(size.width.max(1));
      let right = source_column.within_limits_add(1).cmp(&width);
      *pixel = match (source_row, source_column, right) {
        (_, _, Ordering::Greater) => break 'columns,
        (_, 0, _) | (0 | 12, _, _) | (_, _, Ordering::Equal) => [0x10, 0x10, 0x10, 0xff],
        _ => [0xf8, 0xf8, 0xf8, 0xff],
      };
    }
  }

  Ok(())
}

fn cursor_for_pixels(row: u32) -> Result<u32, Never> {
  let width: u32 = match row {
    0..=8 => row.within_limits_add(1),
    9..=12 => 4,
    _ => 0,
  };
  Ok(width)
}

enum Coverage {
  Opaque,
  NeedsBackground,
}

#[derive(Clone, Copy)]
struct Projection {
  layout: FrameLayout,
  geometry: OutputGeometry,
  origin: Point<u32>,
  clip: Bounds<u32>,
}

impl Projection {
  fn coverage(self, command: &Draw<&Frame>) -> Result<Coverage, Never> {
    let image = match command {
      Draw::Image(image) => image,
      Draw::Border(_) | Draw::Clear(_) => return Ok(Coverage::NeedsBackground),
    };
    let Ok(end) = image.area.end();
    let start = image.area.origin;
    let Ok(bounds) = self.pixel_edges(start.x..end.x, start.y..end.y);
    Ok(
      match (
        image.resource.format,
        bounds.x0 <= i64::from(self.clip.x0),
        bounds.y0 <= i64::from(self.clip.y0),
        bounds.x1 >= i64::from(self.clip.x1),
        bounds.y1 >= i64::from(self.clip.y1),
      ) {
        (PixelFormat::Opaque, true, true, true, true) => Coverage::Opaque,
        _ => Coverage::NeedsBackground,
      },
    )
  }

  fn full(layout: FrameLayout, logical: Size<u32>) -> Result<Self, Never> {
    Self::region(
      layout,
      OutputGeometry {
        pixels: layout.extent,
        logical,
      },
      Point::default(),
    )
  }

  fn region(
    layout: FrameLayout,
    geometry: OutputGeometry,
    origin: Point<u32>,
  ) -> Result<Self, Never> {
    let local = Rectangle {
      origin: Point::default(),
      size: layout.extent,
    };
    let Ok(clip) = local.bounds();

    Ok(Self {
      layout,
      geometry,
      origin,
      clip,
    })
  }

  fn pixel_edges(self, x: Range<i32>, y: Range<i32>) -> Result<Bounds<i64>, Never> {
    let horizontal = AxisProjection {
      pixels: self.geometry.pixels.width,
      logical: self.geometry.logical.width,
    };
    let vertical = AxisProjection {
      pixels: self.geometry.pixels.height,
      logical: self.geometry.logical.height,
    };
    let Ok(left) = horizontal.edge(x.start);
    let Ok(right) = horizontal.edge(x.end);
    let Ok(top) = vertical.edge(y.start);
    let Ok(bottom) = vertical.edge(y.end);
    let origin_x = i64::from(self.origin.x);
    let origin_y = i64::from(self.origin.y);

    Ok(Bounds {
      x0: left.within_limits_subtract(origin_x),
      y0: top.within_limits_subtract(origin_y),
      x1: right.within_limits_subtract(origin_x),
      y1: bottom.within_limits_subtract(origin_y),
    })
  }
}

#[cfg(test)]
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
  let image = Image {
    resource: frame,
    area: tile,
    transform,
    crop,
  };

  match composite_window(output, projection, &image, None) {
    Ok(()) => {}
    Err(fault) => {
      console_core_logging::warn!("compositor: could not paint window pixels: {fault:?}")
    }
  }

  Ok(())
}

fn composite_window(
  output: &mut [u8],
  projection: Projection,
  image: &Image<&Frame>,
  background: Option<[u8; 3]>,
) -> Result<(), RowLayoutError> {
  let tile = image.area;
  let Ok(end) = tile.end();
  let Ok(placement) = projection.pixel_edges(tile.origin.x..end.x, tile.origin.y..end.y);
  let frame = image.resource;
  let source = CompositeSource {
    pixels: &frame.pixels,
    size: frame.size,
    transform: image.transform,
    crop: image.crop,
    alpha: match (frame.format, background) {
      (PixelFormat::Opaque, _) => SourceAlpha::Opaque,
      (PixelFormat::Premultiplied, None) => SourceAlpha::Premultiplied,
      (PixelFormat::Premultiplied, Some([red, green, blue])) => {
        SourceAlpha::PremultipliedOn([blue, green, red])
      }
    },
  };
  let target = PixelTarget {
    bytes: output,
    size: projection.layout.extent,
    stride: projection.layout.pitch,
  };

  composite_nearest(source, target, placement, projection.clip)
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply};
  use console_core_geometry::Point;

  #[test]
  #[ignore = "opt-in Criterion software composition benchmark"]
  fn benchmark_window_composition() -> io::Result<()> {
    use console_compositor_wayland_buffers::frame_pixels;
    use criterion::Criterion;
    use std::hint::black_box;

    let nested = Size {
      width: 800,
      height: 480,
    };
    let panel = Size {
      width: 1600,
      height: 2560,
    };
    let icon = Size {
      width: 64,
      height: 64,
    };
    let mut runner = Criterion::default()
      .without_plots()
      .sample_size(30)
      .warm_up_time(console_core_time::Duration::from_millis(500))
      .measurement_time(console_core_time::Duration::from_secs(2));
    let mut group = runner.benchmark_group("composition");

    for (name, size, extent, format) in [
      ("opaque", nested, nested, PixelFormat::Opaque),
      ("enlarged", icon, nested, PixelFormat::Opaque),
      ("panel", panel, panel, PixelFormat::Opaque),
      ("translucent", nested, nested, PixelFormat::Premultiplied),
    ] {
      let mut pixels = frame_pixels(size)?;
      pixels.as_chunks_mut::<4>().0.fill([0x50, 0x14, 0x25, 0x80]);
      let frame = Frame {
        pixels,
        size,
        format,
      };
      let layout = FrameLayout {
        extent,
        pitch: extent.width.within_limits_multiply(PIXEL_BYTES),
      };
      let Ok(projection) = Projection::full(layout, extent);
      let Ok(width) = fitted(extent.width);
      let Ok(height) = fitted(extent.height);
      let tile = Rectangle {
        origin: Point::default(),
        size: Size { width, height },
      };
      let mut target = frame_pixels(extent)?;

      let _measured = group.bench_function(name, |bench| {
        bench.iter(|| {
          let Ok(()) = paint_window(
            black_box(&mut target),
            projection,
            tile,
            black_box(&frame),
            PictureTransform::NORMAL,
            None,
          );
        });
      });
    }

    group.finish();

    Ok(())
  }

  #[test]
  #[ignore = "opt-in software scanout rotation benchmark"]
  fn benchmark_handheld_scanout_rotation() -> io::Result<()> {
    use console_operating_system_waiting::clock::SystemMonotonicClock;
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
    let count = panel
      .extent
      .width
      .within_limits_multiply(panel.extent.height);
    let picture: Vec<_> = (0..count).map(u32::to_le_bytes).collect();
    let Ok(pitch) = index(panel.pitch);
    let Ok(packed_width) = index(panel.extent.width.within_limits_multiply(PIXEL_BYTES));

    for rotation in [Transform::Degrees90, Transform::Degrees270] {
      let target = check_rotation(panel, &picture, rotation)?;
      let Ok(upright) = rotation.picture_size(panel.extent);

      for (y, row) in (0..panel.extent.height).zip(target.chunks_exact(pitch.max(1))) {
        let visible = row
          .get(..packed_width)
          .ok_or_else(|| io::Error::other(INVALID_SCANOUT))?;
        let padding = row
          .get(packed_width..)
          .ok_or_else(|| io::Error::other(INVALID_SCANOUT))?;
        assert_eq!(padding, [0xa5; 3]);

        let Ok(()) = check_row(panel, rotation, upright, y, visible);
      }
    }

    Ok(())
  }

  #[cfg(test)]
  fn check_rotation(
    panel: FrameLayout,
    picture: &[[u8; 4]],
    rotation: Transform,
  ) -> io::Result<[u8; 9581]> {
    let mut target = [0xa5; const { 143 * 67 }];
    let scanout = Scanout::from_buffer(panel, &mut target)?;
    rotate_scanout(rotation, picture.as_flattened(), scanout)?;
    Ok(target)
  }

  #[cfg(test)]
  fn check_row(
    panel: FrameLayout,
    rotation: Transform,
    upright: Size<u32>,
    y: u32,
    visible: &[u8],
  ) -> core::result::Result<(), Never> {
    for (x, pixel) in (0..panel.extent.width).zip(visible.as_chunks::<4>().0) {
      let Ok(source) = rotation.pixel_on_picture(panel.extent, Point { x, y });
      let position = source
        .y
        .within_limits_multiply(upright.width)
        .within_limits_add(source.x);
      assert_eq!(*pixel, position.to_le_bytes());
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
  fn clearing_a_full_frame_preserves_row_padding_and_trailing_storage()
  -> Result<(), RowLayoutError> {
    let extent = Size {
      width: 1,
      height: 2,
    };
    let target = Target {
      pixels: extent,
      logical: extent,
      clip: None,
    };
    let mut pixels = [0xa5; 16];
    let mut renderer = SoftwareRenderer {
      bytes: &mut pixels,
      pitch: 5,
    };
    renderer.render(target, &mut [Draw::Clear([1, 2, 3])].into_iter())?;
    assert_eq!(
      pixels,
      [
        3, 2, 1, 255, 0xa5, 3, 2, 1, 255, 0xa5, 0xa5, 0xa5, 0xa5, 0xa5, 0xa5, 0xa5
      ]
    );
    Ok(())
  }

  #[test]
  fn clear_survives_partial_transparent_and_empty_scenes() -> Result<(), RowLayoutError> {
    let extent = Size {
      width: 2,
      height: 1,
    };
    let target = Target {
      pixels: extent,
      logical: extent,
      clip: None,
    };
    let background = [3, 2, 1, 255];
    let image = [0, 0, 0, 255];
    let mut pixels = [0xa5; 8];

    for (format, width, expected) in [
      (PixelFormat::Opaque, 2, [image, image]),
      (PixelFormat::Opaque, 1, [image, background]),
      (PixelFormat::Premultiplied, 2, [background, background]),
    ] {
      pixels.fill(0xa5);
      let frame = Frame {
        size: Size {
          width: 1,
          height: 1,
        },
        pixels: vec![0; 4],
        format,
      };
      let area = Rectangle {
        origin: Point::default(),
        size: Size { width, height: 1 },
      };
      let mut commands = [
        Draw::Clear([1, 2, 3]),
        Draw::Image(Image {
          resource: &frame,
          area,
          transform: PictureTransform::NORMAL,
          crop: None,
        }),
      ]
      .into_iter();
      let mut renderer = SoftwareRenderer {
        bytes: &mut pixels,
        pitch: 8,
      };
      renderer.render(target, &mut commands)?;
      assert_eq!(pixels, expected.as_flattened());
    }

    pixels.fill(0xa5);
    let mut renderer = SoftwareRenderer {
      bytes: &mut pixels,
      pitch: 8,
    };
    renderer.render(target, &mut [Draw::Clear([1, 2, 3])].into_iter())?;
    assert_eq!(pixels, [background, background].as_flattened());
    Ok(())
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
  fn clipping_and_cropping_a_scaled_window_and_border_preserves_pixels() -> io::Result<()> {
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
    let region = Rectangle {
      origin: Point { x: 2, y: 2 },
      size: Size {
        width: 5,
        height: 3,
      },
    };
    let Ok(clip) = region.bounds();
    let Ok(compact) = Projection::region(
      FrameLayout {
        extent: region.size,
        pitch: 20,
      },
      full.geometry,
      region.origin,
    );
    let (mut reference, mut partial) = ([0x25; 216], [0x25; 216]);
    let mut cropped = [0x25; 60];

    paint_window_samples(
      (&mut reference, &mut partial, &mut cropped),
      (full, clip, compact),
      tile,
      &frame,
      border,
      crop,
    )?;

    check_clipped_pixels(&reference, &partial, clip)?;

    check_region_pixels(&reference, &cropped)
  }

  fn paint_window_samples(
    (reference, partial, cropped): (&mut [u8], &mut [u8], &mut [u8]),
    (full, clip, compact): (Projection, Bounds<u32>, Projection),
    tile: Rectangle<i32>,
    frame: &Frame,
    border: Border,
    crop: Rectangle<f64>,
  ) -> io::Result<()> {
    for (pixels, projection) in [
      (reference, full),
      (partial, Projection { clip, ..full }),
      (cropped, compact),
    ] {
      let Ok(()) = paint_window(
        pixels,
        projection,
        tile,
        frame,
        PictureTransform::NORMAL,
        Some(crop),
      );
      let Ok(()) = paint_border(pixels, projection, border);
    }

    Ok(())
  }

  fn check_clipped_pixels(reference: &[u8], partial: &[u8], clip: Bounds<u32>) -> io::Result<()> {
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

    Ok(())
  }

  #[test]
  fn cropping_a_scaled_default_cursor_preserves_the_visible_part() -> io::Result<()> {
    let logical = Size {
      width: 5,
      height: 4,
    };
    let Ok(full) = Projection::full(CLIPPING_LAYOUT, logical);
    let Ok(compact) = Projection::region(
      FrameLayout {
        extent: Size {
          width: 5,
          height: 3,
        },
        pitch: 20,
      },
      full.geometry,
      Point { x: 2, y: 2 },
    );
    let cursor = CursorImage::Default(crate::desktop::BuiltinCursor {
      at: Point { x: 1, y: 1 },
      pixels: DEFAULT_CURSOR_SIZE,
    });
    let mut reference = [0; 216];
    let mut cropped = [0; 60];
    let Ok(()) = paint_projected_cursor(&mut reference, full, cursor);
    let Ok(()) = paint_projected_cursor(&mut cropped, compact, cursor);
    assert!(cropped.iter().any(|byte| *byte != 0));

    check_region_pixels(&reference, &cropped)
  }

  fn check_region_pixels(reference: &[u8; 216], cropped: &[u8; 60]) -> io::Result<()> {
    let full_rows = reference.chunks_exact(36).skip(2);

    for (full, packed) in full_rows.zip(cropped.chunks_exact(20)) {
      let expected = full
        .get(8..28)
        .ok_or_else(|| io::Error::other(INVALID_SCANOUT))?;
      assert_eq!(packed, expected);
    }

    Ok(())
  }
}

#[cfg(test)]
mod night_light {
  use super::*;

  #[test]
  fn adjusts_only_new_pixels_and_preserves_alpha_and_padding() {
    let mut buffer = [200; 24];
    let layout = FrameLayout {
      extent: Size {
        width: 2,
        height: 2,
      },
      pitch: 12,
    };
    let clip = Bounds {
      x0: 1,
      y0: 1,
      x1: 2,
      y1: 2,
    };
    let Ok(()) = apply_gains_to_damage(&mut buffer, layout, Some(clip), [512, 256, 128]);
    assert_eq!(buffer.get(16..20), Some([100, 200, 255, 200].as_slice()));
    assert_eq!(buffer.get(..16), Some([200; 16].as_slice()));
    assert_eq!(buffer.get(20..), Some([200; 4].as_slice()));
  }
}
