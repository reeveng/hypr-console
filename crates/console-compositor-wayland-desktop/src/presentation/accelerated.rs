//! Record portable drawing commands through the compositor graphics contract.

use super::{FrameLayout, Projection, paint_list_clipped};
use crate::desktop::DisplayList;
use console_compositor_core::rendering::{Draw, Image, Renderer, Target};
pub use console_compositor_graphics::Outcome;
use console_compositor_graphics::{
  self as graphics, Alpha, Device, DisplayQueue, ImportSupport, LinearLayout, Scene, Selection,
};
use console_compositor_wayland_buffers::graphics::scanout::Lease;
use console_compositor_wayland_buffers::graphics::{Format, Importer, Layout, Pixels};
use console_compositor_wayland_buffers::{Frame, PixelFormat};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_geometry::{Bounds, Size};
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_number_conversion::{checked_index, fitted, index};
use console_core_picture_scaling::SamplingAxis;
use console_core_pixel_buffers::RowLayout;
use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::sync::{Arc, Mutex, MutexGuard, TryLockError};

pub struct Accelerated {
  device: QueueAccess,
  maps: SampleMaps,
  pixels: Vec<u32>,
}

#[derive(Default)]
struct SampleMaps {
  columns: Vec<u32>,
  rows: Vec<u32>,
}

#[derive(Clone)]
struct QueueAccess(Arc<Mutex<Box<dyn Device>>>);

impl QueueAccess {
  fn new(device: Box<dyn Device>) -> Result<Self, Never> {
    Ok(Self(Arc::new(Mutex::new(device))))
  }

  fn try_lock(&self) -> io::Result<MutexGuard<'_, Box<dyn Device>>> {
    self.0.try_lock().map_err(|fault| match fault {
      TryLockError::WouldBlock => io::Error::from(io::ErrorKind::WouldBlock),
      TryLockError::Poisoned(_poisoned) => io::Error::other("graphics device is unavailable"),
    })
  }
}

impl Accelerated {
  pub fn open(selection: Selection<'_>) -> io::Result<Option<Self>> {
    let Some(driver) = graphics::open(selection)? else {
      return Ok(None);
    };
    let Ok(device) = QueueAccess::new(driver);
    Ok(Some(Self {
      device,
      maps: SampleMaps::default(),
      pixels: Vec::new(),
    }))
  }

  pub fn nested_importer() -> Result<Option<Box<dyn Importer>>, Never> {
    match Self::open(Selection::Hardware) {
      Ok(Some(renderer)) => renderer.importer(),
      Ok(None) => Ok(None),
      Err(fault) => {
        console_core_logging::debug!("compositor: nested graphics import unavailable: {fault}");
        Ok(None)
      }
    }
  }

  pub fn importer(&self) -> Result<Option<Box<dyn Importer>>, Never> {
    let available = match self.device.try_lock() {
      Ok(device) => {
        let Ok(support) = device.graphics_buffer_support();
        support
      }
      Err(_poisoned) => ImportSupport::Unavailable,
    };

    Ok(match available {
      ImportSupport::Import => Some(Box::new(GraphicsImporter(self.device.clone()))),
      ImportSupport::Unavailable => None,
    })
  }

  pub(super) fn paint(
    &mut self,
    list: &DisplayList<'_>,
    bytes: &mut [u8],
    layout: FrameLayout,
    clip: Option<Bounds<u32>>,
  ) -> Result<(), Never> {
    let target = Target {
      logical: list.display.geometry.logical,
      pixels: layout.extent,
      clip,
    };
    let Ok(mut commands) = list.commands();
    let mut surface = Surface {
      renderer: self,
      bytes,
      pitch: layout.pitch,
    };

    match surface.render(target, &mut commands) {
      Ok(()) => super::apply_gains_to_damage(bytes, layout, clip, list.gains),
      Err(fault) => {
        console_core_logging::debug!(
          "compositor: graphics composition fell back for this frame: {fault}"
        );
        paint_list_clipped(list, bytes, layout, clip)
      }
    }
  }
}

