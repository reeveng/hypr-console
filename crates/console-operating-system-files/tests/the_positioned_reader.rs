//! Exercise the read protocol without opening a file or selecting a host.
use console_operating_system_files::{Effect, ReadAt, ReadFailure, ReadProgress, read_exact_at};
use std::io::ErrorKind;

struct Script {
  replies: std::vec::IntoIter<Result<u64, ErrorKind>>,
  offsets: Vec<u64>,
}

impl From<Vec<Result<u64, ErrorKind>>> for Script {
  fn from(replies: Vec<Result<u64, ErrorKind>>) -> Self {
    Self {
      replies: replies.into_iter(),
      offsets: Vec::new(),
    }
  }
}

impl ReadAt for Script {
  type Error = ErrorKind;

  fn read_at(&mut self, offset: u64, into: &mut [u8]) -> Result<ReadProgress, ErrorKind> {
    self.offsets.push(offset);
    let response = self.replies.next().ok_or(ErrorKind::Other)?;
    let [value, ..] = offset.to_le_bytes();

    match response {
      Err(ErrorKind::Interrupted) => Ok(ReadProgress::Interrupted),
      Ok(count) => write_prefix(value, into, count),
      Err(fault) => Err(fault),
    }
  }
}

fn write_prefix(value: u8, into: &mut [u8], count: u64) -> Result<ReadProgress, ErrorKind> {
  let used = console_core_number_conversion::checked_index(count)
    .map_err(|_wide| ErrorKind::InvalidData)?;

  match into.get_mut(..used) {
    Some(part) => part.fill(value),
    None => return Ok(ReadProgress::Bytes(count)),
  }

  Ok(ReadProgress::Bytes(count))
}

#[test]
fn interruptions_repeat_the_same_request_and_short_reads_preserve_the_prefix()
-> Result<(), ReadFailure<ErrorKind>> {
  let retry = Err(ErrorKind::Interrupted);
  let mut source = Script::from(vec![retry, retry, Ok(2), retry, Ok(1)]);
  let mut bytes = [0; 3];
  read_exact_at(7, &mut bytes).run(&mut source)?;
  assert_eq!(source.offsets, [7, 7, 7, 9, 9]);
  assert_eq!(bytes, [7, 7, 9]);
  Ok(())
}

#[test]
fn a_fault_after_progress_ends_the_request() {
  for (reply, expected) in [
    (Ok(0), ReadFailure::UnexpectedEof),
    (Ok(2), ReadFailure::InvalidCount),
    (
      Err(ErrorKind::PermissionDenied),
      ReadFailure::Source(ErrorKind::PermissionDenied),
    ),
  ] {
    let mut source = Script::from(vec![Ok(1), reply]);
    let mut bytes = [0; 2];
    let result = read_exact_at(2, &mut bytes).run(&mut source);
    assert_eq!(result, Err(expected));
    assert_eq!(source.offsets, [2, 3]);
    assert_eq!(bytes, [2, 0]);
  }
}

#[test]
fn completion_needs_neither_a_probe_nor_a_representable_next_offset()
-> Result<(), ReadFailure<ErrorKind>> {
  let mut source = Script::from(vec![Ok(1), Ok(1)]);
  read_exact_at(u64::MAX, &mut []).run(&mut source)?;
  read_exact_at(u64::MAX, &mut [0]).run(&mut source)?;
  let result = read_exact_at(u64::MAX, &mut [0; 2]).run(&mut source);
  assert_eq!(result, Err(ReadFailure::OffsetOverflow));
  assert_eq!(source.offsets, [u64::MAX; 2]);
  Ok(())
}
