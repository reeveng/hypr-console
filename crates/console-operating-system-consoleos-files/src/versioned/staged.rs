//! Adapt one compact edit to an asynchronous sector publisher. The owner
//! reserves three sectors at mount. One journal record fits a payload, a
//! possible tail clear and a commit. Each sector must be written, flushed
//! and verified in order before confirmation. This strengthens the journal's
//! ordering by flushing even between payload and tail clear.
//!
//! The dispatcher holds the exclusive grant until the queue drains. Once a
//! write is accepted the dispatcher must finish publication even if the seat
//! detaches. While pending the private candidate is inaccessible. An uncertain
//! sector or failed submission seals the writer until the driver remounts.
//! Snapshots read from the replayed index. Every queued sector carries its
//! own physical barrier and readback.

use super::{BlockDevice, Error, Never, Volume};
use alloc::collections::VecDeque;
use console_core_effect::portable::Effect;
use console_program_contract::services::storage::{
  Block, BlockReading, BlockSynchronization, BlockWriting,
};

pub struct Sector {
  pub block: Block,
  pub data: [u8; 512],
}

pub struct Batch(VecDeque<Sector>);

pub struct Writer {
  volume: Volume<Batch>,
}

impl<D: BlockDevice> Volume<D> {
  #[doc = "Return the physical device to the sole dispatcher and retain its mounted index."]
  pub fn into_staged(self) -> Result<(D, Writer), Error> {
    let _ready = self.current()?;
    let mut sectors = VecDeque::new();
    sectors.try_reserve_exact(3).map_err(|_| Error::Full)?;
    let Ok((device, journal)) = self.journal.stage(Batch(sectors));
    let volume = Volume {
      journal,
      catalog: self.catalog,
    };
    Ok((device, Writer { volume }))
  }
}

impl Writer {
  #[doc = "Run a trusted query or one compact edit. A successful edit is only staged."]
  pub fn access<T, E: From<Error>>(
    &mut self,
    action: impl Effect<T, E, Volume<Batch>>,
  ) -> Result<T, E> {
    let pending = self.pending()?;
    pending.is_none().then_some(()).ok_or(Error::Unavailable)?;

    match action.run(&mut self.volume) {
      Ok(answer) => Ok(answer),
      Err(failure) => {
        match self.volume.journal.device.0.len() {
          0 => {}
          1.. => {
            let Ok(()) = self.seal();
          }
        }

        Err(failure)
      }
    }
  }

  pub fn pending(&self) -> Result<Option<&Sector>, Error> {
    let _ready = self.volume.current()?;
    Ok(self.volume.journal.device.0.front())
  }

  #[doc = "Advance only on matching verified completion from the exclusive disk queue."]
  pub fn confirmed(&mut self, block: Block) -> Result<(), Error> {
    let front = self.pending()?;
    let pending = front.ok_or(Error::Stale)?;
    (pending.block == block).then_some(()).ok_or(Error::Stale)?;
    let _consumed = self.volume.journal.device.0.pop_front();
    Ok(())
  }

  pub fn seal(&mut self) -> Result<(), Never> {
    self.volume.catalog = Err(Error::Uncertain);
    self.volume.journal.device.0.clear();
    Ok(())
  }
}

impl BlockReading for Batch {
  type Error = Error;

  fn read_blocks(&mut self, _: Block, _: &mut [u8]) -> Result<(), Error> {
    Err(Error::Unavailable)
  }
}

impl BlockWriting for Batch {
  type Error = Error;

  fn write_blocks(&mut self, block: Block, bytes: &[u8]) -> Result<(), Error> {
    match self.0.len() {
      0..=2 => {}
      3.. => return Err(Error::Full),
    }

    let data = bytes.try_into().map_err(|_| Error::InvalidGeometry)?;
    self.0.push_back(Sector { block, data });
    Ok(())
  }
}

impl BlockSynchronization for Batch {
  type Error = Error;

  fn flush(&mut self) -> Result<(), Error> {
    Ok(())
  }
}
