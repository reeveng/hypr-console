//! Session-scoped checkpoint requests. Each live registration owns a kernel
//! lock and a nonblocking datagram endpoint. The lock disappears on crash.
//! Each request gets a fresh connected reply socket per participant, so one
//! program cannot fill another's queue or acknowledge its outstanding work.
//! Only lifecycle metadata crosses these sockets. Drafts remain with the app.

use crate::descriptor_wait::{Conditions, LocalPolling, Polling, Wake, WatchSource};
use crate::latch::{self, LocalWakeups, Ready};
use crate::unix_datagram::{self, LocalDatagrams};
use crate::wall_clock::measurements;
use console_core_iteration::{Step, iterate};
use console_core_never::Never;
use console_core_randomness::{Randomness, SystemRandomness};
use console_core_time::{Duration, DurationArithmetic};
use console_device_locations::{LocalPlaces, Locations};
use console_operating_system_atomic_writes::{LocalFiles, filesystem, run_shared};
use console_operating_system_waiting::clock::{Instant, SystemMonotonicClock};
use console_program_lifetime::threads::{Cause, Exit, Fiber, LocalThreads};
use std::cmp::Ordering;
use std::fs::{File, TryLockError};
use std::io;
use std::os::fd::{AsFd, BorrowedFd};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::os::unix::net::{SocketAddr, UnixDatagram};
use std::path::{Path, PathBuf};

mod draft;
mod item;
pub use item::{Recovery, Review};

const SLOTS: u16 = 64;
const LIMIT: Duration = Duration::from_secs(3);

#[doc = "Read one byte beyond the exact frame length to detect datagram truncation."]
const RECEIVE_BUFFER: [u8; 19] = [0; 19];

struct EntryName(String);

impl EntryName {
  fn application(name: &str) -> io::Result<Self> {
    (1..=96)
      .contains(&name.len())
      .then_some(())
      .ok_or(io::ErrorKind::InvalidInput)?;
    name
      .bytes()
      .all(|byte| matches!(byte, b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_'))
      .then(|| Self(name.to_owned()))
      .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))
  }

  fn checkpoint(number: u16) -> Result<Self, Never> {
    Ok(Self(number.to_string()))
  }

  fn draft(number: u8) -> Result<Self, Never> {
    Ok(Self(format!("{number}.draft")))
  }
}

impl AsRef<Path> for EntryName {
  fn as_ref(&self) -> &Path {
    Path::new(&self.0)
  }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Reason {
  Checkpoint,
  Logout,
  Reboot,
  Poweroff,
  Sleep,
  Hibernate,
  Pause,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
  Current,
  Committed(u64),
  Ephemeral,
  AtRisk,
}

struct Frame {
  id: u64,
  tag: u8,
  value: u64,
}

impl Frame {
  fn encode(&self) -> Result<Vec<u8>, Never> {
    let mut bytes = Vec::with_capacity(18);
    bytes.extend([1, self.tag]);
    bytes.extend(self.id.to_le_bytes());
    bytes.extend(self.value.to_le_bytes());
    Ok(bytes)
  }

  fn decode(bytes: &[u8]) -> io::Result<Self> {
    let (tag, body) = match bytes {
      [1, tag, body @ ..] => (*tag, body),
      _ => return Err(io::Error::from(io::ErrorKind::InvalidData)),
    };
    let (serial, payload) = body.split_at_checked(8).ok_or(io::ErrorKind::InvalidData)?;
    let id = serial.try_into().map_err(|_| io::ErrorKind::InvalidData)?;
    let value = payload.try_into().map_err(|_| io::ErrorKind::InvalidData)?;
    Ok(Self {
      id: u64::from_le_bytes(id),
      tag,
      value: u64::from_le_bytes(value),
    })
  }
}

impl Reason {
  fn tag(self) -> Result<u8, Never> {
    Ok(match self {
      Self::Checkpoint => 1,
      Self::Logout => 2,
      Self::Reboot => 3,
      Self::Poweroff => 4,
      Self::Sleep => 5,
      Self::Hibernate => 6,
      Self::Pause => 7,
    })
  }

