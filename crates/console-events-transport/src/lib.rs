//! The Unix socket driver used by the scoped compositor and workspace feeds.

use console_core_application_programming_interface_compatibility::NativeSize;
use console_core_time::DurationArithmetic;
use console_operating_system_descriptors::{IoCondition, classify_io};
mod readiness;

use console_core_time::Duration;
use std::cmp::Ordering;
use std::fs::File;
use std::future::{Future, poll_fn, ready};
use std::io::{self, BufReader, Read};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::task::Poll;

use console_core_bounded_reads::{Line, LineEnding, LinePart, ReadError};
use console_core_effect::async_effect::{AsyncClock, Running};
use console_core_effect::{Cause, Effect, Exit, Runtime};
use console_core_iteration::{Step, iterate_async};
use console_core_never::Never;
use console_core_synchronization::nonpoison::Mutex;
use console_operating_system::latch::{self, Ready};
use console_operating_system_descriptors::registrations::Direction;

use readiness::Ended;
pub use readiness::Readiness;

pub const FRAME_TIME: Duration = Duration::from_secs(1);

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the scoped socket driver and effect share a stop descriptor and readiness registration while the effect runs"
  )
)]
pub fn worker<E>(
  runtime: Runtime,
  readiness: Arc<Readiness>,
  make: impl FnOnce(Arc<OwnedFd>) -> Effect<(), E>,
  error: impl Fn(io::Error) -> E + Send + 'static,
) -> io::Result<(File, impl FnOnce() -> Exit<(), E> + Send + 'static)>
where
  E: Send + 'static,
{
  let stop = latch::LocalWakeups::run(latch::pipe())?;
  let stopped = Arc::new(stop.waiting);
  let done = latch::LocalWakeups::run(latch::pipe())?;
  let completed = Mutex::new(Some(done.saying));
  let work = make(Arc::clone(&stopped)).fork_join().on_exit(move |_| {
    drop(completed.lock().take());
    ready(Ok(()))
  });

  let run = move || {
    let running = match start_worker(&stopped, &runtime, work, &error) {
      Ok(running) => running,
      Err(cause) => return Exit::Failure(cause),
    };
    let ended = readiness.wait(&stopped, &done.waiting);
    let Ok(exit) = finish_worker(running, ended, error);
    exit
  };

  Ok((stop.saying, run))
}

fn start_worker<E: Send + 'static>(
  stopped: &OwnedFd,
  runtime: &Runtime,
  work: Effect<(), E>,
  error: &impl Fn(io::Error) -> E,
) -> Result<Running<(), E>, Cause<E>> {
  check_stop(stopped).map_err(|cause| {
    let Ok(fault) = cause.map_error(error);
    fault
  })?;
  runtime
    .start(work, ())
    .map_err(|fault| Cause::Fail(error(fault)))
}

fn finish_worker<E>(
  running: Running<(), E>,
  ended: io::Result<Ended>,
  error: impl Fn(io::Error) -> E,
) -> Result<Exit<(), E>, Never> {
  let failed = match ended {
    Ok(Ended::Finished) => None,
    Ok(Ended::Stopped) => {
      let Ok(()) = running.interrupt();
      None
    }
    Err(fault) => {
      let Ok(()) = running.interrupt();
      Some(error(fault))
    }
  };

  worker_exit(failed, running.wait())
}

pub fn check_stop(stopped: &OwnedFd) -> Result<(), Cause<io::Error>> {
  let ready = latch::LocalWakeups::run(latch::wait(stopped.as_fd(), None, Some(Duration::ZERO)))
    .map_err(Cause::Fail)?;

  match ready {
    Ready::Elapsed | Ready::Readable => Ok(()),
    Ready::Stopped => Err(Cause::Interrupt),
  }
}

fn worker_exit<E>(failed: Option<E>, exit: Exit<(), E>) -> Result<Exit<(), E>, Never> {
  Ok(match (failed, exit) {
    (None, outcome) => outcome,
    (Some(fault), Exit::Success(()) | Exit::Failure(Cause::Interrupt)) => {
      Exit::Failure(Cause::Fail(fault))
    }
    (Some(fault), Exit::Failure(cause)) => Exit::Failure(Cause::Sequential(
      Box::new(Cause::Fail(fault)),
      Box::new(cause),
    )),
  })
}

pub async fn ready_before(
  socket: &UnixStream,
  readiness: &Readiness,
  clock: &AsyncClock,
  interest: Direction,
  deadline: Option<Duration>,
) -> io::Result<()> {
  let end = match deadline {
    Some(end) => end,
    None => return readiness.wait_for(socket, interest).await,
  };

  let mut timer = std::pin::pin!(clock.sleep_until(end));
  let mut waiting = std::pin::pin!(readiness.wait_for(socket, interest));

  poll_fn(move |cx| match timer.as_mut().poll(cx) {
    Poll::Ready(Ok(())) => Poll::Ready(Err(io::Error::from(io::ErrorKind::TimedOut))),
    Poll::Pending => waiting.as_mut().poll(cx),
  })
  .await
}

pub async fn write(
  socket: &UnixStream,
  bytes: &[u8],
  readiness: &Readiness,
  clock: &AsyncClock,
  deadline: Duration,
) -> io::Result<()> {
  iterate_async(bytes, |pending| async move {
    let action = write_part(socket, pending, clock, deadline)?;

    match action {
      Write::Complete => Ok(Step::Halt(())),
      Write::Retry(remaining) => Ok(Step::Again(remaining)),
      Write::Wait => {
        ready_before(socket, readiness, clock, Direction::Write, Some(deadline)).await?;
        Ok(Step::Again(pending))
      }
    }
  })
  .await
}

