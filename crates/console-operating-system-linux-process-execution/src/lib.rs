//! Low-level Linux child operations. Keep these below the sandbox launcher,
//! which uses the bounded command API to run external programs.

#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]

pub use console_operating_system_unix_processes::{
  ExitWatch, executable, pipe, replace, search_path, timed_input,
};
use rustix::process::{Pid, PidfdFlags, pidfd_open};
use std::io;
use std::num::NonZeroI32;
use std::os::fd::OwnedFd;

fn native_pid(process: NonZeroI32) -> io::Result<Pid> {
  match process.get() {
    1.. => {
      Pid::from_raw(process.get()).ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))
    }
    ..=0 => Err(io::Error::from(io::ErrorKind::InvalidInput)),
  }
}

pub fn require_live(process: NonZeroI32) -> io::Result<()> {
  let pid = native_pid(process)?;
  rustix::process::test_kill_process(pid).map_err(io::Error::from)
}

pub fn observe_exit(process: NonZeroI32) -> io::Result<OwnedFd> {
  let pid = native_pid(process)?;
  pidfd_open(pid, PidfdFlags::empty()).map_err(io::Error::from)
}

#[doc = "A pidfd wakes the waiter after pipe EOF. The child handle still owns status and reaping."]
pub fn watch_exit(child: u32) -> io::Result<ExitWatch> {
  let process = match i32::try_from(child).map(NonZeroI32::new) {
    Ok(Some(process)) => process,
    Ok(None) => return Ok(ExitWatch::Polling),
    Err(_outside_pid_range) => return Ok(ExitWatch::Polling),
  };

  observe_exit(process).map(ExitWatch::Descriptor)
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_time::Duration;
  use pipe::{LocalPipes, PipeService, TimedPipe};
  use rustix::io::{Errno, write};
  use rustix::pipe::{PipeFlags, pipe_with};
  use std::os::fd::AsFd;

  const WAIT: Duration = Duration::from_millis(20);

  #[test]
  fn an_invalid_child_number_never_opens_a_descriptor() {
    for number in [0, u32::MAX] {
      assert!(matches!(watch_exit(number), Ok(ExitWatch::Polling)));
    }
  }

  #[test]
  fn negative_numbers_cannot_select_a_process_group() {
    let group = NonZeroI32::MIN;
    assert_eq!(
      observe_exit(group).map(drop).map_err(|fault| fault.kind()),
      Err(io::ErrorKind::InvalidInput)
    );
    assert_eq!(
      require_live(group).map_err(|fault| fault.kind()),
      Err(io::ErrorKind::InvalidInput)
    );
  }

  fn fill_pipe(output: &OwnedFd) -> io::Result<(TimedPipe, Vec<u8>)> {
    let size = rustix::pipe::fcntl_getpipe_size(output).map(u32::try_from)?;
    let capacity = size.map_err(io::Error::other)?;
    let copy = output.try_clone()?;
    let writer = LocalPipes::run(TimedPipe::new(copy))?;
    let bytes = (0..capacity).map(|_| b'a').collect::<Vec<_>>();
    let written = LocalPipes::run(writer.write_some(&bytes, WAIT))?;
    assert_eq!(written, capacity);
    Ok((writer, bytes))
  }

  #[test]
  fn a_full_child_pipe_returns_control_and_resumes_in_order() -> io::Result<()> {
    let (reader, output) = pipe_with(PipeFlags::CLOEXEC)?;
    let (writer, bytes) = fill_pipe(&output)?;
    assert_eq!(write(&output, b"b"), Err(Errno::AGAIN));
    assert_eq!(
      LocalPipes::run(writer.write_some(b"b", WAIT)).map_err(|fault| fault.kind()),
      Err(io::ErrorKind::TimedOut)
    );

    let mut drained = vec![0; bytes.len()];
    assert_eq!(
      rustix::io::read(&reader, drained.as_mut_slice()),
      Ok(bytes.len())
    );
    assert_eq!(drained, bytes);

    let resumed = LocalPipes::run(writer.write_some(b"bc", WAIT))?;

    assert_eq!(resumed, 2);

    let mut last = [0; 2];
    let _bytes_read = rustix::io::read(&reader, &mut last)?;

    assert_eq!(&last, b"bc");

    drop(reader);
    LocalPipes.wait_writable(output.as_fd(), Duration::from_secs(2))?;

    assert_eq!(
      LocalPipes::run(writer.write_some(b"z", WAIT)).map_err(|fault| fault.kind()),
      Err(io::ErrorKind::BrokenPipe)
    );

    Ok(())
  }
}
