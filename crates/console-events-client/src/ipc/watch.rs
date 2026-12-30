//! The workspace subscription and its socket lifetime.

mod session;

use self::session::{Outcome, SERIAL, Session, Work};
use console_core_state_machine::SingleEffectMachine;
use console_core_time::Duration;
use console_core_time::DurationArithmetic;
use console_operating_system::unix_stream::LocalSocket;
use console_operating_system_descriptors::{IoCondition, classify_io};
use std::fs::File;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::Arc;

use console_core_effect::async_effect::{AsyncClock, TraceContext};
use console_core_effect::{Cause, Effect, Exit, Fiber, LiveClock, Runtime, ScopeStatus};
use console_core_iteration::{Step, iterate_async};
use console_core_never::Never;
use console_core_synchronization::nonpoison::Mutex;
use console_operating_system::unix_stream::connect_nonblocking;

use super::{
  ConnectionService, Direction, Error, LocalEvents, REPLY_BYTES, Reply, Request, Trace,
  Workspace, decode_reply, trace_line,
};
use console_events_transport::{self, FrameError, Frames, Readiness};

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

pub trait SubscriptionService: ConnectionService {
  fn subscribe(
    &mut self,
    at: &Path,
    waking: File,
    trace: Trace,
    runtime: Runtime,
  ) -> Result<Watch, Error>;
}

impl SubscriptionService for LocalEvents {
  fn subscribe(
    &mut self,
    at: &Path,
    waking: File,
    trace: Trace,
    runtime: Runtime,
  ) -> Result<Watch, Error> {
    Watch::start_local(at, waking, trace, runtime)
  }
}

impl Watch {
  #[must_use = "this effect does nothing until it is run"]
  pub fn session<Service: SubscriptionService>(
    waking: File,
    trace: Trace,
  ) -> impl super::Effect<Self, Error, Service> {
    move |service: &mut Service| {
      let Ok(clock) = LiveClock::started();
      super::Effect::run(Self::session_with_clock(waking, trace, clock), service)
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn session_with_clock<Service: SubscriptionService>(
    waking: File,
    trace: Trace,
    clock: LiveClock,
  ) -> impl super::Effect<Self, Error, Service> {
    move |service: &mut Service| {
      let at = super::Effect::run(crate::place::socket(), service.locations())
        .map_err(|_| Error::Session)?;

      super::Effect::run(Self::at(&at, waking, trace, clock), service)
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn at<Service: SubscriptionService>(
    at: &Path,
    waking: File,
    trace: Trace,
    clock: LiveClock,
  ) -> impl super::Effect<Self, Error, Service> {
    move |service: &mut Service| {
      super::Effect::run(
        Self::at_with_runtime(at, waking, trace, Runtime::from(clock)),
        service,
      )
    }
  }

  #[doc = "Start a workspace subscription using the supplied effect runtime."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn at_with_runtime<Service: SubscriptionService>(
    at: &Path,
    waking: File,
    trace: Trace,
    runtime: Runtime,
  ) -> impl super::Effect<Self, Error, Service> {
    move |service: &mut Service| service.subscribe(at, waking, trace, runtime)
  }

  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "the readiness registration is shared by the scoped driver and the active feed"
    )
  )]
  fn start_local(at: &Path, waking: File, trace: Trace, runtime: Runtime) -> Result<Self, Error> {
    let path = at.to_path_buf();
    let driver = Readiness::new()?;
    let readiness = Arc::new(driver);
    Self::start(runtime, waking, trace, readiness, move || {
      console_operating_system::Effect::run(connect_nonblocking(&path), &mut LocalSocket)
        .map_err(Error::from)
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
    let Ok(schedule) = console_core_effect::reconnect::schedule();
    let Ok(runtime_2) = match trace {
      Trace::Enabled => runtime.with_recorder(super::record),
      Trace::Disabled => Ok(runtime),
    };
    let (stop, run) = console_events_transport::worker(
      runtime_2,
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
        Effect::instrumented(move |_, clock, spans| {
          let attempt = Arc::clone(&feed);
          async move { attempt.attempt(&clock, &spans).await }
        })
        .with_span("workspace.connection")
        .retry_classified(schedule)
        .with_span("workspace.subscription")
      },
      Error::from,
    )?;
    let scope = console_program_lifetime::threads::LocalThreads::run(Fiber::start(stop, run))?;
    Ok(Self { current, scope })
  }

  #[must_use]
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

struct Connection<'a> {
  socket: &'a UnixStream,
  clock: &'a AsyncClock,
  spans: &'a TraceContext,
}

impl<Open: Fn() -> Result<UnixStream, Error>> Feed<Open> {
  async fn attempt(&self, clock: &AsyncClock, spans: &TraceContext) -> Exit<(), Error> {
    let fault = match self.round(clock, spans).await {
      Ok(()) => return Exit::Success(()),
      Err(Cause::Fail(fault)) => fault,
      Err(cause) => return Exit::Failure(cause),
    };

    self.failed_attempt(fault)
  }

