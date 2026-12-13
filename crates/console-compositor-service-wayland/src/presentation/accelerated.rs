//! Translate portable compositor drawing commands into the Linux Vulkan renderer.

use super::{FrameLayout, Projection, paint_scene_clipped};
use crate::buffers::{Frame, PixelFormat};
use crate::desktop::{Desktop, output::Display};
use crate::graphics_buffers::{Format, Importer, Layout, Pixels};
use console_compositor_core::rendering::{Draw, Image, Renderer, Target};
use console_core_geometry::{Bounds, Size};
use console_core_never::Never;
use console_core_number_conversion::{checked_index, fitted, index};
use console_core_picture_scaling::SamplingAxis;
use console_core_pixel_buffers::RowLayout;
use console_operating_system_linux::vulkan::{
  Alpha, DeviceSelection, GraphicsBufferSupport, LinearLayout, Scene, Vulkan,
};
use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::sync::{Arc, Mutex, MutexGuard, TryLockError};

pub(crate) struct Accelerated {
  device: QueueAccess,
  scene: Scene,
  maps: SampleMaps,
  pixels: Vec<u32>,
}

#[derive(Default)]
struct SampleMaps {
  columns: Vec<u32>,
  rows: Vec<u32>,
}

#[derive(Clone)]
struct QueueAccess(
  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "Wayland imports and the native output share a synchronized Vulkan queue, including buffers that outlive their import parameters"
    )
  )]
  Arc<Mutex<Vulkan>>,
);

impl QueueAccess {
  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "this is the sole synchronized queue shared by Wayland import resources and the native output"
    )
  )]
  fn new(device: Vulkan) -> Result<Self, Never> {
    Ok(Self(Arc::new(Mutex::new(device))))
  }

  fn try_lock(&self) -> io::Result<MutexGuard<'_, Vulkan>> {
    self.0.try_lock().map_err(|fault| match fault {
      TryLockError::WouldBlock => io::Error::from(io::ErrorKind::WouldBlock),
      TryLockError::Poisoned(_poisoned) => io::Error::other("Vulkan device is unavailable"),
    })
  }
}

impl Accelerated {
  pub(crate) fn open(selection: DeviceSelection) -> io::Result<Self> {
    let driver = Vulkan::open(selection)?;
    let Ok(scene) = driver.scene(Bounds::default());
    let Ok(device) = QueueAccess::new(driver);

    Ok(Self {
      device,
      scene,
      maps: SampleMaps::default(),
      pixels: Vec::new(),
    })
  }

  pub(crate) fn importer(&self) -> Result<Option<Box<dyn Importer>>, Never> {
    let available = match self.device.try_lock() {
      Ok(device) => {
        let Ok(support) = device.graphics_buffer_support();
        support
      }
      Err(_poisoned) => GraphicsBufferSupport::Unavailable,
    };

    Ok(match available {
      GraphicsBufferSupport::Import => Some(Box::new(GraphicsImporter(self.device.clone()))),
      GraphicsBufferSupport::Unavailable => None,
    })
  }

  pub(crate) fn paint(
    &mut self,
    desktop: &Desktop,
    display: Display,
    bytes: &mut [u8],
    layout: FrameLayout,
    clip: Option<Bounds<u32>>,
  ) -> Result<(), Never> {
    let target = Target {
      logical: display.geometry.logical,
      pixels: layout.extent,
      clip,
    };
    let Ok(mut commands) = desktop.render_commands(display);
    let mut surface = Surface {
      renderer: self,
      bytes,
      pitch: layout.pitch,
    };

    match surface.render(target, &mut commands) {
      Ok(()) => Ok(()),
      Err(fault) => {
        console_core_logging::debug!(
          "compositor: Vulkan composition fell back for this frame: {fault}"
        );
        paint_scene_clipped(desktop, display, bytes, layout, clip)
      }
    }
  }
}

struct GraphicsImporter(QueueAccess);

struct ImportedPixels {
  device: QueueAccess,
  descriptor: OwnedFd,
  layout: LinearLayout,
}

