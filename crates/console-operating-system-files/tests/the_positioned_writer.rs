//! A caller supplies the range and the provider owns completion or failure.
use console_operating_system_files::{Effect, WriteAt, write_all_at};
use std::io::ErrorKind;

struct Record {
  attempts: Vec<(u64, Vec<u8>)>,
  result: Result<(), ErrorKind>,
}

impl WriteAt for Record {
  type Error = ErrorKind;

  fn write_all_at(&mut self, offset: u64, bytes: &[u8]) -> Result<(), ErrorKind> {
    self.attempts.push((offset, bytes.to_vec()));
    self.result
  }
}

#[test]
fn the_provider_receives_the_exact_range_once() {
  for result in [
    Ok(()),
    Err(ErrorKind::Unsupported),
    Err(ErrorKind::WriteZero),
  ] {
    let mut record = Record {
      attempts: Vec::new(),
      result,
    };
    let request = write_all_at(42, b"record");
    assert!(record.attempts.is_empty());
    assert_eq!(request.run(&mut record), result);
    assert_eq!(record.attempts, [(42, b"record".to_vec())]);
  }
}
