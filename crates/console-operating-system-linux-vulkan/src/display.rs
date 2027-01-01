//! One queue-owned DMA-BUF dispatch. Keep every binding alive through the fence.
use super::{Buffer, Completion, Device, LinearLayout, Scene, Vulkan, active_resources, dma};
use ash::vk;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply};
use console_core_geometry::{PixelRegions, Point};
use console_core_never::Never;
use console_core_screen_orientation::Transform;
use console_core_state_machine::portable::Effect;
use console_core_time::Duration;
use console_operating_system_linux_descriptor_polling::LocalPolling;
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};

// Each Linux DMA-BUF has a file identity. Keep its file alive as long as
// the binding exists, even after the client destroys the Wayland resource.
// A descriptor number alone can be reused between consecutive submissions.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Identity {
  device: u64,
  inode: u64,
  required: u64,
}

impl Identity {
  pub(super) fn of(fd: BorrowedFd<'_>, required: u64) -> io::Result<Self> {
    let stat = rustix::fs::fstat(fd)?;
    Ok(Self {
      device: stat.st_dev,
      inode: stat.st_ino,
      required,
    })
  }
}

pub(super) struct Import {
  identity: Identity,
  access: dma::Access,
  _file: OwnedFd,
  allocation: u64,
  pub(super) buffer: Buffer,
}

#[derive(Default)]
pub(super) struct Imports {
  idle: std::collections::VecDeque<Import>,
}

impl Imports {
  fn take(&mut self, identity: Identity, access: dma::Access) -> Option<Import> {
    let index = self
      .idle
      .iter()
      .position(|entry| entry.identity == identity && entry.access == access)?;
    self.idle.remove(index)
  }

  // At most two scanout slots and two triple-buffered clients. Cap the
  // actual retained allocations, including any padding beyond the bound view.
  fn retire(&mut self, completed: Option<Buffers>) {
    const CAPACITY: usize = 8;
    const BUDGET: u64 = 128 * 1024 * 1024;
    let Some(bindings) = completed else { return };
    for imported in std::iter::once(bindings.output).chain(bindings.sources) {
      if imported.allocation <= BUDGET {
        self.idle.push_front(imported);
      }
    }
    let mut remaining = BUDGET;
    let keep = self
      .idle
      .iter()
      .take(CAPACITY)
      .take_while(|entry| match remaining.checked_sub(entry.allocation) {
        Some(next) => {
          remaining = next;
          true
        }
        None => false,
      })
      .count();
    self.idle.truncate(keep);
  }
}

pub(super) struct Buffers {
  pub(super) output: Import,
  pub(super) sources: Vec<Import>,
  pub(super) family: u32,
  pub(super) dispatches: Vec<[u32; 8]>,
}

pub(super) fn storage_plan(layout: LinearLayout) -> io::Result<dma::CopyPlan> {
  let plan = dma::CopyPlan::try_from(layout)?;
  (plan.required <= u64::from(u32::MAX))
    .then_some(())
    .ok_or_else(|| io::Error::other("display buffer exceeds addressable storage"))?;
  Ok(plan)
}

fn storage(
  device: &Device,
  imports: &mut Imports,
  fd: BorrowedFd<'_>,
  layout: LinearLayout,
  access: dma::Access,
  budget: Duration,
) -> io::Result<Import> {
  let plan = storage_plan(layout)?;
  let limit = u64::from(device.limits.max_storage_buffer_range);
  (plan.required <= limit)
    .then_some(())
    .ok_or_else(|| io::Error::other("display plane exceeds Vulkan storage"))?;
  let fence = dma::export_fence(fd, access).run(&mut dma::LocalFenceSource)?;
  dma::wait_with_budget(fence, budget).run(&mut LocalPolling)?;
  // A cache hit reuses the allocation only. Every use needs fresh synchronization.
  let identity = Identity::of(fd, plan.required)?;
  if let Some(binding) = imports.take(identity, access) {
    return Ok(binding);
  }
  let file = fd.try_clone_to_owned()?;
  let usage = vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::TRANSFER_SRC;
  let mut imported = dma::import(device, fd, plan, usage)?;
  // Bind just the validated range, even if the allocation contains other planes.
  let allocation = imported.bytes;
  imported.bytes = plan.required;
  Ok(Import {
    identity,
    access,
    _file: file,
    allocation,
    buffer: imported,
  })
}

