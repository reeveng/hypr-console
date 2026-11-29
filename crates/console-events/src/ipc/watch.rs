//! The workspace subscription and its socket lifetime.

use std::fs::File;
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use console_core_bounded_reads::ReadError;
use console_core_effect::async_effect::{AsyncClock, yield_now};
use console_core_effect::{Cause, Effect, Exit, Fiber, LiveClock, Runtime, ScopeStatus};
use console_core_never::Never;
use console_core_synchronization::nonpoison::Mutex;
use console_operating_system_linux::unix_stream::connect_nonblocking;
use rustix::io::Errno;

use super::{
  Direction, Error, REPLY_BYTES, Reply, Request, Trace, Workspace, decode_reply, reply_for,
  request_span, trace_clock, trace_line, workspace_reply,
};
use crate::socket_effect::{self, FrameError, Frames, Readiness};

const HANDSHAKE_TIME: Duration = Duration::from_millis(150);

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the watch handle consumes a single published workspace from the live feed"
  )
)]
pub struct Watch {
  current: Arc<Mutex<Option<Workspace>>>,
  scope: Fiber<File, (), Error>,
}

impl Watch {
  pub fn session(waking: File, trace: Trace) -> Result<Self, Error> {
    let Ok(clock) = LiveClock::started();
    Self::session_with_clock(waking, trace, clock)
  }

  pub fn session_with_clock(waking: File, trace: Trace, clock: LiveClock) -> Result<Self, Error> {
    let at = crate::place::socket().map_err(|_| Error::Session)?;
    Self::at(&at, waking, trace, clock)
  }

  pub fn at(at: &Path, waking: File, trace: Trace, clock: LiveClock) -> Result<Self, Error> {
    Self::at_with_runtime(at, waking, trace, Runtime::with_live_clock(clock))
  }

  #[doc = "Start a workspace subscription using the supplied effect runtime."]
  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "the readiness registration is shared by the scoped driver and the active feed"
    )
  )]
  pub fn at_with_runtime(
    at: &Path,
    waking: File,
    trace: Trace,
    runtime: Runtime,
  ) -> Result<Self, Error> {
    let path = at.to_path_buf();
    let driver = Readiness::new()?;
    let readiness = Arc::new(driver);
    Self::start(runtime, waking, trace, readiness, move || {
      connect_nonblocking(&path).map_err(Error::from)
    })
  }

  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "the watch and scoped driver share a single publication slot and readiness registration"
    )
  )]
  fn start<Open>(
    runtime: Runtime,
    waking: File,
    trace: Trace,
    readiness: Arc<Readiness>,
    open: Open,
  ) -> Result<Self, Error>
  where
    Open: Fn() -> Result<UnixStream, Error> + Send + Sync + 'static,
  {
    let current = Arc::new(Mutex::new(None));
    let slot = Arc::clone(&current);
    let io = Arc::clone(&readiness);
    let Ok(schedule) = console_core_reconnect::schedule();
    let (stop, run) = socket_effect::worker(
      runtime,
      readiness,
      move |stopped| {
        let feed = Arc::new(Feed {
          open,
          stopped,
          io,
          slot,
          waking,
          trace,
        });
        Effect::timed(move |_, clock| {
          let attempt = Arc::clone(&feed);
          async move { attempt.attempt(&clock).await }
        })
        .retry_classified(schedule)
      },
      Error::from,
    )?;
    let scope = Fiber::start(stop, run)?;
    Ok(Self { current, scope })
  }

  #[must_use]
  #[cfg_attr(
    dylint_lib = "explicit002_infallible_result",
    expect(
      explicit002_infallible_result,
      reason = "closing returns the typed exit after the active socket and its scope have cleaned up"
    )
  )]
  pub fn close(self) -> Exit<(), Error> {
    self.scope.interrupt()
  }

  pub fn take(&self) -> Result<Option<Workspace>, Never> {
    Ok(match self.current.try_lock() {
      Some(mut current) => current.take(),
      None => None,
    })
  }

  pub fn status(&self) -> Result<ScopeStatus, Never> {
    self.scope.status()
  }
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the scoped worker owns the effect and shares only its stop descriptor, readiness registration, and publication slot"
  )
)]
struct Feed<Open> {
  open: Open,
  stopped: Arc<OwnedFd>,
  io: Arc<Readiness>,
  slot: Arc<Mutex<Option<Workspace>>>,
  waking: File,
  trace: Trace,
}

