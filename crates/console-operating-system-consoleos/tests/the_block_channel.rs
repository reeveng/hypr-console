//! Exercise the real capability checks with one exclusive, two-sector disk.
//! No filesystem code runs in the provider.

use console_core_never::Never;
use console_core_state_machine::portable::Effect;
use console_kernel::handles::{
  Boot, ByteCount, ChannelHandle, CreatedProcess, HandleValue, Kernel,
};
use console_operating_system_consoleos::{
  block_channel::{Channel, Device, Error, Grant, Provider},
  interprocess_communication::{
    RequestIdentifier,
    block::{self, Completion, Invalid, Operation, Reply, Request, Sector, Tag},
    document_store::{Commit, Document, OperationIdentifier, Store},
    supervised::Failure,
  },
  publication::{VACANT, Volume, submit},
};
use console_program_contract::services::storage::{
  Block, BlockReading, BlockSynchronization, BlockWriting, flush, read_blocks, write_blocks,
};

const FIRST: block::Volume = block::Volume {
  generation: 1,
  sectors: 2,
};
const SECOND: block::Volume = block::Volume {
  generation: 2,
  sectors: 2,
};

struct Session {
  endpoint: HandleValue,
  task: CreatedProcess,
  channel: Channel,
}

impl Session {
  fn open(boot: &mut Boot, generation: u64) -> Result<Self, Failure> {
    let task = boot.kernel.create_process(boot.root, boot.root_job)?;
    let handles = boot.kernel.handles(task.id)?;
    let handle = match handles.as_slice() {
      [only] => *only,
      _ => return Err(Failure::Offline),
    };
    let channel = Channel::open(Grant {
      client: ChannelHandle {
        process: task.id,
        handle,
      },
      driver: ChannelHandle {
        process: boot.root,
        handle: task.channel,
      },
      volume: block::Volume {
        generation,
        sectors: 2,
      },
    })?;
    Ok(Self {
      task,
      channel,
      endpoint: handle,
    })
  }

  fn close(mut self, boot: &mut Boot) -> Result<(), Failure> {
    let Ok(()) = self.channel.revoke();
    boot.kernel.kill(boot.root, self.task.process)?;
    boot.kernel.close(boot.root, self.task.channel)?;
    boot.kernel.close(boot.root, self.task.process)?;
    Ok(())
  }
}

struct Media {
  sectors: [Sector; 2],
  operations: Vec<Operation>,
}

impl Media {
  fn blank() -> Result<Self, Never> {
    Ok(Self {
      sectors: [[0; 512], VACANT],
      operations: Vec::new(),
    })
  }

  fn sector(&mut self, sector: Block) -> Result<&mut Sector, Invalid> {
    let [body, selector] = &mut self.sectors;

    match sector {
      Block(0) => Ok(body),
      Block(1) => Ok(selector),
      Block(2..) => Err(Invalid::OutOfRange),
    }
  }
}

impl BlockReading for Media {
  type Error = Invalid;

  fn read_blocks(&mut self, start: Block, into: &mut [u8]) -> Result<(), Invalid> {
    self.operations.push(Operation::Read(start.0));
    let out = <&mut Sector>::try_from(into).map_err(|_| Invalid::Length)?;
    let source = self.sector(start)?;
    *out = *source;
    Ok(())
  }
}

impl BlockWriting for Media {
  type Error = Invalid;

  fn write_blocks(&mut self, start: Block, bytes: &[u8]) -> Result<(), Invalid> {
    self.operations.push(Operation::Write(start.0));
    let value = Sector::try_from(bytes).map_err(|_| Invalid::Length)?;
    let destination = self.sector(start)?;
    *destination = value;
    Ok(())
  }
}

impl BlockSynchronization for Media {
  type Error = Invalid;

  fn flush(&mut self) -> Result<(), Invalid> {
    self.operations.push(Operation::Flush);
    Ok(())
  }
}

#[test]
fn refusal_and_revocation_never_dispatch_to_the_disk() -> Result<(), Failure> {
  let mut boot = Kernel::boot_with_memory_backing(ByteCount(65536), ByteCount(0), 0)?;
  let mut session = Session::open(&mut boot, 1)?;
  let Ok(mut disk) = Media::blank();
  let before = boot.kernel.budget(boot.root, boot.root_job)?;

  {
    let provider = Device {
      disk: &mut disk,
      volume: FIRST,
    };
    let Ok(mut foreign) = session
      .channel
      .client(&mut boot.kernel, boot.root, provider);
    assert_eq!(
      flush().run(&mut foreign),
      Err(Error::Transport(Failure::Stale))
    );
  }

  let Ok(()) = session.channel.revoke();
  let provider = Device {
    disk: &mut disk,
    volume: FIRST,
  };
  let Ok(mut revoked) = session
    .channel
    .client(&mut boot.kernel, session.task.id, provider);
  assert_eq!(
    flush().run(&mut revoked),
    Err(Error::Transport(Failure::Revoked))
  );
  assert!(disk.operations.is_empty());
  assert_eq!(boot.kernel.budget(boot.root, boot.root_job), Ok(before));
  session.close(&mut boot)
}