  #[must_use]
  fn failed_attempt(&self, fault: Error) -> Exit<(), Error> {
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

  async fn round(&self, clock: &AsyncClock, spans: &TraceContext) -> Result<(), Cause<Error>> {
    self.check_stop()?;
    let Ok(started) = clock.elapsed();
    let deadline = started.within_limits_add(HANDSHAKE_TIME);
    let socket = (self.open)().map_err(Cause::Fail)?;
    let connection = &Connection {
      socket: &socket,
      clock,
      spans,
    };
    let Ok(frames) = Frames::new(&socket, REPLY_BYTES);
    let Ok(initial) = Session::initialize(&deadline, None);
    iterate_async((frames, initial), |(mut input, turn)| async move {
      let work = match turn.effect {
        Some(work) => work,
        None => return Ok(Step::Halt(())),
      };
      let outcome = self.perform(connection, &mut input, work).await?;
      let Ok(next) = Session::handle(turn.state, outcome);
      Ok(Step::Again((input, next)))
    })
    .await
  }

  async fn perform(
    &self,
    connection: &Connection<'_>,
    frames: &mut Frames<'_>,
    work: Work,
  ) -> Result<Outcome, Cause<Error>> {
    self.check_stop()?;
    let clock = connection.clock;
    Ok(match work {
      Work::Subscribe(until) => {
        let Ok(_span) = connection.spans.span(clock, "workspace.handshake");
        Outcome::Frame(
          self
            .handshake(connection.socket, frames, clock, until)
            .await,
        )
      }
      Work::Receive => Outcome::Frame(self.receive(frames, clock, None).await),
      Work::Publish(workspace) => Outcome::Published(self.replace(workspace)),
      Work::Reject(fault) => return Err(Cause::Fail(fault)),
    })
  }

  async fn handshake(
    &self,
    socket: &UnixStream,
    frames: &mut Frames<'_>,
    clock: &AsyncClock,
    deadline: Duration,
  ) -> Result<(u64, Reply), Error> {
    let Ok(line) = Request::WatchWorkspace.line(SERIAL);
    let Ok(()) = trace_line(line.trim_end(), self.trace, Direction::Send);
    console_events_transport::write(socket, line.as_bytes(), &self.io, clock, deadline).await?;
    self.receive(frames, clock, Some(deadline)).await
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
        FrameError::Reading(failure) => Error::from(failure),
        FrameError::Waiting(io) => Error::from(io),
      })?;
    let frame = received.ok_or(Error::Closed)?;
    decode_reply(frame, self.trace)
  }

  fn check_stop(&self) -> Result<(), Cause<Error>> {
    console_events_transport::check_stop(&self.stopped).map_err(|cause| {
      let Ok(fault) = cause.map_error(Error::from);
      fault
    })
  }

  fn replace(&self, workspace: Workspace) -> Result<(), Error> {
    let previous = self.slot.lock().replace(workspace);
    drop(previous);

    match classify_io(console_operating_system_descriptors::write_available(
      &self.waking,
      &[1],
    )) {
      Ok(_) => Ok(()),
      Err((IoCondition::WouldBlock, _wouldblock)) => Ok(()),
      Err((_condition, fault)) => Err(Error::from(fault)),
    }
  }
}

#[cfg(test)]
mod tests;