  fn decode(value: u8) -> io::Result<Self> {
    Ok(match value {
      1 => Self::Checkpoint,
      2 => Self::Logout,
      3 => Self::Reboot,
      4 => Self::Poweroff,
      5 => Self::Sleep,
      6 => Self::Hibernate,
      7 => Self::Pause,
      _ => return Err(io::Error::from(io::ErrorKind::InvalidData)),
    })
  }
}

impl Outcome {
  fn response(self, id: u64) -> Result<Frame, Never> {
    let (tag, value) = match self {
      Self::Current => (8, 0),
      Self::Committed(revision) => (9, revision),
      Self::Ephemeral => (10, 0),
      Self::AtRisk => (11, 0),
    };
    Ok(Frame { tag, value, id })
  }

  fn decode(frame: Frame, expected: u64) -> Result<Self, Never> {
    Ok(match (frame.id == expected, frame.tag, frame.value) {
      (true, 8, 0) => Self::Current,
      (true, 9, revision) => Self::Committed(revision),
      (true, 10, 0) => Self::Ephemeral,
      _ => Self::AtRisk,
    })
  }
}

fn directory() -> io::Result<PathBuf> {
  let Ok(root) = LocalPlaces::run(console_device_locations::runtime());
  let runtime = root.ok_or_else(|| io::Error::other("no private session runtime directory"))?;
  require_private_directory(&runtime)?;
  let registry = runtime.join("console-checkpoints");
  ensure_directory(&registry)?;
  require_private_directory(&registry)?;
  Ok(registry)
}

fn ensure_directory(path: &Path) -> io::Result<()> {
  LocalFiles::run(filesystem::create_private_directory(path)).or_else(|fault| {
    match fault.kind().cmp(&io::ErrorKind::AlreadyExists) {
      Ordering::Equal => Ok(()),
      Ordering::Less | Ordering::Greater => Err(fault),
    }
  })
}

fn require_private_directory(path: &Path) -> io::Result<()> {
  let metadata = LocalFiles::run(filesystem::link_metadata(path))?;
  let Ok(user) = LocalPlaces.user_id();

  match (
    metadata.is_dir(),
    metadata.uid() == user,
    metadata.mode() & 0o077,
  ) {
    (true, true, 0) => Ok(()),
    _ => Err(io::Error::from(io::ErrorKind::PermissionDenied)),
  }
}

fn claim(at: &Path) -> io::Result<Option<File>> {
  let lock = LocalFiles::run(filesystem::open_nonblocking_lock_file(
    &at.with_extension("lock"),
  ))?;

  match run_shared(filesystem::try_lock(), &lock) {
    Ok(()) => Ok(Some(lock)),
    Err(TryLockError::WouldBlock) => Ok(None),
    Err(TryLockError::Error(fault)) => Err(fault),
  }
}

fn remove_socket(at: &Path) -> io::Result<()> {
  match LocalFiles::run(filesystem::link_metadata(at)) {
    Ok(metadata) => {
      metadata
        .file_type()
        .is_socket()
        .then_some(())
        .ok_or(io::ErrorKind::AlreadyExists)?;
      LocalFiles::run(filesystem::remove_file(at))
    }
    Err(fault) => filesystem::missing_is_gone(fault),
  }
}

pub struct Participant {
  socket: UnixDatagram,
  path: PathBuf,
  _lease: File,
}

impl AsFd for Participant {
  fn as_fd(&self) -> BorrowedFd<'_> {
    self.socket.as_fd()
  }
}

impl Drop for Participant {
  fn drop(&mut self) {
    let Ok(()) = console_core_state_machine::portable::run_on_drop(
      Self::withdraw,
      self,
      "Revoke outstanding replies and unlink the socket before releasing the slot lock.",
    );
  }
}

