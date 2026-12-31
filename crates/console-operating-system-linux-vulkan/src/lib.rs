//! Vulkan rendering behind Linux display adapters.

#![cfg(target_os = "linux")]

use ash::vk;
use console_core_arithmetic::WithinLimitsMultiply;
use console_core_geometry::Bounds;
use console_core_never::Never;
use console_core_number_conversion::{checked_index, fixed_index};
use console_core_state_machine::portable::Effect;
use console_operating_system_linux_descriptor_polling::LocalPolling;
use std::cmp::Ordering;
use std::io;
use std::mem::ManuallyDrop;
use std::os::fd::BorrowedFd;

mod commands;
mod device;
mod dma;
mod pipeline;
mod scene;
mod submission;
mod viewport;

#[cfg(test)]
mod tests;

use commands::Commands;
use device::{Buffer, Device};
pub use dma::LinearLayout;
use pipeline::Pipeline;
pub use scene::{Alpha, Image, Scene};
use submission::Completion;
pub use viewport::ResidentScene;

#[derive(Clone, Copy)]
pub enum DeviceSelection {
  Hardware,
  Display { major: u32, minor: u32 },
  Any,
}

impl DeviceSelection {
  pub fn display(card: impl std::os::fd::AsFd) -> io::Result<Self> {
    let node = console_operating_system_files_local::transactions::descriptor_metadata(&card)?;

    Ok(Self::Display {
      major: rustix::fs::major(node.st_rdev),
      minor: rustix::fs::minor(node.st_rdev),
    })
  }
}

pub enum GraphicsBufferSupport {
  Import,
  Unavailable,
}

pub struct Vulkan {
  resources: Option<ManuallyDrop<QueueResources>>,
  storage_words: u32,
  words: Vec<u32>,
}

struct QueueResources {
  commands: Commands,
  pipeline: Pipeline,
  upload: Option<Buffer>,
  download: Option<Buffer>,
  external: Option<Buffer>,
  device: Device,
}

impl Vulkan {
  pub fn open(selection: DeviceSelection) -> io::Result<Self> {
    let device = Device::open(selection)?;
    let commands = Commands::open(&device)?;
    let pipeline = Pipeline::open(&device)?;
    let storage_words = device.limits.max_storage_buffer_range.wrapping_div(4);
    let resources = QueueResources {
      commands,
      pipeline,
      upload: None,
      download: None,
      external: None,
      device,
    };

    Ok(Self {
      resources: Some(ManuallyDrop::new(resources)),
      storage_words,
      words: Vec::new(),
    })
  }

  /// Linux dev_t of the render node belonging to this queue's physical device.
  pub fn render_node(&self) -> Result<Option<u64>, Never> {
    Ok(
      self
        .resources
        .as_ref()
        .and_then(|resources| resources.device.render_node),
    )
  }

  pub fn graphics_buffer_support(&self) -> Result<GraphicsBufferSupport, Never> {
    let external = self
      .resources
      .as_ref()
      .and_then(|resources| resources.device.external_memory.as_ref());

    Ok(match external {
      Some(_loader) => GraphicsBufferSupport::Import,
      None => GraphicsBufferSupport::Unavailable,
    })
  }

  pub fn check_import(&self, descriptor: BorrowedFd<'_>, layout: LinearLayout) -> io::Result<()> {
    let resources = active_resources(self.resources.as_ref())?;
    let plan = dma::CopyPlan::try_from(layout)?;
    let _fence = dma::read_fence(descriptor).run(&mut dma::LocalFenceSource)?;
    let _imported = dma::import(&resources.device, descriptor, plan)?;

    Ok(())
  }

  pub fn scene(&self, clip: Bounds<u32>) -> Result<Scene, Never> {
    Scene::new(clip, self.storage_words)
  }

  pub fn render(&mut self, scene: &Scene, pixels: &mut [u32]) -> io::Result<()> {
    let resources = active_resources(self.resources.as_mut())?;
    let Ok(count) = fixed_index(pixels.len());
    resources.render(
      scene,
      &mut self.words,
      (count.within_limits_multiply(4), pixels),
      Buffer::read,
    )
  }