/// Drop the queue before releasing the leases held by an outstanding job.
pub struct DisplayRenderer {
  queue: Box<dyn DisplayQueue>,
  held: Vec<Lease>,
  maps: SampleMaps,
}

impl DisplayRenderer {
  pub fn open(card: std::os::fd::BorrowedFd<'_>) -> io::Result<Option<Self>> {
    Ok(graphics::open_display(card)?.map(|queue| Self {
      queue,
      held: Vec::new(),
      maps: SampleMaps::default(),
    }))
  }

  pub fn wake(&self) -> std::os::fd::BorrowedFd<'_> {
    self.queue.wake()
  }

  pub fn finish(&mut self, budget: console_core_time::Duration) -> io::Result<()> {
    let _retired = self.queue.finish(budget)?;
    self.held.clear();
    Ok(())
  }

  pub fn ready(&mut self) -> io::Result<Outcome> {
    let outcome = self.queue.ready()?;
    self.held.clear();
    Ok(outcome)
  }

  pub fn submit(
    &mut self,
    desktop: &crate::desktop::Desktop,
    display: crate::desktop::output::Display,
    retained: &mut super::retained::RetainedScanout,
    descriptor: OwnedFd,
    mode: console_operating_system::kms::OutputMode,
  ) -> io::Result<()> {
    let Ok(cursor) = desktop.primary_cursor(display, retained.primary_cursor);
    let Ok(list) = desktop.display_list(display, super::Audience::Display);
    let Ok(extent) = display.transform.picture_size(mode.size);
    if display.geometry.pixels != extent {
      return Err(io::Error::from(io::ErrorKind::Unsupported));
    }
    let Ok(revision) = desktop.scene_revision(&list, cursor);
    let Ok(update) = retained.display_damage(revision, display, cursor, mode.slot);
    let layout = FrameLayout {
      pitch: mode.pitch,
      extent,
    };
    let Ok(full) = Projection::full(layout, display.geometry.logical);
    let Ok(area) = mode.size.area();
    let pixels = checked_index(area).map_err(io::Error::other)?;
    let scene = self.queue.record(full.clip)?;
    let Ok(parts) = update
      .clip
      .as_ref()
      .map(console_core_geometry::PixelRegions::parts)
      .transpose();
    let held = &mut self.held;
    for &clip in parts.into_iter().flatten() {
      let projection = Projection { clip, ..full };
      let recorded = Self::record(
        scene,
        &mut self.maps,
        &list,
        cursor,
        projection,
        pixels,
        held,
      );
      if let Err(fault) = recorded {
        let Ok(()) = self.queue.cancel_recording();
        held.clear();
        return Err(fault);
      }
    }
    if let Err(fault) = self.queue.submit(graphics::Target {
      descriptor,
      layout: LinearLayout {
        size: mode.size,
        stride: mode.pitch,
        offset: 0,
      },
      transform: display.transform,
      regions: update.clip,
    }) {
      held.clear();
      return Err(fault);
    }
    let Ok(()) = retained.submitted(update);
    Ok(())
  }

  fn record(
    scene: &mut dyn Scene,
    maps: &mut SampleMaps,
    list: &DisplayList<'_>,
    cursor: crate::desktop::CursorImage<'_>,
    projection: Projection,
    pixels: usize,
    held: &mut Vec<Lease>,
  ) -> io::Result<()> {
    use crate::desktop::CursorImage;
    use console_core_screen_orientation::PictureTransform;
    let clip = projection.clip;
    let Ok(commands) = list.graphics_commands();
    let overlay = match cursor {
      CursorImage::Hidden | CursorImage::Default(_) => None,
      CursorImage::Surface(picture) => Some(Image {
        resource: picture.frame,
        area: picture.area,
        crop: picture.source,
        transform: picture.transform,
      }),
      CursorImage::Themed(area, frame) => Some(Image {
        resource: frame,
        area,
        crop: None,
        transform: PictureTransform::NORMAL,
      }),
    };
    for draw in commands {
      match draw {
        Draw::Clear(color) => scene.fill(clip, color)?,
        Draw::Border(border) => add_border(scene, projection, border)?,
        Draw::Image(image) => {
          let (frame, lease) = image.resource;
          let layer = Image {
            resource: frame,
            area: image.area,
            crop: image.crop,
            transform: image.transform,
          };
          add_image(
            scene,
            projection,
            layer,
            pixels,
            maps,
            lease.map(|source| (source, &mut *held)),
          )?;
        }
      }
    }
    scene.gains(clip, list.gains)?;
    if let Some(image) = overlay {
      add_image(scene, projection, image, pixels, maps, None)?;
    }
    if let CursorImage::Default(arrow) = cursor {
      add_builtin_cursor(scene, projection, arrow)?;
    }

    Ok(())
  }
}

