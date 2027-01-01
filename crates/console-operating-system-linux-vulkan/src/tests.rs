use super::{
  Buffer, Completion, Device, DeviceSelection, LinearLayout, QueueResources, Vulkan,
  active_resources, fault,
};
use ash::vk;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply};
use console_core_geometry::{Bounds, Size};

use console_core_screen_orientation::PictureTransform;
use std::io;
use std::os::fd::{AsFd, FromRawFd, OwnedFd};

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "the fixture allocates and binds exportable memory using the live source buffer's Vulkan requirements"
  )
)]
fn exportable_buffer(
  device: &Device,
  size: u64,
  usage: vk::BufferUsageFlags,
  properties: vk::MemoryPropertyFlags,
) -> io::Result<Buffer> {
  let handle_type = vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT;
  let mut sharing = vk::ExternalMemoryBufferCreateInfo::default().handle_types(handle_type);
  let info = vk::BufferCreateInfo::default()
    .size(size)
    .usage(usage)
    .push_next(&mut sharing);
  let mut source = Buffer::unbound(device, size, &info)?;
  // SAFETY: The buffer is live on this device and will be bound to the returned memory type.
  let requirements = unsafe { device.raw.get_buffer_memory_requirements(source.handle) };
  let memory_type = device.memory_type(requirements.memory_type_bits, properties)?;
  let mut export = vk::ExportMemoryAllocateInfo::default().handle_types(handle_type);
  let mut dedicated = vk::MemoryDedicatedAllocateInfo::default().buffer(source.handle);
  let allocation = vk::MemoryAllocateInfo::default()
    .allocation_size(requirements.size)
    .memory_type_index(memory_type)
    .push_next(&mut export)
    .push_next(&mut dedicated);

  // SAFETY: Allocation follows the live buffer's limits and binding at zero satisfies its alignment.
  unsafe {
    let memory = device
      .raw
      .allocate_memory(&allocation, None)
      .map_err(fault)?;
    source.memory = memory;
    device
      .raw
      .bind_buffer_memory(source.handle, source.memory, 0)
      .map_err(fault)?;
  }

  Ok(source)
}

const PIXELS: [u32; 6] = [
  0xff123456_u32,
  0xffabcdef,
  0xff789abc,
  0xffaabbcc,
  0xff0055aa,
  0xfff0f0f0,
];
const PADDED_LAYOUT: LinearLayout = LinearLayout {
  size: Size {
    width: 3,
    height: 2,
  },
  stride: 16,
  offset: 8,
};

#[test]
#[ignore = "requires a hardware Vulkan device with DMA buffer export"]
fn vulkan_imports_a_dma_buffer_with_row_padding_and_offset() -> io::Result<()> {
  let mut renderer = Vulkan::open(DeviceSelection::Hardware)?;
  let resources = active_resources(renderer.resources.as_mut())?;
  let descriptor = padded_buffer(resources)?;
  renderer.check_import(descriptor.as_fd(), PADDED_LAYOUT)?;
  let pixels = renderer.snapshot(descriptor.as_fd(), PADDED_LAYOUT)?;

  assert_eq!(
    pixels,
    PIXELS
      .into_iter()
      .flat_map(u32::to_ne_bytes)
      .collect::<Vec<_>>()
  );
  Ok(())
}

fn padded_buffer(resources: &mut QueueResources) -> io::Result<OwnedFd> {
  resources
    .device
    .export
    .transfer
    .contains(vk::ExternalMemoryFeatureFlags::EXPORTABLE)
    .then_some(())
    .ok_or_else(|| io::Error::other("device cannot export a transfer buffer"))?;
  let mut source = exportable_buffer(
    &resources.device,
    4096,
    vk::BufferUsageFlags::TRANSFER_SRC,
    vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
  )?;
  let [first, second, third, fourth, fifth, sixth] = PIXELS;
  source.write(&[0, 0, first, second, third, 0, fourth, fifth, sixth])?;
  release_buffer(resources, source, Producer::Host)
}

enum Producer {
  Host,
  Shader([u32; 5]),
}

struct Write<'a> {
  stage: vk::PipelineStageFlags,
  access: vk::AccessFlags,
  drawing: Option<(&'a Buffer, [u32; 5])>,
}