impl Participant {
  fn withdraw(&mut self) -> Result<(), Never> {
    match run_shared(unix_datagram::shutdown(), &self.socket) {
      Ok(()) => {}
      Err(fault) => console_core_logging::warn!("revoking checkpoint replies: {fault}"),
    }

    match remove_socket(&self.path) {
      Ok(()) => {}
      Err(fault) => console_core_logging::warn!("releasing checkpoint endpoint: {fault}"),
    }

    Ok(())
  }

  pub fn register() -> io::Result<Self> {
    let root = directory()?;
    Self::register_at(&root)
  }

  fn register_at(root: &Path) -> io::Result<Self> {
    for index in 0..SLOTS {
      let Ok(name) = EntryName::checkpoint(index);
      let path = root.join(name);
      let available = claim(&path)?;
      let lease = match available {
        Some(lease) => lease,
        None => continue,
      };
      return Self::bind(path, lease);
    }

    Err(io::Error::other("all checkpoint slots are occupied"))
  }

  fn bind(path: PathBuf, lease: File) -> io::Result<Self> {
    remove_socket(&path)?;
    let socket = LocalDatagrams::run(unix_datagram::bind(&path))?;
    let participant = Self {
      socket,
      path,
      _lease: lease,
    };
    run_shared(unix_datagram::nonblocking(), &participant.socket)?;
    Ok(participant)
  }

  pub fn poll(&self) -> io::Result<Option<Prepare>> {
    let mut buffer = RECEIVE_BUFFER;
    let (bytes, peer) = match run_shared(unix_datagram::receive_from(&mut buffer), &self.socket) {
      Ok((count, peer)) => (
        {
          let Ok(end) = console_core_number_conversion::index(count);
          buffer.get(..end)
        },
        peer,
      ),
      Err(fault) => return read_fault(fault),
    };
    let received = bytes.ok_or(io::ErrorKind::InvalidData)?;
    let frame = Frame::decode(received)?;
    self.request(frame, peer)
  }

  fn request(&self, frame: Frame, peer: SocketAddr) -> io::Result<Option<Prepare>> {
    let reason = Reason::decode(frame.tag)?;
    let Ok(now) = SystemMonotonicClock::observe();
    let elapsed = measurements::monotonic()?;
    let remaining = Duration::from_nanos(frame.value).within_limits_subtract(elapsed);

    match remaining {
      Duration::ZERO => Ok(None),
      budget => self
        .prepare(frame.id, reason, peer, (now, budget))
        .map(Some),
    }
  }

  fn prepare(
    &self,
    id: u64,
    reason: Reason,
    peer: SocketAddr,
    (now, remaining): (Instant, Duration),
  ) -> io::Result<Prepare> {
    (remaining <= LIMIT)
      .then_some(())
      .ok_or(io::ErrorKind::InvalidData)?;
    peer.as_abstract_name().ok_or(io::ErrorKind::InvalidData)?;
    let deadline = now
      .checked_add(remaining)
      .ok_or(io::ErrorKind::InvalidData)?;
    let socket = run_shared(unix_datagram::duplicate(), &self.socket)?;
    Ok(Prepare {
      reason,
      id,
      deadline,
      peer,
      socket,
    })
  }
}

#[doc = "One bounded reply owns a duplicate descriptor. Participant shutdown revokes all copies."]
#[derive(Debug)]
pub struct Prepare {
  pub reason: Reason,
  pub id: u64,
  pub deadline: Instant,
  peer: SocketAddr,
  socket: UnixDatagram,
}

impl Prepare {
  pub fn reply(self, outcome: Outcome) -> io::Result<()> {
    let Ok(now) = SystemMonotonicClock::observe();

    (now < self.deadline)
      .then_some(())
      .ok_or(io::ErrorKind::TimedOut)?;

    let Ok(frame) = outcome.response(self.id);
    let Ok(bytes) = frame.encode();
    run_shared(
      unix_datagram::send_to_address(&bytes, &self.peer),
      &self.socket,
    )
  }
}