enum Write<'a> {
  Complete,
  Retry(&'a [u8]),
  Wait,
}

fn check_deadline(clock: &AsyncClock, deadline: Option<Duration>) -> io::Result<()> {
  match deadline.map(|end| {
    let Ok(now) = clock.elapsed();
    now.cmp(&end)
  }) {
    Some(Ordering::Equal | Ordering::Greater) => Err(io::Error::from(io::ErrorKind::TimedOut)),
    Some(Ordering::Less) | None => Ok(()),
  }
}

fn write_part<'a>(
  socket: &UnixStream,
  pending: &'a [u8],
  clock: &AsyncClock,
  deadline: Duration,
) -> io::Result<Write<'a>> {
  match pending {
    [] => return Ok(Write::Complete),
    [_, ..] => {}
  }

  check_deadline(clock, Some(deadline))?;
  let progress =
    console_operating_system_descriptors::write_available(socket, pending).and_then(|count| {
      pending
        .split_at_checked(count)
        .ok_or_else(|| io::Error::from(io::ErrorKind::Other))
    });
  Write::after(pending, progress)
}

impl<'a> Write<'a> {
  fn after(pending: &'a [u8], progress: io::Result<(&[u8], &'a [u8])>) -> io::Result<Self> {
    match classify_io(progress) {
      Ok(([], _)) => Err(io::Error::from(io::ErrorKind::WriteZero)),
      Ok(([_, ..], remaining)) => Ok(Self::Retry(remaining)),
      Err((IoCondition::WouldBlock, _wouldblock)) => Ok(Self::Wait),
      Err((IoCondition::Interrupted, _interrupted)) => Ok(Self::Retry(pending)),
      Err((IoCondition::Other, fault)) => Err(fault),
    }
  }
}

pub enum FrameError {
  Reading(ReadError),
  Waiting(io::Error),
}

struct Reader<'a>(&'a UnixStream);

impl Read for Reader<'_> {
  fn read(&mut self, bytes: &mut [u8]) -> io::Result<NativeSize> {
    console_operating_system_descriptors::read_available(self.0, bytes)
  }
}

pub struct Frames<'a> {
  input: BufReader<Reader<'a>>,
  frame: Line,
}

impl<'a> Frames<'a> {
  pub fn new(socket: &'a UnixStream, limit: u32) -> Result<Self, Never> {
    let Ok(frame) = Line::new(limit, LineEnding::Required);
    Ok(Self {
      input: BufReader::new(Reader(socket)),
      frame,
    })
  }

  pub async fn read(
    &mut self,
    readiness: &Readiness,
    clock: &AsyncClock,
    deadline: Option<Duration>,
  ) -> Result<Option<&Line>, FrameError> {
    let Ok(()) = self.frame.clear();

    iterate_async((self, deadline), |(frames, until)| async move {
      check_deadline(clock, until).map_err(|fault| FrameError::Reading(ReadError::Io(fault)))?;

      match console_core_bounded_reads::Effect::run(frames.frame.read_part(), &mut frames.input) {
        Ok(LinePart::Complete) => Ok(Step::Halt(Some(&frames.frame))),
        Ok(LinePart::End) => Ok(Step::Halt(None)),
        Ok(LinePart::Partial) => {
          let end = until.or_else(|| {
            let Ok(now) = clock.elapsed();
            Some(now.within_limits_add(FRAME_TIME))
          });
          Ok(Step::Again((frames, end)))
        }
        Err(fault) => frames
          .recover(fault, readiness, clock, until)
          .await
          .map(|()| Step::Again((frames, until))),
      }
    })
    .await
  }

  async fn recover(
    &mut self,
    fault: ReadError,
    readiness: &Readiness,
    clock: &AsyncClock,
    until: Option<Duration>,
  ) -> Result<(), FrameError> {
    let condition = match &fault {
      ReadError::Io(error) => IoCondition::from(error.kind()),
      ReadError::TooLong { .. } | ReadError::NotUtf8(_) => IoCondition::Other,
    };

    match condition {
      IoCondition::Interrupted => Ok(()),
      IoCondition::Other => Err(FrameError::Reading(fault)),
      IoCondition::WouldBlock => self.await_input(readiness, clock, until).await,
    }
  }

  async fn await_input(
    &mut self,
    readiness: &Readiness,
    clock: &AsyncClock,
    until: Option<Duration>,
  ) -> Result<(), FrameError> {
    ready_before(
      self.input.get_ref().0,
      readiness,
      clock,
      Direction::Read,
      until,
    )
    .await
    .map_err(
      |waiting| match waiting.kind().cmp(&io::ErrorKind::TimedOut) {
        Ordering::Equal => FrameError::Reading(ReadError::Io(waiting)),
        Ordering::Less | Ordering::Greater => FrameError::Waiting(waiting),
      },
    )
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn only_progress_consumes_bytes_and_only_a_blocked_write_waits() -> io::Result<()> {
    let bytes = b"abc";
    let partial = Write::after(bytes, Ok((b"a", b"bc")))?;
    assert!(matches!(partial, Write::Retry(b"bc")));
    let interrupted = Write::after(bytes, Err(io::Error::from(io::ErrorKind::Interrupted)))?;
    assert!(matches!(interrupted, Write::Retry(b"abc")));
    let blocked = Write::after(bytes, Err(io::Error::from(io::ErrorKind::WouldBlock)))?;
    assert!(matches!(blocked, Write::Wait));
    assert!(
      matches!(Write::after(bytes, Ok((b"", bytes))), Err(fault) if fault.kind() == io::ErrorKind::WriteZero)
    );
    Ok(())
  }
}
