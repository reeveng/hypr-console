//! Translate the compositor contract into Linux Vulkan operations.
use crate::{Device, DisplayQueue, ImportSupport, LinearLayout, Outcome, Selection, Target};
use console_core_geometry::Bounds;
use console_core_never::Never;
use console_core_time::Duration;
use console_operating_system::vulkan::{
  self, DeviceSelection, GraphicsBufferSupport, Scene, Vulkan,
};
use std::io;
use std::os::fd::{AsFd, BorrowedFd};

mod queue;

impl<'a> From<crate::Image<'a>> for vulkan::Image<'a> {
  fn from(image: crate::Image<'a>) -> Self {
    Self {
      pixels: image.pixels,
      size: image.size,
      bounds: image.bounds,
      transform: image.transform,
      columns: image.columns,
      rows: image.rows,
      alpha: match image.alpha {
        crate::Alpha::Opaque => vulkan::Alpha::Opaque,
        crate::Alpha::Premultiplied => vulkan::Alpha::Premultiplied,
      },
    }
  }
}

impl crate::Scene for Scene {
  fn fill(&mut self, bounds: Bounds<u32>, color: [u8; 3]) -> io::Result<()> {
    self.fill(bounds, color)
  }

  fn gains(&mut self, bounds: Bounds<u32>, gains: [u16; 3]) -> io::Result<()> {
    self.gains(bounds, gains)
  }

  fn image(&mut self, image: crate::Image<'_>) -> io::Result<()> {
    self.image(image.into())
  }

  fn imported_image(
    &mut self,
    image: crate::Image<'_>,
    plane: crate::Plane<'_>,
  ) -> io::Result<()> {
    let order = match plane.order {
      crate::PixelOrder::BlueFirst => vulkan::PixelOrder::BlueFirst,
      crate::PixelOrder::BlueFirstInverted => vulkan::PixelOrder::BlueFirstInverted,
      crate::PixelOrder::RedFirst => vulkan::PixelOrder::RedFirst,
      crate::PixelOrder::RedFirstInverted => vulkan::PixelOrder::RedFirstInverted,
    };
    self.imported_image(
      image.into(),
      vulkan::Plane {
        descriptor: plane.descriptor,
        layout: plane.layout,
        order,
      },
    )
  }
}

struct Staging {
  device: Vulkan,
  scene: Scene,
}

pub fn open(selection: Selection<'_>) -> io::Result<Option<Box<dyn Device>>> {
  let selected = match selection {
    Selection::Hardware => DeviceSelection::Hardware,
    Selection::Display(card) => DeviceSelection::display(card)?,
    Selection::Any => DeviceSelection::Any,
  };
  let device = Vulkan::open(selected)?;
  let Ok(scene) = device.scene(Bounds::default());
  Ok(Some(Box::new(Staging { device, scene })))
}

impl Device for Staging {
  fn render_node(&self) -> Result<Option<u64>, Never> {
    self.device.render_node()
  }

  fn graphics_buffer_support(&self) -> Result<ImportSupport, Never> {
    let Ok(support) = self.device.graphics_buffer_support();
    Ok(match support {
      GraphicsBufferSupport::Import => ImportSupport::Import,
      GraphicsBufferSupport::Unavailable => ImportSupport::Unavailable,
    })
  }

  fn check_import(&self, descriptor: BorrowedFd<'_>, layout: LinearLayout) -> io::Result<()> {
    self.device.check_import(descriptor, layout)
  }

  fn snapshot(
    &mut self,
    descriptor: BorrowedFd<'_>,
    layout: LinearLayout,
  ) -> io::Result<Vec<u8>> {
    self.device.snapshot(descriptor, layout)
  }

  fn record(&mut self, clip: Bounds<u32>) -> &mut dyn crate::Scene {
    let Ok(()) = self.scene.reset(clip);
    &mut self.scene
  }

  fn render(&mut self, pixels: &mut [u32]) -> io::Result<()> {
    self.device.render(&self.scene, pixels)
  }

  fn render_bytes(&mut self, pixels: &mut [u8]) -> io::Result<()> {
    self.device.render_bytes(&self.scene, pixels)
  }
}

struct Display {
  worker: queue::Queue,
  recording: Option<Scene>,
}

pub fn open_display(card: BorrowedFd<'_>) -> io::Result<Option<Box<dyn DisplayQueue>>> {
  let device = Vulkan::open(DeviceSelection::display(card)?)?;
  device.check_display()?;
  let Ok(scene) = device.scene(Bounds::default());
  Ok(Some(Box::new(Display {
    worker: queue::Queue::open(device)?,
    recording: Some(scene),
  })))
}

impl Display {
  fn retire(&mut self, (scene, result): (Scene, io::Result<Outcome>)) -> io::Result<Outcome> {
    let outcome = result?;
    self.recording = Some(scene);
    Ok(outcome)
  }
}

impl DisplayQueue for Display {
  fn wake(&self) -> BorrowedFd<'_> {
    self.worker.wake.as_fd()
  }

  fn record(&mut self, clip: Bounds<u32>) -> io::Result<&mut dyn crate::Scene> {
    let scene = self.recording.as_mut().ok_or(io::ErrorKind::WouldBlock)?;
    let Ok(()) = scene.reset(clip);
    Ok(scene)
  }

  fn cancel_recording(&mut self) -> Result<(), Never> {
    if let Some(scene) = &mut self.recording {
      let Ok(()) = scene.reset(Bounds::default());
    }
    Ok(())
  }

  fn submit(&mut self, target: Target) -> io::Result<()> {
    let scene = self.recording.take().ok_or(io::ErrorKind::WouldBlock)?;
    if let Err(scene) = self.worker.submit(queue::Job { scene, target }) {
      self.recording = Some(scene);
      let Ok(()) = self.cancel_recording();
      return Err(io::Error::other("display worker unavailable"));
    }
    Ok(())
  }

  fn ready(&mut self) -> io::Result<Outcome> {
    self.retire(self.worker.ready()?)
  }

  fn finish(&mut self, budget: Duration) -> io::Result<Outcome> {
    self.retire(self.worker.finish(budget)?)
  }
}
