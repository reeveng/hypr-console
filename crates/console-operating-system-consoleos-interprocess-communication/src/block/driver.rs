//! One supervisor-owned slot for an isolated driver of a two-sector volume.
//! The dispatcher authenticates both peers and holds the immutable request
//! until completion. The driver receives four words and can propose four
//! words. Neither an address nor a buffer length comes from that process.
//! Only the supervisor can supply the original write sector, report device
//! completion, enforce the deadline and retire DMA after a fault.

pub mod wire;

pub use wire::{
  COMPLETE, FINISHED, FLUSH, PENDING, POLL, READ, VIRTIO_FLUSH, VIRTIO_READ, VIRTIO_WRITE, WRITE,
};

use super::{
  Completion, Invalid, Operation, Reply, Request, RequestIdentifier, Sector, Tag, Volume,
};
use console_core_computer_concepts::Equality;
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

const SECTORS: u64 = 2;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(C)]
pub struct Registers {
  pub generation: u64,
  pub request: u64,
  pub operation: u64,
  pub sector: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(C)]
pub struct Command {
  pub generation: u64,
  pub request: u64,
  pub opcode: u64,
  pub sector: u64,
}

#[derive(Clone, Copy)]
struct Pending {
  tag: Tag,
  operation: Operation,
}

impl Pending {
  fn registers(self) -> Result<Registers, Never> {
    let (operation, sector) = match self.operation {
      Operation::Read(at) => (READ, at),
      Operation::Write(at) => (WRITE, at),
      Operation::Flush => (FLUSH, 0),
    };

    Ok(Registers {
      generation: self.tag.generation,
      request: self.tag.request.0,
      operation,
      sector,
    })
  }

  fn check(self, command: Command) -> Result<(), Invalid> {
    let proposed = match (command.opcode, command.sector) {
      (VIRTIO_READ, at) => Operation::Read(at),
      (VIRTIO_WRITE, at) => Operation::Write(at),
      (VIRTIO_FLUSH, 0) => Operation::Flush,
      _ => return Err(Invalid::Operation),
    };

    match (
      Equality::from(self.tag.generation == command.generation),
      Equality::from(self.tag.request.0 == command.request),
      Equality::from(self.operation == proposed),
    ) {
      (Equality::Unequal, _, _) => Err(Invalid::Generation),
      (Equality::Equal, Equality::Unequal, _) => Err(Invalid::RequestNumber),
      (Equality::Equal, Equality::Equal, Equality::Unequal) => Err(Invalid::Operation),
      (Equality::Equal, Equality::Equal, Equality::Equal) => Ok(()),
    }
  }

  fn reply(self, bytes: &[u8]) -> Result<Reply, Invalid> {
    let completion = match (self.operation, bytes) {
      (Operation::Read(_), supplied) => {
        let sector = Sector::try_from(supplied).map_err(|_| Invalid::Length)?;
        Completion::Read(sector)
      }
      (Operation::Write(_), []) => Completion::Written,
      (Operation::Flush, []) => Completion::Flushed,
      (Operation::Write(_) | Operation::Flush, [_, ..]) => return Err(Invalid::Length),
    };

    Reply::new(self.tag, self.operation, completion)
  }
}

#[derive(Default)]
enum Slot {
  Ready {
    volume: Volume,
    last: RequestIdentifier,
  },
  Offered(Pending),
  Posted(Pending),
  #[default]
  Retired,
}

enum Turn<'a> {
  Offer(&'a Request),
  Post(Command),
  Complete(Command, &'a [u8]),
  Retire,
}

enum Action {
  Dispatch(Registers),
  Submit(Operation),
  Return(Reply),
  Refused(Invalid),
}

impl EffectDependencies for Action {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Dispatch(_) | Self::Return(_) => &[Service::Channels],
      Self::Submit(_) => &[Service::BlockDevice],
      Self::Refused(_) => &[],
    })
  }
}

impl Slot {
  fn offer(&mut self, request: &Request) -> Result<Action, Invalid> {
    let (volume, last) = match *self {
      Self::Ready { volume, last } => (volume, last),
      Self::Offered(_) | Self::Posted(_) | Self::Retired => return Err(Invalid::Operation),
    };
    request.check_volume(volume)?;
    let Ok(tag) = request.tag();
    let Ok(operation) = request.operation();
    let Ok(payload) = request.payload();

    match (operation, payload) {
      (Operation::Write(_), Some(_)) | (Operation::Read(_) | Operation::Flush, None) => {}
      (Operation::Write(_), None) | (Operation::Read(_) | Operation::Flush, Some(_)) => {
        return Err(Invalid::Length);
      }
    }

    (tag.request > last)
      .then_some(())
      .ok_or(Invalid::RequestNumber)?;
    let pending = Pending { tag, operation };
    let Ok(registers) = pending.registers();
    *self = Self::Offered(pending);
    Ok(Action::Dispatch(registers))
  }

