//! Read framed child output while observing a Linux wakeup descriptor.

use std::io::{BufReader, Read};
use std::os::fd::{AsFd, BorrowedFd};
use std::time::Duration;

use console_core_bounded_reads::{Line, LinePart, ReadError};

use crate::Effect;

#[doc = "Read one line from an exclusively owned child pipe, waking on stop during idle reads and partial lines."]
#[must_use]
pub fn read_line_until<Reader: AsFd + Read, Dependency: crate::latch::Wakeups>(
  input: &mut BufReader<Reader>,
  frame: &mut Line,
  stopped: BorrowedFd<'_>,
) -> impl Effect<crate::unix_stream::Transfer<LinePart>, ReadError, Dependency> {
  move |wakeups: &mut Dependency| read_line_with(input, frame, stopped, wakeups)
}

fn read_line_with<Reader: AsFd + Read>(
  input: &mut BufReader<Reader>,
  frame: &mut Line,
  stopped: BorrowedFd<'_>,
  wakeups: &mut impl crate::latch::Wakeups,
) -> Result<crate::unix_stream::Transfer<LinePart>, ReadError> {
  use crate::latch::{Ready, wait};
  use crate::unix_stream::Transfer;

  let Ok(()) = frame.clear();

  #[cfg_attr(
    dylint_lib = "explicit054_no_loop",
    expect(
      explicit054_no_loop,
      reason = "each read ends the frame or spends some of its finite byte budget"
    )
  )]
  loop {
    let (descriptor, timeout) = match input.buffer().is_empty().then_some(()) {
      Some(()) => (Some(input.get_ref().as_fd()), None),
      None => (None, Some(Duration::ZERO)),
    };
    let ready = wait(stopped, descriptor, timeout)
      .run(wakeups)
      .map_err(ReadError::Io)?;

    match ready {
      Ready::Stopped => return Ok(Transfer::Interrupted),
      Ready::Readable | Ready::Elapsed => {}
    }

    let part = console_core_bounded_reads::Effect::run(frame.read_part(), input)?;

    match part {
      LinePart::Partial => {}
      LinePart::Complete | LinePart::End => return Ok(Transfer::Complete(part)),
    }
  }
}
