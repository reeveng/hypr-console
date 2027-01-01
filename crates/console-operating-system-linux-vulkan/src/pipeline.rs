//! The compositor's compute pipeline and its scene, output and two optional client buffers.

use super::{
  device::{Buffer, Device},
  fault,
};
use ash::{util::read_spv, vk};
use console_core_never::Never;
use std::io::{self, Cursor};

const PUSH_BYTES: u32 = 32;

pub(super) struct Pipeline {
  raw: ash::Device,
  bindings: vk::DescriptorSetLayout,
  pool: vk::DescriptorPool,
  set: vk::DescriptorSet,
  layout: vk::PipelineLayout,
  pipeline: vk::Pipeline,
}

impl Pipeline {
  pub(super) fn open(device: &Device) -> io::Result<Self> {
    let bindings = [0, 1, 2, 3].map(|binding| {
      vk::DescriptorSetLayoutBinding::default()
        .binding(binding)
        .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
        .descriptor_count(1)
        .stage_flags(vk::ShaderStageFlags::COMPUTE)
    });
    let sizes = [vk::DescriptorPoolSize::default()
      .ty(vk::DescriptorType::STORAGE_BUFFER)
      .descriptor_count(4)];
    let words = read_spv(&mut Cursor::new(include_bytes!("composite.spv")))?;

    let binding_info = vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings);
    let pool_info = vk::DescriptorPoolCreateInfo::default()
      .max_sets(1)
      .pool_sizes(&sizes);
    let module_info = vk::ShaderModuleCreateInfo::default().code(&words);