  #[doc = "Write tightly packed native-endian pixels into the completed damage region."]
  pub fn render_bytes(&mut self, scene: &Scene, pixels: &mut [u8]) -> io::Result<()> {
    let resources = active_resources(self.resources.as_mut())?;
    let Ok(bytes) = fixed_index(pixels.len());

    resources.render(scene, &mut self.words, (bytes, pixels), Buffer::read_bytes)
  }

  pub fn snapshot(
    &mut self,
    descriptor: BorrowedFd<'_>,
    layout: LinearLayout,
  ) -> io::Result<Vec<u8>> {
    let resources = active_resources(self.resources.as_mut())?;

    resources.snapshot(descriptor, layout)
  }
}

impl QueueResources {
  fn render<Pixel>(
    &mut self,
    scene: &Scene,
    words: &mut Vec<u32>,
    (supplied, pixels): (u64, &mut [Pixel]),
    read: impl FnOnce(&mut Buffer, &mut [Pixel]) -> io::Result<()>,
  ) -> io::Result<()> {
    let dispatch = self.prepare(scene, words, supplied)?;

    match dispatch.bytes {
      0 => return Ok(()),
      1.. => {}
    }

    self.upload_scene(words)?;
    self.draw(dispatch, pixels, read)
  }

  fn prepare(
    &mut self,
    scene: &Scene,
    words: &mut Vec<u32>,
    supplied: u64,
  ) -> io::Result<viewport::Dispatch> {
    self.commands.ready()?;
    let target = scene.write(words)?;
    let dispatch = self.dispatch(target)?;
    dispatch.check_length(supplied)?;

    Ok(dispatch)
  }

  fn upload_scene(&mut self, words: &[u32]) -> io::Result<()> {
    let Ok(word_count) = fixed_index(words.len());
    let input = buffer(
      &self.device,
      &mut self.upload,
      word_count.within_limits_multiply(4),
      vk::BufferUsageFlags::STORAGE_BUFFER,
    )?;

    input.write(words)
  }

  fn draw<Pixel>(
    &mut self,
    dispatch: viewport::Dispatch,
    pixels: &mut [Pixel],
    read: impl FnOnce(&mut Buffer, &mut [Pixel]) -> io::Result<()>,
  ) -> io::Result<()> {
    let input = self
      .upload
      .as_ref()
      .ok_or_else(|| io::Error::other("missing Vulkan scene"))?;
    let output = buffer(
      &self.device,
      &mut self.download,
      dispatch.bytes,
      vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::TRANSFER_DST,
    )?;
    let pipeline = &self.pipeline;
    self
      .commands
      .submit(self.device.queue, Completion::Bounded, |command| {
        let Ok(()) = pipeline.record(command, input, output, dispatch.target);
      })?;

    read(output, pixels)
  }

  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "the importer records raw Vulkan ownership transfers and restricts the copy to the DMA-BUF layout validated against both allocations"
    )
  )]
  fn snapshot(
    &mut self,
    descriptor: BorrowedFd<'_>,
    layout: LinearLayout,
  ) -> io::Result<Vec<u8>> {
    let plan = dma::CopyPlan::try_from(layout)?;
    self.commands.ready()?;
    let fence = dma::read_fence(descriptor).run(&mut dma::LocalFenceSource)?;
    dma::wait_for_fence(fence).run(&mut LocalPolling)?;
    let source = dma::import(&self.device, descriptor, plan)?;
    let (output, mut pixels) = snapshot_output(&self.device, &mut self.download, plan)?;
    let imported = self.external.insert(source);
    let transfer = vk::BufferMemoryBarrier::default()
      .buffer(imported.handle)
      .size(vk::WHOLE_SIZE);
    let acquire = [transfer
      .src_queue_family_index(vk::QUEUE_FAMILY_EXTERNAL)
      .dst_queue_family_index(self.device.family)
      .dst_access_mask(vk::AccessFlags::TRANSFER_READ)];
    let release = [transfer
      .src_queue_family_index(self.device.family)
      .dst_queue_family_index(vk::QUEUE_FAMILY_EXTERNAL)
      .src_access_mask(vk::AccessFlags::TRANSFER_READ)];
    let host = [vk::MemoryBarrier::default()
      .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
      .dst_access_mask(vk::AccessFlags::HOST_READ)];
    let raw = &self.device.raw;
    let copied = self
      .commands
      .submit(self.device.queue, Completion::Blocking, |mut command| {
        // SAFETY: The producer fence is complete. The copy regions were bounded against the imported and destination allocations.
        unsafe {
          raw.cmd_pipeline_barrier(
            command,
            vk::PipelineStageFlags::TOP_OF_PIPE,
            vk::PipelineStageFlags::TRANSFER,
            vk::DependencyFlags::empty(),
            &[],
            &acquire,
            &[],
          );
          let Ok(()) = plan.copy_regions(&mut command, |recording, regions| {
            raw.cmd_copy_buffer(*recording, imported.handle, output.handle, regions)
          });
          raw.cmd_pipeline_barrier(
            command,
            vk::PipelineStageFlags::TRANSFER,
            vk::PipelineStageFlags::BOTTOM_OF_PIPE,
            vk::DependencyFlags::empty(),
            &[],
            &release,
            &[],
          );
          raw.cmd_pipeline_barrier(
            command,
            vk::PipelineStageFlags::TRANSFER,
            vk::PipelineStageFlags::HOST,
            vk::DependencyFlags::empty(),
            &host,
            &[],
            &[],
          );
        }
      });

    self.commands.drain()?;
    let _retired = self.external.take();
    copied?;
    output.read_bytes(&mut pixels)?;

    Ok(pixels)
  }
}

