//! Own the Vulkan instance, compute device, and allocated buffers.

use super::{DeviceSelection, fault};
use ash::{Entry, vk};
use console_core_arithmetic::WithinLimitsMultiply;
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_number_conversion::{fixed_index, index};
use std::cmp::{Ordering, Reverse};
use std::ffi::CStr;
use std::io;
use std::ptr;

struct Instance(ash::Instance);

impl Drop for Instance {
  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "the instance owner destroys the raw Vulkan instance after its child device is gone"
    )
  )]
  fn drop(&mut self) {
    // SAFETY: Device owns its instance and destroys the device first.
    unsafe { self.0.destroy_instance(None) };
  }
}

pub(super) struct Device {
  pub(super) render_node: Option<u64>,
  pub(super) raw: ash::Device,
  pub(super) queue: vk::Queue,
  pub(super) family: u32,
  pub(super) limits: vk::PhysicalDeviceLimits,
  pub(super) external_memory: Option<ash::khr::external_memory_fd::Device>,
  #[cfg(test)]
  pub(super) export: ExportSupport,
  memory: vk::PhysicalDeviceMemoryProperties,
  _instance: Instance,
}

#[cfg(test)]
pub(super) struct ExportSupport {
  pub(super) transfer: vk::ExternalMemoryFeatureFlags,
  pub(super) storage: vk::ExternalMemoryFeatureFlags,
}

struct Sharing {
  enabled: Extension,
  #[cfg(test)]
  export: ExportSupport,
}

const EXTERNAL: [&CStr; 2] = [
  ash::khr::external_memory_fd::NAME,
  ash::ext::external_memory_dma_buf::NAME,
];

struct Created {
  raw: ash::Device,
  queue: vk::Queue,
  external_memory: Option<ash::khr::external_memory_fd::Device>,
  #[cfg(test)]
  export: ExportSupport,
}

