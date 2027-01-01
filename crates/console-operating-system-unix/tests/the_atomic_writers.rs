//! Concurrent publication through the public filesystem contract.
#![cfg(unix)]

use console_operating_system_atomic_writes::{LocalFiles, Unwritten, filesystem, read_bytes, whole};
use console_operating_system_temporary_directories::{LocalTemporaryDirectories, private};
use std::error::Error;
use std::io;
use std::path::Path;

#[test]
fn two_writers_at_once_each_leave_a_whole_file() -> Result<(), Box<dyn Error>> {
  let temporary = LocalTemporaryDirectories::run(private("concurrent-writers"))?;
  let here = LocalFiles::run(filesystem::canonicalize(&temporary))?;
  let at = here.join("thing");
  let long = vec![b'a'; 1_048_576];
  let short = vec![b'b'; 1_024];
  LocalFiles::run(whole(&at, &short))?;

  std::thread::scope(|scope| {
    let one = scope.spawn(|| repeat_write(&at, &long));
    let two = scope.spawn(|| repeat_write(&at, &short));
    check_whole_reads(&at, &long, &short)?;
    finish_writers([one, two])
  })
}

fn repeat_write(at: &Path, bytes: &[u8]) -> Result<(), Unwritten> {
  for _ in 0..50 {
    LocalFiles::run(whole(at, bytes))?;
  }

  Ok(())
}

fn check_whole_reads(at: &Path, long: &[u8], short: &[u8]) -> io::Result<()> {
  for _ in 0..100 {
    let held = LocalFiles::run(read_bytes(at))?;
    assert!(
      [long, short].contains(&held.as_slice()),
      "a write came back torn, {} bytes",
      held.len()
    );
  }

  Ok(())
}

fn finish_writers(
  writers: [std::thread::ScopedJoinHandle<'_, Result<(), Unwritten>>; 2],
) -> Result<(), Box<dyn Error>> {
  for writer in writers {
    let written = console_program_lifetime::threads::join_scoped_within(
      writer,
      console_core_time::Duration::from_secs(30),
    )
    .map_err(|_panicked| io::Error::other("writer thread panicked"))?;
    written?;
  }

  Ok(())
}