  fn post(&mut self, command: Command) -> Result<Action, Invalid> {
    let pending = match *self {
      Self::Offered(pending) => pending,
      Self::Ready { .. } | Self::Posted(_) | Self::Retired => return Err(Invalid::Operation),
    };
    pending.check(command)?;
    *self = Self::Posted(pending);
    Ok(Action::Submit(pending.operation))
  }

  fn complete(&mut self, command: Command, bytes: &[u8]) -> Result<Action, Invalid> {
    let pending = match *self {
      Self::Posted(pending) => pending,
      Self::Ready { .. } | Self::Offered(_) | Self::Retired => return Err(Invalid::Operation),
    };
    pending.check(command)?;
    let reply = pending.reply(bytes)?;
    *self = Self::Ready {
      volume: Volume {
        generation: pending.tag.generation,
        sectors: SECTORS,
      },
      last: pending.tag.request,
    };
    Ok(Action::Return(reply))
  }
}

#[doc = "Owner = The supervisor holds one slot and the original request for one driver generation."]
#[doc = "Lifetime = 1 offer through post and completion or supervisor retirement on timeout or exit."]
#[doc = "Cost = 4 register words per direction and one 512-byte read result with no allocation."]
#[doc = "Failure = A malformed or mismatched turn leaves the current slot unchanged."]
#[doc = "Recovery = Retire the driver and quiesce hardware before granting a fresh generation."]
#[doc = "Late events = Only the pending generation, request, operation and sector may advance."]
#[doc = "Authorize Initialize by volume supervisor -> none"]
#[doc = "Authorize Offer by authenticated block endpoint -> Dispatch, Refused"]
#[doc = "Authorize Post by isolated driver on its bound endpoint -> Submit, Refused"]
#[doc = "Authorize Complete by hardware supervisor -> Return, Refused"]
#[doc = "Authorize Retire by driver supervisor -> none"]
impl<'a> SingleEffectMachine for Turn<'a> {
  type Input = Volume;
  type State = Slot;
  type Request = Self;
  type Effect = Action;

  fn initialize(
    volume: &Volume,
    previous: Option<Slot>,
  ) -> Result<SingleTransition<Slot, Action>, Never> {
    let state = match previous {
      Some(saved) => saved,
      None => Slot::Ready {
        volume: *volume,
        last: RequestIdentifier(0),
      },
    };
    Ok(SingleTransition {
      state,
      effect: None,
    })
  }

  fn handle(mut state: Slot, turn: Self) -> Result<SingleTransition<Slot, Action>, Never> {
    let result = match turn {
      Self::Offer(request) => state.offer(request),
      Self::Post(command) => state.post(command),
      Self::Complete(command, bytes) => state.complete(command, bytes),
      Self::Retire => {
        return Ok(SingleTransition {
          state: Slot::Retired,
          effect: None,
        });
      }
    };
    let effect = match result {
      Ok(action) => action,
      Err(fault) => Action::Refused(fault),
    };
    Ok(SingleTransition {
      state,
      effect: Some(effect),
    })
  }
}

pub struct Driver {
  slot: Slot,
}

impl Driver {
  pub fn new(volume: Volume) -> Result<Self, Invalid> {
    match (volume.generation, volume.sectors) {
      (0, _) => return Err(Invalid::Generation),
      (1.., SECTORS) => {}
      (1.., _) => return Err(Invalid::OutOfRange),
    }

    let Ok(start) = Turn::initialize(&volume, None);
    Ok(Self { slot: start.state })
  }

  pub fn offer(&mut self, request: &Request) -> Result<Registers, Invalid> {
    let Ok(effect) = Turn::apply_to(&mut self.slot, Turn::Offer(request));

    match effect {
      Some(Action::Dispatch(words)) => Ok(words),
      Some(Action::Refused(fault)) => Err(fault),
      None | Some(Action::Submit(_) | Action::Return(_)) => Err(Invalid::Operation),
    }
  }

  #[doc = "Only the returned operation may be submitted. For writes use the original request's immutable sector."]
  pub fn post(&mut self, command: Command) -> Result<Operation, Invalid> {
    let Ok(effect) = Turn::apply_to(&mut self.slot, Turn::Post(command));

    match effect {
      Some(Action::Submit(operation)) => Ok(operation),
      Some(Action::Refused(fault)) => Err(fault),
      None | Some(Action::Dispatch(_) | Action::Return(_)) => Err(Invalid::Operation),
    }
  }