impl Device {
  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "the device owner creates the raw Vulkan instance and enumerates its physical device handles"
    )
  )]
  pub(super) fn open(selection: DeviceSelection) -> io::Result<Self> {
    let entry = Entry::linked();
    let application = vk::ApplicationInfo::default()
      .application_name(c"Console compositor")
      .api_version(vk::API_VERSION_1_1);
    let creation = vk::InstanceCreateInfo::default().application_info(&application);
    // SAFETY: The Vulkan loader is linked and `creation` borrows local data for this call.
    let instance_handle = unsafe { entry.create_instance(&creation, None) }.map_err(fault)?;
    let instance = Instance(instance_handle);
    // SAFETY: The instance is live for enumeration and all subsequent device queries.
    let devices = unsafe { instance.0.enumerate_physical_devices() }.map_err(fault)?;
    let Ok(suitable) = Self::candidates(&instance, devices, selection);

    Self::open_first(instance, suitable)
  }

  fn candidates(
    instance: &Instance,
    devices: Vec<vk::PhysicalDevice>,
    selection: DeviceSelection,
  ) -> Result<Vec<Physical>, Never> {
    let mut suitable = Vec::new();

    for physical in devices {
      match Physical::select(instance, physical, selection) {
        Ok(Some(candidate)) => suitable.push(candidate),
        Ok(None) => {}
        Err(reason) => console_core_logging::debug!("Vulkan device selection: {reason}"),
      }
    }

    suitable.sort_by_key(|candidate| Reverse(candidate.rank));
    Ok(suitable)
  }

  fn open_first(instance: Instance, suitable: Vec<Physical>) -> io::Result<Self> {
    let mut last = io::Error::other("no Vulkan 1.1 compute device is available");

    for Physical {
      handle,
      family,
      limits,
      render_node,
      memory,
      ..
    } in suitable
    {
      match Self::create(&instance, handle, family) {
        Ok(created) => {
          return Ok(Self {
            render_node,
            raw: created.raw,
            queue: created.queue,
            family,
            limits,
            external_memory: created.external_memory,
            #[cfg(test)]
            export: created.export,
            memory,
            _instance: instance,
          });
        }
        Err(error) => last = error,
      }
    }

    Err(last)
  }

  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "the device owner queries external buffer features only for a physical device supporting both required extensions"
    )
  )]
  fn sharing(instance: &Instance, physical: vk::PhysicalDevice) -> io::Result<Sharing> {
    let available =
      // SAFETY: The physical device belongs to the live instance and was selected for compute.
      unsafe { instance.0.enumerate_device_extension_properties(physical) }.map_err(fault)?;
    let query = vk::PhysicalDeviceExternalBufferInfo::default()
      .usage(vk::BufferUsageFlags::TRANSFER_SRC)
      .handle_type(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
    let mut support = vk::ExternalBufferProperties::default();
    #[cfg(test)]
    let mut storage = vk::ExternalBufferProperties::default();
    let [external_fd, dma_buf] = EXTERNAL.map(|name| {
      let Ok(found) = extension(&available, name);
      found
    });

    match (external_fd, dma_buf) {
      (Extension::Available, Extension::Available) => {
        // SAFETY: Vulkan 1.1 exposes this query and both extension names are present.
        unsafe {
          instance.0.get_physical_device_external_buffer_properties(
            physical,
            &query,
            &mut support,
          );
          #[cfg(test)]
          instance.0.get_physical_device_external_buffer_properties(
            physical,
            &query
              .usage(vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::TRANSFER_SRC),
            &mut storage,
          );
        };
      }
      (Extension::Absent, _) | (_, Extension::Absent) => {}
    }

    let features = support.external_memory_properties.external_memory_features;
    let enabled = Extension::from(features.contains(vk::ExternalMemoryFeatureFlags::IMPORTABLE));
    Ok(Sharing {
      enabled,
      #[cfg(test)]
      export: ExportSupport {
        transfer: features,
        storage: storage.external_memory_properties.external_memory_features,
      },
    })
  }

  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "the device owner creates the raw Vulkan device and obtains its enumerated compute queue"
    )
  )]
  fn create(
    instance: &Instance,
    physical: vk::PhysicalDevice,
    family: u32,
  ) -> io::Result<Created> {
    let support = Self::sharing(instance, physical)?;
    let extensions = EXTERNAL.map(|name| name.as_ptr());
    let enabled_names: &[_] = match support.enabled {
      Extension::Available => &extensions,
      Extension::Absent => &[],
    };
    let queues = [vk::DeviceQueueCreateInfo::default()
      .queue_family_index(family)
      .queue_priorities(&[1.0])];
    let info = vk::DeviceCreateInfo::default()
      .queue_create_infos(&queues)
      .enabled_extension_names(enabled_names);
    // SAFETY: All pointers refer to local data. The queue and named extensions were enumerated above.
    let raw = unsafe { instance.0.create_device(physical, &info, None) }.map_err(fault)?;
    // SAFETY: The creation above requested one queue from this family.
    let queue = unsafe { raw.get_device_queue(family, 0) };
    let external_memory = (!enabled_names.is_empty())
      .then(|| ash::khr::external_memory_fd::Device::new(&instance.0, &raw));

    Ok(Created {
      raw,
      queue,
      external_memory,
      #[cfg(test)]
      export: support.export,
    })
  }

  pub(super) fn memory_type(
    &self,
    allowed: u32,
    required: vk::MemoryPropertyFlags,
  ) -> io::Result<u32> {
    select_memory(
      &self.memory,
      allowed,
      required,
      vk::BufferUsageFlags::empty(),
    )
  }
}

fn select_memory(
  properties: &vk::PhysicalDeviceMemoryProperties,
  allowed: u32,
  required: vk::MemoryPropertyFlags,
  usage: vk::BufferUsageFlags,
) -> io::Result<u32> {
  let Ok(count) = index(properties.memory_type_count);

  (0_u32..)
    .zip(properties.memory_types.iter().take(count))
    .reject(|(slot, memory)| {
      !matches!(
        (
          allowed & 1_u32.wrapping_shl(*slot),
          memory.property_flags.contains(required)
        ),
        (1.., true)
      )
    })
    .min_by_key(|(_, memory)| {
      matches!(
        (
          usage.contains(vk::BufferUsageFlags::TRANSFER_DST),
          memory
            .property_flags
            .contains(vk::MemoryPropertyFlags::HOST_CACHED)
        ),
        (true, false)
      )
    })
    .map(|(slot, _)| slot)
    .ok_or_else(|| io::Error::other("no matching Vulkan memory type"))
}