impl Importer for GraphicsImporter {
  fn formats(&self) -> &[Format] {
    &[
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

    let row_bytes = u64::from(size.width).saturating_mul(4);
    let start = u64::from(clip.y0)
      .saturating_mul(u64::from(self.pitch))
      .saturating_add(u64::from(clip.x0).saturating_mul(4));
    let right = u64::from(clip.x1).saturating_mul(4);
    (right <= u64::from(self.pitch))
      .then_some(())
      .ok_or_else(|| io::Error::other("Vulkan target stride is too short"))?;
    let rows = RowLayout::new(
      Size {
        width: row_bytes,
        height: u64::from(size.height),
      },
      start,
      i64::from(self.pitch),
    )
    .map_err(|fault| io::Error::other(format!("Vulkan target layout: {fault:?}")))?;
    let requested = checked_index(area).map_err(io::Error::other)?;
    rows
      .validate_len(self.bytes.len())
      .map_err(|fault| io::Error::other(format!("Vulkan target storage: {fault:?}")))?;

    let projection = Projection { clip, ..full };
    let target_pixels = self.bytes.as_chunks::<4>().0;
    let scene = &mut self.renderer.scene;
    let Ok(()) = scene.reset(clip);
    let background = match commands.next() {
      Some(Draw::Clear(color)) => color,
      Some(Draw::Image(_) | Draw::Border(_)) | None => {
        return Err(io::Error::other(
          "Vulkan composition needs a cleared damage region",
        ));
      }
    };
    scene.fill(clip, background)?;

    for draw in commands {
      match draw {
        Draw::Clear(color) => scene.fill(clip, color)?,
        Draw::Border(border) => {
          let Ok(bands) = border.bands();

          for band in bands {
            let Ok(bounds) = projection.pixel_edges(band.x0..band.x1, band.y0..band.y1);
            let Ok(visible) = intersect(bounds, clip);
            scene.fill(visible, border.color)?;
          }
        }
        Draw::Image(image) => add_image(
          scene,
          projection,
          image,
          target_pixels,
          &mut self.renderer.maps,
        )?,
      }
    }

    let Ok(width) = index(size.width);
    let canvas = &mut self.renderer.pixels;
    canvas
      .try_reserve(
        requested
          .min(target_pixels.len())
          .saturating_sub(canvas.len()),
      )
      .map_err(io::Error::other)?;
    canvas.resize(requested.min(canvas.capacity()), 0);

    let mut device = self.renderer.device.try_lock()?;
    device.render(scene, canvas)?;
    let destination = rows
      .rows_mut(self.bytes)
      .map_err(|fault| io::Error::other(format!("Vulkan target storage: {fault:?}")))?;

    for (from, to) in canvas.chunks_exact(width.max(1)).zip(destination) {
      for (pixel, bytes) in from.iter().zip(to.as_chunks_mut::<4>().0) {
        *bytes = pixel.to_le_bytes();
      }
    }

    Ok(())
  }
}

fn add_image(
  scene: &mut Scene,
  projection: Projection,
  image: Image<&Frame>,
  target_pixels: &[[u8; 4]],
  maps: &mut SampleMaps,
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
  let alpha = match frame.format {
    PixelFormat::Opaque => Alpha::Opaque,
    PixelFormat::Premultiplied => Alpha::Premultiplied,
  };

  scene.image(console_operating_system_linux::vulkan::Image {
    pixels: frame.pixels.as_chunks::<4>().0,
    size: frame.size,
    bounds: visible,
    columns: &maps.columns,
    rows: &maps.rows,
    transform: image.transform,
    alpha,
  })
}

fn samples(
  axis: &SamplingAxis,
  length: u32,
  target_pixels: &[[u8; 4]],
  mapped: &mut Vec<u32>,
) -> io::Result<()> {
  let capacity = checked_index(length).map_err(io::Error::other)?;
  (capacity <= target_pixels.len())
    .then_some(())
    .ok_or_else(|| io::Error::other("Vulkan samples exceed the validated target storage"))?;
  mapped.clear();
  mapped
    .try_reserve(capacity.min(target_pixels.len()))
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
  use console_waiting::{Schedule, clock::LiveClock, until_some_handed_result};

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
    samples(&axis, 4, &target_pixels, &mut mapped)?;
    let storage = mapped.as_ptr();

    let narrower = SamplingAxis { length: 2, ..axis };
    samples(&narrower, 2, &target_pixels, &mut mapped)?;

    assert_eq!(mapped.as_ptr(), storage);
    assert_eq!(mapped, [0, 2]);

    Ok(())
  }

  #[test]
  #[ignore = "requires a Vulkan device or a configured software Vulkan driver"]
  fn vulkan_matches_the_software_renderer_for_clipped_transformed_images() -> io::Result<()> {
    let mut renderer = Accelerated::open(DeviceSelection::Any)?;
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
    let Ok(patience) = Schedule::asking_every(Duration::from_secs(5), Duration::from_millis(5));
    let finished =
      LiveClock::run(until_some_handed_result(
        patience,
        surface,
        |pending| match pending.render(target, &mut commands()) {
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
