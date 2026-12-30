//! Versioned request/reply and snapshot messages on the event relay socket.
//! The existing subscribe, unsubscribe, and publish lines remain version zero.
//!
//! A workspace [`Watch`] signals updates through the nonblocking writer from
//! a wake latch. Dropping it interrupts the scoped feed and waits for cleanup.

mod watch;

use console_core_time::Duration;
pub use console_operating_system::Effect;
use console_operating_system_descriptors::{IoCondition, classify_io};
use console_waiting::clock::Instant;
use std::io::{self, BufReader, Write};
use std::net::Shutdown;
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::net::UnixStream;
use std::path::Path;

use console_compositor::workspace_snapshot::Snapshot;
mod desktop;
use console_core_bounded_reads::{Line, LineEnding, LinePart, ReadError};
use console_core_effect::reconnect::Wait;
use console_core_effect::{Audience, Classification, Classified, LiveClock, Recovery};
use console_core_interprocess_communication::{Frame, Protocol};
use console_core_iteration::{Endless, Step, iterate};
use console_core_never::Never;
use console_core_number_conversion::fixed_index;
use console_core_places::{LocalPlaces, Locations};
use console_core_time::monotonic_time;
use console_core_tracing::{Descriptor, Observation, Span, SpanId, log};
use console_operating_system::unix_stream::{
  Address, Connector, LocalSocket, Mode, Transfer, Within, connect, receive_line_until,
  write_until,
};
use console_operating_system_descriptors::{Conditions, WatchSource, wait_sources};
use console_waiting::clock::SystemMonotonicClock;
pub use desktop::{DesktopState, DesktopUpdate, Focus, current_desktop, recover_desktop};
use serde::{Deserialize, Serialize};

pub use console_core_effect::ScopeStatus;
pub use watch::{SubscriptionService, Watch};

type RequestSpan<'a> = Span<'a, LiveClock, fn(Observation)>;

pub const VERSION: u16 = 1;
const PROTOCOL: Protocol<'_> = Protocol("ipc");
pub use crate::wire::REPLY_BYTES;
pub const STALE_PAYLOAD: &str = "\"stale\"";
use console_events_transport::FRAME_TIME;