fn destination(
  layout: LinearLayout,
  target: [u32; 5],
  transform: Transform,
) -> io::Result<(u32, [u32; 2])> {
  let Ok(extent) = transform.picture_size(layout.size);
  let [width, height, left, top, _] = target;
  let _plan = storage_plan(layout)?;
  match (left.checked_add(width), top.checked_add(height)) {
    (Some(right), Some(bottom))
      if width > 0 && height > 0 && right <= extent.width && bottom <= extent.height => {}
    _ => return Err(io::Error::other("invalid display damage bounds")),
  }
  let Ok(inverse) = transform.inverse();
  let Ok(origin) = inverse.pixel_on_picture(extent, Point { x: left, y: top });
  let pitch = layout.stride / 4;
  // GLSL adds these strides modulo 2^32. The validated upright rectangle
  // maps entirely inside the allocation, including when a stride runs backwards.
  let steps = match transform {
    Transform::Normal => [1, pitch],
    Transform::Degrees90 => [pitch.wrapping_neg(), 1],
    Transform::Degrees180 => [1_u32.wrapping_neg(), pitch.wrapping_neg()],
    Transform::Degrees270 => [pitch, 1_u32.wrapping_neg()],
  };
  let start = (layout.offset / 4)
    .within_limits_add(origin.y.within_limits_multiply(pitch))
    .within_limits_add(origin.x);
  Ok((start, steps))
}

fn display_dispatches(
  layout: LinearLayout,
  transform: Transform,
  target: [u32; 5],
  regions: PixelRegions,
) -> io::Result<Vec<[u32; 8]>> {
  if let PixelRegions::Pair([a, b]) = regions {
    let Ok(overlap) = a.intersect(b);
    let Ok(size) = overlap.size();
    let Ok(area) = size.area();
    if area != 0 {
      return Err(io::Error::other("overlapping Vulkan display writes"));
    }
  }
  let Ok(parts) = regions.parts();
  parts
    .iter()
    .map(|&region| {
      let cropped = super::viewport::crop(target, region)?;
      let (start, [step_x, step_y]) = destination(layout, cropped, transform)?;
      let [width, height, left, top, layers] = cropped;
      Ok([width, height, left, top, layers, start, step_x, step_y])
    })
    .collect()
}

impl Vulkan {
  /// Queue a write into an exclusively held, writable linear KMS back buffer.
  /// Do not release the sources or present the target before display_ready succeeds.
  pub fn submit_display(
    &mut self,
    scene: &Scene,
    descriptor: BorrowedFd<'_>,
    layout: LinearLayout,
  ) -> io::Result<()> {
    self.submit_rotated_display(scene, descriptor, layout, Transform::Normal)
  }

  #[doc = "Render an upright clip into a linear panel buffer with the given orientation."]
  pub fn submit_rotated_display(
    &mut self,
    scene: &Scene,
    descriptor: BorrowedFd<'_>,
    layout: LinearLayout,
    transform: Transform,
  ) -> io::Result<()> {
    self.submit_regions(
      scene,
      descriptor,
      layout,
      transform,
      PixelRegions::One(scene.clip),
      Duration::ZERO,
    )
  }

  /// Worker entry point. Allow up to 50 ms for each of the two producer
  /// fences. The caller must retire a successful submission with finish_display.
  pub fn submit_display_job(
    &mut self,
    scene: &Scene,
    descriptor: BorrowedFd<'_>,
    layout: LinearLayout,
    transform: Transform,
    regions: PixelRegions,
  ) -> io::Result<()> {
    self.submit_regions(
      scene,
      descriptor,
      layout,
      transform,
      regions,
      Duration::from_millis(50),
    )
  }