impl Producer {
  fn prepare(self, upload: Option<&Buffer>) -> io::Result<Write<'_>> {
    let (stage, access, drawing) = match self {
      Producer::Host => (
        vk::PipelineStageFlags::HOST,
        vk::AccessFlags::HOST_WRITE,
        None,
      ),
      Producer::Shader(target) => {
        let input = upload.ok_or_else(|| io::Error::other("no uploaded scene"))?;
        (
          vk::PipelineStageFlags::COMPUTE_SHADER,
          vk::AccessFlags::SHADER_WRITE,
          Some((input, target)),
        )
      }
    };
    Ok(Write {
      stage,
      access,
      drawing,
    })
  }
}

impl Write<'_> {
  fn record(
    &self,
    pipeline: &super::Pipeline,
    command: vk::CommandBuffer,
    source: &Buffer,
  ) -> Result<(), console_core_never::Never> {
    match self.drawing {
      None => {}
      Some((input, target)) => {
        let Ok(()) = pipeline.record(command, input, source, target, None);
      }
    }

    Ok(())
  }
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "this fixture releases and exports its own Vulkan DMA buffer to exercise the production import boundary"
  )
)]
fn release_buffer(
  resources: &mut QueueResources,
  buffer: Buffer,
  producer: Producer,
) -> io::Result<OwnedFd> {
  let QueueResources {
    commands,
    device,
    pipeline,
    external: storage,
    upload,
    ..
  } = resources;

  commands.ready()?;
  let source = storage.insert(buffer);
  let write = producer.prepare(upload.as_ref())?;
  let release = [vk::BufferMemoryBarrier::default()
    .buffer(source.handle)
    .size(vk::WHOLE_SIZE)
    .src_queue_family_index(device.family)
    .dst_queue_family_index(vk::QUEUE_FAMILY_EXTERNAL)
    .src_access_mask(write.access)];
  let sent = commands.submit(device.queue, Completion::Blocking, |command| {
    let Ok(()) = write.record(pipeline, command, source);

    // SAFETY: The barrier follows the producer on this queue. Both buffers
    // are owned by the queue until its submission fence completes.
    unsafe {
      device.raw.cmd_pipeline_barrier(
        command,
        write.stage,
        vk::PipelineStageFlags::BOTTOM_OF_PIPE,
        vk::DependencyFlags::empty(),
        &[],
        &release,
        &[],
      );
    }
  });
  commands.drain()?;
  sent?;

  export_descriptor(device, source)
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "the Vulkan export returns one owned file descriptor for the completed allocation"
  )
)]
fn export_descriptor(device: &Device, source: &Buffer) -> io::Result<OwnedFd> {
  let external = device
    .external_memory
    .as_ref()
    .ok_or_else(|| io::Error::other("device has no Vulkan DMA buffer support"))?;
  let handle_type = vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT;
  let export_info = vk::MemoryGetFdInfoKHR::default()
    .memory(source.memory)
    .handle_type(handle_type);
  // SAFETY: Vulkan owns the allocation and returns a fresh descriptor for its DMA buffer.
  let exported = unsafe { external.get_memory_fd(&export_info) }.map_err(fault)?;
  #[cfg_attr(
    dylint_lib = "explicit090_no_raw_descriptor",
    expect(
      explicit090_no_raw_descriptor,
      reason = "a successful Vulkan DMA-BUF export transfers the fresh descriptor to this test"
    )
  )]
  // SAFETY: This live device allocation was created for export. A successful export returns an owned descriptor.
  let descriptor = unsafe { OwnedFd::from_raw_fd(exported) };
  Ok(descriptor)
}

impl super::ResidentScene<'_> {
  fn export(&mut self, window: Bounds<u32>) -> io::Result<OwnedFd> {
    let dispatch = self.window(window)?;
    let device = &self.queue.device;
    device
      .export
      .storage
      .contains(vk::ExternalMemoryFeatureFlags::EXPORTABLE)
      .then_some(())
      .ok_or_else(|| io::Error::other("device cannot export a storage buffer"))?;
    let output = exportable_buffer(
      device,
      dispatch.bytes,
      vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::TRANSFER_SRC,
      vk::MemoryPropertyFlags::DEVICE_LOCAL,
    )?;

    release_buffer(self.queue, output, Producer::Shader(dispatch.target))
  }
}

const SIDE: u32 = 64;
const LAYOUT: LinearLayout = LinearLayout {
  size: Size {
    width: SIDE,
    height: SIDE,
  },
  stride: SIDE * 4,
  offset: 0,
};