#[doc = "For actors without a descriptor loop. Drop wakes and joins the listener."]
#[doc = "The handler should enqueue a bounded request and leave acknowledgment to the actor."]
#[must_use = "dropping the listener withdraws this registration"]
pub struct Listener {
  _worker: Fiber<File, (), io::Error>,
}

impl Listener {
  pub fn start(handler: impl FnMut(Prepare) + Send + 'static) -> io::Result<Self> {
    let endpoint = Participant::register()?;
    Self::listen(endpoint, handler)
  }

  fn listen(
    endpoint: Participant,
    handler: impl FnMut(Prepare) + Send + 'static,
  ) -> io::Result<Self> {
    let stop = LocalWakeups::run(latch::pipe())?;
    let worker = LocalThreads::run(Fiber::start(stop.saying, move || {
      let outcome = iterate(handler, |dispatch| {
        let ready = LocalWakeups::run(latch::wait(
          stop.waiting.as_fd(),
          Some(endpoint.as_fd()),
          None,
        ));
        Self::turn(&endpoint, ready, dispatch)
      });

      match outcome {
        Ok(exit) => exit,
        Err(fault) => Exit::Failure(Cause::Fail(io::Error::other(fault))),
      }
    }))?;
    Ok(Self { _worker: worker })
  }

  fn turn<Handler: FnMut(Prepare)>(
    endpoint: &Participant,
    ready: io::Result<Ready>,
    dispatch: Handler,
  ) -> Result<Step<Handler, Exit<(), io::Error>>, Never> {
    Ok(match ready {
      Ok(Ready::Stopped) => Step::Halt(Exit::Success(())),
      Ok(Ready::Elapsed) => Step::Again(dispatch),
      Ok(Ready::Readable) => return Self::dispatch(endpoint, dispatch),
      Err(fault) => Step::Halt(Exit::Failure(Cause::Fail(fault))),
    })
  }

  fn dispatch<Handler: FnMut(Prepare)>(
    endpoint: &Participant,
    mut dispatch: Handler,
  ) -> Result<Step<Handler, Exit<(), io::Error>>, Never> {
    Ok(match endpoint.poll() {
      Ok(Some(request)) => {
        dispatch(request);
        Step::Again(dispatch)
      }
      Ok(None) => Step::Again(dispatch),
      Err(fault) => match fault.kind().cmp(&io::ErrorKind::InvalidData) {
        Ordering::Equal => Step::Again(dispatch),
        Ordering::Less | Ordering::Greater => Step::Halt(Exit::Failure(Cause::Fail(fault))),
      },
    })
  }
}

#[derive(Debug, Default)]
pub struct Report {
  pub outcomes: Vec<Outcome>,
}

impl Report {
  pub fn require_current(&self) -> io::Result<()> {
    (!self.outcomes.contains(&Outcome::AtRisk))
      .then_some(())
      .ok_or_else(|| {
        io::Error::other("unsaved work may be at risk. Save or recover it before trying again.")
      })
  }
}

pub fn prepare(reason: Reason, budget: Duration) -> io::Result<Report> {
  let batch = Preparation::begin(reason, budget)?;
  batch.finish()
}

pub fn best_effort(reason: Reason, budget: Duration) -> Result<(), Never> {
  match prepare(reason, budget).and_then(|report| report.require_current()) {
    Ok(()) => {}
    Err(fault) => console_core_logging::warn!("preparing for {reason:?}: {fault}"),
  }

  Ok(())
}

pub struct Preparation {
  id: u64,
  deadline: Duration,
  pending: Vec<UnixDatagram>,
  report: Report,
}

impl Preparation {
  #[doc = "Dispatch before waiting so logind's lock and checkpoints can run in parallel."]
  pub fn begin(reason: Reason, budget: Duration) -> io::Result<Self> {
    let root = directory()?;
    Self::start(&root, reason, budget)
  }

