//! The Unix socket driver used by the scoped compositor and workspace feeds.

use console_operating_system_descriptors::{IoCondition, classify_io};
use console_core_time::DurationArithmetic;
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
use console_core_effect::async_effect::{AsyncClock, yield_now};
use console_core_effect::{Cause, Effect, Exit, Runtime};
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
  let work = make(Arc::clone(&stopped))
    .fork_join()
    .on_exit(move |_| {
      drop(completed.lock().take());
      ready(Ok(()))
    });

  let run = move || {
    match check_stop(&stopped) {
      Ok(()) => {}
      Err(cause) => {
        let Ok(fault) = cause.map_error(&error);
        return Exit::Failure(fault);
      }
    }

    let running = match runtime.start(work, ()) {
      Ok(running) => running,
      Err(fault) => return Exit::Failure(Cause::Fail(error(fault))),
    };
    let failed = match readiness.wait(&stopped, &done.waiting) {
      Ok(Ended::Finished) => None,
      Ok(Ended::Stopped) => {
        running.interrupt();
        None
      }
      Err(fault) => {
        running.interrupt();
        Some(error(fault))
      }
    };

    let Ok(exit) = worker_exit(failed, running.wait());
    exit
  };

  Ok((stop.saying, run))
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
    Poll::Ready(()) => Poll::Ready(Err(io::Error::from(io::ErrorKind::TimedOut))),
    Poll::Pending => waiting.as_mut().poll(cx),
  })
  .await
}

pub async fn write(
  socket: &UnixStream,
  mut bytes: &[u8],
  readiness: &Readiness,
  clock: &AsyncClock,
  deadline: Duration,
) -> io::Result<()> {
  #[cfg_attr(
    dylint_lib = "explicit054_no_loop",
    expect(
      explicit054_no_loop,
      reason = "each successful write consumes bytes and blocked writes await the socket with the original deadline"
    )
  )]
  loop {
    match bytes {
      [] => return Ok(()),
      [_, ..] => {}
    }

    match clock.elapsed().cmp(&deadline) {
      Ordering::Equal | Ordering::Greater => {
        return Err(io::Error::from(io::ErrorKind::TimedOut));
      }
      Ordering::Less => {}
    }

    match classify_io(console_operating_system_descriptors::write_available(socket, bytes)) {
      Ok(0) => return Err(io::Error::from(io::ErrorKind::WriteZero)),
      Ok(count) => {
        let remaining = bytes.get(count..).ok_or(io::ErrorKind::Other)?;
        bytes = remaining;
      }
      Err((IoCondition::WouldBlock, _wouldblock)) => {
        ready_before(socket, readiness, clock, Direction::Write, Some(deadline)).await?;
      }
      Err((IoCondition::Interrupted, _interrupted)) => {
        yield_now().await;
        continue;
      }
      Err((_condition, fault)) => return Err(fault),
    }

    yield_now().await;
  }
}

pub enum FrameError {
  Reading(ReadError),
  Waiting(io::Error),
}

struct Reader<'a>(&'a UnixStream);

impl Read for Reader<'_> {
  #[cfg_attr(
    dylint_lib = "explicit051_no_machine_width",
    expect(
      explicit051_no_machine_width,
      reason = "the Read trait and the descriptor adapter use the same native width at the borrowed buffer boundary"
    )
  )]
  fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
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
    mut deadline: Option<Duration>,
  ) -> Result<Option<&Line>, FrameError> {
    let Ok(()) = self.frame.clear();

    #[cfg_attr(
      dylint_lib = "explicit054_no_loop",
      expect(
        explicit054_no_loop,
        reason = "a frame consumes bytes up to its limit and waits for readiness using the frame deadline"
      )
    )]
    loop {
      match deadline.map(|end| clock.elapsed().cmp(&end)) {
        Some(Ordering::Equal | Ordering::Greater) => {
          let timeout = io::Error::from(io::ErrorKind::TimedOut);
          return Err(FrameError::Reading(ReadError::Io(timeout)));
        }
        Some(Ordering::Less) | None => {}
      }

      match console_core_bounded_reads::Effect::run(self.frame.read_part(), &mut self.input) {
        Ok(LinePart::Complete) => return Ok(Some(&self.frame)),
        Ok(LinePart::End) => return Ok(None),
        Ok(LinePart::Partial) => {
          deadline = deadline.or_else(|| Some(clock.elapsed().within_limits_add(FRAME_TIME)));
        }
        Err(ReadError::Io(fault)) => {
          let kind = fault.kind();
          let waits = (kind == io::ErrorKind::WouldBlock).then_some(());
          let interrupted = (kind == io::ErrorKind::Interrupted).then_some(());

          match (waits, interrupted) {
            (Some(()), _) => {
              ready_before(
                self.input.get_ref().0,
                readiness,
                clock,
                Direction::Read,
                deadline,
              )
              .await
              .map_err(|waiting| {
                match waiting.kind().cmp(&io::ErrorKind::TimedOut) {
                  Ordering::Equal => FrameError::Reading(ReadError::Io(waiting)),
                  Ordering::Less | Ordering::Greater => FrameError::Waiting(waiting),
                }
              })?;
            }
            (None, Some(())) => {
              yield_now().await;
              continue;
            }
            (None, None) => return Err(FrameError::Reading(ReadError::Io(fault))),
          }
        }
        Err(fault @ (ReadError::TooLong { .. } | ReadError::NotUtf8(_))) => {
          return Err(FrameError::Reading(fault));
        }
      }

      yield_now().await;
    }
  }
}