fn picture(renderer: &Vulkan, height: u32) -> io::Result<super::Scene> {
  let bounds = Bounds {
    x0: 0,
    y0: 0,
    x1: SIDE,
    y1: height,
  };
  let Ok(mut scene) = renderer.scene(bounds);
  let columns: Vec<_> = (0..SIDE).collect();
  let rows: Vec<_> = (0..height).collect();
  let pixels: Vec<_> = (0..SIDE.within_limits_multiply(height))
    .map(|pixel| {
      let [blue, green, red, _] = pixel.to_le_bytes();
      [blue, green, red, 255]
    })
    .collect();
  scene.image(super::Image {
    pixels: &pixels,
    size: Size {
      width: SIDE,
      height,
    },
    bounds,
    transform: PictureTransform::NORMAL,
    columns: &columns,
    rows: &rows,
    alpha: super::Alpha::Opaque,
  })?;
  Ok(scene)
}

fn window(top: u32) -> Result<Bounds<u32>, console_core_never::Never> {
  Ok(Bounds {
    x0: 0,
    y0: top,
    x1: SIDE,
    y1: top.within_limits_add(SIDE),
  })
}

fn expected(top: u32) -> Result<Vec<u32>, console_core_never::Never> {
  let first = top.within_limits_multiply(SIDE);
  let end = first.within_limits_add(SIDE.within_limits_multiply(SIDE));

  Ok((first..end).map(|pixel| pixel | 0xff000000).collect())
}

#[test]
#[ignore = "requires a Vulkan device"]
fn retained_scroll_rejects_bad_views_and_returns_the_queue_for_a_new_scene() -> io::Result<()> {
  let mut renderer = Vulkan::open(DeviceSelection::Any)?;
  let scene = picture(&renderer, 192)?;
  let mut pixels = [0; 64 * 64];

  {
    let mut resident = renderer.retain(&scene)?;
    verify_scroll(&mut resident, &mut pixels)?;
  }

  verify_replacement(&mut renderer, &mut pixels)
}

fn verify_replacement(renderer: &mut Vulkan, pixels: &mut [u32]) -> io::Result<()> {
  let Ok(clip) = window(0);
  let Ok(mut replacement) = renderer.scene(clip);
  replacement.fill(clip, [12, 34, 56])?;
  renderer.render(&replacement, pixels)?;
  assert!(pixels.iter().all(|pixel| *pixel == 0xff0c2238));
  Ok(())
}

fn verify_scroll(resident: &mut super::ResidentScene<'_>, pixels: &mut [u32]) -> io::Result<()> {
  let Ok(invalid) = window(129);
  assert_eq!(
    resident
      .render(invalid, pixels)
      .map_err(|error| error.kind()),
    Err(io::ErrorKind::Other)
  );
  let Ok(first) = window(0);
  assert_eq!(
    resident
      .render(first, &mut [])
      .map_err(|error| error.kind()),
    Err(io::ErrorKind::Other)
  );

  for top in [0, 7, 128, 0] {
    let Ok(region) = window(top);
    resident.render(region, pixels)?;
    let Ok(reference) = expected(top);
    assert_eq!(pixels, reference);
  }

  Ok(())
}

#[test]
#[ignore = "requires hardware DMA buffer export and import"]
fn scrolled_frames_import_without_overwriting_an_outstanding_frame() -> io::Result<()> {
  let mut renderer = Vulkan::open(DeviceSelection::Hardware)?;
  let mut consumer = Vulkan::open(DeviceSelection::Hardware)?;
  let scene = picture(&renderer, 192)?;
  let mut resident = renderer.retain(&scene)?;
  let frames = scroll_frames(&mut resident)?;
  verify_imports(&mut consumer, frames)
}

fn scroll_frames(resident: &mut super::ResidentScene<'_>) -> io::Result<Vec<(u32, OwnedFd)>> {
  let mut frames = Vec::new();

  for top in [0, 11, 128, 7] {
    let Ok(region) = window(top);
    let descriptor = resident.export(region)?;
    frames.push((top, descriptor));
  }

  Ok(frames)
}

fn verify_imports(consumer: &mut Vulkan, frames: Vec<(u32, OwnedFd)>) -> io::Result<()> {
  for (top, descriptor) in frames.into_iter().rev() {
    let pixels = consumer.snapshot(descriptor.as_fd(), LAYOUT)?;
    let Ok(reference) = expected(top);
    assert!(
      pixels
        .iter()
        .copied()
        .eq(reference.into_iter().flat_map(u32::to_ne_bytes))
    );
  }

  Ok(())
}

