//! One outstanding DMA chain owns the recovery buffer. Only a matching
//! completion returns ownership. A device may reject a request with one
//! status byte. An ambiguous timeout, length or identifier retires the
//! buffer permanently, even if the device later advances its index.
use console_core_state_machine::{Never, portable::Effect};
use console_kernel::paravirtual_devices::block::{
  BlockError,
  split_queue::{SectorData, Transfer},
};

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Queue {
  Available(u16),
  Outstanding,
}

#[derive(Clone, Copy)]
pub(super) struct Completion {
  pub(super) id: u32,
  pub(super) written: u32,
  pub(super) status: u8,
}

pub(super) trait Port {
  fn submit(
    &mut self,
    indices: (u16, u16),
    request: Transfer,
    data: SectorData,
  ) -> Result<u16, Never>;

  fn produced(&mut self) -> Result<u16, Never>;

  fn completion(&mut self) -> Result<Completion, Never>;

  fn payload(&mut self) -> Result<SectorData, Never>;
}

impl Queue {
  #[must_use = "provide the device that owns this queue"]
  pub(super) fn transfer<P: Port>(
    &mut self,
    request: Transfer,
    data: SectorData,
    polls: u32,
  ) -> impl Effect<SectorData, BlockError, P> {
    move |port: &mut P| {
      let current = match *self {
        Self::Available(index) => index,
        Self::Outstanding => return Err(BlockError::Completion),
      };
      *self = Self::Outstanding;
      let next = current.wrapping_add(1);
      let Ok(head) = port.submit((current, next), request, data);
      let result = poll(port, (current, next), polls)?;
      self.complete(request, (head, next), result)?;
      let Ok(payload) = port.payload();
      Ok(payload)
    }
  }

  fn complete(
    &mut self,
    request: Transfer,
    (head, next): (u16, u16),
    result: Completion,
  ) -> Result<(), BlockError> {
    let Completion {
      id,
      written,
      status,
    } = result;
    let () = (id == u32::from(head))
      .then_some(())
      .ok_or(BlockError::Completion)?;
    let checked = request.check_completion(written, status);

    match (checked, status, written) {
      (Ok(()), _, _) | (Err(BlockError::Device), 1 | 2, 1) => *self = Self::Available(next),
      (Err(failure), _, _) => return Err(failure),
    }

    checked
  }
}

fn poll(
  port: &mut impl Port,
  (current, next): (u16, u16),
  polls: u32,
) -> Result<Completion, BlockError> {
  for _ in 0..polls {
    let Ok(produced) = port.produced();

    match (produced == current, produced == next) {
      (true, false) => core::hint::spin_loop(),
      (_, true) => {
        let Ok(result) = port.completion();
        return Ok(result);
      }
      (false, false) => return Err(BlockError::Completion),
    }
  }

  Err(BlockError::Timeout)
}