  fn start(root: &Path, reason: Reason, budget: Duration) -> io::Result<Self> {
    let now = measurements::monotonic()?;
    let deadline = now.within_limits_add(budget.min(LIMIT));
    let mut random = [0; 8];
    SystemRandomness.fill(&mut random)?;
    let id = u64::from_le_bytes(random);
    let Ok(tag) = reason.tag();
    let value = u64::try_from(deadline.as_nanos()).map_err(|_| io::ErrorKind::InvalidData)?;
    let Ok(frame) = Frame { id, tag, value }.encode();
    let mut batch = Self {
      id,
      deadline,
      pending: Vec::new(),
      report: Report::default(),
    };

    for index in 0..SLOTS {
      let Ok(name) = EntryName::checkpoint(index);
      let path = root.join(name);

      batch.contact(&path, &frame)?;
    }

    Ok(batch)
  }

  fn contact(&mut self, path: &Path, frame: &[u8]) -> io::Result<()> {
    let metadata = match LocalFiles::run(filesystem::link_metadata(path)) {
      Ok(meta) => meta,
      Err(fault) => return filesystem::missing_is_gone(fault),
    };
    metadata
      .file_type()
      .is_socket()
      .then_some(())
      .ok_or(io::ErrorKind::InvalidData)?;
    let available = claim(path)?;
    self.contact_claimed(path, frame, available)
  }

  fn contact_claimed(
    &mut self,
    path: &Path,
    frame: &[u8],
    available: Option<File>,
  ) -> io::Result<()> {
    match available {
      Some(_stale) => remove_socket(path),
      None => {
        match dispatch(path, frame) {
          Ok(socket) => self.pending.push(socket),
          Err(fault) => {
            console_core_logging::debug!("checkpoint dispatch failed: {fault}");
            self.report.outcomes.push(Outcome::AtRisk);
          }
        }

        Ok(())
      }
    }
  }

  pub fn finish(mut self) -> io::Result<Report> {
    for _ in 0..SLOTS {
      let wake = self.wait()?;

      match wake {
        Wake::TimedOut => break,
        Wake::Interrupted => continue,
        Wake::Ready => {
          let Ok(()) = self.collect_replies();
        }
      }
    }

    self
      .report
      .outcomes
      .extend(self.pending.iter().map(|_| Outcome::AtRisk));
    Ok(self.report)
  }

  fn wait(&self) -> io::Result<Wake> {
    match self.pending.as_slice() {
      [] => return Ok(Wake::TimedOut),
      [_, ..] => {}
    }

    let now = measurements::monotonic()?;

    match self.deadline.within_limits_subtract(now) {
      Duration::ZERO => Ok(Wake::TimedOut),
      remaining => self.poll_replies(remaining),
    }
  }

  fn poll_replies(&self, remaining: Duration) -> io::Result<Wake> {
    let mut sources: Vec<_> = self
      .pending
      .iter()
      .map(|socket| WatchSource::from((socket, Conditions::READABLE)))
      .collect();
    let wake = LocalPolling.wait(&mut sources, Some(remaining))?;
    drop(sources);

    match wake {
      Wake::TimedOut | Wake::Interrupted => Ok(wake),
      Wake::Ready => self.check_deadline(),
    }
  }

  fn check_deadline(&self) -> io::Result<Wake> {
    let observed = measurements::monotonic()?;

    match observed.cmp(&self.deadline) {
      Ordering::Less => Ok(Wake::Ready),
      Ordering::Equal | Ordering::Greater => Ok(Wake::TimedOut),
    }
  }

  fn collect_replies(&mut self) -> Result<(), Never> {
    let mut waiting = Vec::with_capacity(self.pending.len());

    for socket in self.pending.drain(..) {
      match receive(&socket, self.id) {
        Ok(None) => waiting.push(socket),
        Ok(Some(outcome)) => self.report.outcomes.push(outcome),
        Err(fault) => {
          console_core_logging::debug!("checkpoint response failed: {fault}");
          self.report.outcomes.push(Outcome::AtRisk);
        }
      }
    }

    self.pending = waiting;
    Ok(())
  }
}

