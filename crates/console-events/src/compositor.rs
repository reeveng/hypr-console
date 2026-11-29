//! Scoped compositor subscriptions backed by a nonblocking Unix socket.

use std::fmt;
use std::future::ready;
use std::io;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::Arc;

use console_core_bounded_reads::ReadError;
use console_core_effect::async_effect::{AsyncClock, yield_now};
use console_core_effect::{
  Audience, Cause, Classification, Classified, Effect, Exit, LiveClock, Recovery, Runtime,
  Schedule, Supervisor, WorkerEvent,
};
use console_core_never::Never;
use console_core_reconnect::{FIRST, LONGEST, STOOD};
use console_core_synchronization::nonpoison::Mutex;
use console_operating_system_linux::unix_stream::connect_nonblocking;
use console_program_contract::EventGroup;

use crate::serving::Publisher;
use crate::sources::{self, Worker};

use crate::socket_effect::{self, FrameError, Frames, Readiness};
const MAX_RESTARTS: u32 = 8;

#[derive(Debug)]
enum Fault {
  Locating(io::Error),
  Opening(PathBuf, io::Error),
  Reading(ReadError),
  Closed,
  Waiting(io::Error),
}

impl fmt::Display for Fault {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Locating(fault) => write!(to, "locating the compositor socket: {fault}"),
      Self::Opening(at, fault) => write!(to, "opening {}: {fault}", at.display()),
      Self::Reading(fault) => write!(to, "reading compositor events: {fault}"),
      Self::Closed => to.write_str("the compositor event stream closed"),
      Self::Waiting(fault) => write!(to, "waiting for stop or retry: {fault}"),
    }
  }
}

impl std::error::Error for Fault {}

impl Classified for Fault {
  fn classification(&self) -> Result<Classification, Never> {
    let Ok(recovery) = match self {
      Self::Locating(_) | Self::Waiting(_) => Ok(Recovery::Fatal),
      Self::Opening(_, fault) | Self::Reading(ReadError::Io(fault)) => crate::io_recovery(fault),
      Self::Closed | Self::Reading(ReadError::TooLong { .. } | ReadError::NotUtf8(_)) => {
        Ok(Recovery::Retryable)
      }
    };

    Ok(Classification {
      recovery,
      audience: Audience::Internal,
    })
  }
}

