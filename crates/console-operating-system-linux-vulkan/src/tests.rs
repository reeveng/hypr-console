use super::{
  Buffer, Completion, Device, DeviceSelection, LinearLayout, QueueResources, Vulkan,
  active_resources, fault,
};
use ash::vk;
use console_core_geometry::Size;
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
  handle_type: vk::ExternalMemoryHandleTypeFlags,
) -> io::Result<Buffer> {
  let size = 4096;
  let mut sharing = vk::ExternalMemoryBufferCreateInfo::default().handle_types(handle_type);
  let info = vk::BufferCreateInfo::default()
    .size(size)
    .usage(vk::BufferUsageFlags::TRANSFER_SRC)
    .push_next(&mut sharing);
  let mut source = Buffer::unbound(device, size, &info)?;
  // SAFETY: The buffer is live on this device and will be bound to the returned memory type.
  let requirements = unsafe { device.raw.get_buffer_memory_requirements(source.handle) };
  let memory_type = device.memory_type(
    requirements.memory_type_bits,
    vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
  )?;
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
#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "this fixture releases and exports its own Vulkan DMA buffer to exercise the production import boundary"
  )
)]
fn vulkan_imports_a_dma_buffer_with_row_padding_and_offset() -> io::Result<()> {
  let mut renderer = Vulkan::open(DeviceSelection::Hardware)?;
  let resources = active_resources(renderer.resources.as_mut())?;
  let QueueResources {
    commands, device, ..
  } = &mut **resources;
  let external = device
    .external_memory
    .as_ref()
    .ok_or_else(|| io::Error::other("device has no Vulkan DMA buffer support"))?;
  let handle_type = vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT;
  let mut source = exportable_buffer(device, handle_type)?;
  let [first, second, third, fourth, fifth, sixth] = PIXELS;
  source.write(&[0, 0, first, second, third, 0, fourth, fifth, sixth])?;
  let release = [vk::BufferMemoryBarrier::default()
    .buffer(source.handle)
    .size(vk::WHOLE_SIZE)
    .src_queue_family_index(device.family)
    .dst_queue_family_index(vk::QUEUE_FAMILY_EXTERNAL)
    .src_access_mask(vk::AccessFlags::HOST_WRITE)];
  let sent = commands.submit(device.queue, Completion::Blocking, |command| {
    // SAFETY: The source is host-written, unmapped, and being handed to the external queue family.
    unsafe {
      device.raw.cmd_pipeline_barrier(
        command,
        vk::PipelineStageFlags::HOST,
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