  /// Check device-wide support before enabling the native display worker.
  /// Individual KMS allocations still need a successful import.
  pub fn check_display(&self) -> io::Result<()> {
    let device = &active_resources(self.resources.as_ref())?.device;
    match device.external_memory.as_ref() {
      Some(_)
        if device
          .export
          .storage
          .contains(vk::ExternalMemoryFeatureFlags::IMPORTABLE) =>
      {
        Ok(())
      }
      _ => Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Vulkan cannot import storage buffers",
      )),
    }
  }

  fn submit_regions(
    &mut self,
    scene: &Scene,
    descriptor: BorrowedFd<'_>,
    layout: LinearLayout,
    transform: Transform,
    regions: PixelRegions,
    producer_budget: Duration,
  ) -> io::Result<()> {
    self.check_display()?;
    let queue: &mut super::QueueResources = active_resources(self.resources.as_mut())?;
    queue.commands.ready()?;
    let target = scene.write_display(&mut self.words)?;
    let dispatches = display_dispatches(layout, transform, target, regions)?;
    for &[width, height, left, top, layers, ..] in &dispatches {
      let _dispatch = queue.dispatch([width, height, left, top, layers])?;
    }
    queue.imports.retire(queue.display.take());
    let output = storage(
      &queue.device,
      &mut queue.imports,
      descriptor,
      layout,
      dma::Access::Write,
      Duration::ZERO,
    )?;
    let mut sources = Vec::new();
    for source in &scene.sources {
      sources.push(storage(
        &queue.device,
        &mut queue.imports,
        source.descriptor.as_fd(),
        source.layout,
        dma::Access::Read,
        producer_budget,
      )?);
    }
    queue.upload_scene(&self.words)?;
    let input = queue
      .upload
      .as_ref()
      .ok_or_else(|| io::Error::other("missing Vulkan scene"))?;
    let bindings = queue.display.insert(Buffers {
      output,
      sources,
      family: queue.device.family,
      dispatches,
    });
    let pipeline = &queue.pipeline;
    queue
      .commands
      .submit(queue.device.queue, Completion::Deferred, |command| {
        let Ok(()) = pipeline.record(
          command,
          input,
          &bindings.output.buffer,
          target,
          Some(bindings),
        );
      })
  }

  /// Bound the exceptional wait before a modeset reuses the writable buffer.
  pub fn finish_display(&mut self) -> io::Result<()> {
    let queue: &mut super::QueueResources = active_resources(self.resources.as_mut())?;
    queue.commands.finish()?;
    queue.imports.retire(queue.display.take());
    Ok(())
  }

  /// A pending fence returns WouldBlock without waiting or recycling storage.
  pub fn display_ready(&mut self) -> io::Result<()> {
    let queue: &mut super::QueueResources = active_resources(self.resources.as_mut())?;
    queue.commands.ready()?;
    queue.imports.retire(queue.display.take());
    Ok(())
  }
}