struct Physical {
  render_node: Option<u64>,
  rank: u8,
  handle: vk::PhysicalDevice,
  family: u32,
  limits: vk::PhysicalDeviceLimits,
  memory: vk::PhysicalDeviceMemoryProperties,
}

impl Physical {
  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "the device selector reads Vulkan properties from a physical handle enumerated by its own live instance"
    )
  )]
  fn select(
    instance: &Instance,
    handle: vk::PhysicalDevice,
    selection: DeviceSelection,
  ) -> io::Result<Option<Self>> {
    // SAFETY: The instance enumerated this physical handle before invoking the selector.
    let properties = unsafe { instance.0.get_physical_device_properties(handle) };

    match properties.api_version.cmp(&vk::API_VERSION_1_1) {
      Ordering::Less => return Ok(None),
      Ordering::Equal | Ordering::Greater => {}
    }

    let nodes = drm_nodes(instance, handle)?;
    match selection {
      DeviceSelection::Display { major, minor } => {
        let Ok(display) = nodes.uses_display((major, minor));

        match display {
          DisplayMatch::Same => {}
          DisplayMatch::Different => return Ok(None),
        }
      }
      DeviceSelection::Hardware | DeviceSelection::Any => {}
    }

    // SAFETY: The handle belongs to this live instance, and queue information is returned by value.
    let families = unsafe {
      instance
        .0
        .get_physical_device_queue_family_properties(handle)
    };
    let queue_family = (0_u32..).zip(&families).find(|(_, family)| {
      matches!(
        (
          family.queue_count,
          family.queue_flags.contains(vk::QueueFlags::COMPUTE)
        ),
        (1.., true)
      )
    });
    let family = match queue_family {
      Some((family, _)) => family,
      None => return Ok(None),
    };
    let rank = match properties.device_type {
      vk::PhysicalDeviceType::DISCRETE_GPU => 3,
      vk::PhysicalDeviceType::INTEGRATED_GPU => 2,
      vk::PhysicalDeviceType::VIRTUAL_GPU => 1,
      _ => match selection {
        DeviceSelection::Hardware | DeviceSelection::Display { .. } => return Ok(None),
        DeviceSelection::Any => 0,
      },
    };
    // SAFETY: The same live instance owns the physical device whose memory properties are queried.
    let memory = unsafe { instance.0.get_physical_device_memory_properties(handle) };

    Ok(Some(Self {
      rank,
      handle,
      family,
      render_node: nodes.render,
      limits: properties.limits,
      memory,
    }))
  }
}

enum Extension {
  Available,
  Absent,
}

impl From<bool> for Extension {
  fn from(found: bool) -> Self {
    match found {
      true => Self::Available,
      false => Self::Absent,
    }
  }
}

fn extension(
  properties: &[vk::ExtensionProperties],
  expected: &CStr,
) -> Result<Extension, Never> {
  let present = properties
    .iter()
    .any(|property| match property.extension_name_as_c_str() {
      Ok(name) => name == expected,
      Err(fault) => {
        console_core_logging::debug!("Vulkan returned a malformed extension name: {fault}");
        false
      }
    });

  Ok(Extension::from(present))
}

enum DisplayMatch {
  Same,
  Different,
}

#[derive(Default)]
struct DrmNodes {
  primary: Option<(i64, i64)>,
  render: Option<u64>,
}

impl DrmNodes {
  fn uses_display(&self, (major, minor): (u32, u32)) -> Result<DisplayMatch, Never> {
    let requested = (i64::from(major), i64::from(minor));
    Ok(match self.primary.cmp(&Some(requested)) {
      Ordering::Equal => DisplayMatch::Same,
      Ordering::Less | Ordering::Greater => DisplayMatch::Different,
    })
  }
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "the selector verifies Vulkan advertises DRM properties before querying the device node identified by the Linux display owner"
  )
)]
fn drm_nodes(instance: &Instance, physical: vk::PhysicalDevice) -> io::Result<DrmNodes> {
  let extensions =
    // SAFETY: The physical device was enumerated from this live instance.
    unsafe { instance.0.enumerate_device_extension_properties(physical) }.map_err(fault)?;
  let Ok(drm) = extension(&extensions, ash::ext::physical_device_drm::NAME);

  match drm {
    Extension::Available => {}
    Extension::Absent => return Ok(DrmNodes::default()),
  }

  let mut display = vk::PhysicalDeviceDrmPropertiesEXT::default();
  let mut properties = vk::PhysicalDeviceProperties2::default().push_next(&mut display);

  // SAFETY: The extension exposes this properties structure and it is writable for the duration of the query.
  unsafe {
    instance
      .0
      .get_physical_device_properties2(physical, &mut properties)
  };

  let primary = match display.has_primary {
    0 => None,
    _ => Some((display.primary_major, display.primary_minor)),
  };
  let render = match (
    display.has_render,
    u32::try_from(display.render_major),
    u32::try_from(display.render_minor),
  ) {
    (1.., Ok(major), Ok(minor)) => Some(rustix::fs::makedev(major, minor)),
    _ => None,
  };
  Ok(DrmNodes { primary, render })
}

