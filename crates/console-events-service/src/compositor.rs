//! Scoped compositor subscriptions backed by a nonblocking Unix socket.

use console_operating_system::unix_stream::LocalSocket;
use std::fmt;
use std::future::ready;
use std::io;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::Arc;

use console_core_bounded_reads::ReadError;
use console_core_effect::async_effect::AsyncClock;
use console_core_effect::{
  Audience, Cause, Classification, Classified, Effect, Exit, LiveClock, Recovery, Runtime,
  Schedule, Supervisor, WorkerEvent,
};
use console_core_iteration::{Step, iterate_async};
use console_core_never::Never;
use console_core_reconnect::{FIRST, LONGEST, STOOD};
use console_core_synchronization::nonpoison::Mutex;
use console_operating_system::unix_stream::connect_nonblocking;
use console_program_contract::EventGroup;

use crate::serving::Publisher;
use crate::sources::{self, Worker};

use console_events_transport::{self, FrameError, Frames, Readiness};
const MAX_RESTARTS: u32 = 8;

#[derive(Debug)]
enum CompositorError {
  Locating(io::Error),
  Opening(PathBuf, io::Error),
  Reading(ReadError),
  Closed,
  Waiting(io::Error),
}

impl fmt::Display for CompositorError {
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

impl std::error::Error for CompositorError {}

impl Classified for CompositorError {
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

impl From<CompositorError> for io::Error {
  fn from(fault: CompositorError) -> Self {
    let kind = match &fault {
      CompositorError::Locating(_) => io::ErrorKind::InvalidInput,
      CompositorError::Opening(_, source)
      | CompositorError::Reading(ReadError::Io(source))
      | CompositorError::Waiting(source) => source.kind(),
      CompositorError::Closed => io::ErrorKind::UnexpectedEof,
      CompositorError::Reading(ReadError::TooLong { .. } | ReadError::NotUtf8(_)) => {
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

fn connection<E>(
  at: impl Fn() -> Result<PathBuf, E> + Send + Sync + 'static,
) -> Effect<UnixStream, CompositorError>
where
  E: Into<Box<dyn std::error::Error + Send + Sync>>,
{
  Effect::from_sync(move |_| {
    at()
      .map_err(|why| CompositorError::Locating(io::Error::other(why)))
      .and_then(|path| {
        let connected = console_operating_system::Effect::run(
          connect_nonblocking(&path),
          &mut LocalSocket,
        );

        connected.map_err(|fault| CompositorError::Opening(path, fault))
      })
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
  open: Effect<UnixStream, CompositorError>,
  say: Publisher,
  io: Arc<Readiness>,
  observe: impl Fn(WorkerEvent<'_, CompositorError>) -> Result<(), Never> + Send + Sync + 'static,
) -> io::Result<Worker> {
  let input = Arc::clone(&io);
  let make = move |stopped: Arc<std::os::fd::OwnedFd>| {
    let checked = Effect::from_exit(move |_| {
      let exit = match sources::check_stop(&stopped) {
        Ok(()) => Exit::Success(()),
        Err(cause) => {
          let Ok(fault) = cause.map_error(CompositorError::Waiting);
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
    policy.boot(checked, move |socket| stream(socket, &say, &input), observe)
  };
  let (stop, run) = console_events_transport::worker(runtime, io, make, CompositorError::Waiting)?;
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
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the scoped relay and its current socket reader share only the readiness registration. The socket has one owner"
  )
)]
fn stream(
  socket: UnixStream,
  say: &Publisher,
  readiness: &Arc<Readiness>,
) -> Effect<(), CompositorError> {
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
) -> Result<(), CompositorError> {
  use console_compositor::socket::Connection;
  let Ok(native) = console_compositor::LocalCompositor::default().native_control();

  match native {
    Some(endpoint) => return forward_native(socket, say, readiness, clock, &endpoint).await,
    None => {}
  }

  forward_continued(socket, say, readiness, clock).await
}

impl From<FrameError> for CompositorError {
  fn from(fault: FrameError) -> Self {
    match fault {
      FrameError::Reading(read) => Self::Reading(read),
      FrameError::Waiting(wait) => Self::Waiting(wait),
    }
  }
}

async fn forward_continued(
  socket: &UnixStream,
  say: &Publisher,
  readiness: &Readiness,
  clock: &AsyncClock,
) -> Result<(), CompositorError> {
  let Ok(input) = Frames::new(socket, sources::SOURCE_FRAME_BYTES);

  iterate_async(input, |mut frames| async move {
    let received = frames
      .read(readiness, clock, None)
      .await
      .map_err(CompositorError::from)?;
    let frame = received.ok_or(CompositorError::Closed)?;
    let Ok(change) = sources::line_change(EventGroup::Compositor, frame);

    Ok(match say.send_async(change).await {
      Ok(()) => Step::Again(frames),
      Err(std::sync::mpsc::SendError(_undelivered)) => Step::Halt(()),
    })
  })
  .await
}

async fn forward_native(
  socket: &UnixStream,
  say: &Publisher,
  readiness: &Readiness,
  clock: &AsyncClock,
  endpoint: &std::path::Path,
) -> Result<(), CompositorError> {
  use console_compositor::native::{Changes, WorkspaceUpdate, read_update};
  use console_operating_system_descriptors::registrations::Direction;

  iterate_async(Changes::default(), |mut changes| async move {
    console_events_transport::ready_before(socket, readiness, clock, Direction::Read, None)
      .await
      .map_err(CompositorError::Waiting)?;
    let update = console_compositor::native::run_shared(read_update(), socket)
      .map_err(|fault| CompositorError::Reading(ReadError::Io(fault)))?;

    match update {
      WorkspaceUpdate::Disconnected => return Err(CompositorError::Closed),
      WorkspaceUpdate::Pending => return Ok(Step::Again(changes)),
      WorkspaceUpdate::Modified => {}
    }

    let updates = changes
      .refresh(endpoint)
      .map_err(|fault| CompositorError::Reading(ReadError::Io(io::Error::other(fault))))?;

    for text in updates {
      let change = console_program_contract::Change {
        event_group: EventGroup::Compositor,
        text,
      };

      match say.send_async(change).await {
        Ok(()) => {}
        Err(std::sync::mpsc::SendError(_undelivered)) => return Ok(Step::Halt(())),
      }
    }

    Ok(Step::Again(changes))
  })
  .await
}

fn report(event: WorkerEvent<'_, CompositorError>) -> Result<(), Never> {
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
