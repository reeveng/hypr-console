//! Shared frames can keep arriving without contacting QEMU. Watch its exit
//! descriptor alongside the viewer pipe, including between buffered requests.
use super::Result;
use console_core_bounded_reads::{Line, LineEnding, LinePart};
use console_core_iteration::{Step, iterate};
use console_operating_system::latch::LocalWakeups;
use console_operating_system::program_lifetime::read_line_until;
use console_operating_system::unix_stream::Transfer;
use std::io::{BufReader, Read};
use std::os::fd::{AsFd, BorrowedFd};

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Closed {
  Guest,
  Viewer,
}

pub(super) fn relay(
  output: impl AsFd + Read,
  exited: BorrowedFd<'_>,
  respond: impl FnMut(&str) -> Result<()>,
) -> Result<Closed> {
  let Ok(frame) = Line::new(1024, LineEnding::Required);
  let start = (BufReader::new(output), frame, respond);
  iterate(start, |(mut input, mut line, mut handle)| {
    let read = LocalWakeups::run(read_line_until(&mut input, &mut line, exited));
    Ok(match read {
      Ok(Transfer::Interrupted) => Step::Halt(Ok(Closed::Guest)),
      Ok(Transfer::Complete(LinePart::End)) => Step::Halt(Ok(Closed::Viewer)),
      Ok(Transfer::Complete(LinePart::Partial)) => Step::Halt(Err("partial viewer event".into())),
      Ok(Transfer::Complete(LinePart::Complete)) => {
        let Ok(bytes) = line.bytes();
        let message = std::str::from_utf8(bytes).map_err(super::Failure::from);

        match message.and_then(&mut handle) {
          Ok(()) => Step::Again((input, line, handle)),
          Err(fault) => Step::Halt(Err(fault)),
        }
      }
      Err(fault) => Step::Halt(Err(super::Failure::from(fault))),
    })
  })?
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::io::{Write, pipe};

  #[test]
  fn guest_exit_preempts_even_buffered_viewer_input() -> Result<()> {
    let (exited, mut guest) = pipe()?;
    let (output, mut viewer) = pipe()?;
    viewer.write_all(b"frame bands\nkey 65 0\n")?;
    drop(viewer);
    let mut handled = Vec::new();
    let end = relay(output, exited.as_fd(), |message| {
      handled.push(message.to_owned());
      guest.write_all(b"x")?;
      Ok(())
    })?;
    assert_eq!(end, Closed::Guest);
    assert_eq!(handled, ["frame bands"]);
    Ok(())
  }

  #[test]
  fn viewer_close_and_truncated_input_have_distinct_outcomes() -> Result<()> {
    let (exited, _guest) = pipe()?;
    let (output, viewer) = pipe()?;
    drop(viewer);
    let end = relay(output, exited.as_fd(), |_| Ok(()))?;
    assert_eq!(end, Closed::Viewer);
    let (output, mut viewer) = pipe()?;
    viewer.write_all(b"key 65 0")?;
    drop(viewer);
    assert!(relay(output, exited.as_fd(), |_| Ok(())).is_err());
    Ok(())
  }
}