impl Drop for Device {
  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "the device owner destroys the raw Vulkan device after its queues and allocations are no longer in use"
    )
  )]
  fn drop(&mut self) {
    // SAFETY: Device is dropped after all handles allocated from it are destroyed.
    unsafe { self.raw.destroy_device(None) };
  }
}

pub(super) struct Buffer {
  raw: ash::Device,
  pub(super) handle: vk::Buffer,
  pub(super) memory: vk::DeviceMemory,
  pub(super) bytes: u64,
}

impl Buffer {
  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "the buffer owner creates and tracks a raw Vulkan handle belonging to the supplied device"
    )
  )]
  pub(super) fn unbound(
    device: &Device,
    size: u64,
    info: &vk::BufferCreateInfo<'_>,
  ) -> io::Result<Self> {
    // SAFETY: The device is live, and the caller supplies the creation structure for this size.
    let handle = unsafe { device.raw.create_buffer(info, None) }.map_err(fault)?;

    Ok(Self {
      raw: device.raw.clone(),
      handle,
      memory: vk::DeviceMemory::null(),
      bytes: size,
    })
  }

  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "the allocator uses the buffer's Vulkan requirements to select coherent memory and bind the owned allocation at offset zero"
    )
  )]
  pub(super) fn coherent(
    device: &Device,
    bytes: u64,
    usage: vk::BufferUsageFlags,
  ) -> io::Result<Self> {
    let info = vk::BufferCreateInfo::default().size(bytes).usage(usage);
    let mut buffer = Self::unbound(device, bytes, &info)?;
    // SAFETY: The buffer was created on this device and is currently unbound.
    let requirements = unsafe { device.raw.get_buffer_memory_requirements(buffer.handle) };
    let kind = select_memory(
      &device.memory,
      requirements.memory_type_bits,
      vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
      usage,
    )?;
    let allocation = vk::MemoryAllocateInfo::default()
      .allocation_size(requirements.size)
      .memory_type_index(kind);
    // SAFETY: Allocation size and memory type come from this buffer's requirements.
    let memory = unsafe { device.raw.allocate_memory(&allocation, None) }.map_err(fault)?;
    buffer.memory = memory;
    // SAFETY: The allocation was created for this unbound buffer and offset zero satisfies alignment.
    unsafe {
      device
        .raw
        .bind_buffer_memory(buffer.handle, buffer.memory, 0)
    }
    .map_err(fault)?;

    Ok(buffer)
  }

  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "the Vulkan mapping validates the byte range and the caller's separate slice cannot alias that allocation"
    )
  )]
  pub(super) fn write(&mut self, values: &[u32]) -> io::Result<()> {
    let Ok(count) = fixed_index(values.len());
    let bytes = count.within_limits_multiply(4);
    let mapped = self.map(bytes)?;

    // SAFETY: `map` checked this range. These are disjoint host and Vulkan allocations.
    unsafe {
      ptr::copy_nonoverlapping(
        values.as_ptr().cast::<u8>(),
        mapped.address,
        values.len().within_limits_multiply(4),
      )
    };

    Ok(())
  }

  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "the staging allocation is mapped only after GPU completion and the owned mapping validates the byte range to copy"
    )
  )]
  pub(super) fn read(&mut self, values: &mut [u32]) -> io::Result<()> {
    let Ok(count) = fixed_index(values.len());
    let bytes = count.within_limits_multiply(4);
    let mapped = self.map(bytes)?;

    // SAFETY: The GPU has finished and the validated mapping holds this many bytes. Every u32 bit pattern is valid.
    unsafe {
      ptr::copy_nonoverlapping(
        mapped.address,
        values.as_mut_ptr().cast::<u8>(),
        values.len().within_limits_multiply(4),
      )
    };

    Ok(())
  }

  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "the owning buffer validates the copy against a live Vulkan mapping and the borrowed destination has disjoint storage"
    )
  )]
  pub(super) fn read_bytes(&mut self, values: &mut [u8]) -> io::Result<()> {
    let Ok(bytes) = fixed_index(values.len());
    let mapped = self.map(bytes)?;

    // SAFETY: The caller waits for the completing fence. `map` checked this range and the slices are disjoint.
    unsafe { ptr::copy_nonoverlapping(mapped.address, values.as_mut_ptr(), values.len()) };

    Ok(())
  }

  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "the buffer validates the range and holds a unique mutable borrow for the lifetime of the raw Vulkan mapping"
    )
  )]
  fn map(&mut self, length: u64) -> io::Result<Mapping<'_>> {
    (1..=self.bytes)
      .contains(&length)
      .then_some(())
      .ok_or_else(|| io::Error::other("Vulkan map exceeds the buffer"))?;
    // SAFETY: Mapping is scoped by a mutable borrow and only used for coherent staging allocations on the idle queue.
    let address = unsafe {
      self
        .raw
        .map_memory(self.memory, 0, length, vk::MemoryMapFlags::empty())
    }
    .map_err(fault)?;

    Ok(Mapping {
      buffer: self,
      address: address.cast(),
    })
  }
}