impl Buffers {
  pub(super) fn transfers(
    &self,
  ) -> Result<
    (
      Vec<vk::BufferMemoryBarrier<'static>>,
      Vec<vk::BufferMemoryBarrier<'static>>,
    ),
    Never,
  > {
    // The offscreen fixture binds coherent memory on the recording queue.
    #[cfg(test)]
    if self.family == vk::QUEUE_FAMILY_IGNORED {
      return Ok((Vec::new(), Vec::new()));
    }
    let output = (&self.output.buffer, vk::AccessFlags::SHADER_WRITE);
    let inputs = self
      .sources
      .iter()
      .map(|source| (&source.buffer, vk::AccessFlags::SHADER_READ));
    Ok(
      std::iter::once(output)
        .chain(inputs)
        .map(|(buffer, access)| {
          let barrier = vk::BufferMemoryBarrier::default()
            .buffer(buffer.handle)
            .size(vk::WHOLE_SIZE);
          (
            barrier
              .src_queue_family_index(vk::QUEUE_FAMILY_EXTERNAL)
              .dst_queue_family_index(self.family)
              .dst_access_mask(access),
            barrier
              .src_queue_family_index(self.family)
              .dst_queue_family_index(vk::QUEUE_FAMILY_EXTERNAL)
              .src_access_mask(access),
          )
        })
        .unzip(),
    )
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_geometry::Size;
  #[test]
  fn separate_dispatches_reject_overlaps_and_stay_inside_the_scene() -> io::Result<()> {
    let layout = LinearLayout {
      size: Size {
        width: 5,
        height: 4,
      },
      offset: 4,
      stride: 24,
    };
    let Ok(a) = console_core_geometry::Bounds::new(1, 0, 3, 2);
    let Ok(b) = console_core_geometry::Bounds::new(3, 3, 4, 4);
    let Ok(outside) = console_core_geometry::Bounds::new(0, 0, 1, 1);
    let pair = |second| {
      display_dispatches(
        layout,
        Transform::Degrees90,
        [3, 4, 1, 0, 7],
        PixelRegions::Pair([a, second]),
      )
    };
    assert_eq!(
      pair(b)?,
      [
        [2, 2, 1, 0, 7, 13, 6_u32.wrapping_neg(), 1],
        [1, 1, 3, 3, 7, 4, 6_u32.wrapping_neg(), 1]
      ]
    );
    assert!(pair(a).is_err());
    assert!(pair(outside).is_err());
    Ok(())
  }

  #[test]
  fn display_addresses_include_padding_offset_and_damage_origin() {
    let layout = LinearLayout {
      size: Size {
        width: 3,
        height: 2,
      },
      offset: 8,
      stride: 16,
    };
    assert_eq!(
      destination(layout, [2, 1, 1, 1, 0], Transform::Normal).ok(),
      Some((7, [1, 4]))
    );
    for invalid in [
      [3, 1, 1, 1, 0],
      [1, 1, 0, 2, 0],
      [0, 1, 0, 0, 0],
      [1, 1, u32::MAX, 0, 0],
    ] {
      assert!(destination(layout, invalid, Transform::Normal).is_err());
    }
  }
}

#[cfg(test)]
mod offscreen {
  use super::*;
  use crate::{Alpha, DeviceSelection, Image, PixelOrder, Plane};
  use console_core_geometry::{Bounds, Size};
  use console_core_screen_orientation::PictureTransform;

  // Supply CPU-visible Vulkan storage in place of DMA-BUF memory. Keep the
  // production shader, bindings, sample maps, dispatches and command fence.
  fn local(device: &Device, words: [u32; 10]) -> io::Result<Import> {
    let (reader, _writer) = std::io::pipe()?;
    let identity = Identity::of(reader.as_fd(), 40)?;
    let mut buffer = Buffer::coherent(device, 40, vk::BufferUsageFlags::STORAGE_BUFFER)?;
    buffer.write(&words)?;
    Ok(Import {
      identity,
      access: dma::Access::Read,
      _file: reader.into(),
      allocation: 40,
      buffer,
    })
  }