fn add_builtin_cursor(
  scene: &mut dyn Scene,
  projection: Projection,
  arrow: crate::desktop::BuiltinCursor,
) -> io::Result<()> {
  let Ok(area) = super::cursor_background::cursor_area(
    projection.geometry,
    crate::desktop::CursorImage::Default(arrow),
  );
  let Some(area) = area else { return Ok(()) };
  let Ok(full) = area.bounds();
  let Ok(bounds) = full.intersect(projection.clip);
  let Ok(size) = bounds.size();
  if size.width == 0 || size.height == 0 {
    return Ok(());
  }
  let Ok(origin) = bounds.top_left();
  let layout = FrameLayout {
    pitch: size.width.within_limits_multiply(4),
    extent: size,
  };
  let Ok(local) = Projection::region(layout, projection.geometry, origin);
  let mut pixels = console_compositor_wayland_buffers::frame_pixels(size)?;
  let Ok(()) = super::paint_builtin_cursor(&mut pixels, local, arrow);
  let columns: Vec<_> = (0..size.width).collect();
  let rows: Vec<_> = (0..size.height).collect();
  scene.image(graphics::Image {
    pixels: pixels.as_chunks::<4>().0,
    size,
    bounds,
    columns: &columns,
    rows: &rows,
    transform: console_core_screen_orientation::PictureTransform::NORMAL,
    alpha: Alpha::Premultiplied,
  })
}

fn add_border(
  scene: &mut dyn Scene,
  projection: Projection,
  border: console_compositor_core::rendering::Border,
) -> io::Result<()> {
  let Ok(bands) = border.bands();
  for band in bands {
    let Ok(bounds) = projection.pixel_edges(band.x0..band.x1, band.y0..band.y1);
    let Ok(visible) = intersect(bounds, projection.clip);
    scene.fill(visible, border.color)?;
  }
  Ok(())
}

struct GraphicsImporter(QueueAccess);

struct ImportedPixels {
  device: QueueAccess,
  descriptor: OwnedFd,
  layout: LinearLayout,
}

impl Importer for GraphicsImporter {
  fn render_node(&self) -> Result<Option<u64>, Never> {
    match self.0.try_lock() {
      Ok(device) => device.render_node(),
      Err(_) => Ok(None),
    }
  }

  fn formats(&self) -> &[Format] {
    &[
      Format::Xrgb2101010,
      Format::BlueGreenRedUnused,
      Format::BlueGreenRedAlpha,
      Format::RedGreenBlueUnused,
      Format::RedGreenBlueAlpha,
    ]
  }

  fn import(&mut self, descriptor: OwnedFd, layout: Layout) -> io::Result<Box<dyn Pixels>> {
    let source = LinearLayout {
      size: layout.size,
      stride: layout.stride,
      offset: layout.offset,
    };
    let device = self.0.try_lock()?;
    device.check_import(descriptor.as_fd(), source)?;

    Ok(Box::new(ImportedPixels {
      device: self.0.clone(),
      descriptor,
      layout: source,
    }))
  }
}

impl Pixels for ImportedPixels {
  fn scanout_descriptor(&self) -> Result<Option<std::os::fd::BorrowedFd<'_>>, Never> {
    Ok(Some(self.descriptor.as_fd()))
  }

  fn snapshot(&self) -> io::Result<Vec<u8>> {
    let mut device = self.device.try_lock()?;

    device.snapshot(self.descriptor.as_fd(), self.layout)
  }
}

struct Surface<'frame> {
  renderer: &'frame mut Accelerated,
  bytes: &'frame mut [u8],
  pitch: u32,
}

