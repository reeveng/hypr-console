//! A single short response for a child that may echo its prompt or input.
//! Keep it separate from the command used for progress, logs and retries.

use crate::Effect;
use console_core_arithmetic::WithinLimitsAdd;
use console_core_never::Never;
use std::io::{self, IsTerminal, Write};
use std::process::{Command, ExitStatus, Stdio};

#[doc = "Fits in an empty pipe even at the POSIX minimum, including the newline."]
const MAX_BYTES: u16 = 256;

#[derive(Clone)]
pub struct PrivateLine(Vec<u8>);

impl Drop for PrivateLine {
  fn drop(&mut self) {
    self.0.fill(0);
  }
}

impl PrivateLine {
  pub fn new(text: &str) -> Result<Self, Never> {
    Ok(Self(text.as_bytes().to_vec()))
  }

  pub fn from_pipe() -> io::Result<Self> {
    let input = io::stdin();
    (!input.is_terminal()).then_some(()).ok_or_else(|| {
      io::Error::other("Pipe the password from a private source or use Settings")
    })?;

    cfg_select! {
      unix => {
        use std::os::fd::AsFd;
        let locked = input.lock();
        Self::from_descriptor(locked.as_fd(), crate::commands::COMMAND_TIMEOUT)
      }
      _ => {
        use std::io::Read;
        let mut bytes = input.lock().bytes();
        Self::read(move || bytes.next().transpose())
      }
    }
  }

  #[cfg(unix)]
  fn from_descriptor(
    input: std::os::fd::BorrowedFd<'_>,
    patience: console_core_time::Duration,
  ) -> io::Result<Self> {
    use crate::pipe::{LocalPipes, PipeService};
    let Ok(start) = crate::commands::monotonic_now();
    let deadline = start
      .checked_add(patience)
      .ok_or(io::ErrorKind::InvalidInput)?;

    let read_byte = || {
      let Ok(now) = crate::commands::monotonic_now();
      let remaining = deadline
        .checked_duration_since(now)
        .ok_or(io::ErrorKind::TimedOut)?;
      LocalPipes.wait_readable(input, remaining)?;
      let mut byte = [0];
      let count = LocalPipes.read(input, &mut byte)?;
      let [value] = byte;
      Ok((count != 0).then_some(value))
    };
    Self::read(read_byte)
  }

  fn read(mut next: impl FnMut() -> io::Result<Option<u8>>) -> io::Result<Self> {
    let mut line = Self(Vec::new());

    for _ in 0..MAX_BYTES.within_limits_add(2) {
      let byte = next()?;

      match byte {
        Some(b'\n') => {
          let Ok(()) = line.strip_carriage_return();
          break;
        }
        Some(value) => line.0.push(value),
        None => break,
      }
    }

    line.validate().map(|()| line)
  }

  fn strip_carriage_return(&mut self) -> Result<(), Never> {
    match self.0.last() {
      Some(b'\r') => {
        self.0.pop();
      }
      Some(_) | None => {}
    }

    Ok(())
  }

  fn validate(&self) -> io::Result<()> {
    let length = u16::try_from(self.0.len()).map_err(|_too_long| io::ErrorKind::InvalidInput)?;
    let valid = matches!(
      (length, self.0.iter().any(u8::is_ascii_control)),
      (1..=MAX_BYTES, false)
    );
    valid.then_some(()).ok_or_else(|| {
      io::Error::new(
        io::ErrorKind::InvalidInput,
        "Expected one short line without control characters",
      )
    })
  }

  pub fn attach(self, command: &mut Command) -> io::Result<()> {
    self.validate()?;
    let (reader, mut writer) = io::pipe()?;
    writer.write_all(&self.0)?;
    writer.write_all(b"\n")?;
    drop(writer);
    command
      .stdin(reader)
      .stdout(Stdio::null())
      .stderr(Stdio::null());
    Ok(())
  }

  pub fn run(self, command: &mut Command) -> io::Result<ExitStatus> {
    self.attach(command)?;
    crate::wait_for_exit().run(command)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn read(bytes: &[u8]) -> io::Result<PrivateLine> {
    let mut source = bytes.iter().copied();
    PrivateLine::read(move || Ok(source.next()))
  }

  #[test]
  fn the_limit_excludes_the_line_ending() -> io::Result<()> {
    let mut bytes = vec![b'x'; 256];
    bytes.extend_from_slice(b"\r\n");
    let line = read(&bytes)?;
    assert_eq!(line.0, [b'x'; 256]);
    assert!(matches!(read(b"abc\r"), Err(fault) if fault.kind() == io::ErrorKind::InvalidInput));
    Ok(())
  }

  #[cfg(unix)]
  #[test]
  fn a_partial_line_cannot_hold_the_reader_open() -> io::Result<()> {
    use console_core_time::Duration;
    use std::os::fd::AsFd;
    let (reader, mut writer) = io::pipe()?;
    writer.write_all(b"open")?;
    let result = PrivateLine::from_descriptor(reader.as_fd(), Duration::from_millis(20));
    assert!(matches!(result, Err(fault) if fault.kind() == io::ErrorKind::TimedOut));
    Ok(())
  }

  #[test]
  fn one_line_preserves_spaces_and_rejects_control_sequences() -> io::Result<()> {
    let input = read(b"  secret phrase  \r\nextra\n")?;
    assert_eq!(input.0, b"  secret phrase  ");

    for text in ["", "a\nb", "a\rb", "a\0b", "a\x1bb", &"x".repeat(257)] {
      let Ok(line) = PrivateLine::new(text);
      assert!(
        matches!(line.validate(), Err(fault) if fault.kind() == io::ErrorKind::InvalidInput)
      );
    }

    assert!(
      matches!(read(&[b'x'; 260]), Err(fault) if fault.kind() == io::ErrorKind::InvalidInput)
    );
    Ok(())
  }
}