#[test]
fn the_driver_checks_the_live_generation_and_extent_before_io() -> Result<(), Failure> {
  let mut boot = Kernel::boot_with_memory_backing(ByteCount(65536), ByteCount(0), 0)?;
  let mut session = Session::open(&mut boot, 1)?;
  let Ok(mut disk) = Media::blank();
  let before = boot.kernel.budget(boot.root, boot.root_job)?;
  let mut out = [9; 512];

  {
    let provider = Device {
      disk: &mut disk,
      volume: block::Volume {
        sectors: 1,
        ..FIRST
      },
    };
    let Ok(mut granted) = session
      .channel
      .client(&mut boot.kernel, session.task.id, provider);
    assert_eq!(
      write_blocks(Block(0), &[0; 513]).run(&mut granted),
      Err(Error::Protocol(Invalid::Length))
    );
    assert_eq!(
      read_blocks(Block(2), &mut out).run(&mut granted),
      Err(Error::Protocol(Invalid::OutOfRange))
    );
    assert_eq!(
      read_blocks(Block(1), &mut out).run(&mut granted),
      Err(Error::Protocol(Invalid::OutOfRange))
    );
  }

  let replacement = Device {
    disk: &mut disk,
    volume: SECOND,
  };
  let Ok(mut retired) = session
    .channel
    .client(&mut boot.kernel, session.task.id, replacement);
  assert_eq!(
    write_blocks(Block(0), &[1; 512]).run(&mut retired),
    Err(Error::Protocol(Invalid::Generation))
  );

  assert_eq!(out, [9; 512]);
  assert!(disk.operations.is_empty());
  assert_eq!(boot.kernel.budget(boot.root, boot.root_job), Ok(before));
  session.close(&mut boot)
}

#[test]
fn a_blocked_reply_preserves_the_queue_and_allows_readback() -> Result<(), Failure> {
  let mut boot = Kernel::boot_with_memory_backing(ByteCount(65536), ByteCount(0), 0)?;
  let mut session = Session::open(&mut boot, 1)?;
  let before = boot.kernel.budget(boot.root, boot.root_job)?;
  let Ok(mut disk) = Media::blank();
  boot
    .kernel
    .write(boot.root, session.task.channel, b"prior", &[])?;
  let charged = boot.kernel.budget(boot.root, boot.root_job)?;
  let writer = Device {
    disk: &mut disk,
    volume: FIRST,
  };
  let Ok(mut writing) = session
    .channel
    .client(&mut boot.kernel, session.task.id, writer);
  assert_eq!(
    write_blocks(Block(0), &[7; 512]).run(&mut writing),
    Err(Error::Transport(Failure::Busy))
  );
  assert_eq!(boot.kernel.budget(boot.root, boot.root_job), Ok(charged));
  let prior = boot.kernel.read(session.task.id, session.endpoint)?;
  assert_eq!(prior.bytes, b"prior");
  let reader = Device {
    disk: &mut disk,
    volume: FIRST,
  };
  let Ok(mut reading) = session
    .channel
    .client(&mut boot.kernel, session.task.id, reader);
  let mut out = [0; 512];
  assert_eq!(read_blocks(Block(0), &mut out).run(&mut reading), Ok(()));
  assert_eq!(out, [7; 512]);
  assert_eq!(disk.operations, [Operation::Write(0), Operation::Read(0)]);
  assert_eq!(boot.kernel.budget(boot.root, boot.root_job), Ok(before));
  session.close(&mut boot)
}

struct Delayed;

impl Provider for Delayed {
  type Fault = Invalid;

  fn exchange(&mut self, request: &Request) -> Result<Reply, Error<Invalid>> {
    let Ok(tag) = request.tag();
    let Ok(operation) = request.operation();
    let stale = Tag {
      generation: 1,
      request: tag.request,
    };
    Reply::new(stale, operation, Completion::Read([8; 512])).map_err(Error::Protocol)
  }
}

#[test]
fn a_retired_reply_cannot_expose_data_or_strand_the_credit() -> Result<(), Failure> {
  let mut boot = Kernel::boot_with_memory_backing(ByteCount(65536), ByteCount(0), 0)?;
  let mut session = Session::open(&mut boot, 2)?;
  let mut out = [9; 512];
  let Ok(mut stale) = session
    .channel
    .client(&mut boot.kernel, session.task.id, Delayed);
  assert_eq!(
    read_blocks(Block(0), &mut out).run(&mut stale),
    Err(Error::Protocol(Invalid::Generation))
  );
  assert_eq!(out, [9; 512]);
  let Ok(mut disk) = Media::blank();
  let provider = Device {
    disk: &mut disk,
    volume: SECOND,
  };
  let Ok(mut live) = session
    .channel
    .client(&mut boot.kernel, session.task.id, provider);
  assert_eq!(read_blocks(Block(0), &mut out).run(&mut live), Ok(()));
  assert_eq!(out, [0; 512]);
  session.close(&mut boot)
}