impl Drop for Buffer {
  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "the buffer owner destroys the raw handle and frees its allocation after submissions using the buffer have settled"
    )
  )]
  fn drop(&mut self) {
    // SAFETY: This buffer is idle. Both handles belong to `raw` and Vulkan accepts the null memory handle.
    unsafe {
      self.raw.destroy_buffer(self.handle, None);
      self.raw.free_memory(self.memory, None);
    }
  }
}

struct Mapping<'buffer> {
  buffer: &'buffer mut Buffer,
  address: *mut u8,
}

impl Drop for Mapping<'_> {
  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "the mapping owner unmaps only the live allocation it has uniquely borrowed from the buffer"
    )
  )]
  fn drop(&mut self) {
    // SAFETY: The currently mapped allocation is uniquely borrowed and live.
    unsafe { self.buffer.raw.unmap_memory(self.buffer.memory) };
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn readback_prefers_cached_memory_within_the_allowed_coherent_types() -> io::Result<()> {
    let visible = vk::MemoryPropertyFlags::HOST_VISIBLE;
    let coherent = visible | vk::MemoryPropertyFlags::HOST_COHERENT;
    let cached = vk::MemoryPropertyFlags::HOST_CACHED;
    let mut properties = vk::PhysicalDeviceMemoryProperties {
      memory_type_count: 3,
      ..Default::default()
    };

    for (memory, flags) in
      properties
        .memory_types
        .iter_mut()
        .zip([coherent, visible | cached, coherent | cached])
    {
      memory.property_flags = flags;
    }

    let download = vk::BufferUsageFlags::TRANSFER_DST | vk::BufferUsageFlags::STORAGE_BUFFER;
    let upload = vk::BufferUsageFlags::TRANSFER_SRC;
    let preferred = select_memory(&properties, 7, coherent, download)?;
    assert_eq!(preferred, 2);
    let fallback = select_memory(&properties, 3, coherent, download)?;
    assert_eq!(fallback, 0);
    let source = select_memory(&properties, 7, coherent, upload)?;
    assert_eq!(source, 0);
    let external = select_memory(&properties, 7, visible, vk::BufferUsageFlags::empty())?;
    assert_eq!(external, 0);
    let missing = select_memory(&properties, 2, coherent, download).expect_err("not coherent");
    assert_eq!(missing.kind(), io::ErrorKind::Other);
    properties.memory_type_count = 2;
    let excluded = select_memory(&properties, 4, coherent, download).expect_err("out of range");
    assert_eq!(excluded.kind(), io::ErrorKind::Other);

    Ok(())
  }
}