  #[test]
  #[ignore = "requires a Vulkan device or a configured software Vulkan driver"]
  fn vulkan_sparse_display_preserves_clean_pixels_and_reuses_both_bindings() -> io::Result<()> {
    let mut renderer = Vulkan::open(DeviceSelection::Any)?;
    let queue: &mut super::super::QueueResources = active_resources(renderer.resources.as_mut())?;
    // Only the addressed texels have the expected values. The first
    // input is vertically inverted and both planes start one word in.
    let mut bottom_up = [0; 10];
    bottom_up[5] = 0xff112233;
    let mut top_down = [0; 10];
    top_down[1] = 0x80000010;
    let input = local(&queue.device, bottom_up)?;
    let overlay = local(&queue.device, top_down)?;
    let output = local(&queue.device, [0xfeedface; 10])?;
    let layout = LinearLayout {
      size: Size {
        width: 3,
        height: 2,
      },
      stride: 16,
      offset: 4,
    };
    let Ok(full) = Bounds::new(0, 0, 3, 2);
    let Ok(a) = Bounds::new(0, 0, 1, 1);
    let Ok(b) = Bounds::new(2, 1, 3, 2);
    let Ok(mut scene) = Scene::new(full, 256);
    for bounds in [a, b] {
      for (source, order, alpha) in [
        (&input, PixelOrder::RedFirstInverted, Alpha::Opaque),
        (&overlay, PixelOrder::BlueFirst, Alpha::Premultiplied),
      ] {
        let descriptor = source._file.try_clone()?;
        scene.imported_image(
          Image {
            pixels: &[],
            size: layout.size,
            bounds,
            transform: PictureTransform::NORMAL,
            columns: &[0],
            rows: &[0],
            alpha,
          },
          Plane {
            descriptor: descriptor.as_fd(),
            layout,
            order,
          },
        )?;
      }
      scene.gains(bounds, [512, 128, 256])?;
    }
    assert_eq!(scene.sources.len(), 2);
    let first_id = input.identity;
    let first_handle = input.buffer.handle;
    let target = scene.write_display(&mut renderer.words)?;
    let regions = PixelRegions::Pair([a, b]);
    let dispatches = display_dispatches(layout, Transform::Normal, target, regions)?;
    queue.upload_scene(&renderer.words)?;
    let upload = queue
      .upload
      .as_ref()
      .ok_or_else(|| io::Error::other("no upload"))?;
    let bindings = queue.display.insert(Buffers {
      output,
      sources: vec![input, overlay],
      family: vk::QUEUE_FAMILY_IGNORED,
      dispatches,
    });
    let pipeline = &queue.pipeline;
    queue
      .commands
      .submit(queue.device.queue, Completion::Deferred, |command| {
        let Ok(()) = pipeline.record(
          command,
          upload,
          &bindings.output.buffer,
          target,
          Some(bindings),
        );
      })?;
    // Cold software drivers may compile the shader at first dispatch.
    // Wait again on the same fence, without resubmitting or changing the
    // production deadline.
    for _ in 0..49 {
      match queue.commands.finish() {
        Err(fault) if fault.kind() == io::ErrorKind::TimedOut => {}
        result => {
          result?;
          break;
        }
      }
    }
    queue.commands.finish()?;
    let mut actual = [0; 10];
    bindings.output.buffer.read(&mut actual)?;
    let mut expected = [0xfeedface; 10];
    expected[1] = 0xff320918;
    expected[7] = 0xff320918;
    assert_eq!(actual, expected);
    queue.imports.retire(queue.display.take());
    assert_eq!(queue.imports.idle.len(), 3);
    assert!(queue.imports.take(first_id, dma::Access::Write).is_none());
    assert!(
      queue
        .imports
        .take(
          Identity {
            required: 44,
            ..first_id
          },
          dma::Access::Read
        )
        .is_none()
    );
    let reused = queue
      .imports
      .take(first_id, dma::Access::Read)
      .ok_or_else(|| io::Error::other("missing cached import"))?;
    assert_eq!(reused.buffer.handle, first_handle);
    assert!(queue.imports.take(first_id, dma::Access::Read).is_none());
    for _ in 0..10 {
      queue.imports.retire(Some(Buffers {
        output: local(&queue.device, [0; 10])?,
        sources: Vec::new(),
        family: queue.device.family,
        dispatches: Vec::new(),
      }));
    }
    assert_eq!(queue.imports.idle.len(), 8);
    let mut large = local(&queue.device, [0; 10])?;
    large.allocation = 128 * 1024 * 1024;
    queue.imports.retire(Some(Buffers {
      output: large,
      sources: Vec::new(),
      family: queue.device.family,
      dispatches: Vec::new(),
    }));
    assert_eq!(queue.imports.idle.len(), 1);
    Ok(())
  }
}
