#[path = "../src/xhci/volume/mount.rs"]
mod mount;
#[path = "../src/transfer.rs"]
mod transfer;

use console_core_state_machine::{Never, portable::Effect};
use mount::{
  Command::{Copy, Open},
  Notice, ReadError, Storage, Volume,
};
use transfer::{
  Part::{self, First, Last},
  Progress::{Complete, Pending},
  Transfer,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Failure {
  Retired,
  Controller,
}

#[derive(Default)]
struct Port {
  active: Option<u8>,
  reads: Vec<(u8, Part)>,
  disabled: Vec<u8>,
  failure: Option<ReadError<Failure>>,
  disable_failure: Option<Failure>,
}

impl Storage<u8> for Port {
  type Fault = Failure;
  const RETIRED: Failure = Failure::Retired;

  fn attach(&mut self) -> Result<Option<u8>, Failure> {
    Ok(self.active)
  }

  fn connected(&mut self, device: u8) -> Result<Option<()>, Never> {
    Ok((self.active == Some(device)).then_some(()))
  }

  fn disable(&mut self, device: u8) -> Result<(), Failure> {
    self.disabled.push(device);
    self.disable_failure.map_or(Ok(()), Err)
  }

  fn block(&mut self, device: u8, part: Part) -> Result<[u8; 40], ReadError<Failure>> {
    self.reads.push((device, part));
    self.failure.take().map_or(Ok([device; 40]), Err)
  }
}

#[test]
fn an_unavailable_device_does_not_consume_a_generation() {
  let mut volume = Volume::default();
  let mut port = Port::default();
  assert_eq!(volume.dispatch(Open).run(&mut port), Ok(Notice::Missing));
  port.active = Some(7);
  assert_eq!(volume.dispatch(Copy).run(&mut port), Ok(Notice::Missing));
  assert_eq!(
    volume.dispatch(Open).run(&mut port),
    Ok(Notice::Attached(1))
  );
  assert!(port.reads.is_empty());
}

#[test]
fn a_replacement_never_finishes_its_predecessors_copy() {
  let mut volume = Volume::default();
  let mut port = Port {
    active: Some(1),
    ..Port::default()
  };
  assert_eq!(
    volume.dispatch(Open).run(&mut port),
    Ok(Notice::Attached(1))
  );
  let effect = volume.dispatch(Copy);
  assert!(port.reads.is_empty());
  assert_eq!(effect.run(&mut port), Ok(Notice::Copy(Pending)));
  port.active = Some(2);
  assert_eq!(
    volume.dispatch(Copy).run(&mut port),
    Ok(Notice::Interrupted)
  );
  assert_eq!(port.disabled, [1]);
  assert_eq!(
    volume.dispatch(Open).run(&mut port),
    Ok(Notice::Attached(2))
  );
  assert_eq!(
    volume.dispatch(Copy).run(&mut port),
    Ok(Notice::Copy(Pending))
  );
  assert_eq!(
    volume.dispatch(Open).run(&mut port),
    Ok(Notice::AlreadyOpen)
  );
  assert_eq!(
    volume.dispatch(Copy).run(&mut port),
    Ok(Notice::Copy(Complete([[2; 40]; 2])))
  );
  assert_eq!(port.reads, [(1, First), (2, First), (2, Last)]);
}

#[test]
fn logout_discards_the_prefix_and_a_mid_read_disconnect_releases_the_slot() {
  let mut volume = Volume::default();
  let mut port = Port {
    active: Some(4),
    ..Port::default()
  };
  assert_eq!(
    volume.dispatch(Open).run(&mut port),
    Ok(Notice::Attached(1))
  );
  assert_eq!(
    volume.dispatch(Copy).run(&mut port),
    Ok(Notice::Copy(Pending))
  );
  let Ok(()) = volume.forget();
  assert_eq!(
    volume.dispatch(Copy).run(&mut port),
    Ok(Notice::Copy(Pending))
  );
  port.failure = Some(ReadError::Disconnected);
  assert_eq!(
    volume.dispatch(Copy).run(&mut port),
    Ok(Notice::Interrupted)
  );
  assert_eq!(port.reads, [(4, First), (4, First), (4, Last)]);
  assert_eq!(port.disabled, [4]);
  assert_eq!(
    volume.dispatch(Open).run(&mut port),
    Ok(Notice::Attached(2))
  );
}

#[test]
fn controller_or_cleanup_failures_retire_the_slot_permanently() {
  for (fault, disable_failure) in [
    (ReadError::Failed(Failure::Controller), None),
    (ReadError::Disconnected, Some(Failure::Controller)),
  ] {
    let mut volume = Volume::default();
    let mut port = Port {
      active: Some(1),
      failure: Some(fault),
      disable_failure,
      ..Port::default()
    };
    assert_eq!(
      volume.dispatch(Open).run(&mut port),
      Ok(Notice::Attached(1))
    );
    assert_eq!(
      volume.dispatch(Copy).run(&mut port),
      Err(Failure::Controller)
    );
    let Ok(()) = volume.forget();
    assert_eq!(volume.dispatch(Open).run(&mut port), Err(Failure::Retired));
    assert_eq!(volume.dispatch(Copy).run(&mut port), Err(Failure::Retired));
    assert_eq!(port.reads, [(1, First)]);
  }
}

#[test]
fn an_interrupted_download_restarts_with_a_fresh_first_part() {
  let mut transfer = Transfer::default();
  let mut requests = Vec::new();

  for (data, expected) in [
    (Some(1), Ok(Pending)),
    (None, Err(())),
    (Some(2), Ok(Pending)),
    (Some(3), Ok(Complete([[2; 40], [3; 40]]))),
    (Some(4), Ok(Pending)),
  ] {
    let read = transfer.advance(|log: &mut Vec<Part>, part| {
      log.push(part);
      data.map(|byte| [byte; 40]).ok_or(())
    });
    assert_eq!(read.run(&mut requests), expected);
  }

  assert_eq!(requests, [First, Last, First, Last, First]);
}

#[path = "../src/xhci/volume/wire.rs"]
mod wire;

#[test]
fn command_wrappers_request_only_readiness_or_a_single_sector() {
  let Ok(ready) = wire::Request::Ready.wrapper(0x04030201);
  assert_eq!(
    ready.get(..15),
    Some([b'U', b'S', b'B', b'C', 1, 2, 3, 4, 0, 0, 0, 0, 0, 0, 6].as_slice())
  );

  for (part, sector) in [(First, 0), (Last, 1)] {
    let Ok(read) = wire::Request::Read(part).wrapper(17);
    assert_eq!(read.get(8..15), Some([0, 2, 0, 0, 0x80, 0, 10].as_slice()));
    assert_eq!(
      read.get(15..25),
      Some([0x28, 0, 0, 0, 0, sector, 0, 0, 1, 0].as_slice())
    );
  }
}

#[test]
fn the_controller_must_echo_the_tag_with_zero_residue() -> Result<(), wire::Invalid> {
  let success = [b'U', b'S', b'B', b'S', 1, 2, 3, 4, 0, 0, 0, 0, 0];
  let tag = 0x04030201;
  assert_eq!(wire::status(success, tag), Ok(0));
  assert_eq!(wire::status(success, 0x01020304), Err(wire::Invalid));

  for byte in 0..13u8 {
    let mut invalid = success;
    let Ok(position) = console_core_number_conversion::index(byte);

    let field = invalid.get_mut(position).ok_or(wire::Invalid)?;
    *field = 0xff;

    assert_eq!(wire::status(invalid, tag), Err(wire::Invalid));
  }

  Ok(())
}

#[test]
fn the_bulk_descriptor_and_sector_padding_are_checked() -> Result<(), wire::Invalid> {
  let config = [
    9, 2, 32, 0, 1, 1, 0, 0x80, 50, 9, 4, 0, 0, 2, 8, 6, 80, 0, 7, 5, 0x81, 2, 0, 2, 0, 7, 5, 2,
    2, 0, 2, 0,
  ];
  assert_eq!(wire::configuration(&config), Ok(()));
  let mut swapped = config;
  let input = swapped.get_mut(20).ok_or(wire::Invalid)?;
  *input = 2;
  let output = swapped.get_mut(27).ok_or(wire::Invalid)?;
  *output = 0x81;
  assert_eq!(wire::configuration(&swapped), Err(wire::Invalid));
  let mut block = [0; 512];
  assert_eq!(wire::payload(&block), Ok([0; 40]));
  block.fill(1);
  assert_eq!(wire::payload(&block), Err(wire::Invalid));
  Ok(())
}