impl<'image> Renderer<&'image Frame> for Surface<'_> {
  type Error = io::Error;
  type Submission = ();

  fn render(
    &mut self,
    target: Target,
    commands: &mut dyn Iterator<Item = Draw<&'image Frame>>,
  ) -> io::Result<()> {
    let layout = FrameLayout {
      extent: target.pixels,
      pitch: self.pitch,
    };
    let Ok(full) = Projection::full(layout, target.logical);
    let clip = match target.clip {
      Some(clip) => {
        let Ok(intersection) = full.clip.intersect(clip);
        intersection
      }
      None => full.clip,
    };
    let Ok(size) = clip.size();
    let Ok(area) = size.area();

    match area {
      0 => return Ok(()),
      1.. => {}
    }

    let row_bytes = u64::from(size.width).within_limits_multiply(4);
    let start = u64::from(clip.y0)
      .within_limits_multiply(u64::from(self.pitch))
      .within_limits_add(u64::from(clip.x0).within_limits_multiply(4));
    let right = u64::from(clip.x1).within_limits_multiply(4);
    (right <= u64::from(self.pitch))
      .then_some(())
      .ok_or_else(|| io::Error::other("graphics target stride is too short"))?;
    let rows = RowLayout::new(
      Size {
        width: row_bytes,
        height: u64::from(size.height),
      },
      start,
      i64::from(self.pitch),
    )
    .map_err(|fault| io::Error::other(format!("graphics target layout: {fault:?}")))?;
    rows
      .validate_slice(self.bytes)
      .map_err(|fault| io::Error::other(format!("graphics target storage: {fault:?}")))?;

    let projection = Projection { clip, ..full };
    let background = match commands.next() {
      Some(Draw::Clear(color)) => color,
      Some(Draw::Image(_) | Draw::Border(_)) | None => {
        return Err(io::Error::other(
          "graphics composition needs a cleared damage region",
        ));
      }
    };
    let first = commands.next();
    let mut remaining = commands.peekable();
    let storage_error = |fault| io::Error::other(format!("graphics target storage: {fault:?}"));

    let mut software = super::SoftwareRenderer {
      bytes: self.bytes,
      pitch: self.pitch,
    };

    let single = match (&first, remaining.peek()) {
      (None | Some(Draw::Border(_)), None) => {
        let mut simple = std::iter::once(Draw::Clear(background)).chain(first);
        return software
          .render_projected(projection, &mut simple)
          .map_err(storage_error);
      }
      (Some(Draw::Image(image)), None) => {
        let Ok(packed) = super::full_frame(image, target.logical);
        packed
          .reject(|frame| frame.size != target.pixels)
          .map(|_| image)
      }
      _ => None,
    };

    match single {
      Some(image) => {
        return super::composite_window(self.bytes, projection, image, Some(background))
          .map_err(storage_error);
      }
      None => {}
    }

    let target_pixels = self.bytes.as_chunks::<4>().0;
    let shared = self.renderer.device.clone();
    let mut device = shared.try_lock()?;
    let scene = device.record(clip);
    scene.fill(clip, background)?;

    for draw in first.into_iter().chain(remaining) {
      match draw {
        Draw::Clear(color) => scene.fill(clip, color)?,
        Draw::Border(border) => add_border(scene, projection, border)?,
        Draw::Image(image) => add_image(
          scene,
          projection,
          image,
          target_pixels.len(),
          &mut self.renderer.maps,
          None,
        )?,
      }
    }

    #[cfg(target_endian = "little")]
    match row_bytes.cmp(&u64::from(self.pitch)) {
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {}
      std::cmp::Ordering::Equal => {
        let from = checked_index(start).map_err(io::Error::other)?;
        let end = checked_index(start.within_limits_add(area.within_limits_multiply(4)))
          .map_err(io::Error::other)?;
        let packed = self
          .bytes
          .get_mut(from..end)
          .ok_or_else(|| io::Error::other("graphics target is too short"))?;
        return device.render_bytes(packed);
      }
    }

    self.render_rows(rows, size, device.as_mut())
  }
}