#[test]
#[ignore = "requires hardware DMA buffer export and storage import"]
fn display_submission_samples_two_external_planes_and_repairs_only_the_clip() -> io::Result<()> {
  let mut renderer = Vulkan::open(DeviceSelection::Hardware)?;
  let resources = active_resources(renderer.resources.as_mut())?;
  let first = padded_buffer(resources)?;
  let second = padded_buffer(resources)?;
  let output = padded_buffer(resources)?;
  let mut previous = renderer.snapshot(output.as_fd(), PADDED_LAYOUT)?;
  let Ok(clip) = Bounds::new(1, 1, 3, 2);
  let Ok(mut scene) = renderer.scene(clip);
  scene.fill(clip, [0; 3])?;
  for (left, source, column, order) in [
    (1, &first, 2, super::PixelOrder::BlueFirst),
    (2, &second, 0, super::PixelOrder::RedFirstInverted),
  ] {
    let Ok(bounds) = Bounds::new(left, 1, left.within_limits_add(1), 2);
    scene.imported_image(
      super::Image {
        pixels: &[],
        size: PADDED_LAYOUT.size,
        bounds,
        transform: PictureTransform::NORMAL,
        columns: &[column],
        rows: &[0],
        alpha: super::Alpha::Opaque,
      },
      super::Plane {
        descriptor: source.as_fd(),
        layout: PADDED_LAYOUT,
        order,
      },
    )?;
  }
  assert!(renderer.retain(&scene).is_err());
  renderer.submit_display(&scene, output.as_fd(), PADDED_LAYOUT)?;
  match renderer.display_ready() {
    Ok(()) => {}
    Err(fault) if fault.kind() == io::ErrorKind::WouldBlock => renderer.finish_display()?,
    Err(fault) => return Err(fault),
  }
  renderer.display_ready()?;
  let actual = renderer.snapshot(output.as_fd(), PADDED_LAYOUT)?;
  let [_, _, third, ..] = PIXELS;
  let changed = previous
    .get_mut(16..)
    .ok_or_else(|| io::Error::other("short snapshot"))?;
  changed.copy_from_slice([third, 0xffccbbaa].map(u32::to_ne_bytes).as_flattened());
  assert_eq!(actual, previous);
  Ok(())
}

#[test]
#[ignore = "requires a hardware Vulkan device with DMA buffer export"]
fn display_damage_maps_to_panel_pixels_in_all_four_orientations() -> io::Result<()> {
  use console_core_geometry::Point;
  let mut renderer = Vulkan::open(DeviceSelection::Hardware)?;
  let Ok(clip) = Bounds::new(0, 0, 2, 2);
  let Ok(mut scene) = renderer.scene(clip);
  for x in 0..2_u32 {
    for y in 0..2_u32 {
      let Ok(pixel) = Bounds::new(x, y, x.within_limits_add(1), y.within_limits_add(1));
      scene.fill(
        pixel,
        [
          u8::try_from(x).map_err(io::Error::other)?,
          u8::try_from(y).map_err(io::Error::other)?,
          7,
        ],
      )?;
    }
  }
  for transform in console_core_screen_orientation::EVERY {
    let output = padded_buffer(active_resources(renderer.resources.as_mut())?)?;
    let mut expected = renderer.snapshot(output.as_fd(), PADDED_LAYOUT)?;
    let positions = (0..2).flat_map(|y| (0..3).map(move |x| Point { x, y }));
    for (point, pixel) in positions.zip(expected.chunks_exact_mut(4)) {
      let Ok(at) = transform.pixel_on_picture(PADDED_LAYOUT.size, point);
      if at.x < 2 && at.y < 2 {
        pixel.copy_from_slice(&[
          7,
          u8::try_from(at.y).map_err(io::Error::other)?,
          u8::try_from(at.x).map_err(io::Error::other)?,
          255,
        ]);
      }
    }
    renderer.submit_rotated_display(&scene, output.as_fd(), PADDED_LAYOUT, transform)?;
    renderer.finish_display()?;
    assert_eq!(
      renderer.snapshot(output.as_fd(), PADDED_LAYOUT)?,
      expected,
      "{transform:?}"
    );
  }
  Ok(())
}
