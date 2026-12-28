#[path = "../src/userspace/scheduled/probe/fixture.rs"]
mod fixture;
#[path = "../src/userspace/scheduled/probe/installation.rs"]
mod installation;

use console_core_state_machine::portable::Effect;
use console_program_contract::configuration::{Error, File};
use installation::{
  Change::{Install, Uninstall, Update},
  Package::{self, Empty, First, Second},
};

#[derive(Default)]
struct Slot {
  image: Option<[u8; 9]>,
  writes: Vec<[u8; 9]>,
  fault: Option<Error>,
}

impl File for Slot {
  fn read<const N: usize>(&mut self) -> Result<Option<[u8; N]>, Error> {
    self
      .image
      .map(|bytes| bytes.as_slice().try_into().map_err(|_| Error::InvalidData))
      .transpose()
  }

  fn replace(&mut self, bytes: &[u8]) -> Result<(), Error> {
    let candidate = bytes.try_into().map_err(|_| Error::InvalidData)?;
    self.writes.push(candidate);

    match self.fault {
      Some(Error::DurabilityUnknown) => Ok(()),
      Some(error) => Err(error),
      None => {
        self.image = Some(candidate);
        Ok(())
      }
    }
  }
}

#[test]
fn only_the_four_supported_transitions_can_replace_an_image() {
  let denied = Err(Error::Unavailable);

  for (from, expected) in [
    (Empty, [Ok(First), denied, denied]),
    (First, [denied, Ok(Second), Ok(Empty)]),
    (Second, [denied, denied, Ok(Empty)]),
  ] {
    for (command, outcome) in [Install, Update, Uninstall].into_iter().zip(expected) {
      let Ok(image) = from.image();
      let mut slot = Slot {
        image: Some(image),
        ..Slot::default()
      };
      let effect = command.publish();
      assert!(slot.writes.is_empty());
      assert_eq!(effect.run(&mut slot), outcome);

      match outcome {
        Ok(next) => {
          let Ok(bytes) = next.image();
          assert_eq!(slot.writes, [bytes]);
          assert_eq!(Package::read(&mut slot), Ok(next));
        }
        Err(failure) => {
          assert_eq!(failure, Error::Unavailable);
          assert!(slot.writes.is_empty());
          assert_eq!(slot.image, Some(image));
        }
      }
    }
  }
}

#[test]
fn corrupt_or_unconfirmed_slots_never_report_success() {
  let mut corrupt = Slot {
    image: Some([1; 9]),
    ..Slot::default()
  };
  assert_eq!(Install.publish().run(&mut corrupt), Err(Error::InvalidData));
  assert!(corrupt.writes.is_empty());

  for fault in [Error::Full, Error::DurabilityUnknown] {
    let mut slot = Slot {
      fault: Some(fault),
      ..Slot::default()
    };
    assert_eq!(Install.publish().run(&mut slot), Err(fault));
    assert_eq!(slot.writes.len(), 1);
  }
}

#[derive(Default)]
struct Disk {
  header: [u8; 12],
  failed: Option<u64>,
  reads: Vec<u64>,
}

impl Disk {
  fn header_sector(&self) -> Result<[u8; 512], Error> {
    let mut bytes = [0; 512];
    let prefix = bytes.first_chunk_mut::<12>().ok_or(Error::Full)?;
    *prefix = self.header;
    Ok(bytes)
  }
}

impl fixture::Source for Disk {
  fn read_sector(&mut self, sector: u64) -> Result<[u8; 512], Error> {
    self.reads.push(sector);
    let () = (self.failed != Some(sector))
      .then_some(())
      .ok_or(Error::Unavailable)?;

    match sector {
      64 => self.header_sector(),
      65..=72 => {
        let value = u8::try_from(sector).map_err(|_| Error::InvalidData)?;
        Ok([value; 512])
      }
      _ => Err(Error::InvalidData),
    }
  }
}

#[test]
fn reject_invalid_test_entries_before_the_first_payload_read() {
  for header in [
    *b"BADTEST1\x01\0\0\0",
    *b"COSTEST1\0\0\0\0",
    *b"COSTEST1\x01\x10\0\0",
    *b"COSTEST1\x04\0\x04\0",
  ] {
    let mut disk = Disk {
      header,
      ..Disk::default()
    };
    let mut page = [0; 4096];
    assert_eq!(
      fixture::load(&mut page).run(&mut disk),
      Err(Error::InvalidData)
    );
    assert_eq!(disk.reads, [64]);
  }
}

#[test]
fn a_retry_reads_a_fresh_page_and_exposes_only_the_declared_code() -> Result<(), Error> {
  let mut page = [0; 4096];

  for sector in 64..=72 {
    let mut disk = Disk {
      header: *b"COSTEST1\x01\x02\0\x02",
      failed: Some(sector),
      ..Disk::default()
    };
    assert_eq!(
      fixture::load(&mut page).run(&mut disk),
      Err(Error::Unavailable)
    );
    assert!(disk.reads.into_iter().eq(64..=sector));
  }

  let mut disk = Disk {
    header: *b"COSTEST1\x01\x02\0\x02",
    ..Disk::default()
  };
  let program = fixture::load(&mut page).run(&mut disk)?;
  let Ok((code, offset)) = program.parts();
  assert_eq!(offset, 512);
  assert_eq!(code.len(), 513);
  assert_eq!(code.first(), Some(&65));
  assert_eq!(code.last(), Some(&66));
  assert!(disk.reads.into_iter().eq(64..=72));
  Ok(())
}