impl From<Fault> for io::Error {
  fn from(fault: Fault) -> Self {
    let kind = match &fault {
      Fault::Locating(_) => io::ErrorKind::InvalidInput,
      Fault::Opening(_, source)
      | Fault::Reading(ReadError::Io(source))
      | Fault::Waiting(source) => source.kind(),
      Fault::Closed => io::ErrorKind::UnexpectedEof,
      Fault::Reading(ReadError::TooLong { .. } | ReadError::NotUtf8(_)) => {
        io::ErrorKind::InvalidData
      }
    };

    Self::new(kind, fault)
  }
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the scoped event relay owns the readiness driver while its async effect holds a reference for registration"
  )
)]
pub(crate) fn start<E>(
  clock: LiveClock,
  at: impl Fn() -> Result<PathBuf, E> + Send + Sync + 'static,
  say: Publisher,
) -> io::Result<Worker>
where
  E: Into<Box<dyn std::error::Error + Send + Sync>>,
{
  let driver = Readiness::new()?;
  let readiness = Arc::new(driver);
  start_with(
    Runtime::with_live_clock(clock),
    connection(at),
    say,
    readiness,
    report,
  )
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  expect(
    explicit002_infallible_result,
    reason = "the recipe defers opening the socket and reports the typed outcome when driven"
  )
)]
fn connection<E>(
  at: impl Fn() -> Result<PathBuf, E> + Send + Sync + 'static,
) -> Effect<UnixStream, Fault>
where
  E: Into<Box<dyn std::error::Error + Send + Sync>>,
{
  Effect::from_async(move |_| {
    let opened = at()
      .map_err(|why| Fault::Locating(io::Error::other(why)))
      .and_then(|path| connect_nonblocking(&path).map_err(|fault| Fault::Opening(path, fault)));
    ready(opened)
  })
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the worker owns the kernel wait. The active effect shares its registration and stop latch during the subscription"
  )
)]
fn start_with(
  runtime: Runtime,
  open: Effect<UnixStream, Fault>,
  say: Publisher,
  io: Arc<Readiness>,
  observe: impl Fn(WorkerEvent<'_, Fault>) -> Result<(), Never> + Send + Sync + 'static,
) -> io::Result<Worker> {
  let input = Arc::clone(&io);
  let make = move |stopped: Arc<std::os::fd::OwnedFd>| {
    let checked = Effect::from_exit(move |_| {
      let exit = match sources::check_stop(&stopped) {
        Ok(()) => Exit::Success(()),
        Err(cause) => {
          let Ok(fault) = cause.map_error(Fault::Waiting);
          Exit::Failure(fault)
        }
      };
      ready(exit)
    })
    .and_then(move |()| open.clone());
    let Ok(schedule) = Schedule::exponential(FIRST, LONGEST);
    let policy = Supervisor {
      schedule,
      max_restarts: MAX_RESTARTS,
      steady_after: STOOD,
    };
    policy.supervise(checked, move |socket| stream(socket, &say, &input), observe)
  };
  let (stop, run) = socket_effect::worker(runtime, io, make, Fault::Waiting)?;
  let Ok(worker) = Worker::new(stop, move || match run() {
    Exit::Success(()) => Exit::Success(()),
    Exit::Failure(cause) => {
      let Ok(failure) = cause.map_error(io::Error::from);
      Exit::Failure(failure)
    }
  });
  Ok(worker)
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  expect(
    explicit002_infallible_result,
    reason = "the created recipe owns the connection and reports its typed exit when driven"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the scoped relay and its current socket reader share only the readiness registration. The socket has one owner"
  )
)]
fn stream(socket: UnixStream, say: &Publisher, readiness: &Arc<Readiness>) -> Effect<(), Fault> {
  let connection = Mutex::new(Some(socket));
  let publisher = say.clone();
  let reader = Arc::clone(readiness);
  Effect::timed(move |_, clock| {
    let acquired = connection.lock().take();
    let outgoing = publisher.clone();
    let io = Arc::clone(&reader);
    async move {
      match acquired {
        Some(open) => match forward(&open, &outgoing, &io, &clock).await {
          Ok(()) => Exit::Failure(Cause::Interrupt),
          Err(fault) => Exit::Failure(Cause::Fail(fault)),
        },
        None => Exit::Failure(Cause::Die(console_core_effect::Defect::ClosedScope)),
      }
    }
  })
}

async fn forward(
  socket: &UnixStream,
  say: &Publisher,
  readiness: &Readiness,
  clock: &AsyncClock,
) -> Result<(), Fault> {
  let Ok(mut frames) = Frames::new(socket, sources::SOURCE_FRAME_BYTES);

  #[cfg_attr(
    dylint_lib = "explicit054_no_loop",
    expect(
      explicit054_no_loop,
      reason = "the async feed yields between messages and ends when the socket, publication channel, or scope closes"
    )
  )]
  loop {
    let received = frames
      .read(readiness, clock, None)
      .await
      .map_err(|fault| match fault {
        FrameError::Reading(read) => Fault::Reading(read),
        FrameError::Waiting(wait) => Fault::Waiting(wait),
      })?;
    let frame = received.ok_or(Fault::Closed)?;
    let Ok(change) = sources::line_change(EventGroup::Compositor, frame);

    match say.send_async(change).await {
      Ok(()) => {}
      Err(std::sync::mpsc::SendError(_undelivered)) => return Ok(()),
    }

    yield_now().await;
  }
}

fn report(event: WorkerEvent<'_, Fault>) -> Result<(), Never> {
  match event {
    WorkerEvent::Retrying {
      cause,
      delay,
      next_restart,
    } => {
      console_core_logging::warn!(
        "compositor source ended: {cause}; restart {next_restart} in {delay:?}"
      );
    }
    WorkerEvent::Recovered {
      restarts,
      at,
      outage,
    } => {
      console_core_logging::info!(
        "compositor source recovered after {outage:?} offline; elapsed={at:?} restarts={restarts}"
      );
    }
    WorkerEvent::Stopped {
      exit,
      restarts,
      reason,
    } => match exit {
      Exit::Success(()) | Exit::Failure(Cause::Interrupt) => {
        console_core_logging::info!("compositor source stopped: {reason:?}; restarts={restarts}");
      }
      Exit::Failure(cause) => {
        console_core_logging::error!(
          "compositor source stopped: {reason:?}; restarts={restarts}; {cause}"
        );
      }
    },
  }

  Ok(())
}

#[cfg(test)]
mod tests;