impl Surface<'_> {
  fn render_rows(
    &mut self,
    rows: RowLayout,
    size: Size<u32>,
    device: &mut dyn Device,
  ) -> io::Result<()> {
    let Ok(area) = size.area();
    let requested = checked_index(area).map_err(io::Error::other)?;
    let Ok(width) = index(size.width);
    let target_pixels = self.bytes.as_chunks::<4>().0;
    let canvas = &mut self.renderer.pixels;
    canvas
      .try_reserve(
        requested
          .min(target_pixels.len())
          .within_limits_subtract(canvas.len()),
      )
      .map_err(io::Error::other)?;
    canvas.resize(requested.min(canvas.capacity()), 0);

    device.render(canvas)?;
    let destination = rows
      .rows_mut(self.bytes)
      .map_err(|fault| io::Error::other(format!("graphics target storage: {fault:?}")))?;

    for (from, to) in canvas.chunks_exact(width.max(1)).zip(destination) {
      let Ok(()) = Self::render_pixel(from, to);
    }

    Ok(())
  }

  fn render_pixel(from: &[u32], to: &mut [u8]) -> core::result::Result<(), Never> {
    for (pixel, bytes) in from.iter().zip(to.as_chunks_mut::<4>().0) {
      *bytes = pixel.to_le_bytes();
    }

    Ok(())
  }
}

fn add_image(
  scene: &mut dyn Scene,
  projection: Projection,
  image: Image<&Frame>,
  target_pixels: usize,
  maps: &mut SampleMaps,
  source: Option<(&Lease, &mut Vec<Lease>)>,
) -> io::Result<()> {
  let Ok(end) = image.area.end();
  let Ok(placement) =
    projection.pixel_edges(image.area.origin.x..end.x, image.area.origin.y..end.y);
  let Ok(visible) = intersect(placement, projection.clip);
  let Ok(size) = visible.size();

  match size {
    Size { width: 0, .. } | Size { height: 0, .. } => return Ok(()),
    Size { .. } => {}
  }

  let frame = image.resource;
  let Ok(upright) = image.transform.picture_size(frame.size);
  let horizontal = SamplingAxis {
    offset: i64::from(visible.x0).abs_diff(placement.x0),
    length: placement.x1.abs_diff(placement.x0),
    extent: upright.width,
    crop: image.crop.map(|area| (area.origin.x, area.size.width)),
  };
  let vertical = SamplingAxis {
    offset: i64::from(visible.y0).abs_diff(placement.y0),
    length: placement.y1.abs_diff(placement.y0),
    extent: upright.height,
    crop: image.crop.map(|area| (area.origin.y, area.size.height)),
  };
  samples(&horizontal, size.width, target_pixels, &mut maps.columns)?;
  samples(&vertical, size.height, target_pixels, &mut maps.rows)?;
  let Ok(alpha) = add_alpha(frame);

  let layer = graphics::Image {
    pixels: frame.pixels.as_chunks::<4>().0,
    size: frame.size,
    bounds: visible,
    columns: &maps.columns,
    rows: &maps.rows,
    transform: image.transform,
    alpha,
  };
  match source {
    None => scene.image(layer),
    Some((lease, held)) => {
      let plane = lease.plane()?;
      scene.imported_image(layer, plane)?;
      held.push(lease.clone());
      Ok(())
    }
  }
}

fn add_alpha(frame: &Frame) -> core::result::Result<Alpha, Never> {
  Ok(match frame.format {
    PixelFormat::Opaque => Alpha::Opaque,
    PixelFormat::Premultiplied => Alpha::Premultiplied,
  })
}

fn samples(
  axis: &SamplingAxis,
  length: u32,
  target_pixels: usize,
  mapped: &mut Vec<u32>,
) -> io::Result<()> {
  let capacity = checked_index(length).map_err(io::Error::other)?;
  (capacity <= target_pixels)
    .then_some(())
    .ok_or_else(|| io::Error::other("graphics samples exceed the validated target storage"))?;
  mapped.clear();
  mapped
    .try_reserve(capacity.min(target_pixels))
    .map_err(io::Error::other)?;

  for offset in 0..length {
    let Ok(position) = axis.source(u64::from(offset));
    let Ok(pixel) = fitted(position);
    mapped.push(pixel);
  }

  Ok(())
}