    Self::create(device, binding_info, pool_info, module_info)
  }

  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "the pipeline owner constructs and tracks raw Vulkan handles whose creation arrays are live for each driver call"
    )
  )]
  fn create(
    device: &Device,
    binding_info: vk::DescriptorSetLayoutCreateInfo<'_>,
    pool_info: vk::DescriptorPoolCreateInfo<'_>,
    module_info: vk::ShaderModuleCreateInfo<'_>,
  ) -> io::Result<Self> {
    let mut resources = Self {
      raw: device.raw.clone(),
      bindings: vk::DescriptorSetLayout::null(),
      pool: vk::DescriptorPool::null(),
      set: vk::DescriptorSet::null(),
      layout: vk::PipelineLayout::null(),
      pipeline: vk::Pipeline::null(),
    };
    let push = [vk::PushConstantRange::default()
      .stage_flags(vk::ShaderStageFlags::COMPUTE)
      .size(PUSH_BYTES)];

    // SAFETY: Each handle is created on `device` and all arrays live through their creating call.
    unsafe {
      let binding_layout = device
        .raw
        .create_descriptor_set_layout(&binding_info, None)
        .map_err(fault)?;
      resources.bindings = binding_layout;
      let pool = device
        .raw
        .create_descriptor_pool(&pool_info, None)
        .map_err(fault)?;
      resources.pool = pool;
      let layouts = [binding_layout];
      let allocation = vk::DescriptorSetAllocateInfo::default()
        .descriptor_pool(pool)
        .set_layouts(&layouts);
      let sets = device
        .raw
        .allocate_descriptor_sets(&allocation)
        .map_err(fault)?;
      let set = sets
        .first()
        .copied()
        .ok_or_else(|| io::Error::other("Vulkan did not allocate descriptor bindings"))?;
      resources.set = set;
      let layout_info = vk::PipelineLayoutCreateInfo::default()
        .set_layouts(&layouts)
        .push_constant_ranges(&push);
      let layout = device
        .raw
        .create_pipeline_layout(&layout_info, None)
        .map_err(fault)?;
      resources.layout = layout;
      let module = device
        .raw
        .create_shader_module(&module_info, None)
        .map_err(fault)?;
      let stage = vk::PipelineShaderStageCreateInfo::default()
        .stage(vk::ShaderStageFlags::COMPUTE)
        .module(module)
        .name(c"main");
      let info = vk::ComputePipelineCreateInfo::default()
        .stage(stage)
        .layout(resources.layout);
      let compiled =
        device
          .raw
          .create_compute_pipelines(vk::PipelineCache::null(), &[info], None);
      device.raw.destroy_shader_module(module, None);

      match compiled {
        Ok(pipelines) => {
          let pipeline = pipelines
            .first()
            .copied()
            .ok_or_else(|| io::Error::other("Vulkan did not compile the compositor pipeline"))?;
          resources.pipeline = pipeline;
        }
        Err((partial, error)) => {
          for pipeline in partial {
            device.raw.destroy_pipeline(pipeline, None);
          }

          return Err(fault(error));
        }
      }
    }

    Ok(resources)
  }

  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "the Vulkan command owner supplies the idle recording buffer and the validated dispatch binds the live buffers owned by the renderer"
    )
  )]
  pub(super) fn record(
    &self,
    command: vk::CommandBuffer,
    input: &Buffer,
    output: &Buffer,
    target: [u32; 5],
    display: Option<&super::display::Buffers>,
  ) -> Result<(), Never> {
    let [width, height, left, top, layers] = target;
    let packed = [[width, height, left, top, layers, 0, 1, width]];
    let (dispatches, sources, transfers) = match display {
      Some(buffers) => {
        let Ok(transfers) = buffers.transfers();
        (
          buffers.dispatches.as_slice(),
          buffers.sources.as_slice(),
          transfers,
        )
      }
      None => (packed.as_slice(), &[][..], (Vec::new(), Vec::new())),
    };
    let (acquire, release) = transfers;
    let clients = match sources {
      [first, second, ..] => [&first.buffer, &second.buffer],
      [first] => [&first.buffer, input],
      [] => [input, input],
    };
    let [one, two] = clients;
    let bindings = [input, output, one, two].map(|buffer| {
      [vk::DescriptorBufferInfo::default()
        .buffer(buffer.handle)
        .range(buffer.bytes)]
    });
    let [scene, image, first, second] = &bindings;
    let writes = [(0, scene), (1, image), (2, first), (3, second)].map(|(binding, info)| {
      vk::WriteDescriptorSet::default()
        .dst_set(self.set)
        .dst_binding(binding)
        .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
        .buffer_info(info)
    });
    let expose = [vk::MemoryBarrier::default()
      .src_access_mask(vk::AccessFlags::SHADER_WRITE)
      .dst_access_mask(vk::AccessFlags::HOST_READ)];

    // SAFETY: The pipeline and buffers belong to this idle queue. Target validation bounds shader accesses to these buffers.
    unsafe {
      self.raw.update_descriptor_sets(&writes, &[]);
      if !acquire.is_empty() {
        self.raw.cmd_pipeline_barrier(
          command,
          vk::PipelineStageFlags::TOP_OF_PIPE,
          vk::PipelineStageFlags::COMPUTE_SHADER,
          vk::DependencyFlags::empty(),
          &[],
          &acquire,
          &[],
        );
      }
      self
        .raw
        .cmd_bind_pipeline(command, vk::PipelineBindPoint::COMPUTE, self.pipeline);
      self.raw.cmd_bind_descriptor_sets(
        command,
        vk::PipelineBindPoint::COMPUTE,
        self.layout,
        0,
        &[self.set],
        &[],
      );
      for &dispatch in dispatches {
        let [columns, rows, ..] = dispatch;
        let push = dispatch.map(u32::to_ne_bytes);
        self.raw.cmd_push_constants(
          command,
          self.layout,
          vk::ShaderStageFlags::COMPUTE,
          0,
          push.as_flattened(),
        );
        self
          .raw
          .cmd_dispatch(command, columns.div_ceil(8), rows.div_ceil(8), 1);
      }
      if !release.is_empty() {
        self.raw.cmd_pipeline_barrier(
          command,
          vk::PipelineStageFlags::COMPUTE_SHADER,
          vk::PipelineStageFlags::BOTTOM_OF_PIPE,
          vk::DependencyFlags::empty(),
          &[],
          &release,
          &[],
        );
        return Ok(());
      }
      self.raw.cmd_pipeline_barrier(
        command,
        vk::PipelineStageFlags::COMPUTE_SHADER,
        vk::PipelineStageFlags::HOST,
        vk::DependencyFlags::empty(),
        &expose,
        &[],
        &[],
      );
    }

    Ok(())
  }
}

impl Drop for Pipeline {
  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "the pipeline owner destroys its own Vulkan resources after the command owner drains their queued use"
    )
  )]
  fn drop(&mut self) {
    // SAFETY: These objects belong to `raw` and any queued use was finished before teardown.
    unsafe {
      self.raw.destroy_pipeline(self.pipeline, None);
      self.raw.destroy_pipeline_layout(self.layout, None);
      self.raw.destroy_descriptor_pool(self.pool, None);
      self.raw.destroy_descriptor_set_layout(self.bindings, None);
    }
  }
}
