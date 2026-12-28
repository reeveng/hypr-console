//! A kernel job groups processes under one memory budget so they can be stopped together.

#![no_std]
#![forbid(unsafe_code)]

use console_kernel::handles::{
  ByteCount, CreatedProcess, HandleError, HandleValue, Kernel, ProcessId,
};

pub struct ProcessGroup {
  owner: ProcessId,
  job: HandleValue,
}

impl ProcessGroup {
  pub fn reserve(
    kernel: &mut Kernel,
    owner: ProcessId,
    parent: HandleValue,
    bytes: ByteCount,
  ) -> Result<Self, HandleError> {
    let job = kernel.create_job(owner, parent, bytes)?;
    Ok(Self { owner, job })
  }

  pub fn launch(&self, kernel: &mut Kernel) -> Result<CreatedProcess, HandleError> {
    kernel.create_process(self.owner, self.job)
  }

  pub fn stop(self, kernel: &mut Kernel) -> Result<(), HandleError> {
    kernel.kill(self.owner, self.job)?;
    kernel.close(self.owner, self.job)
  }
}
