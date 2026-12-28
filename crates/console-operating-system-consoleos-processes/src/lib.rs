//! A process can only query handles in its own kernel table.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;
use alloc::vec::Vec;
use console_kernel::handles::{HandleError, HandleValue, Kernel, ProcessId, Rights};

pub struct Process<'kernel> {
  kernel: &'kernel mut Kernel,
  id: ProcessId,
}

impl<'kernel> Process<'kernel> {
  pub fn bind(kernel: &'kernel mut Kernel, id: ProcessId) -> Result<Self, HandleError> {
    let _live = kernel.handles(id)?;
    Ok(Self { kernel, id })
  }

  pub fn handles(&mut self) -> Result<Vec<HandleValue>, HandleError> {
    self.kernel.handles(self.id)
  }

  pub fn rights(&mut self, handle: HandleValue) -> Result<Rights, HandleError> {
    self.kernel.handle_rights(self.id, handle)
  }

  pub fn exit(self) -> Result<(), HandleError> {
    self.kernel.exit(self.id)
  }
}
