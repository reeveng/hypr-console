//! A fresh filesystem and block task own each attempt. Only the storage
//! frontend with a reviewed write may start a publication. Verification
//! receives no write grant. Each crossing copies one fixed private sector.
//! Stop both tasks before reusing their private pages, even on a failed turn.

use super::{
  AddressSpace, Error, ExperimentError, Kernel, Task, Turn, driver,
  frame::{Call, Entry},
  session::Host,
};
use crate::virtio_block::recovery::Disk;
use console_core_never::Never;

use console_operating_system_consoleos::interprocess_communication::{
  block::{Volume, driver::wire::MAX_BLOCK_REQUESTS},
  document_store::{Commit, Document, OperationIdentifier},
};
use console_program_contract::services::storage::{
  Block, BlockReading, BlockSynchronization, BlockWriting,
};
use core::fmt::Write;

#[path = "../../../native-storage/filesystem_wire.rs"]
mod wire;

const IMAGE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/native-filesystem.bin"));
const _: () = assert!(wire::BUFFER == super::super::paging::STACK_TOP - 4096);

pub(super) enum ResultOfCall {
  Verified(Option<Document>),
  Committed(Commit),
}

pub(super) fn damaged() -> Error {
  Error::Experiment(ExperimentError::Publication)
}

impl Host<'_, '_> {
  pub(super) fn execute(
    &mut self,
    disk: &mut Disk,
    volume: Volume,
    request: Option<Document>,
    retained: Option<Document>,
  ) -> Result<ResultOfCall, Error> {
    self.with_pair(IMAGE, driver::IMAGE, |kernel, turn, pair| {
      let mut device = driver::Process::start(pair.service, pair.driver, volume)?;
      let mut endpoint = Slot {
        task: pair.service,
        space: &mut pair.spaces[0],
        device: &mut device,
        disk,
      };
      let response = endpoint.call(kernel, turn, request, retained);
      let Ok(()) = device.retire();
      response
    })
  }
}

struct Slot<'a, 'task> {
  task: &'a mut Task,
  space: &'a mut AddressSpace,
  device: &'a mut driver::Process<'task>,
  disk: &'a mut Disk,
}

fn words(document: Option<Document>) -> Result<(u64, u64), Never> {
  match document {
    Some(value) => {
      let Ok(number) = value.operation.wire_number();
      Ok((number, u64::from_le_bytes(value.bytes)))
    }
    None => Ok((0, 0)),
  }
}

impl Slot<'_, '_> {
  fn call(
    &mut self,
    kernel: &mut Kernel,
    turn: &mut Turn<'_>,
    request: Option<Document>,
    retained: Option<Document>,
  ) -> Result<ResultOfCall, Error> {
    let Ok(handle) = self.task.endpoint.wire_number();
    let Ok((id, bytes)) = words(request);
    let Ok((previous, value)) = words(retained);
    let Ok(()) = self.task.context.supply(Entry {
      call: Call {
        handle,
        argument: id,
        value: bytes,
        extra: previous,
        action: 0,
      },
      extension: value,
    });
    let _trace = writeln!(
      crate::serial::Serial,
      "console-kernel: filesystem {:?} root {:#x} endpoint {handle} operation {id} entry {:#x}\r",
      self.task.process.id,
      self.task.root,
      self.task.context.instruction
    );

    for index in 0..=MAX_BLOCK_REQUESTS {
      let call = self.task.next_call(turn)?;
      let action = call.action;
      let at = call.argument;

      match (action, at, request) {
        (wire::VERIFIED, 0, None) => return Self::verified(call),
        (wire::PUBLISHED, 0, Some(_)) => return Ok(ResultOfCall::Committed(Commit::Published)),
        (wire::RECOVERED, 0, Some(_)) => return Ok(ResultOfCall::Committed(Commit::Recovered)),
        (wire::CONFLICT, 0, Some(_)) => return Ok(ResultOfCall::Committed(Commit::Conflict)),
        (wire::DAMAGED, _, _) => {
          return Err(Error::Experiment(ExperimentError::Storage(
            crate::virtio_block::Error::Media(crate::virtio_block::MediaError::Record),
          )));
        }
        (wire::READ, 0..=1, _) | (wire::FLUSH, 0, _) | (wire::WRITE, 0..=1, Some(_)) => {}
        _ => return Err(Error::Transport),
      }

      (index < MAX_BLOCK_REQUESTS)
        .then_some(())
        .ok_or(Error::DispatchLimit)?;
      self.io(kernel, turn, action, Block(at))?;
      let Ok(()) = self.task.context.respond(0);
    }

    Err(Error::DispatchLimit)
  }

  fn io(
    &mut self,
    kernel: &mut Kernel,
    turn: &mut Turn<'_>,
    action: u64,
    block: Block,
  ) -> Result<(), Error> {
    let current = Turn {
      stack: turn.stack,
      controls: turn.controls,
    };
    let Ok(mut device) = self
      .device
      .bind(kernel, self.task.process.id, self.disk, current);
    let bytes = self.space.scratch::<512>()?;
    let result = match action {
      wire::READ => device.read_blocks(block, bytes),
      wire::WRITE => device.write_blocks(block, bytes),
      wire::FLUSH => device.flush(),
      _ => return Err(Error::Transport),
    };
    result.map_err(super::session::storage_error)
  }

  fn verified(call: Call) -> Result<ResultOfCall, Error> {
    let Ok(id) = OperationIdentifier::from_wire(call.value);
    let document = match (id, call.extra) {
      (None, 0) => None,
      (None, _) => return Err(damaged()),
      (Some(operation), bytes) => Some(Document {
        operation,
        bytes: bytes.to_le_bytes(),
      }),
    };
    Ok(ResultOfCall::Verified(document))
  }
}
