//! Interpret one recovery queue effect at a time. The sector stays with the
//! driver and is only read back on an explicit payload request.

use console_core_state_machine::{Never, SingleEffectMachine, portable::Effect};
pub(super) use console_kernel::paravirtual_devices::block::recovery::{Completion, Queue};
use console_kernel::paravirtual_devices::block::{
  BlockError,
  recovery::{Request, Work},
  split_queue::{SectorData, Transfer},
};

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

#[must_use = "provide the device that owns this queue"]
pub(super) fn transfer<P: Port>(
  queue: &mut Queue,
  request: Transfer,
  data: SectorData,
  polls: u32,
) -> impl Effect<SectorData, BlockError, P> {
  move |port: &mut P| {
    let index = submit(queue, port, request, data)?;
    let result = poll(queue, port, index, polls)?;

    match result {
      Work::Payload => {
        let Ok(payload) = port.payload();
        Ok(payload)
      }
      Work::Submit { .. } | Work::Poll(_) | Work::Inspect(_) | Work::Failed(_) => {
        Err(BlockError::Completion)
      }
    }
  }
}

fn step(queue: &mut Queue, request: Request) -> Result<Work, BlockError> {
  let Ok(effect) = Queue::apply_to(queue, request);

  match effect {
    Some(Work::Failed(error)) => Err(error),
    Some(work) => Ok(work),
    None => Err(BlockError::Completion),
  }
}

pub(super) fn submit(
  queue: &mut Queue,
  port: &mut impl Port,
  request: Transfer,
  data: SectorData,
) -> Result<u16, BlockError> {
  let Ok(first) = Queue::apply_to(queue, Request::Start(request));
  let (indices, operation) = match first {
    Some(Work::Submit {
      indices,
      request: operation,
    }) => (indices, operation),
    Some(Work::Poll(_) | Work::Inspect(_) | Work::Payload | Work::Failed(_)) | None => {
      return Err(BlockError::Completion);
    }
  };
  let Ok(head) = port.submit(indices, operation, data);
  let submitted = Request::Submitted {
    index: indices.1,
    head,
  };
  let waiting = step(queue, submitted)?;

  match waiting {
    Work::Poll(index) => Ok(index),
    Work::Submit { .. } | Work::Inspect(_) | Work::Payload | Work::Failed(_) => {
      Err(BlockError::Completion)
    }
  }
}

fn poll(
  queue: &mut Queue,
  port: &mut impl Port,
  mut index: u16,
  polls: u32,
) -> Result<Work, BlockError> {
  for _ in 0..polls {
    let work = probe(queue, port, index)?;

    match work {
      Work::Poll(pending) => {
        index = pending;
        core::hint::spin_loop();
      }
      Work::Submit { .. } | Work::Inspect(_) | Work::Payload | Work::Failed(_) => {
        return Ok(work);
      }
    }
  }

  step(queue, Request::Timeout(index))
}

fn probe(queue: &mut Queue, port: &mut impl Port, index: u16) -> Result<Work, BlockError> {
  let Ok(produced) = port.produced();
  let work = step(queue, Request::Polled { index, produced })?;

  match work {
    Work::Inspect(ready) => {
      let Ok(result) = port.completion();
      step(
        queue,
        Request::Completed {
          index: ready,
          result,
        },
      )
    }
    Work::Submit { .. } | Work::Poll(_) | Work::Payload | Work::Failed(_) => Ok(work),
  }
}

#[cfg(any(feature = "installed-generation", feature = "native-session"))]
pub(super) fn once(
  queue: &mut Queue,
  port: &mut impl Port,
  index: u16,
  remaining: u32,
) -> Result<Option<SectorData>, BlockError> {
  let work = match remaining {
    0 => step(queue, Request::Timeout(index))?,
    _ => probe(queue, port, index)?,
  };

  match work {
    Work::Poll(_) => Ok(None),
    Work::Payload => {
      let Ok(bytes) = port.payload();
      Ok(Some(bytes))
    }
    Work::Inspect(_) | Work::Submit { .. } | Work::Failed(_) => Err(BlockError::Completion),
  }
}
