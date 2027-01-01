//! Own the reusable command buffer and synchronization for one compute queue.

use super::submission::{Completion, FenceAction, Observation, Request, Submission};
use super::{device::Device, fault};
use ash::vk;
use console_core_state_machine::portable::Effect;
use std::io;

const SUBMISSION_BUDGET_NANOSECONDS: u64 = 100_000_000;

pub(super) struct Commands {
  raw: ash::Device,
  pool: vk::CommandPool,
  buffer: vk::CommandBuffer,
  fence: vk::Fence,
  submission: Submission,
}

struct Fence<'device> {
  device: &'device ash::Device,
  handle: vk::Fence,
}

impl FenceAction {
  #[must_use = "this effect does nothing until it is run"]
  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "the command owner observes its live fence before allowing its command buffer and submitted resources to be reused"
    )
  )]
  fn perform<'device>(self) -> impl Effect<Observation, vk::Result, Fence<'device>> {
    move |fence: &mut Fence<'device>| {
      // SAFETY: The fence belongs to this live device. The command owner exclusively accesses the device's queue and fence.
      unsafe {
        match self {
          Self::Probe => fence
            .device
            .get_fence_status(fence.handle)
            .map(Observation::from),
          Self::Wait(completion) => {
            let timeout = match completion {
              Completion::Deferred => 0,
              Completion::Bounded => SUBMISSION_BUDGET_NANOSECONDS,
              Completion::Blocking => u64::MAX,
            };

            fence
              .device
              .wait_for_fences(&[fence.handle], true, timeout)
              .map(|()| Observation::Complete)
          }
          Self::Drain => fence
            .device
            .device_wait_idle()
            .map(|()| Observation::Complete),
        }
      }
    }
  }
}

impl Commands {
  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "the command owner creates the queue-family pool, its buffer, and its fence through Vulkan's raw handle API"
    )
  )]
  pub(super) fn open(device: &Device) -> io::Result<Self> {
    let options = vk::CommandPoolCreateInfo::default()
      .queue_family_index(device.family)
      .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER);
    // SAFETY: The family was enabled when this live device was created.
    let pool = unsafe { device.raw.create_command_pool(&options, None) }.map_err(fault)?;
    let mut commands = Self {
      raw: device.raw.clone(),
      pool,
      buffer: vk::CommandBuffer::null(),
      fence: vk::Fence::null(),
      submission: Submission::default(),
    };
    let allocation = vk::CommandBufferAllocateInfo::default()
      .command_pool(pool)
      .level(vk::CommandBufferLevel::PRIMARY)
      .command_buffer_count(1);
    // SAFETY: The new pool belongs to this device and is used only here.
    let buffers = unsafe { device.raw.allocate_command_buffers(&allocation) }.map_err(fault)?;
    let buffer = buffers
      .first()
      .copied()
      .ok_or_else(|| io::Error::other("Vulkan did not allocate a command buffer"))?;
    // SAFETY: The device is live, and this fence starts unsignaled.
    let fence = unsafe {
      device
        .raw
        .create_fence(&vk::FenceCreateInfo::default(), None)
    }
    .map_err(fault)?;
    commands.buffer = buffer;
    commands.fence = fence;

    Ok(commands)
  }

  pub(super) fn finish(&mut self) -> io::Result<()> {
    self.check_fence(Request::Finish)
  }

  pub(super) fn ready(&mut self) -> io::Result<()> {
    self.check_fence(Request::Check)
  }

  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "the command owner checks that its previous batch completed before recording and queueing a new batch with the same Vulkan handles"
    )
  )]
  pub(super) fn submit(
    &mut self,
    queue: vk::Queue,
    completion: Completion,
    record: impl FnOnce(vk::CommandBuffer),
  ) -> io::Result<()> {
    self.ready()?;
    let begin =
      vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
    let enqueue = |owner: &mut Self| {
      let buffers = [owner.buffer];
      let submission = vk::SubmitInfo::default().command_buffers(&buffers);

      // SAFETY: The previous batch is complete. The handles belong to the same device and this command owner has exclusive use of them.
      unsafe {
        owner.raw.reset_fences(&[owner.fence])?;
        owner.raw.begin_command_buffer(owner.buffer, &begin)?;
        record(owner.buffer);
        owner.raw.end_command_buffer(owner.buffer)?;
        owner.raw.queue_submit(queue, &[submission], owner.fence)
      }
    };

    match enqueue.run(self) {
      Ok(()) => match completion {
        Completion::Deferred => {
          let Ok(_deferred) = self.submission.request(Request::Queued(completion));
          Ok(())
        }
        Completion::Bounded | Completion::Blocking => {
          self.check_fence(Request::Queued(completion))
        }
      },
      Err(failure) => self.observe_failure(failure),
    }
  }

  fn check_fence(&mut self, request: Request) -> io::Result<()> {
    let Ok(action) = self.submission.request(request);

    match action {
      Some(effect) => {
        let mut fence = Fence {
          device: &self.raw,
          handle: self.fence,
        };

        match effect.perform().run(&mut fence) {
          Ok(observed) => {
            let Ok(_followup) = self.submission.request(Request::Observed(observed));
          }
          Err(failure) => return self.observe_failure(failure),
        }
      }
      None => {}
    }

    self.check_submission()
  }

  fn check_submission(&mut self) -> io::Result<()> {
    match self.submission {
      Submission::Idle => Ok(()),
      Submission::InFlight => Err(io::Error::from(io::ErrorKind::WouldBlock)),
      Submission::Lost => Err(fault(vk::Result::ERROR_DEVICE_LOST)),
    }
  }

  fn observe_failure(&mut self, failure: vk::Result) -> io::Result<()> {
    let observation = match failure {
      vk::Result::ERROR_DEVICE_LOST => Observation::DeviceLost,
      _other_failure => Observation::Pending,
    };
    let Ok(_followup) = self.submission.request(Request::Observed(observation));

    Err(fault(failure))
  }

  pub(super) fn drain(&mut self) -> io::Result<()> {
    let outcome = self.check_fence(Request::Drain);

    match self.submission {
      Submission::Idle | Submission::Lost => Ok(()),
      Submission::InFlight => outcome,
    }
  }
}

impl Drop for Commands {
  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "the command owner destroys its own Vulkan fence and pool after draining submitted work"
    )
  )]
  fn drop(&mut self) {
    match self.drain() {
      Ok(()) => {}
      Err(fault) => {
        console_core_logging::debug!("could not retire the Vulkan command pool: {fault}");
        return;
      }
    }

    // SAFETY: The last submission is complete or the device was lost. The pool owns the command buffer.
    unsafe {
      self.raw.destroy_fence(self.fence, None);
      self.raw.destroy_command_pool(self.pool, None);
    }
  }
}