fn intersect(
  bounds: Bounds<i64>,
  clip: Bounds<u32>,
) -> Result<Bounds<u32>, console_core_never::Never> {
  let Ok(mapped) = bounds.intersect(Bounds {
    x0: i64::from(clip.x0),
    y0: i64::from(clip.y0),
    x1: i64::from(clip.x1),
    y1: i64::from(clip.y1),
  });
  let Ok(x0) = fitted(mapped.x0);
  let Ok(y0) = fitted(mapped.y0);
  let Ok(x1) = fitted(mapped.x1);
  let Ok(y1) = fitted(mapped.y1);

  Ok(Bounds { x0, y0, x1, y1 })
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::presentation::SoftwareRenderer;
  use console_compositor_core::rendering::Border;
  use console_core_computer_concepts::Equality;
  use console_core_geometry::{Point, Rectangle};
  use console_core_screen_orientation::{PictureTransform, Reflection};
  use console_core_time::Duration;
  use console_operating_system_waiting::{Schedule, clock::LiveClock, until_some_handed_result};

  #[test]
  fn shorter_sample_maps_reuse_the_allocation_and_exclude_the_previous_axis() -> io::Result<()> {
    let target_pixels = [[0; 4]; 4];
    let axis = SamplingAxis {
      offset: 0,
      length: 4,
      extent: 4,
      crop: None,
    };
    let mut mapped = Vec::new();
    samples(&axis, 4, target_pixels.len(), &mut mapped)?;
    let storage = mapped.as_ptr();

    let narrower = SamplingAxis { length: 2, ..axis };
    samples(&narrower, 2, target_pixels.len(), &mut mapped)?;

    assert_eq!(mapped.as_ptr(), storage);
    assert_eq!(mapped, [0, 2]);

    Ok(())
  }

  #[test]
  #[ignore = "opt-in graphics staging benchmark on a hardware device"]
  fn benchmark_vulkan_readback() -> io::Result<()> {
    use console_operating_system_waiting::clock::SystemMonotonicClock;

    const FRAMES: u32 = 96;
    let mut renderer =
      Accelerated::open(Selection::Hardware)?.ok_or(io::ErrorKind::Unsupported)?;
    let pixels = Size {
      width: 1920,
      height: 1200,
    };
    let target = Target {
      logical: pixels,
      pixels,
      clip: None,
    };
    let mut frame = Frame {
      size: pixels,
      pixels: vec![255; const { 7680 * 1200 }],
      format: PixelFormat::Opaque,
    };
    let mut bytes = vec![0; const { 7684 * 1200 }];

    for (name, format) in [
      ("opaque", PixelFormat::Opaque),
      ("premultiplied", PixelFormat::Premultiplied),
    ] {
      frame.format = format;

      for pitch in [7684, 7680, 7680, 7684] {
        let commands = || {
          [
            Draw::Clear([17, 91, 39]),
            Draw::Image(Image {
              resource: &frame,
              area: Rectangle {
                origin: Point::default(),
                size: Size {
                  width: 1920,
                  height: 1200,
                },
              },
              crop: None,
              transform: PictureTransform::NORMAL,
            }),
          ]
          .into_iter()
        };
        let mut surface = Surface {
          renderer: &mut renderer,
          bytes: &mut bytes,
          pitch,
        };

        for _ in 0..8 {
          render_when_ready(&mut surface, target, commands)?;
        }

        let Ok(started) = SystemMonotonicClock::observe();

        for _ in 0..FRAMES {
          render_when_ready(&mut surface, target, commands)?;
        }

        let Ok(elapsed) = SystemMonotonicClock::elapsed_since(started);
        let milliseconds = elapsed.as_secs_f64() * 1_000.0 / f64::from(FRAMES);
        println!("{name} pitch {pitch}, {FRAMES} frames, {milliseconds:.3} ms per frame");
      }
    }

    Ok(())
  }

  #[test]
  #[ignore = "requires a graphics device or a configured software graphics driver"]
  fn vulkan_matches_the_clipped_builtin_cursor_on_a_scaled_panel() -> io::Result<()> {
    let mut device = graphics::open(Selection::Any)?.ok_or(io::ErrorKind::Unsupported)?;
    let extent = Size {
      width: 24,
      height: 18,
    };
    let logical = Size {
      width: 12,
      height: 9,
    };
    let Ok(mut projection) = Projection::full(FrameLayout { extent, pitch: 96 }, logical);
    let Ok(clip) = Bounds::new(6, 5, 16, 14);
    projection.clip = clip;
    let scene = device.record(clip);
    scene.fill(clip, [0; 3])?;
    let arrow = crate::desktop::BuiltinCursor {
      at: Point { x: 2, y: 1 },
      pixels: super::super::DEFAULT_CURSOR_SIZE,
    };
    add_builtin_cursor(scene, projection, arrow)?;
    let mut actual = [0; 360];
    when_ready(|| device.render_bytes(&mut actual))?;
    let mut expected = [0; 1728];
    for pixel in expected.chunks_exact_mut(4) {
      pixel.copy_from_slice(&[0, 0, 0, 255]);
    }
    let Ok(()) = super::super::paint_builtin_cursor(&mut expected, projection, arrow);
    let rows = expected.chunks_exact(96).skip(5).take(9);
    for (row, painted) in rows.zip(actual.chunks_exact(40)) {
      assert_eq!(row.get(24..64), Some(painted));
    }
    Ok(())
  }

  #[test]
  #[ignore = "requires a graphics device or a configured software graphics driver"]
  fn vulkan_matches_the_software_renderer_for_clipped_transformed_images() -> io::Result<()> {
    let mut renderer = Accelerated::open(Selection::Any)?.ok_or(io::ErrorKind::Unsupported)?;
    let frame = Frame {
      size: Size {
        width: 3,
        height: 2,
      },
      pixels: vec![
        20, 0, 0, 127, 0, 10, 0, 64, 0, 0, 40, 255, 0, 30, 0, 128, 64, 32, 7, 100, 8, 24, 50, 255,
      ],
      format: PixelFormat::Premultiplied,
    };
    let extent = Size {
      width: 12,
      height: 9,
    };
    let logical = Size {
      width: 8,
      height: 6,
    };
    let pitch = 51;
    let area = Rectangle {
      origin: Point { x: -1, y: 1 },
      size: Size {
        width: 9,
        height: 4,
      },
    };

    let full = prepare_full(&mut renderer, extent, logical, pitch)?;

    for rotation in console_core_screen_orientation::EVERY {
      let transform = PictureTransform {
        rotation,
        reflection: Reflection::AcrossVerticalAxis,
      };
      let target = Target {
        logical,
        pixels: extent,
        clip: Some(Bounds {
          x0: 1,
          y0: 2,
          x1: 11,
          y1: 8,
        }),
      };
      assert_vulkan_matches_software(&mut renderer, target, &frame, area, transform, pitch)?;
      assert_vulkan_matches_software(&mut renderer, full, &frame, area, transform, 48)?;
    }

    Ok(())
  }

  #[cfg(test)]
  fn prepare_full(
    renderer: &mut Accelerated,
    extent: Size<u32>,
    logical: Size<u32>,
    pitch: u32,
  ) -> io::Result<Target> {
    let full = Target {
      logical,
      pixels: extent,
      clip: None,
    };
    check_clear(renderer, full, pitch)?;
    check_single_image(renderer, full, pitch)?;
    Ok(full)
  }

  fn check_clear(renderer: &mut Accelerated, target: Target, pitch: u32) -> io::Result<()> {
    let mut cleared = [0x93; 459];
    let mut surface = Surface {
      renderer,
      bytes: &mut cleared,
      pitch,
    };
    render_when_ready(&mut surface, target, || {
      std::iter::once(Draw::Clear([17, 91, 39]))
    })?;

    for row in cleared.chunks_exact(51) {
      let (pixels, padding) = row.as_chunks::<4>();
      assert_eq!(pixels, [[39, 91, 17, 255]; 12]);
      assert_eq!(padding, [0x93; 3]);
    }

    Ok(())
  }

  fn check_single_image(
    renderer: &mut Accelerated,
    target: Target,
    pitch: u32,
  ) -> io::Result<()> {
    for (format, sample, expected) in [
      (PixelFormat::Opaque, [37, 37, 37, 37], [37, 37, 37, 255]),
      (PixelFormat::Premultiplied, [0, 0, 0, 0], [39, 91, 17, 255]),
      (
        PixelFormat::Premultiplied,
        [0, 10, 0, 128],
        [19, 55, 8, 255],
      ),
    ] {
      let solid = Frame {
        size: target.pixels,
        pixels: sample.repeat(108),
        format,
      };
      let clip = Bounds {
        x0: 1,
        y0: 2,
        x1: 11,
        y1: 8,
      };
      let mut actual = [0x93; 459];
      let mut clipped = Surface {
        renderer,
        bytes: &mut actual,
        pitch,
      };
      let commands = [
        Draw::Clear([17, 91, 39]),
        Draw::Image(Image {
          resource: &solid,
          area: Rectangle {
            origin: Point::default(),
            size: Size {
              width: 8,
              height: 6,
            },
          },
          transform: PictureTransform::NORMAL,
          crop: None,
        }),
      ];
      clipped.render(
        Target {
          clip: Some(clip),
          ..target
        },
        &mut commands.into_iter(),
      )?;

      let mut cleared = [0x93; 459];

      for row in cleared.chunks_exact_mut(51).skip(2).take(6) {
        for pixel in row.as_chunks_mut::<4>().0.iter_mut().skip(1).take(10) {
          *pixel = expected;
        }
      }

      assert_eq!(actual, cleared);
    }

    Ok(())
  }

  fn assert_vulkan_matches_software(
    renderer: &mut Accelerated,
    target: Target,
    frame: &Frame,
    area: Rectangle<i32>,
    transform: PictureTransform,
    pitch: u32,
  ) -> io::Result<()> {
    let commands = || {
      [
        Draw::Clear([17, 91, 39]),
        Draw::Image(Image {
          resource: frame,
          area,
          crop: Some(Rectangle {
            origin: Point { x: 0.25, y: 0.0 },
            size: Size {
              width: 1.75,
              height: 2.0,
            },
          }),
          transform,
        }),
        Draw::Border(Border {
          area: Rectangle {
            origin: Point { x: 2, y: 1 },
            size: Size {
              width: 3,
              height: 4,
            },
          },
          width: 1,
          color: [70, 50, 80],
        }),
      ]
      .into_iter()
    };
    let mut expected = [0x93; 459];
    let mut actual = expected;
    let mut software = SoftwareRenderer {
      bytes: &mut expected,
      pitch,
    };
    software
      .render(target, &mut commands())
      .map_err(|fault| io::Error::other(format!("software layout: {fault:?}")))?;
    let mut surface = Surface {
      renderer,
      bytes: &mut actual,
      pitch,
    };
    render_when_ready(&mut surface, target, commands)?;

    assert_eq!(actual, expected);

    Ok(())
  }

  fn render_when_ready<'image, Commands: Iterator<Item = Draw<&'image Frame>>>(
    surface: &mut Surface<'_>,
    target: Target,
    commands: impl Fn() -> Commands,
  ) -> io::Result<()> {
    when_ready(|| surface.render(target, &mut commands()))
  }

  // Software drivers can compile shaders on the first dispatch.
  fn when_ready(mut draw: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    let Ok(patience) = Schedule::asking_every(Duration::from_secs(5), Duration::from_millis(5));
    let finished =
      LiveClock::run(until_some_handed_result(
        patience,
        &mut draw,
        |attempt| match attempt() {
          Ok(()) => Ok(Some(())),
          Err(fault) => {
            let retry = matches!(
              fault.kind(),
              io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
            );

            match Equality::from(retry) {
              Equality::Equal => Ok(None),
              Equality::Unequal => Err(fault),
            }
          }
        },
      ))?;

    finished.ok_or_else(|| io::Error::from(io::ErrorKind::TimedOut))
  }
}
