use console_core_number_conversion::checked_index;
use console_operating_system_consoleos_files::versioned::{Error, Volume};
use console_program_contract::services::storage::{
  Block, BlockReading, BlockSynchronization, BlockWriting,
};

pub const BLOCKS: u64 = 128;

#[derive(Clone)]
pub struct Disk {
  pub pending: Vec<[u8; 512]>,
  pub durable: Vec<[u8; 512]>,
  pub lose_reply: Option<u32>,
}

impl Default for Disk {
  fn default() -> Self {
    Self {
      pending: vec![[0; 512]; 128],
      durable: vec![[0; 512]; 128],
      lose_reply: None,
    }
  }
}

pub fn volume(namespace: u128) -> Result<Volume<Disk>, Error> {
  Volume::format(Disk::default(), namespace, BLOCKS)
}

impl BlockReading for Disk {
  type Error = Error;

  fn read_blocks(&mut self, Block(number): Block, into: &mut [u8]) -> Result<(), Error> {
    let index = checked_index(number).map_err(|_| Error::OutOfRange)?;
    let source = self.pending.get(index).ok_or(Error::OutOfRange)?;
    let block: &mut [u8; 512] = into.try_into().map_err(|_| Error::OutOfRange)?;
    *block = *source;
    Ok(())
  }
}

impl BlockWriting for Disk {
  type Error = Error;

  fn write_blocks(&mut self, Block(number): Block, bytes: &[u8]) -> Result<(), Error> {
    let index = checked_index(number).map_err(|_| Error::OutOfRange)?;
    let target = self.pending.get_mut(index).ok_or(Error::OutOfRange)?;
    let block = bytes.try_into().map_err(|_| Error::OutOfRange)?;
    *target = block;
    Ok(())
  }
}

impl BlockSynchronization for Disk {
  type Error = Error;

  fn flush(&mut self) -> Result<(), Error> {
    self.durable.clone_from(&self.pending);

    match self.lose_reply {
      Some(0) => {
        self.lose_reply = None;
        Err(Error::Uncertain)
      }
      Some(left) => {
        self.lose_reply = left.checked_sub(1);
        Ok(())
      }
      None => Ok(()),
    }
  }
}
