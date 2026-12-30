//! Each provider implements just one role. Widening a requirement breaks the
//! call here even when a full system provider could still run the effect.

use console_core_computer_concepts::ByteCount;
use console_core_effect::filesystem::File;
use console_core_effect::portable::Effect;
use console_core_never::Never;
use console_program_contract::services::desktop::Presentation;
use console_program_contract::services::identity::{Grant, Operation};
use console_program_contract::services::kernel::Fault;
use console_program_contract::services::{accounts, control, desktop, devices, links, storage};

struct RefusingFiles(Fault);

impl storage::FileOpening for RefusingFiles {
  type Error = Fault;

  fn open(&mut self, _: Grant, _: File, _: storage::Access) -> Result<storage::Opened, Fault> {
    Err(self.0)
  }
}

#[test]
fn opening_a_document_preserves_each_kernel_refusal() {
  use storage::{PlatformError, SystemError};
  let file = File {
    namespace: 1,
    identity: [2; 16],
  };

  for (fault, kind) in [
    (Fault::Denied, SystemError::PermissionDenied),
    (Fault::Stale, SystemError::Stale),
    (Fault::Exhausted, SystemError::Exhausted),
    (Fault::OutOfRange, SystemError::OutOfRange),
    (Fault::Busy, SystemError::Busy),
    (Fault::Closed, SystemError::Closed),
    (Fault::Unsupported, SystemError::Unsupported),
    (Fault::DeviceLost, SystemError::DeviceLost),
  ] {
    let open = storage::open(Grant(3), file, storage::Access::Read);
    assert_eq!(
      open.run(&mut RefusingFiles(fault)),
      Err(PlatformError::SystemError {
        module: "FileSystem",
        method: "open",
        kind,
        source: fault,
      })
    );
  }
}

struct Bytes;

impl accounts::Randomness for Bytes {
  type Error = Never;

  fn fill(&mut self, bytes: &mut [u8]) -> Result<(), Never> {
    bytes.fill(7);
    Ok(())
  }
}

#[test]
fn entropy_needs_no_credential_store() {
  let mut output = [0; 8];
  let Ok(()) = accounts::random_bytes(&mut output).run(&mut Bytes);
  assert_eq!(output, [7; 8]);
}

struct Output;

impl desktop::DisplayPresentation for Output {
  type Output = ();
  type Frame = u8;
  type Error = Never;

  fn present(&mut self, (): (), frame: u8) -> Result<Presentation, Never> {
    match frame {
      0 => Ok(Presentation::Discarded),
      _ => Ok(Presentation::Presented),
    }
  }
}

#[test]
fn a_display_without_capture_can_present() {
  let Ok(result) = desktop::present((), 1).run(&mut Output);
  assert_eq!(result, Presentation::Presented);
}

struct Inventory;

impl control::PeerDiscovery for Inventory {
  fn discover(
    &mut self,
    cursor: control::Cursor,
  ) -> Result<Option<(control::Candidate, control::Cursor)>, control::Fault> {
    match cursor {
      control::Cursor(0) => Ok(Some((control::Candidate(3), control::Cursor(1)))),
      _ => Ok(None),
    }
  }
}

#[test]
fn discovery_does_not_require_pairing_or_delegation() -> Result<(), control::Fault> {
  let first = control::discover(control::Cursor(0)).run(&mut Inventory)?;
  assert_eq!(first, Some((control::Candidate(3), control::Cursor(1))));
  let end = control::discover(control::Cursor(1)).run(&mut Inventory)?;
  assert_eq!(end, None);
  Ok(())
}

struct Packets(Option<u8>);

impl links::Datagrams for Packets {
  type Endpoint = u8;
  type Error = Fault;

  fn send_to(&mut self, destination: u8, packet: &[u8]) -> Result<(), Fault> {
    match (destination, packet, self.0) {
      (1, [byte], None) => {
        self.0 = Some(*byte);
        Ok(())
      }
      (1, [_], Some(_)) => Err(Fault::Busy),
      (1, _, _) => Err(Fault::OutOfRange),
      _ => Err(Fault::Denied),
    }
  }

  fn receive_from(&mut self, buffer: &mut [u8]) -> Result<links::Datagram<u8>, Fault> {
    let destination = buffer.first_mut().ok_or(Fault::OutOfRange)?;
    let byte = self.0.take().ok_or(Fault::Busy)?;
    *destination = byte;
    Ok(links::Datagram {
      source: 1,
      length: ByteCount(1),
    })
  }
}

#[test]
fn datagrams_need_no_stream_and_a_refusal_preserves_the_packet() -> Result<(), Fault> {
  let mut device = Packets(None);
  links::send_to(1, &[7]).run(&mut device)?;
  assert_eq!(links::send_to(2, &[8]).run(&mut device), Err(Fault::Denied));
  assert_eq!(links::send_to(1, &[9]).run(&mut device), Err(Fault::Busy));
  assert_eq!(
    links::receive_from(&mut []).run(&mut device),
    Err(Fault::OutOfRange)
  );
  let mut output = [0];
  let packet = links::receive_from(&mut output).run(&mut device)?;
  assert_eq!(packet.length, ByteCount(1));
  assert_eq!(output, [7]);
  Ok(())
}

struct Completion(Option<Operation>);

impl devices::DeviceInterrupts for Completion {
  fn interrupt(&mut self, binding: Grant) -> Result<devices::Interrupt, Fault> {
    match binding {
      Grant(3) => self
        .0
        .take()
        .map(devices::Interrupt::Completed)
        .ok_or(Fault::Stale),
      _ => Err(Fault::Denied),
    }
  }
}

#[test]
fn receiving_a_completion_needs_no_mapping_or_reset_access() -> Result<(), Fault> {
  let mut completion = Completion(Some(Operation(8)));
  assert_eq!(
    devices::interrupt(Grant(4)).run(&mut completion),
    Err(Fault::Denied)
  );
  let accepted = devices::interrupt(Grant(3)).run(&mut completion)?;
  assert_eq!(accepted, devices::Interrupt::Completed(Operation(8)));
  assert_eq!(
    devices::interrupt(Grant(3)).run(&mut completion),
    Err(Fault::Stale)
  );
  Ok(())
}

struct ReadOnly;

impl storage::BlockReading for ReadOnly {
  type Error = Fault;

  fn read_blocks(&mut self, start: storage::Block, into: &mut [u8]) -> Result<(), Fault> {
    match (start, into) {
      (storage::Block(0), [byte]) => {
        *byte = 42;
        Ok(())
      }
      _ => Err(Fault::OutOfRange),
    }
  }
}

#[test]
fn a_read_only_volume_needs_no_write_or_flush_implementation() -> Result<(), Fault> {
  let mut buffer = [0];
  storage::read_blocks(storage::Block(0), &mut buffer).run(&mut ReadOnly)?;
  assert_eq!(buffer, [42]);
  Ok(())
}
