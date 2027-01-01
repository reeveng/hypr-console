//! Read explicitly linear Linux graphics buffers through Vulkan transfer commands.

use super::{
  device::{Buffer, Device},
  fault,
};
use ash::vk;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_never::Never;
use console_core_number_conversion::{fixed_index, index};
use console_core_pixel_buffers::BYTES_PER_PIXEL;
pub use console_core_pixel_buffers::LinearLayout;
use console_core_state_machine::portable::Effect;
use console_core_time::Duration;
use console_operating_system_linux_descriptor_polling::{Conditions, WatchSource};
use console_operating_system_linux_descriptor_polling::{Polling, Readiness, Wake, wait};
use rustix::fs::{SeekFrom, seek};
use rustix::ioctl::{Opcode, Updater, ioctl, opcode};
use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd, IntoRawFd, OwnedFd};
use std::{cmp::Ordering, io};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Access {
  Read,
  Write,
}

impl Access {
  fn flags(self) -> Result<u32, Never> {
    Ok(match self {
      Self::Read => 1,
      Self::Write => 2,
    })
  }
}

#[repr(C)]
struct ExportFence {
  flags: u32,
  descriptor: i32,
}

const EXPORT_FENCE: Opcode = opcode::read_write::<ExportFence>(b'b', 2);

impl TryFrom<LinearLayout> for CopyPlan {
  type Error = io::Error;

  fn try_from(layout: LinearLayout) -> io::Result<Self> {
    let rows = layout.rows().map_err(|_| {
      io::Error::other("invalid linear graphics buffer stride, dimensions, or offset")
    })?;
    let Ok(span) = rows.span();

    Ok(Self {
      row_bytes: u64::from(layout.size.width).within_limits_multiply(u64::from(BYTES_PER_PIXEL)),
      stride: u64::from(layout.stride),
      rows: u64::from(layout.size.height),
      offset: span.start,
      required: span.end,
    })
  }
}

#[derive(Clone, Copy)]
pub(super) struct CopyPlan {
  row_bytes: u64,
  stride: u64,
  rows: u64,
  offset: u64,
  pub(super) required: u64,
}

impl CopyPlan {
  pub(super) fn packed_bytes(self) -> Result<u64, Never> {
    Ok(self.row_bytes.within_limits_multiply(self.rows))
  }

  #[doc = "Record packed copies once and padded copies in fixed-size batches."]
  pub(super) fn copy_regions<Context>(
    self,
    context: &mut Context,
    mut record: impl FnMut(&mut Context, &[vk::BufferCopy]),
  ) -> Result<(), Never> {
    match self.row_bytes.cmp(&self.stride) {
      Ordering::Equal => {
        let Ok(bytes) = self.packed_bytes();
        record(
          context,
          &[vk::BufferCopy::default()
            .src_offset(self.offset)
            .size(bytes)],
        );
      }
      Ordering::Less | Ordering::Greater => {
        let Ok(()) = self.copy_padded_regions(context, record);
      }
    }

    Ok(())
  }

  fn copy_padded_regions<Context>(
    self,
    context: &mut Context,
    mut record: impl FnMut(&mut Context, &[vk::BufferCopy]),
  ) -> Result<(), Never> {
    let mut batch = [vk::BufferCopy::default(); 32];
    let Ok(batch_rows) = fixed_index(batch.len());

    for batch_index in 0..self.rows.div_ceil(batch_rows) {
      let first = batch_index.within_limits_multiply(batch_rows);
      let rows = self.rows.within_limits_subtract(first).min(batch_rows);
      let Ok(length) = index(rows);

      match batch.get_mut(..length) {
        Some(regions) => {
          for (slot, row) in regions.iter_mut().zip(first..self.rows) {
            let from = self
              .offset
              .within_limits_add(self.stride.within_limits_multiply(row));
            let to = self.row_bytes.within_limits_multiply(row);
            *slot = vk::BufferCopy::default()
              .src_offset(from)
              .dst_offset(to)
              .size(self.row_bytes);
          }

          record(context, regions);
        }
        None => {}
      }
    }

    Ok(())
  }
}