impl<Open: Fn() -> Result<UnixStream, Error>> Feed<Open> {
  #[cfg_attr(
    dylint_lib = "explicit002_infallible_result",
    expect(
      explicit002_infallible_result,
      reason = "each supervised attempt returns its typed exit after publishing a failure if needed"
    )
  )]
  async fn attempt(&self, clock: &AsyncClock) -> Exit<(), Error> {
    let fault = match self.round(clock).await {
      Ok(()) => return Exit::Success(()),
      Err(Cause::Fail(fault)) => fault,
      Err(cause) => return Exit::Failure(cause),
    };

    console_core_logging::debug!("workspace feed: {fault}");

    match self.check_stop() {
      Ok(()) => {}
      Err(cause) => return Exit::Failure(cause),
    }

    match self.replace(Workspace::Stale) {
      Ok(()) => Exit::Failure(Cause::Fail(fault)),
      Err(wake) => Exit::Failure(Cause::Sequential(
        Box::new(Cause::Fail(fault)),
        Box::new(Cause::Fail(wake)),
      )),
    }
  }

  async fn round(&self, clock: &AsyncClock) -> Result<(), Cause<Error>> {
    self.check_stop()?;
    let deadline = clock.elapsed().saturating_add(HANDSHAKE_TIME);
    let socket = (self.open)().map_err(Cause::Fail)?;
    self.check_stop()?;
    let Ok(mut frames) = Frames::new(&socket, REPLY_BYTES);
    let first = self
      .handshake(&socket, &mut frames, clock, deadline)
      .await?;
    self.publish(first)?;

    #[cfg_attr(
      dylint_lib = "explicit054_no_loop",
      expect(
        explicit054_no_loop,
        reason = "the subscription awaits a bounded frame and stops when an attempt fails or the owning scope interrupts"
      )
    )]
    loop {
      yield_now().await;
      let frame = self
        .receive(&mut frames, clock, None)
        .await
        .map_err(Cause::Fail)?;
      let workspace = workspace_reply(frame).map_err(Cause::Fail)?;
      self.publish(workspace)?;
    }
  }

  async fn handshake(
    &self,
    socket: &UnixStream,
    frames: &mut Frames<'_>,
    clock: &AsyncClock,
    deadline: Duration,
  ) -> Result<Workspace, Cause<Error>> {
    let serial = 1;
    let Ok(tracing) = trace_clock(self.trace);
    let Ok(_span) = request_span(tracing.as_ref(), serial);
    let Ok(line) = Request::WatchWorkspace.line(serial);
    let Ok(()) = trace_line(line.trim_end(), self.trace, Direction::Send);
    socket_effect::write(socket, line.as_bytes(), &self.io, clock, deadline)
      .await
      .map_err(Error::from)
      .map_err(Cause::Fail)?;

    let frame = self
      .receive(frames, clock, Some(deadline))
      .await
      .map_err(Cause::Fail)?;
    let reply = reply_for(serial, frame).map_err(Cause::Fail)?;

    match reply {
      Reply::Workspace(workspace) => Ok(workspace),
      Reply::Pong | Reply::Fault(_) => Err(Cause::Fail(Error::InvalidReply)),
    }
  }

  async fn receive(
    &self,
    frames: &mut Frames<'_>,
    clock: &AsyncClock,
    deadline: Option<Duration>,
  ) -> Result<(u64, Reply), Error> {
    let received = frames
      .read(&self.io, clock, deadline)
      .await
      .map_err(|fault| match fault {
        FrameError::Reading(ReadError::TooLong { .. }) => Error::FrameTooLarge,
        FrameError::Reading(ReadError::NotUtf8(_)) => Error::InvalidReply,
        FrameError::Reading(ReadError::Io(io)) | FrameError::Waiting(io) => Error::from(io),
      })?;
    let frame = received.ok_or(Error::Closed)?;
    decode_reply(frame, self.trace)
  }

  fn check_stop(&self) -> Result<(), Cause<Error>> {
    crate::sources::check_stop(&self.stopped).map_err(|cause| {
      let Ok(fault) = cause.map_error(Error::from);
      fault
    })
  }

  fn publish(&self, workspace: Workspace) -> Result<(), Cause<Error>> {
    self.check_stop()?;
    self.replace(workspace).map_err(Cause::Fail)
  }

  fn replace(&self, workspace: Workspace) -> Result<(), Error> {
    let mut latest = self.slot.lock();
    *latest = Some(workspace);
    drop(latest);

    match rustix::io::write(&self.waking, &[1]) {
      Ok(_) | Err(Errno::AGAIN) => Ok(()),
      Err(fault) => Err(Error::from(io::Error::from(fault))),
    }
  }
}

#[cfg(test)]
mod tests;
