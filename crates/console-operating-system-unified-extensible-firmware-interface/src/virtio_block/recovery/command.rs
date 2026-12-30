//! The privileged side of the block gate translates only volume-relative
//! sectors. The private token keeps one device borrowed until a matching
//! completion or teardown. No DMA address or mutable descriptor is shared.

use super::{Disk, Error, LocalPort, Slot, SlotLayout, Transfer, queue};
use console_kernel::paravirtual_devices::block::BlockError;
use console_operating_system_consoleos::interprocess_communication::block::{
  Operation, Request, Sector,
};
use console_program_contract::services::storage::Block;
use core::task::Poll;

pub(crate) struct Pending<'a> {
  queue: &'a mut queue::Queue,
  port: LocalPort<'a>,
  index: u16,
}

impl Disk {
  pub(crate) fn post(
    &mut self,
    operation: Operation,
    request: &Request,
  ) -> Result<Pending<'_>, Error> {
    let Ok(payload) = request.payload();
    let Ok(pair) = self.primary();
    let (transfer, bytes) = match (operation, payload) {
      (Operation::Read(at), None) => {
        let sector = pair.sector(Block(at))?;
        (Transfer::Read(sector), [0; 512])
      }
      (Operation::Write(at), Some(data)) => {
        let sector = pair.sector(Block(at))?;
        (Transfer::Write(sector), *data)
      }
      (Operation::Flush, None) => (Transfer::Flush, [0; 512]),
      _ => return Err(Error::Read(BlockError::Completion)),
    };
    let Ok(layout) = SlotLayout::for_slot(Slot::First);
    let mut port = LocalPort {
      device: &mut self.device,
      layout,
      ring_slot: 0,
    };
    let index =
      queue::submit(&mut self.queue, &mut port, transfer, bytes).map_err(Error::Read)?;
    Ok(Pending {
      queue: &mut self.queue,
      port,
      index,
    })
  }
}

impl Pending<'_> {
  #[doc = "Each driver poll grants at most 1024 observations of this descriptor."]
  pub(crate) fn poll(&mut self) -> Result<Poll<Sector>, Error> {
    for _ in 0..1024 {
      let ready = queue::once(self.queue, &mut self.port, self.index, 1).map_err(Error::Read)?;

      match ready {
        Some(bytes) => return Ok(Poll::Ready(bytes)),
        None => core::hint::spin_loop(),
      }
    }

    Ok(Poll::Pending)
  }
}