pub(super) trait FenceSource {
  fn export_fence(&mut self, descriptor: BorrowedFd<'_>, access: Access) -> io::Result<OwnedFd>;
}

pub(super) struct LocalFenceSource;

impl FenceSource for LocalFenceSource {
  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "the DMA-BUF adapter owns the C ioctl layout and adopts the fresh synchronization descriptor returned by the kernel"
    )
  )]
  fn export_fence(&mut self, descriptor: BorrowedFd<'_>, access: Access) -> io::Result<OwnedFd> {
    let Ok(flags) = access.flags();
    let mut request = ExportFence {
      flags,
      descriptor: -1,
    };
    // SAFETY: The ioctl reads and writes this Linux DMA-BUF layout, which remains live during the call.
    unsafe {
      let op = Updater::<EXPORT_FENCE, _>::new(&mut request);
      ioctl(descriptor, op)
    }?;
    (request.descriptor >= 0)
      .then_some(())
      .ok_or_else(|| io::Error::other("DMA buffer did not return a producer fence"))?;

    #[cfg_attr(
      dylint_lib = "explicit090_no_raw_descriptor",
      expect(
        explicit090_no_raw_descriptor,
        reason = "DMA_BUF_IOCTL_EXPORT_SYNC_FILE returns a fresh descriptor owned by the caller"
      )
    )]
    // SAFETY: The successful kernel request returned a fresh, owned synchronization descriptor.
    let fence = unsafe { OwnedFd::from_raw_fd(request.descriptor) };

    Ok(fence)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub(super) fn export_fence<Source: FenceSource>(
  descriptor: BorrowedFd<'_>,
  access: Access,
) -> impl Effect<OwnedFd, io::Error, Source> + '_ {
  move |source: &mut Source| source.export_fence(descriptor, access)
}

#[must_use = "this effect does nothing until it is run"]
pub(super) fn wait_for_fence<Poll: Polling>(fence: OwnedFd) -> impl Effect<(), io::Error, Poll> {
  wait_with_budget(fence, Duration::from_millis(100))
}

pub(super) fn wait_with_budget<Poll: Polling>(
  fence: OwnedFd,
  budget: Duration,
) -> impl Effect<(), io::Error, Poll> {
  move |polling: &mut Poll| {
    let mut watched = [WatchSource::from((&fence, Conditions::READABLE))];
    let result = wait(&mut watched, Some(budget)).run(polling)?;
    let [descriptor] = &watched;

    match result {
      Wake::TimedOut if budget.is_zero() => Err(io::Error::from(io::ErrorKind::WouldBlock)),
      Wake::TimedOut => Err(io::Error::new(
        io::ErrorKind::TimedOut,
        "graphics buffer producer did not finish",
      )),
      Wake::Interrupted => Err(io::Error::from(io::ErrorKind::Interrupted)),
      Wake::Ready => match Readiness::from(descriptor.observed) {
        Readiness::Readable => Ok(()),
        Readiness::Idle | Readiness::Failed => {
          Err(io::Error::other("graphics buffer producer fence failed"))
        }
      },
    }
  }
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "the DMA-BUF importer checks the exported handle and allocation requirements and binds imported memory using the owning Vulkan device"
  )
)]
pub(super) fn import(
  device: &Device,
  descriptor: BorrowedFd<'_>,
  plan: CopyPlan,
  usage: vk::BufferUsageFlags,
) -> io::Result<Buffer> {
  let external = device
    .external_memory
    .as_ref()
    .ok_or_else(|| io::Error::other("Vulkan DMA buffer transfer is unsupported"))?;
  let required = plan.required;
  let held = rustix::io::fcntl_dupfd_cloexec(descriptor, 0)?;
  let size = import_size(required, &held)?;
  let handle_type = vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT;
  let mut external_buffer =
    vk::ExternalMemoryBufferCreateInfo::default().handle_types(handle_type);
  let info = vk::BufferCreateInfo::default()
    .size(size)
    .usage(usage)
    .push_next(&mut external_buffer);
  let mut buffer = Buffer::unbound(device, size, &info)?;
  let mut properties = vk::MemoryFdPropertiesKHR::default();
  #[cfg_attr(
    dylint_lib = "explicit090_no_raw_descriptor",
    expect(
      explicit090_no_raw_descriptor,
      reason = "Vulkan only borrows a descriptor number during this synchronous query, and the OwnedFd stays live"
    )
  )]
  // SAFETY: Every caller first exported a sync file from this DMA buffer. The descriptor remains open during the query.
  unsafe { external.get_memory_fd_properties(handle_type, held.as_raw_fd(), &mut properties) }
    .map_err(fault)?;
  // SAFETY: This buffer is live and was created on `device` for DMA buffer memory.
  let requirements = unsafe { device.raw.get_buffer_memory_requirements(buffer.handle) };
  (requirements.size <= size).then_some(()).ok_or_else(|| {
    io::Error::other("Vulkan requires more storage than the DMA buffer contains")
  })?;
  let index = device.memory_type(
    properties.memory_type_bits & requirements.memory_type_bits,
    vk::MemoryPropertyFlags::empty(),
  )?;
  #[cfg_attr(
    dylint_lib = "explicit090_no_raw_descriptor",
    expect(
      explicit090_no_raw_descriptor,
      reason = "Vulkan takes ownership on success and the error arm closes the transferred descriptor on failure"
    )
  )]
  let raw = held.into_raw_fd();
  let mut imported = vk::ImportMemoryFdInfoKHR::default()
    .handle_type(handle_type)
    .fd(raw);
  let mut dedicated = vk::MemoryDedicatedAllocateInfo::default().buffer(buffer.handle);
  let allocation = vk::MemoryAllocateInfo::default()
    .allocation_size(size)
    .memory_type_index(index)
    .push_next(&mut imported)
    .push_next(&mut dedicated);
  // SAFETY: The compatible allocation is defined by the DMA buffer and Vulkan transfers ownership of `raw` on success.
  buffer.memory = match unsafe { device.raw.allocate_memory(&allocation, None) } {
    Ok(memory) => memory,
    Err(error) => {
      #[cfg_attr(
        dylint_lib = "explicit090_no_raw_descriptor",
        expect(
          explicit090_no_raw_descriptor,
          reason = "the failed Vulkan import leaves ownership with the caller, which closes the descriptor here"
        )
      )]
      // SAFETY: Vulkan leaves ownership with the caller if the allocation fails.
      let returned = unsafe { OwnedFd::from_raw_fd(raw) };
      drop(returned);
      return Err(fault(error));
    }
  };
  // SAFETY: The memory and unbound buffer belong to the same device, and the binding satisfies the requirements above.
  unsafe {
    device
      .raw
      .bind_buffer_memory(buffer.handle, buffer.memory, 0)
  }
  .map_err(fault)?;

  Ok(buffer)
}

