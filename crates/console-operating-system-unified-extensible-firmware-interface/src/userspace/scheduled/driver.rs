//! A storage process and a private ring-3 driver share one capability pair.
//! Each successful offer authorizes a single post. Only that driver can ask
//! to poll the posted descriptor and return its completion. A bounded turn
//! runs on the scheduling timer with the storage caller stopped. The driver
//! never receives DMA addresses, port rights, the document or executable.
//! On failure the session stops and the disk owner resets the queue before
//! the reservation can be reused.

use super::{
  Error, ExperimentError, Kernel, Task, Turn,
  frame::{Call, Entry},
};
use crate::virtio_block::recovery::Disk;
use console_core_never::Never;
use console_kernel::handles::ProcessId;
use console_operating_system_consoleos::{
  block_channel::{self, Channel, Grant, Provider},
  interprocess_communication::block::{
    Operation, Reply, Request, Sector, Volume,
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

  pub(super) fn bind<'a, 'cpu>(
    &'a mut self,
    kernel: &'a mut Kernel,
    caller: ProcessId,
    disk: &'a mut Disk,
    turn: Turn<'cpu>,
  ) -> Result<block_channel::Client<'a, Port<'a, 'cpu>>, Never> {
    let provider = Port {
      task: self.task,
      gate: &mut self.gate,
      disk,
      turn,
      remaining: MAX_TRAPS,
      transfers: &mut self.transfers,
      traps: &mut self.traps,
    };
    self.channel.client(kernel, caller, provider)
  }
}

pub(super) struct Port<'a, 'cpu> {
  task: &'a mut Task,
  gate: &'a mut Driver,
  disk: &'a mut Disk,
  turn: Turn<'cpu>,
  remaining: u32,
  transfers: &'a mut u64,
  traps: &'a mut u32,
}

impl Provider for Port<'_, '_> {
  type Fault = Error;

  fn exchange(&mut self, request: &Request) -> Result<Reply, block_channel::Error<Error>> {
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
      extension: 0,
    });
    let command = resume(self.task, &mut self.turn, &mut self.remaining)
      .map_err(block_channel::Error::Device)?;
    let operation = self.gate.post(command)?;
    let bytes = self
      .submit(command, operation, request)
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
  fn submit(
    &mut self,
    command: Command,
    operation: Operation,
    request: &Request,
  ) -> Result<Sector, Error> {
    let mut pending = self.disk.post(operation, request).map_err(storage)?;

    for _ in 0..MAX_TRAPS {
      let result = pending.poll().map_err(storage)?;

      match result {
        Poll::Pending => {
          let Ok(()) = self.task.context.respond(driver::PENDING);
          let poll = resume(self.task, &mut self.turn, &mut self.remaining)?;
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
          let done = resume(self.task, &mut self.turn, &mut self.remaining)?;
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

fn resume(task: &mut Task, turn: &mut Turn<'_>, remaining: &mut u32) -> Result<Command, Error> {
  let call = task.until_call(turn, remaining)?;
  Ok(Command {
    generation: call.argument,
    request: call.value,
    opcode: call.action,
    sector: call.extra,
  })
}