  #[doc = "The supervisor supplies successful hardware results only. A read returns one full sector."]
  pub fn complete(&mut self, command: Command, bytes: &[u8]) -> Result<Reply, Invalid> {
    let Ok(effect) = Turn::apply_to(&mut self.slot, Turn::Complete(command, bytes));

    match effect {
      Some(Action::Return(reply)) => Ok(reply),
      Some(Action::Refused(fault)) => Err(fault),
      None | Some(Action::Dispatch(_) | Action::Submit(_)) => Err(Invalid::Operation),
    }
  }

  #[doc = "Permanently withdraw permission. Hardware still owns posted DMA until the supervisor confirms cleanup."]
  pub fn retire(&mut self) -> Result<(), Never> {
    let Ok(_none) = Turn::apply_to(&mut self.slot, Turn::Retire);
    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  const VOLUME: Volume = Volume {
    generation: 7,
    sectors: 2,
  };
  const TAG: Tag = Tag {
    generation: 7,
    request: RequestIdentifier(11),
  };
  const READ_SECOND: Command = Command {
    generation: 7,
    request: 11,
    opcode: 0,
    sector: 1,
  };
  const DATA: Sector = [0x5a; 512];

  #[test]
  fn the_register_contract_keeps_device_opcodes_separate_from_request_numbers()
  -> Result<(), Invalid> {
    let mut driver = Driver::new(VOLUME)?;
    let mut original = DATA;
    let write = Request::new(TAG, Operation::Write(1), &original, 2)?;
    original.fill(0);
    let words = driver.offer(&write)?;
    assert_eq!(
      words,
      Registers {
        generation: 7,
        request: 11,
        operation: 2,
        sector: 1
      }
    );
    let command = Command {
      opcode: 1,
      ..READ_SECOND
    };
    assert_eq!(driver.post(command), Ok(Operation::Write(1)));
    assert_eq!(write.payload(), Ok(Some(&DATA)));
    assert_eq!(driver.complete(command, &DATA), Err(Invalid::Length));
    let written = driver.complete(command, &[])?;
    assert_eq!(write.validate(&written), Ok(Completion::Written));

    let next = Tag {
      request: RequestIdentifier(12),
      ..TAG
    };
    let flush = Request::new(next, Operation::Flush, &[], 2)?;
    let flush_words = driver.offer(&flush)?;
    assert_eq!(
      flush_words,
      Registers {
        generation: 7,
        request: 12,
        operation: 3,
        sector: 0
      }
    );
    let sync = Command {
      generation: 7,
      request: 12,
      opcode: 4,
      sector: 0,
    };
    assert_eq!(
      driver.post(Command { sector: 1, ..sync }),
      Err(Invalid::Operation)
    );
    assert_eq!(driver.post(sync), Ok(Operation::Flush));
    assert_eq!(driver.complete(sync, &[0]), Err(Invalid::Length));
    let flushed = driver.complete(sync, &[])?;
    assert_eq!(flush.validate(&flushed), Ok(Completion::Flushed));
    Ok(())
  }

  const WRONG: [(Command, Invalid); 6] = [
    (
      Command {
        generation: 6,
        ..READ_SECOND
      },
      Invalid::Generation,
    ),
    (
      Command {
        request: 10,
        ..READ_SECOND
      },
      Invalid::RequestNumber,
    ),
    (
      Command {
        opcode: 1,
        ..READ_SECOND
      },
      Invalid::Operation,
    ),
    (
      Command {
        opcode: 0x1_0000_0000,
        ..READ_SECOND
      },
      Invalid::Operation,
    ),
    (
      Command {
        sector: 0,
        ..READ_SECOND
      },
      Invalid::Operation,
    ),
    (
      Command {
        sector: u64::MAX,
        ..READ_SECOND
      },
      Invalid::Operation,
    ),
  ];

  #[test]
  fn only_the_posted_read_can_complete_and_only_once() -> Result<(), Invalid> {
    let mut driver = Driver::new(VOLUME)?;
    let read = Request::new(TAG, Operation::Read(1), &[], 2)?;
    assert_eq!(driver.post(READ_SECOND), Err(Invalid::Operation));
    let words = driver.offer(&read)?;
    assert_eq!(
      words,
      Registers {
        generation: 7,
        request: 11,
        operation: 1,
        sector: 1
      }
    );
    assert_eq!(driver.complete(READ_SECOND, &DATA), Err(Invalid::Operation));

    for (command, fault) in WRONG {
      assert_eq!(driver.post(command), Err(fault));
    }

    assert_eq!(driver.post(READ_SECOND), Ok(Operation::Read(1)));
    assert_eq!(driver.post(READ_SECOND), Err(Invalid::Operation));

    for (command, fault) in WRONG {
      assert_eq!(driver.complete(command, &DATA), Err(fault));
    }

    let invalid_lengths: [&[u8]; 3] = [&[], &[0; 511], &[0; 513]];

    for bytes in invalid_lengths {
      assert_eq!(driver.complete(READ_SECOND, bytes), Err(Invalid::Length));
    }

    let reply = driver.complete(READ_SECOND, &DATA)?;
    assert_eq!(read.validate(&reply), Ok(Completion::Read(DATA)));
    assert_eq!(driver.complete(READ_SECOND, &DATA), Err(Invalid::Operation));
    assert_eq!(driver.offer(&read), Err(Invalid::RequestNumber));
    Ok(())
  }

  #[test]
  fn a_larger_grant_cannot_extend_the_driver_volume_or_overwrite_a_live_slot()
  -> Result<(), Invalid> {
    for sectors in [0, 1, 3, u64::MAX] {
      assert!(matches!(
        Driver::new(Volume { sectors, ..VOLUME }),
        Err(Invalid::OutOfRange)
      ));
    }

    assert!(matches!(
      Driver::new(Volume {
        generation: 0,
        ..VOLUME
      }),
      Err(Invalid::Generation)
    ));
    let mut driver = Driver::new(VOLUME)?;
    let outside = Request::new(TAG, Operation::Write(2), &DATA, 3)?;
    let stale = Request::new(
      Tag {
        generation: 6,
        ..TAG
      },
      Operation::Read(1),
      &[],
      2,
    )?;
    assert_eq!(driver.offer(&outside), Err(Invalid::OutOfRange));
    assert_eq!(driver.offer(&stale), Err(Invalid::Generation));
    let read = Request::new(TAG, Operation::Read(1), &[], 2)?;
    let last = Tag {
      request: RequestIdentifier(u64::MAX),
      ..TAG
    };
    let flush = Request::new(last, Operation::Flush, &[], 2)?;
    let _offered = driver.offer(&read)?;
    assert_eq!(driver.offer(&flush), Err(Invalid::Operation));
    let _posted = driver.post(READ_SECOND)?;
    assert_eq!(driver.offer(&flush), Err(Invalid::Operation));
    let _read = driver.complete(READ_SECOND, &DATA)?;
    let _final_offer = driver.offer(&flush)?;
    let command = Command {
      request: u64::MAX,
      opcode: 4,
      sector: 0,
      ..READ_SECOND
    };
    let _final_post = driver.post(command)?;
    let _flushed = driver.complete(command, &[])?;
    assert_eq!(driver.offer(&read), Err(Invalid::RequestNumber));
    assert_eq!(driver.offer(&flush), Err(Invalid::RequestNumber));
    Ok(())
  }

  #[test]
  fn a_driver_exit_at_any_phase_withdraws_the_grant_permanently() -> Result<(), Invalid> {
    let request = Request::new(TAG, Operation::Read(1), &[], 2)?;
    let mut offered = Driver::new(VOLUME)?;
    let _first = offered.offer(&request)?;
    let mut posted = Driver::new(VOLUME)?;
    let _second = posted.offer(&request)?;
    let _authorized = posted.post(READ_SECOND)?;
    let idle = Driver::new(VOLUME)?;

    for mut driver in [idle, offered, posted] {
      let Ok(()) = driver.retire();
      let Ok(()) = driver.retire();
      assert_eq!(driver.offer(&request), Err(Invalid::Operation));
      assert_eq!(driver.post(READ_SECOND), Err(Invalid::Operation));
      assert_eq!(driver.complete(READ_SECOND, &DATA), Err(Invalid::Operation));
    }

    let mut replacement = Driver::new(Volume {
      generation: 8,
      ..VOLUME
    })?;
    let fresh = Request::new(
      Tag {
        generation: 8,
        ..TAG
      },
      Operation::Read(1),
      &[],
      2,
    )?;
    let _offer = replacement.offer(&fresh)?;
    assert_eq!(replacement.post(READ_SECOND), Err(Invalid::Generation));
    let current = Command {
      generation: 8,
      ..READ_SECOND
    };
    let _posted = replacement.post(current)?;
    assert_eq!(
      replacement.complete(READ_SECOND, &DATA),
      Err(Invalid::Generation)
    );
    let reply = replacement.complete(current, &DATA)?;
    assert_eq!(fresh.validate(&reply), Ok(Completion::Read(DATA)));
    Ok(())
  }
}
