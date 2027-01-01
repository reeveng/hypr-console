//! A fresh filesystem and block task own each attempt. Only the storage
//! frontend with a reviewed write may start a publication. Verification
//! receives no write grant. Each crossing copies one fixed private sector.
//! Stop both tasks before reusing their private pages, even on a failed turn.

use super::{
  AddressSpace, Error, ExperimentError, Task, driver,
  frame::{Call, Entry},
  providers::{self, Behavior, Dispatch, Pool},
  session::Host,
};
use crate::virtio_block::recovery::{Disk, command::Location};
use console_core_never::Never;

use console_operating_system_consoleos::interprocess_communication::{
  block::{Completion, Operation, Volume, driver::wire::MAX_BLOCK_REQUESTS},
  document_store::{Commit, Document, OperationIdentifier},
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
    let cpu = Dispatch::new(self.kernel, &mut self.turn);
    let target = driver::Target {
      disk,
      location: Location::Primary,
      behavior: Behavior::Run,
    };
    providers::run(
      self
        .storage
        .attempt(&cpu, target, volume, request, retained),
    )
  }
}

impl Pool<'_> {
  pub(super) async fn attempt(
    &mut self,
    cpu: &Dispatch<'_, '_>,
    target: driver::Target<'_>,
    volume: Volume,
    request: Option<Document>,
    retained: Option<Document>,
  ) -> Result<ResultOfCall, Error> {
    self
      .with_pair(cpu, IMAGE, driver::IMAGE, async |pair| {
        let mut device = driver::Process::start(pair.service, pair.driver, volume)?;
        let [space, _] = pair.spaces;
        let mut endpoint = Slot {
          task: pair.service,
          space,
          device: &mut device,
          target,
        };
        let response = endpoint.call(cpu, request, retained).await;
        let Ok(()) = device.retire();
        response
      })
      .await
  }
}

struct Slot<'a, 'task, 'disk> {
  task: &'a mut Task,
  space: &'a mut AddressSpace,
  device: &'a mut driver::Process<'task>,
  target: driver::Target<'disk>,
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

impl Slot<'_, '_, '_> {
  async fn call(
    &mut self,
    cpu: &Dispatch<'_, '_>,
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
      let call = self.task.next_call(cpu).await?;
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
      self.io(cpu, action, at).await?;
      let Ok(()) = self.task.context.respond(0);
    }

    Err(Error::DispatchLimit)
  }

  async fn io(&mut self, cpu: &Dispatch<'_, '_>, action: u64, at: u64) -> Result<(), Error> {
    let bytes = self.space.scratch::<512>()?;
    let (operation, payload): (Operation, &[u8]) = match action {
      wire::READ => (Operation::Read(at), &[]),
      wire::WRITE => (Operation::Write(at), bytes),
      wire::FLUSH => (Operation::Flush, &[]),
      _ => return Err(Error::Transport),
    };
    let completion = self
      .device
      .transfer(
        cpu,
        self.task.process.id,
        &mut self.target,
        operation,
        payload,
      )
      .await
      .map_err(super::session::storage_error)?;
    match completion {
      Completion::Read(data) => *bytes = data,
      Completion::Written | Completion::Flushed => {}
      Completion::Failed(_) => return Err(Error::Transport),
    }
    Ok(())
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