impl Drop for Vulkan {
  fn drop(&mut self) {
    let mut resources = match self.resources.take() {
      Some(resources) => resources,
      None => return,
    };

    match resources.commands.drain() {
      Ok(()) => drop(ManuallyDrop::into_inner(resources)),
      Err(fault) => console_core_logging::warn!(
        "retaining Vulkan resources whose submission could not be retired: {fault}"
      ),
    }
  }
}

fn active_resources<Access>(resources: Option<Access>) -> io::Result<Access> {
  resources.ok_or_else(|| io::Error::other("Vulkan queue has been retired"))
}

fn snapshot_output<'slot>(
  device: &Device,
  storage: &'slot mut Option<Buffer>,
  plan: dma::CopyPlan,
) -> io::Result<(&'slot mut Buffer, Vec<u8>)> {
  let Ok(required) = plan.packed_bytes();
  let length = checked_index(required).map_err(io::Error::other)?;
  let usage = vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::TRANSFER_DST;
  let output = buffer(device, storage, required, usage)?;
  let mut pixels = Vec::new();

  #[cfg_attr(
    dylint_lib = "explicit088_no_arriving_length",
    expect(
      explicit088_no_arriving_length,
      reason = "the validated copy plan determines the requested byte count and the Vulkan staging allocation checked it against the device storage limit"
    )
  )]
  {
    pixels.try_reserve_exact(length).map_err(io::Error::other)?;
    pixels.resize(length, 0);
  }

  Ok((output, pixels))
}

fn buffer<'slot>(
  device: &Device,
  storage: &'slot mut Option<Buffer>,
  size: u64,
  usage: vk::BufferUsageFlags,
) -> io::Result<&'slot mut Buffer> {
  let maximum = u64::from(device.limits.max_storage_buffer_range);
  (size <= maximum)
    .then_some(())
    .ok_or_else(|| io::Error::other("Vulkan storage exceeds the device limit"))?;

  match storage.as_ref().map(|buffer| buffer.bytes.cmp(&size)) {
    Some(Ordering::Equal | Ordering::Greater) => {}
    Some(Ordering::Less) | None => {
      let capacity = match size.checked_next_power_of_two() {
        Some(rounded) => rounded.min(maximum),
        None => maximum,
      };
      let replacement = Buffer::coherent(device, capacity, usage)?;
      *storage = Some(replacement);
    }
  }

  storage
    .as_mut()
    .ok_or_else(|| io::Error::other("Vulkan storage was not allocated"))
}

#[must_use]
#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  expect(
    explicit002_infallible_result,
    reason = "Result::map_err needs a callback returning the converted error itself at the Vulkan boundary"
  )
)]
fn fault(value: vk::Result) -> io::Error {
  let kind = match value {
    vk::Result::TIMEOUT => io::ErrorKind::TimedOut,
    vk::Result::ERROR_OUT_OF_DEVICE_MEMORY | vk::Result::ERROR_OUT_OF_HOST_MEMORY => {
      io::ErrorKind::OutOfMemory
    }
    _ => io::ErrorKind::Other,
  };

  io::Error::new(kind, format!("Vulkan returned {value:?}"))
}