fn dispatch(path: &Path, request: &[u8]) -> io::Result<UnixDatagram> {
  let socket = LocalDatagrams::run(unix_datagram::unnamed())?;
  run_shared(unix_datagram::nonblocking(), &socket)?;
  run_shared(unix_datagram::connect(path), &socket)?;
  run_shared(unix_datagram::send(request), &socket)?;
  Ok(socket)
}

fn read_fault<T>(fault: io::Error) -> io::Result<Option<T>> {
  match fault.kind().cmp(&io::ErrorKind::WouldBlock) {
    Ordering::Equal => Ok(None),
    Ordering::Less | Ordering::Greater => Err(fault),
  }
}

fn receive(socket: &UnixDatagram, expected: u64) -> io::Result<Option<Outcome>> {
  let mut buffer = RECEIVE_BUFFER;
  let bytes = match run_shared(unix_datagram::receive(&mut buffer), socket) {
    Ok(count) => {
      let Ok(end) = console_core_number_conversion::index(count);
      buffer.get(..end)
    }
    Err(fault) => return read_fault(fault),
  };
  let received = bytes.ok_or(io::ErrorKind::InvalidData)?;
  let frame = Frame::decode(received)?;
  let Ok(outcome) = Outcome::decode(frame, expected);
  Ok(Some(outcome))
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_operating_system_temporary_directories::{LocalTemporaryDirectories, private};

  pub(super) fn with_runtime(check: impl FnOnce(&Path) -> io::Result<()>) -> io::Result<()> {
    let root = LocalTemporaryDirectories::run(private("checkpoint")).map_err(io::Error::other)?;
    let checked = check(&root);
    LocalFiles::run(filesystem::remove_folder_tree(root))?;
    checked
  }

  #[test]
  fn dropping_an_idle_listener_joins_the_worker_and_releases_the_registration() -> io::Result<()>
  {
    with_runtime(|root| {
      let endpoint = Participant::register_at(root)?;
      let listener = Listener::listen(endpoint, |request| {
        let _result = request.reply(Outcome::Committed(4));
      })?;
      let batch = Preparation::start(root, Reason::Poweroff, LIMIT)?;
      let report = batch.finish()?;
      assert_eq!(report.outcomes, [Outcome::Committed(4)]);
      drop(listener);
      let next = Preparation::start(root, Reason::Checkpoint, LIMIT)?;
      assert!(next.pending.is_empty());
      Ok(())
    })
  }

  #[test]
  fn all_participants_receive_the_same_request_before_waiting() -> io::Result<()> {
    with_runtime(|root| {
      let editor = Participant::register_at(root)?;
      let browser = Participant::register_at(root)?;
      let idle = editor.poll()?;
      assert!(idle.is_none());
      let batch = Preparation::start(root, Reason::Checkpoint, LIMIT)?;
      let first_pending = editor.poll()?;
      let first = first_pending.ok_or(io::ErrorKind::NotFound)?;
      let second_pending = browser.poll()?;
      let second = second_pending.ok_or(io::ErrorKind::NotFound)?;
      assert_eq!(first.id, second.id);
      assert_eq!(first.reason, Reason::Checkpoint);
      second.reply(Outcome::Current)?;
      first.reply(Outcome::Committed(9))?;
      let report = batch.finish()?;
      report.require_current()?;
      assert_eq!(report.outcomes.len(), 2);
      assert!(report.outcomes.contains(&Outcome::Committed(9)));
      assert!(report.outcomes.contains(&Outcome::Current));
      Ok(())
    })
  }

  #[test]
  fn missing_replies_share_one_deadline_and_late_replies_cannot_clear_a_new_request()
  -> io::Result<()> {
    with_runtime(|root| {
      let first = Participant::register_at(root)?;
      let silent = Participant::register_at(root)?;
      let batch = Preparation::start(root, Reason::Sleep, Duration::from_millis(100))?;
      let old = first.poll()?;
      let report = batch.finish()?;
      assert_eq!(report.outcomes, [Outcome::AtRisk, Outcome::AtRisk]);
      assert!(
        matches!(report.require_current(), Err(fault) if fault.kind() == io::ErrorKind::Other)
      );
      let next = Preparation::start(root, Reason::Hibernate, LIMIT)?;

      match old {
        Some(expired) => assert!(
          matches!(expired.reply(Outcome::Current), Err(fault) if fault.kind() == io::ErrorKind::TimedOut)
        ),
        None => {}
      }

      let request_pending = first.poll()?;
      let request = request_pending.ok_or(io::ErrorKind::NotFound)?;
      assert_eq!(request.reason, Reason::Hibernate);
      request.reply(Outcome::AtRisk)?;
      let expired = silent.poll()?;
      assert!(expired.is_none());
      let current_pending = silent.poll()?;
      let current = current_pending.ok_or(io::ErrorKind::NotFound)?;
      current.reply(Outcome::Ephemeral)?;
      let latest = next.finish()?;
      assert!(latest.outcomes.contains(&Outcome::Ephemeral));
      assert!(latest.outcomes.contains(&Outcome::AtRisk));
      Ok(())
    })
  }

  #[test]
  fn registration_refuses_exhausted_slots_without_displacing_a_live_owner() -> io::Result<()> {
    with_runtime(|root| {
      let mut leases = Vec::new();

      for index in 0..SLOTS {
        let Ok(name) = EntryName::checkpoint(index);
        let held = claim(&root.join(name))?;
        let lease = held.ok_or(io::ErrorKind::AlreadyExists)?;
        leases.push(lease);
      }

      assert!(
        matches!(Participant::register_at(root), Err(fault) if fault.kind() == io::ErrorKind::Other)
      );
      drop(leases.pop());
      let _new_owner = Participant::register_at(root)?;
      assert!(
        matches!(Participant::register_at(root), Err(fault) if fault.kind() == io::ErrorKind::Other)
      );
      Ok(())
    })
  }

  #[test]
  fn replacement_withdraws_reply_authority_and_a_stale_endpoint_is_reclaimed() -> io::Result<()> {
    with_runtime(|root| {
      let stale = root.join("0");
      let abandoned = LocalDatagrams::run(unix_datagram::bind(&stale))?;
      drop(abandoned);
      let empty = Preparation::start(root, Reason::Pause, LIMIT)?;
      let initial = empty.finish()?;
      assert!(initial.outcomes.is_empty());
      let first = Participant::register_at(root)?;
      let batch = Preparation::start(root, Reason::Logout, LIMIT)?;
      let request_pending = first.poll()?;
      let request = request_pending.ok_or(io::ErrorKind::NotFound)?;
      drop(first);
      let replacement = Participant::register_at(root)?;
      assert!(
        matches!(request.reply(Outcome::Current), Err(fault) if fault.kind() == io::ErrorKind::BrokenPipe)
      );
      let idle = replacement.poll()?;
      assert!(idle.is_none());
      drop(batch);
      let next = Preparation::start(root, Reason::Reboot, LIMIT)?;
      let retry = replacement.poll()?;
      let fresh = retry.ok_or(io::ErrorKind::NotFound)?;
      fresh.reply(Outcome::AtRisk)?;
      let latest = next.finish()?;
      assert_eq!(latest.outcomes, [Outcome::AtRisk]);
      Ok(())
    })
  }

  #[test]
  fn bounded_frames_reject_malformed_or_mismatched_results() {
    assert!(
      matches!(Frame::decode(&[]), Err(fault) if fault.kind() == io::ErrorKind::InvalidData)
    );
    assert!(
      matches!(Frame::decode(&[1; 19]), Err(fault) if fault.kind() == io::ErrorKind::InvalidData)
    );
    let Ok(receipt) = Outcome::Committed(9).response(12);
    assert_eq!(Outcome::decode(receipt, 13), Ok(Outcome::AtRisk));
  }
}