const PING: u16 = 1;
const GET_WORKSPACE: u16 = 2;
const WATCH_WORKSPACE: u16 = 3;
const PONG: u16 = 101;
const WORKSPACE: u16 = 102;
const FAULT: u16 = 103;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
  Ping,
  GetWorkspace { max_age_ms: u32 },
  WatchWorkspace,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Workspace {
  Stale,
  Fresh {
    generation: u64,
    revision: u64,
    snapshot: Snapshot,
  },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProtocolError {
  UnsupportedVersion,
  UnknownMethod,
  InvalidRequest,
  Unavailable,
  Overloaded,
  TimedOut,
}

#[derive(Debug, PartialEq)]
pub enum Reply {
  Pong,
  Workspace(Workspace),
  Failure(ProtocolError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trace {
  Disabled,
  Enabled,
}

pub enum Direction {
  Send,
  Receive,
  Publish,
}

console_core_failures::failure! {
  #[derive(Debug)]
  pub enum Error {
    Io(fault: io::Error) => fault,
    Session => "the Console session has no event socket",
    Closed => "the event relay closed the connection",
    FrameTooLarge => "the event relay frame exceeded its byte limit",
    InvalidReply => "the event relay sent an unexpected reply",
    TimedOut => "the event relay did not reply before the deadline",
    SerialExhausted => "the connection used every request serial",
    Remote(remote: ProtocolError) => "the event relay refused the request: {remote:?}",
  }
}

impl std::error::Error for Error {}

impl From<ReadError> for Error {
  fn from(fault: ReadError) -> Self {
    match fault {
      ReadError::TooLong { .. } => Self::FrameTooLarge,
      ReadError::Io(failure) => Self::from(failure),
      ReadError::NotUtf8(_) => Self::InvalidReply,
    }
  }
}

impl From<io::Error> for Error {
  fn from(fault: io::Error) -> Self {
    use std::cmp::Ordering;

    let kind = fault.kind();

    match (
      kind.cmp(&io::ErrorKind::WouldBlock),
      kind.cmp(&io::ErrorKind::TimedOut),
    ) {
      (Ordering::Equal, _) | (_, Ordering::Equal) => Self::TimedOut,
      (Ordering::Less | Ordering::Greater, Ordering::Less | Ordering::Greater) => Self::Io(fault),
    }
  }
}

impl Classified for ProtocolError {
  fn classification(&self) -> Result<Classification, Never> {
    Ok(match self {
      Self::Unavailable | Self::Overloaded | Self::TimedOut => Classification {
        recovery: Recovery::Retryable,
        audience: Audience::UserVisible,
      },
      Self::UnsupportedVersion | Self::UnknownMethod | Self::InvalidRequest => Classification {
        recovery: Recovery::Fatal,
        audience: Audience::Internal,
      },
    })
  }
}

impl Classified for Error {
  fn classification(&self) -> Result<Classification, Never> {
    Ok(match self {
      Self::Remote(fault) => return fault.classification(),
      Self::Io(_) | Self::Session | Self::Closed | Self::TimedOut => Classification {
        recovery: Recovery::Retryable,
        audience: Audience::Internal,
      },
      Self::FrameTooLarge | Self::InvalidReply | Self::SerialExhausted => Classification {
        recovery: Recovery::Fatal,
        audience: Audience::Internal,
      },
    })
  }
}

fn outgoing(code: u16, serial: u64, payload: &str) -> Result<String, Never> {
  Ok(
    Frame {
      protocol: PROTOCOL,
      version: VERSION,
      code,
      serial,
      payload,
    }
    .to_string(),
  )
}

impl Request {
  pub fn line(self, serial: u64) -> Result<String, Never> {
    let (code, payload) = match self {
      Self::Ping => (PING, "-".to_owned()),
      Self::GetWorkspace { max_age_ms } => (GET_WORKSPACE, max_age_ms.to_string()),
      Self::WatchWorkspace => (WATCH_WORKSPACE, "-".to_owned()),
    };

    outgoing(code, serial, &payload)
  }

  pub fn read(line: &str) -> Result<(u64, Result<Self, ProtocolError>), ProtocolError> {
    let header = Frame::read(line, PROTOCOL).map_err(|_invalid| ProtocolError::InvalidRequest)?;
    let request = match (header.version, header.serial) {
      (VERSION, 0) => Err(ProtocolError::InvalidRequest),
      (VERSION, _) => Self::read_version(header),
      (_, _) => Err(ProtocolError::UnsupportedVersion),
    };

    Ok((header.serial, request))
  }

  fn read_version(header: Frame<'_>) -> core::result::Result<Request, ProtocolError> {
    match (header.code, header.payload) {
      (PING, "-") => Ok(Self::Ping),
      (GET_WORKSPACE, ms) => ms
        .parse()
        .map(|max_age_ms| Self::GetWorkspace { max_age_ms })
        .map_err(|_| ProtocolError::InvalidRequest),
      (WATCH_WORKSPACE, "-") => Ok(Self::WatchWorkspace),
      (PING | WATCH_WORKSPACE, _) => Err(ProtocolError::InvalidRequest),
      _ => Err(ProtocolError::UnknownMethod),
    }
  }
}

impl Reply {
  pub fn line(&self, serial: u64) -> Result<String, serde_json::Error> {
    match self {
      Self::Pong => {
        let Ok(line) = outgoing(PONG, serial, "-");
        Ok(line)
      }
      Self::Workspace(workspace) => workspace_line(workspace, serial),
      Self::Failure(fault) => {
        let payload = serde_json::to_string(fault)?;

        let Ok(line) = outgoing(FAULT, serial, &payload);

        Ok(line)
      }
    }
  }

  pub fn read(line: &str) -> Result<(u64, Self), Error> {
    let header = Frame::read(line, PROTOCOL).map_err(|_invalid| Error::InvalidReply)?;
    let reply = match (header.version, header.code, header.payload) {
      (VERSION, PONG, "-") => Ok(Self::Pong),
      (VERSION, WORKSPACE, json) => serde_json::from_str(json).map(Self::Workspace),
      (VERSION, FAULT, json) => serde_json::from_str(json).map(Self::Failure),
      _ => return Err(Error::InvalidReply),
    };
    reply
      .map(|body| (header.serial, body))
      .map_err(|_invalid| Error::InvalidReply)
  }
}

fn workspace_line(workspace: &Workspace, serial: u64) -> Result<String, serde_json::Error> {
  let payload = serde_json::to_string(workspace)?;

  let Ok(line) = workspace_frame(&payload, serial);

  Ok(line)
}

pub fn workspace_frame(payload: &str, serial: u64) -> Result<String, Never> {
  outgoing(WORKSPACE, serial, payload)
}

pub fn trace_line(line: &str, trace: Trace, direction: Direction) -> Result<(), Never> {
  match trace {
    Trace::Disabled => return Ok(()),
    Trace::Enabled => {}
  }

  trace_frame(line, direction)
}

fn trace_frame(line: &str, direction: Direction) -> Result<(), Never> {
  let Ok(bytes) = fixed_index(line.len());

  let header = match Frame::read(line, PROTOCOL) {
    Ok(header) => header,
    Err(_invalid_header) => return Ok(()),
  };

  const NAMES: &[(u16, &str)] = &[
    (PING, "ping"),
    (GET_WORKSPACE, "get-workspace"),
    (WATCH_WORKSPACE, "watch-workspace"),
    (PONG, "pong"),
    (WORKSPACE, "workspace"),
    (FAULT, "fault"),
  ];
  let named = NAMES
    .iter()
    .find(|(code, _name)| *code == header.code)
    .map_or("unknown", |(_code, name)| *name);
  let action = match direction {
    Direction::Send => "send",
    Direction::Receive => "receive",
    Direction::Publish => "publish",
  };
  console_core_logging::info!(
    "ipc {action} v{} {} {named} serial={} bytes={bytes}",
    header.version,
    header.code,
    header.serial
  );

  Ok(())
}

pub struct Client {
  stream: BufReader<UnixStream>,
  frame: Line,
  serial: u64,
  trace: Trace,
  trace_clock: Option<LiveClock>,
}

pub trait ConnectionService: Connector {
  type Places: Locations;

  fn locations(&mut self) -> &mut Self::Places;
}

pub struct LocalEvents(LocalPlaces);

impl LocalEvents {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide_with(Self::acquire()).run(&mut ())
  }

  #[must_use = "acquire the local provider when the program runs"]
  pub fn acquire<Failure>() -> impl Effect<Self, Failure, ()> {
    |_: &mut ()| Ok(Self::default())
  }
}

impl Default for LocalEvents {
  fn default() -> Self {
    Self(LocalPlaces)
  }
}

impl Connector for LocalEvents {
  fn connect(&mut self, address: Address<'_>, mode: Mode) -> io::Result<UnixStream> {
    LocalSocket.connect(address, mode)
  }
}

impl ConnectionService for LocalEvents {
  type Places = LocalPlaces;

  fn locations(&mut self) -> &mut Self::Places {
    &mut self.0
  }
}

pub fn wait_for_stop(stopped: &impl AsFd, gap: Duration) -> Result<Wait, Error> {
  let timeout = gap;
  let mut watched = [WatchSource::from((stopped, Conditions::READABLE))];

  wait_for_ready(&mut watched, &timeout)
}

fn wait_for_ready(
  watched: &mut [WatchSource<'_>],
  timeout: &console_core_time::Duration,
) -> Result<Wait, Error> {
  let waiting = iterate(watched, |descriptors| {
    Ok(
      match classify_io(wait_sources(descriptors, Some(timeout))) {
        Ok(0) => Step::Halt(Ok(Wait::Elapsed)),
        Ok(_) => Step::Halt(Ok(Wait::Interrupted)),
        Err((IoCondition::Interrupted, _interrupted)) => Step::Again(descriptors),
        Err((_condition, fault)) => Step::Halt(Err(Error::from(fault))),
      },
    )
  });

  waiting.map_err(|Endless| Error::Closed)?
}

impl Client {
  #[must_use = "this effect does nothing until it is run"]
  pub fn session<Service: ConnectionService>(trace: Trace) -> impl Effect<Self, Error, Service> {
    move |service: &mut Service| {
      let at = crate::place::socket()
        .run(service.locations())
        .map_err(|_| Error::Session)?;

      Self::at(&at, trace).run(service)
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn at<SocketService: Connector>(
    at: &Path,
    trace: Trace,
  ) -> impl Effect<Self, Error, SocketService> {
    move |socket: &mut SocketService| {
      let stream = connect(at).run(socket)?;
      let Ok(client) = Self::from_stream(stream, trace);

      Ok(client)
    }
  }

  fn from_stream(stream: UnixStream, trace: Trace) -> Result<Self, Never> {
    let Ok(frame) = Line::new(REPLY_BYTES, LineEnding::Required);
    let Ok(trace_clock) = trace_clock(trace);

    Ok(Self {
      stream: BufReader::new(stream),
      frame,
      serial: 0,
      trace,
      trace_clock,
    })
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn call(request: Request, timeout: Duration) -> impl Effect<Reply, Error, Self> {
    move |client: &mut Self| {
      let deadline = deadline_after(timeout)?;
      let reply = client.call_before(request, deadline, None)?;

      transfer_result(reply)
    }
  }

  #[doc = "Connect and make one request within a single timeout."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn request_session<Service: ConnectionService>(
    request: Request,
    timeout: Duration,
    trace: Trace,
  ) -> impl Effect<Reply, Error, Service> {
    move |service: &mut Service| {
      let deadline = deadline_after(timeout)?;
      let mut client = Self::session(trace).run(service)?;
      let reply = client.call_before(request, deadline, None)?;

      transfer_result(reply)
    }
  }

  fn call_before(
    &mut self,
    request: Request,
    deadline: Instant,
    stopped: Option<BorrowedFd<'_>>,
  ) -> Result<Transfer<Reply>, Error> {
    let serial = self.serial.checked_add(1).ok_or(Error::SerialExhausted)?;
    let trace_clock = self.trace_clock;
    let Ok(_span) = request_span(trace_clock.as_ref(), serial);
    let Ok(line) = request.line(serial);
    let Ok(()) = trace_line(line.trim_end(), self.trace, Direction::Send);
    let outcome = self.exchange(&line, serial, deadline, stopped);

    match outcome {
      Err(Error::Remote(fault)) => Err(Error::Remote(fault)),
      Err(fault) => {
        let _closed = self.stream.get_ref().shutdown(Shutdown::Both);

        Err(fault)
      }
      Ok(Transfer::Interrupted) => {
        let _closed = self.stream.get_ref().shutdown(Shutdown::Both);

        Ok(Transfer::Interrupted)
      }
      Ok(Transfer::Complete(reply)) => Ok(Transfer::Complete(reply)),
    }
  }

  fn exchange(
    &mut self,
    line: &str,
    serial: u64,
    deadline: Instant,
    stopped: Option<BorrowedFd<'_>>,
  ) -> Result<Transfer<Reply>, Error> {
    let written = self.send(line, deadline, stopped)?;

    match written {
      Transfer::Interrupted => return Ok(Transfer::Interrupted),
      Transfer::Complete(()) => {}
    }

    self.receive_reply(serial, deadline, stopped)
  }

  fn send(
    &self,
    line: &str,
    deadline: Instant,
    stopped: Option<BorrowedFd<'_>>,
  ) -> io::Result<Transfer<()>> {
    let mut stream = self.stream.get_ref();

    match stopped {
      Some(stop) => write_until(line.as_bytes(), deadline, stop).run(&mut stream),
      None => {
        let Ok(mut writer) = Within::before(stream, deadline);
        writer.write_all(line.as_bytes())?;
        Ok(Transfer::Complete(()))
      }
    }
  }

  fn receive_reply(
    &mut self,
    serial: u64,
    deadline: Instant,
    stopped: Option<BorrowedFd<'_>>,
  ) -> Result<Transfer<Reply>, Error> {
    self.serial = serial;
    let answer = self.receive(Some(deadline), stopped)?;
    let (answered, reply) = match answer {
      Transfer::Complete(frame) => frame,
      Transfer::Interrupted => return Ok(Transfer::Interrupted),
    };

    reply_for(serial, (answered, reply)).map(Transfer::Complete)
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn next_workspace(deadline: Option<Instant>) -> impl Effect<Workspace, Error, Self> {
    move |client: &mut Self| {
      let answer = client.workspace_before(deadline, None)?;

      transfer_result(answer)
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn workspace_until_stopped(
    stopped: &impl AsFd,
  ) -> impl Effect<Option<Workspace>, Error, Self> {
    move |client: &mut Self| {
      let answer = client.workspace_before(None, Some(stopped.as_fd()))?;

      Ok(match answer {
        Transfer::Complete(workspace) => Some(workspace),
        Transfer::Interrupted => None,
      })
    }
  }

  fn workspace_before(
    &mut self,
    deadline: Option<Instant>,
    stopped: Option<BorrowedFd<'_>>,
  ) -> Result<Transfer<Workspace>, Error> {
    let answer = self.receive(deadline, stopped)?;

    match answer {
      Transfer::Complete(frame) => workspace_reply(frame).map(Transfer::Complete),
      Transfer::Interrupted => Ok(Transfer::Interrupted),
    }
  }

  fn receive(
    &mut self,
    deadline: Option<Instant>,
    stopped: Option<BorrowedFd<'_>>,
  ) -> Result<Transfer<(u64, Reply)>, Error> {
    let received =
      receive_line_until(&mut self.frame, deadline, FRAME_TIME, stopped).run(&mut self.stream)?;

    match received {
      Transfer::Complete(LinePart::Complete) => {
        decode_reply(&self.frame, self.trace).map(Transfer::Complete)
      }
      Transfer::Complete(LinePart::End | LinePart::Partial) => Err(Error::Closed),
      Transfer::Interrupted => Ok(Transfer::Interrupted),
    }
  }
}

fn transfer_result<Value>(answer: Transfer<Value>) -> Result<Value, Error> {
  match answer {
    Transfer::Complete(value) => Ok(value),
    Transfer::Interrupted => Err(Error::from(io::Error::from(io::ErrorKind::Interrupted))),
  }
}

fn trace_clock(trace: Trace) -> Result<Option<LiveClock>, Never> {
  Ok(match trace {
    Trace::Disabled => None,
    Trace::Enabled => {
      let Ok(clock) = LiveClock::started();
      Some(clock)
    }
  })
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  expect(
    explicit002_infallible_result,
    reason = "the tracing span takes an observer that handles its diagnostic internally"
  )
)]
fn record(observation: Observation) {
  let Ok(()) = log(observation);
}

fn request_span(
  clock: Option<&LiveClock>,
  serial: u64,
) -> Result<Option<RequestSpan<'_>>, Never> {
  Ok(clock.map(|live| {
    let record_span: fn(Observation) = record;
    let Ok(span) = Span::started(
      live,
      record_span,
      Descriptor {
        name: "ipc request",
        id: SpanId(serial),
        parent: None,
      },
    );

    span
  }))
}

fn decode_reply(frame: &Line, trace: Trace) -> Result<(u64, Reply), Error> {
  let Ok(bytes) = frame.bytes();
  let line = std::str::from_utf8(bytes).map_err(|_utf8| Error::InvalidReply)?;
  let Ok(()) = trace_line(line, trace, Direction::Receive);
  Reply::read(line)
}

fn reply_for(serial: u64, (answered, reply): (u64, Reply)) -> Result<Reply, Error> {
  match (answered == serial, reply) {
    (true, Reply::Failure(fault)) => Err(Error::Remote(fault)),
    (true, answer) => Ok(answer),
    (false, _) => Err(Error::InvalidReply),
  }
}

fn workspace_reply(frame: (u64, Reply)) -> Result<Workspace, Error> {
  match frame {
    (0, Reply::Workspace(workspace)) => Ok(workspace),
    (_, Reply::Failure(fault)) => Err(Error::Remote(fault)),
    (_, Reply::Pong | Reply::Workspace(_)) => Err(Error::InvalidReply),
  }
}

fn deadline_after(timeout: Duration) -> Result<Instant, Error> {
  let Ok(now) = console_core_time::Effect::run(monotonic_time(), &mut &SystemMonotonicClock);
  now.checked_add(timeout).ok_or(Error::TimedOut)
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_effect::{Cause, Exit, Fiber};
  use console_operating_system::latch;
  use std::io::Read;

  #[test]
  fn cancellation_closes_a_request_before_a_late_reply_can_settle_it()
  -> Result<(), Box<dyn std::error::Error>> {
    let (mut peer, scope) = pending_ping()?;
    send_partial_pong(&mut peer)?;

    assert!(matches!(scope.interrupt(), Exit::Failure(Cause::Interrupt)));
    let late = peer.write_all(b"\n");
    assert!(matches!(late, Err(fault) if fault.kind() == io::ErrorKind::BrokenPipe));

    Ok(())
  }

  type PendingPing = (UnixStream, Fiber<std::fs::File, Reply, Error>);

  fn pending_ping() -> Result<PendingPing, Box<dyn std::error::Error>> {
    let (connection, peer) = UnixStream::pair()?;
    let stop = latch::LocalWakeups::run(latch::pipe())?;
    let timeout = Duration::from_secs(5);
    let deadline = deadline_after(timeout)?;
    let scope = console_program_lifetime::threads::LocalThreads::run(Fiber::start(
      stop.saying,
      move || {
        let Ok(mut client) = Client::from_stream(connection, Trace::Disabled);

        let result = client.call_before(Request::Ping, deadline, Some(stop.waiting.as_fd()));
        let Ok(exit) = ping_exit(result);
        exit
      },
    ))?;
    peer.set_read_timeout(Some(timeout))?;
    Ok((peer, scope))
  }

  fn ping_exit(result: Result<Transfer<Reply>, Error>) -> Result<Exit<Reply, Error>, Never> {
    Ok(match result {
      Ok(Transfer::Interrupted) => Exit::Failure(Cause::Interrupt),
      Ok(Transfer::Complete(reply)) => Exit::Success(reply),
      Err(fault) => Exit::Failure(Cause::Fail(fault)),
    })
  }

  fn send_partial_pong(peer: &mut UnixStream) -> io::Result<()> {
    let mut request = *b"ipc 1 1 1 -\n";
    #[cfg_attr(
      dylint_lib = "explicit057_no_unbounded_wait",
      expect(
        explicit057_no_unbounded_wait,
        reason = "the peer read has a five-second kernel timeout"
      )
    )]
    peer.read_exact(&mut request)?;
    assert_eq!(&request, b"ipc 1 1 1 -\n");
    peer.write_all(b"ipc 1 101 1 -")
  }

  #[test]
  fn dropping_a_watch_waits_for_an_incomplete_handshake_to_release_its_descriptors()
  -> Result<(), Box<dyn std::error::Error>> {
    let directory = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh("workspace-handshake"),
    )?;
    let at = directory.join("socket");
    let listener = console_operating_system::unix_stream::LocalSocket::run(
      console_operating_system::unix_stream::bind(&at),
    )?;
    let wake = latch::LocalWakeups::run(latch::pipe())?;
    let Ok(clock) = LiveClock::started();
    let watch = LocalEvents::run(Watch::at(&at, wake.saying, Trace::Disabled, clock))?;
    let _stalled = accept_handshake(&listener)?;
    drop(watch);
    assert_closed(&wake.waiting)
  }

  fn accept_handshake(
    listener: &std::os::unix::net::UnixListener,
  ) -> Result<UnixStream, Box<dyn std::error::Error>> {
    let mut incoming = [WatchSource::from((listener, Conditions::READABLE))];
    let deadline = Duration::from_secs(5);
    let ready = wait_for_ready(&mut incoming, &deadline)?;
    assert_eq!(ready, Wait::Interrupted);
    let (stalled, _peer) =
      LocalSocket::run(console_operating_system::unix_stream::accept(listener))?;
    Ok(stalled)
  }

  fn assert_closed(waiting: &std::os::fd::OwnedFd) -> Result<(), Box<dyn std::error::Error>> {
    let mut watched = [WatchSource::from((waiting, Conditions::READABLE))];
    let now = Duration::ZERO;
    let _ready = wait_for_ready(&mut watched, &now)?;
    let [descriptor] = watched;
    assert!(descriptor.observed & Conditions::CLOSED == Conditions::CLOSED);

    Ok(())
  }

  #[test]
  fn dropping_a_watch_during_reconnect_releases_the_workers_wake_descriptor()
  -> Result<(), Box<dyn std::error::Error>> {
    let directory = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh("workspace-watch"),
    )?;
    let wake = latch::LocalWakeups::run(latch::pipe())?;
    let Ok(clock) = LiveClock::started();
    let watch = LocalEvents::run(Watch::at(
      &directory.join("absent"),
      wake.saying,
      Trace::Disabled,
      clock,
    ))?;
    let mut watched = [WatchSource::from((&wake.waiting, Conditions::READABLE))];
    let deadline = Duration::from_secs(5);
    let ready = wait_for_ready(&mut watched, &deadline)?;
    assert_eq!(ready, Wait::Interrupted);
    assert!(matches!(watch.take(), Ok(Some(Workspace::Stale))));

    assert!(matches!(watch.close(), Exit::Failure(Cause::Interrupt)));

    let now = Duration::ZERO;
    let _ready = wait_for_ready(&mut watched, &now)?;
    let [descriptor] = watched;
    assert!(descriptor.observed & Conditions::CLOSED == Conditions::CLOSED);

    Ok(())
  }

  #[test]
  fn version_one_request_and_reply_ids_are_stable() -> Result<(), Box<dyn std::error::Error>> {
    assert_eq!(Request::Ping.line(9), Ok("ipc 1 1 9 -\n".to_string()));
    assert_eq!(
      Request::read("ipc 1 2 43 250"),
      Ok((43, Ok(Request::GetWorkspace { max_age_ms: 250 })))
    );
    assert_eq!(
      Request::read("ipc 2 1 9 -"),
      Ok((9, Err(ProtocolError::UnsupportedVersion)))
    );
    assert_eq!(
      Request::read("ipc 1 99 9 -"),
      Ok((9, Err(ProtocolError::UnknownMethod)))
    );
    assert_eq!(
      Request::read("ipc 1 1 0 -"),
      Ok((0, Err(ProtocolError::InvalidRequest)))
    );
    let line = Reply::Pong.line(9)?;
    assert_eq!(line, "ipc 1 101 9 -\n");
    let stale = Reply::Workspace(Workspace::Stale).line(0)?;
    assert_eq!(stale, "ipc 1 102 0 \"stale\"\n");
    assert!(matches!(
      Reply::read("ipc 1 103 9 \"overloaded\""),
      Ok((9, Reply::Failure(ProtocolError::Overloaded)))
    ));

    Ok(())
  }
}