fn import_size(required: u64, held: &OwnedFd) -> io::Result<u64> {
  let size = seek(held, SeekFrom::End(0))?;
  let _restored = seek(held, SeekFrom::Start(0))?;
  (size >= required)
    .then_some(())
    .ok_or_else(|| io::Error::other("linear graphics buffer extends beyond its descriptor"))?;
  Ok(size)
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_geometry::Size;
  use console_operating_system_linux_descriptor_polling::LocalPolling;
  use rustix::event::{EventfdFlags, eventfd};

  #[test]
  fn padded_rows_are_recorded_in_bounded_batches() -> io::Result<()> {
    let layout = LinearLayout {
      size: Size {
        width: 2,
        height: 33,
      },
      stride: 12,
      offset: 4,
    };
    let plan = CopyPlan::try_from(layout)?;
    assert_eq!(plan.required, 396);
    let mut batches = Vec::new();
    let Ok(()) = plan.copy_regions(&mut batches, |out, regions| out.push(regions.to_vec()));
    let (first, last) = match batches.as_slice() {
      [first, last] => (first, last),
      _ => return Err(io::Error::other("expected two batches")),
    };
    assert_eq!(first.len(), 32);
    let row = match last.as_slice() {
      [row] => row,
      _ => return Err(io::Error::other("expected one remaining row")),
    };
    assert_eq!((row.src_offset, row.dst_offset, row.size), (388, 256, 8));

    Ok(())
  }

  #[test]
  fn a_signaled_producer_fence_is_readable() -> io::Result<()> {
    let fence = eventfd(1, EventfdFlags::CLOEXEC)?;

    wait_for_fence(fence).run(&mut LocalPolling)
  }

  #[test]
  fn output_writes_wait_for_readers_and_input_reads_only_wait_for_writers() {
    assert_eq!(Access::Read.flags(), Ok(1));
    assert_eq!(Access::Write.flags(), Ok(2));
  }

  #[test]
  fn probes_and_worker_timeouts_have_distinct_outcomes() -> io::Result<()> {
    for (budget, expected) in [
      (Duration::ZERO, io::ErrorKind::WouldBlock),
      (Duration::from_millis(1), io::ErrorKind::TimedOut),
    ] {
      let fence = eventfd(0, EventfdFlags::CLOEXEC)?;
      let result = wait_with_budget(fence, budget).run(&mut LocalPolling);
      assert_eq!(result.map_err(|error| error.kind()), Err(expected));
    }
    Ok(())
  }

  #[test]
  fn an_interrupted_producer_wait_reports_interruption() -> io::Result<()> {
    struct Interrupted;

    impl Polling for Interrupted {
      fn wait(
        &mut self,
        _: &mut [WatchSource<'_>],
        timeout: Option<Duration>,
      ) -> io::Result<Wake> {
        assert_eq!(timeout, Some(Duration::from_millis(100)));
        Ok(Wake::Interrupted)
      }
    }

    let fence = eventfd(0, EventfdFlags::CLOEXEC)?;
    let fault = wait_for_fence(fence)
      .run(&mut Interrupted)
      .expect_err("interrupted wait");
    assert_eq!(fault.kind(), io::ErrorKind::Interrupted);

    Ok(())
  }
}
