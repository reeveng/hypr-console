//! A storage process and a private ring-3 driver share one capability pair.
//! Each successful offer authorizes a single post. Only that driver can ask
//! to poll the posted descriptor and return its completion. A bounded turn
//! runs on the scheduling timer with the storage caller stopped. The driver
//! never receives DMA addresses, port rights, the document or executable.
//! On failure the session stops and the disk owner resets the queue before
//! the reservation can be reused.

use super::{
  Error, ExperimentError, Task,
  frame::{Call, Entry},
  providers::{Behavior, Dispatch},
};
use crate::virtio_block::recovery::{Disk, command::Location};
use console_core_never::Never;
use console_kernel::handles::ProcessId;
use console_operating_system_consoleos::{
  block_channel::{self, Channel, Grant},
  interprocess_communication::block::{
    Completion, Operation, Reply, Request, Sector, Volume,
    driver::{self, Command, Driver},
  },
};
use core::fmt::Write;
use core::task::Poll;

pub(super) const IMAGE: &[u8] =
  include_bytes!(concat!(env!("OUT_DIR"), "/native-block-driver.bin"));
const MAX_TRAPS: u32 = driver::wire::MAX_BLOCK_POLLS;

pub(super) struct Process<'task> {
  channel: Channel,
  task: &'task mut Task,
  gate: Driver,
  transfers: u64,
  traps: u32,
}

impl<'task> Process<'task> {
  pub(super) fn start(
    storage: &Task,
    task: &'task mut Task,
    volume: Volume,
  ) -> Result<Self, Error> {
    let gate = Driver::new(volume).map_err(|_| Error::Transport)?;
    let Ok(client) = storage.endpoint();
    let Ok(driver) = task.endpoint();
    let channel = Channel::open(Grant {
      client,
      driver,
      volume,
    })
    .map_err(|_| Error::Transport)?;
    let _trace = writeln!(
      crate::serial::Serial,
      "console-kernel: block {:?} root {:#x} endpoint {:?} generation {} entry {:#x}\r",
      driver.process,
      task.root,
      driver.handle,
      volume.generation,
      task.context.instruction
    );
    Ok(Self {
      task,
      channel,
      gate,
      transfers: 0,
      traps: 0,
    })
  }

  pub(super) fn retire(&mut self) -> Result<(), Never> {
    let Ok(()) = self.channel.revoke();
    let Ok(()) = self.gate.retire();
    let process = self.task.process;

    match self.transfers {
      0 => {}
      count => {
        let _written = writeln!(
          crate::serial::Serial,
          "console-kernel: ring-3 block driver {:?} retired after {count} transfers and {} traps\r",
          process.id,
          self.traps
        );
      }
    }

    Ok(())
  }

  pub(super) async fn transfer(
    &mut self,
    cpu: &Dispatch<'_, '_>,
    caller: ProcessId,
    target: &mut Target<'_>,
    operation: Operation,
    bytes: &[u8],
  ) -> Result<Completion, block_channel::Error<Error>> {
    let pending = self.channel.begin(
      &mut *cpu.kernel().map_err(block_channel::Error::Device)?,
      caller,
      operation,
      bytes,
    )?;
    let Ok(request) = pending.request();
    let mut provider = Port {
      task: self.task,
      gate: &mut self.gate,
      target,
      remaining: MAX_TRAPS,
      transfers: &mut self.transfers,
      traps: &mut self.traps,
    };
    let returned = provider.exchange(cpu, request).await;
    pending.finish(
      &mut *cpu.kernel().map_err(block_channel::Error::Device)?,
      returned,
    )
  }
}

pub(super) struct Target<'a> {
  pub(super) disk: &'a mut Disk,
  pub(super) location: Location,
  pub(super) behavior: Behavior,
}

struct Port<'a, 'disk> {
  task: &'a mut Task,
  gate: &'a mut Driver,
  target: &'a mut Target<'disk>,
  remaining: u32,
  transfers: &'a mut u64,
  traps: &'a mut u32,
}

impl Port<'_, '_> {
  async fn exchange(
    &mut self,
    cpu: &Dispatch<'_, '_>,
    request: &Request,
  ) -> Result<Reply, block_channel::Error<Error>> {
    let registers = self.gate.offer(request)?;
    let Ok(endpoint) = self.task.endpoint.wire_number();
    let Ok(()) = self.task.context.supply(Entry {
      call: Call {
        handle: endpoint,
        argument: registers.generation,
        value: registers.request,
        extra: registers.sector,
        action: registers.operation,
      },
      extension: self.target.behavior.extension(),
    });
    let command = resume(self.task, cpu, &mut self.remaining)
      .await
      .map_err(block_channel::Error::Device)?;
    let operation = self.gate.post(command)?;
    let bytes = self
      .submit(cpu, command, operation, request)
      .await
      .map_err(block_channel::Error::Device)?;
    let payload: &[u8] = match operation {
      Operation::Read(_) => &bytes,
      Operation::Write(_) | Operation::Flush => &[],
    };
    let reply = self.gate.complete(command, payload)?;
    let next = self
      .transfers
      .checked_add(1)
      .ok_or(block_channel::Error::Device(Error::Accounting))?;
    *self.transfers = next;
    let used = MAX_TRAPS.saturating_sub(self.remaining);
    let total = self
      .traps
      .checked_add(used)
      .ok_or(block_channel::Error::Device(Error::Accounting))?;
    *self.traps = total;
    Ok(reply)
  }
}

impl Port<'_, '_> {
  async fn submit(
    &mut self,
    cpu: &Dispatch<'_, '_>,
    command: Command,
    operation: Operation,
    request: &Request,
  ) -> Result<Sector, Error> {
    let mut pending = self
      .target
      .disk
      .post(self.target.location, operation, request)
      .map_err(storage)?;

    for _ in 0..MAX_TRAPS {
      let result = pending.poll().map_err(storage)?;

      match result {
        Poll::Pending => {
          let Ok(()) = self.task.context.respond(driver::PENDING);
          let poll = resume(self.task, cpu, &mut self.remaining).await?;
          authorize(
            poll,
            Command {
              opcode: driver::POLL,
              ..command
            },
          )?;
        }
        Poll::Ready(bytes) => {
          let Ok(()) = self.task.context.respond(driver::FINISHED);
          let done = resume(self.task, cpu, &mut self.remaining).await?;
          authorize(
            done,
            Command {
              opcode: driver::COMPLETE,
              ..command
            },
          )?;
          return Ok(bytes);
        }
      }
    }

    Err(Error::DispatchLimit)
  }
}

fn storage(error: crate::virtio_block::Error) -> Error {
  Error::Experiment(ExperimentError::Storage(error))
}

fn authorize(observed: Command, expected: Command) -> Result<(), Error> {
  (observed == expected).then_some(()).ok_or(Error::Transport)
}

async fn resume(
  task: &mut Task,
  cpu: &Dispatch<'_, '_>,
  remaining: &mut u32,
) -> Result<Command, Error> {
  let call = task.until_call(cpu, remaining).await?;
  Ok(Command {
    generation: call.argument,
    request: call.value,
    opcode: call.action,
    sector: call.extra,
  })
}