struct LostFinalReply<'a>(Device<'a, Media>);

impl Provider for LostFinalReply<'_> {
  type Fault = Invalid;

  fn exchange(&mut self, request: &Request) -> Result<Reply, Error<Invalid>> {
    let reply = self.0.exchange(request)?;
    let Ok(tag) = request.tag();

    match tag.request {
      RequestIdentifier(5) => Err(Error::Transport(Failure::Offline)),
      RequestIdentifier(_) => Ok(reply),
    }
  }
}

#[test]
fn replacement_recovers_the_receipt_without_a_second_write() -> Result<(), Failure> {
  let mut boot = Kernel::boot_with_memory_backing(ByteCount(65536), ByteCount(0), 0)?;
  let original = boot.kernel.budget(boot.root, boot.root_job)?;
  let objects = boot.kernel.object_count()?;
  let Ok(mut disk) = Media::blank();
  let Ok(decoded) = OperationIdentifier::from_wire(100);
  let operation = decoded.ok_or(Failure::Stale)?;
  let request = Document {
    operation,
    bytes: *b"draft-01",
  };
  let Ok(empty) = Store::default().record();
  let mut old = Session::open(&mut boot, 1)?;
  let lossy = LostFinalReply(Device {
    disk: &mut disk,
    volume: FIRST,
  });
  let Ok(first) = old.channel.client(&mut boot.kernel, old.task.id, lossy);
  assert_eq!(
    submit(request, empty).run(&mut Volume(first)),
    Err(Error::Transport(Failure::Offline))
  );
  old.close(&mut boot)?;
  assert_eq!(
    disk.operations,
    [
      Operation::Read(1),
      Operation::Write(0),
      Operation::Flush,
      Operation::Write(1),
      Operation::Flush
    ]
  );
  disk.operations.clear();
  let mut new = Session::open(&mut boot, 2)?;
  let provider = Device {
    disk: &mut disk,
    volume: SECOND,
  };
  let Ok(client) = new.channel.client(&mut boot.kernel, new.task.id, provider);
  let mut expected = Store::default();
  let Ok(_commit) = expected.commit(request);
  let Ok(record) = expected.record();
  assert_eq!(
    submit(request, empty).run(&mut Volume(client)),
    Ok((Commit::Recovered, record))
  );
  assert_eq!(
    disk.operations,
    [Operation::Read(1), Operation::Read(0), Operation::Flush]
  );
  new.close(&mut boot)?;
  assert_eq!(boot.kernel.object_count(), Ok(objects));
  assert_eq!(boot.kernel.budget(boot.root, boot.root_job), Ok(original));
  Ok(())
}

#[test]
fn a_suspended_block_call_leaves_the_kernel_available_and_refunds_on_timeout()
-> Result<(), Failure> {
  let mut boot = Kernel::boot_with_memory_backing(ByteCount(65536), ByteCount(0), 0)?;
  let original = boot.kernel.budget(boot.root, boot.root_job)?;
  let objects = boot.kernel.object_count()?;
  let mut session = Session::open(&mut boot, 1)?;
  timeout_and_retry(&mut boot, &mut session)?;
  session.close(&mut boot)?;
  assert_eq!(boot.kernel.object_count(), Ok(objects));
  assert_eq!(boot.kernel.budget(boot.root, boot.root_job), Ok(original));
  Ok(())
}

fn timeout_and_retry(boot: &mut Boot, session: &mut Session) -> Result<(), Failure> {
  let caller = session.task.id;
  let call = session
    .channel
    .begin::<Invalid>(&mut boot.kernel, caller, Operation::Write(0), &[7; 512])
    .map_err(|_| Failure::Offline)?;
  let Ok(request) = call.request();
  let Ok(tag) = request.tag();
  let late =
    Reply::new(tag, Operation::Write(0), Completion::Written).map_err(|_| Failure::Stale)?;

  let peer = Session::open(boot, 2)?;
  peer.close(boot)?;
  assert_eq!(
    call.finish::<Invalid>(&mut boot.kernel, Err(Error::Transport(Failure::Offline))),
    Err(Error::Transport(Failure::Offline))
  );

  let retry = session
    .channel
    .begin::<Invalid>(&mut boot.kernel, caller, Operation::Write(0), &[7; 512])
    .map_err(|_| Failure::Offline)?;
  assert_eq!(
    retry.finish::<Invalid>(&mut boot.kernel, Ok(late)),
    Err(Error::Protocol(Invalid::RequestNumber))
  );
  Ok(())
}
