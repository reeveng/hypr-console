use super::*;
use console_core_time::DurationArithmetic;

use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::os::fd::AsFd;
use std::sync::mpsc::sync_channel;

use console_compositor::workspace_snapshot::Snapshot;
use console_core_effect::async_effect::TestClock;
use console_core_reconnect::{FIRST, LONGEST};
use console_operating_system::latch;
use console_operating_system_descriptors::{Conditions, WatchSource, wait_sources};

const LIMIT: Duration = Duration::from_secs(2);
type Failure = Box<dyn std::error::Error>;

fn pair() -> io::Result<(UnixStream, File)> {
  let (socket, peer) = UnixStream::pair()?;
  socket.set_nonblocking(true)?;
  peer.set_nonblocking(true)?;
  let peer_file = File::from(OwnedFd::from(peer));
  Ok((socket, peer_file))
}

#[must_use = "iterators are lazy and must be consumed"]
#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  expect(
    explicit002_infallible_result,
    reason = "the test creates the factory and the returned callback reports when its socket queue is exhausted"
  )
)]
fn sockets(
  sockets: impl IntoIterator<Item = UnixStream>,
) -> impl Fn() -> Result<UnixStream, Error> + Send + Sync + 'static {
  let pending = Mutex::new(sockets.into_iter().collect::<VecDeque<_>>());
  move || pending.lock().pop_front().ok_or(Error::Closed)
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the test observes the same readiness registration as its scoped socket worker"
  )
)]
fn start(
  wake: File,
  clock: &TestClock,
  readiness: &Arc<Readiness>,
  open: impl Fn() -> Result<UnixStream, Error> + Send + Sync + 'static,
) -> Result<Watch, Error> {
  Watch::start(
    Runtime::with_test_clock(clock.clone()),
    wake,
    Trace::Disabled,
    Arc::clone(readiness),
    open,
  )
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the test observes the same readiness registration as its scoped socket worker"
  )
)]
fn shared_readiness() -> io::Result<Arc<Readiness>> {
  let driver = Readiness::new()?;

  Ok(Arc::new(driver))
}

#[cfg_attr(
  dylint_lib = "explicit057_no_unbounded_wait",
  expect(
    explicit057_no_unbounded_wait,
    reason = "the test polls with a deadline before reading this nonblocking socket"
  )
)]
fn next_request(peer: &mut File) -> io::Result<()> {
  let ready = events(&*peer, LIMIT)?;
  assert!(ready & Conditions::READABLE == Conditions::READABLE);
  let mut bytes = *b"ipc 1 3 1 -\n";
  peer.read_exact(&mut bytes)?;
  assert_eq!(&bytes, b"ipc 1 3 1 -\n");
  Ok(())
}

fn events(descriptor: impl AsFd, wait: Duration) -> io::Result<Conditions> {
  let mut ready = [WatchSource::from((&descriptor, Conditions::READABLE))];
  let timeout = wait;
  let _found = wait_sources(&mut ready, Some(&timeout))?;
  let [observed] = ready;
  Ok(observed.observed)
}

fn require_flags(descriptor: impl AsFd, wait: Duration, flags: Conditions) -> io::Result<()> {
  let observed = events(descriptor, wait)?;
  assert_eq!(observed & flags, flags);

  Ok(())
}

fn half_reply(peer: &mut File, readiness: &Readiness, awaiting: u64) -> io::Result<()> {
  peer.write_all(b"ipc 1 102 1 ")?;
  let _rearmed = readiness.wait_until_reading(Some(awaiting), LIMIT)?;
  Ok(())
}

fn fresh(generation: u64) -> Result<Workspace, Never> {
  Ok(Workspace::Fresh {
    generation,
    revision: 1,
    snapshot: Snapshot {
      front: None,
      workspaces: Vec::new(),
      clients: Vec::new(),
      monitors: Vec::new(),
    },
  })
}

#[test]
fn dropping_the_watch_joins_an_in_flight_handshake_and_closes_the_socket() -> Result<(), Failure>
{
  let (socket, mut peer) = pair()?;
  let wake = latch::LocalWakeups::run(latch::pipe())?;
  let clock = TestClock::default();
  let readiness = shared_readiness()?;
  let watch = start(wake.saying, &clock, &readiness, sockets([socket]))?;
  next_request(&mut peer)?;
  let awaiting = readiness.wait_until_reading(None, LIMIT)?;
  half_reply(&mut peer, &readiness, awaiting)?;
  assert!(matches!(watch.take(), Ok(None)));

  drop(watch);

  require_flags(&peer, Duration::ZERO, Conditions::CLOSED)?;
  require_flags(&wake.waiting, Duration::ZERO, Conditions::CLOSED)?;
  let late = peer.write_all(b"\"stale\"\n");
  assert!(matches!(late, Err(fault) if fault.kind() == io::ErrorKind::BrokenPipe));
  Ok(())
}

#[test]
fn a_timed_out_request_closes_before_reconnect_and_its_late_reply_is_discarded()
-> Result<(), Failure> {
  let (original, mut old_peer) = pair()?;
  let (replacement, mut new_peer) = pair()?;
  let wake = latch::LocalWakeups::run(latch::pipe())?;
  let clock = TestClock::default();
  let readiness = shared_readiness()?;
  let watch = start(
    wake.saying,
    &clock,
    &readiness,
    sockets([original, replacement]),
  )?;

  next_request(&mut old_peer)?;
  let awaiting = readiness.wait_until_reading(None, LIMIT)?;
  let half = HANDSHAKE_TIME / 2;
  clock.adjust(half);
  half_reply(&mut old_peer, &readiness, awaiting)?;
  clock.adjust(HANDSHAKE_TIME.within_limits_subtract(half));
  require_flags(&wake.waiting, LIMIT, Conditions::READABLE)?;
  assert!(matches!(watch.take(), Ok(Some(Workspace::Stale))));
  let Ok(()) = latch::LocalWakeups::run(latch::drain(&wake.waiting));
  clock.wait_for_sleepers(1, LIMIT)?;
  require_flags(&old_peer, Duration::ZERO, Conditions::CLOSED)?;

  clock.adjust(FIRST);
  next_request(&mut new_peer)?;
  let Ok(stale) = fresh(7);
  let old_reply = Reply::Workspace(stale).line(1)?;
  let tail = old_reply
    .strip_prefix("ipc 1 102 1 ")
    .ok_or(Error::InvalidReply)?;
  let late = old_peer.write_all(tail.as_bytes());
  assert!(matches!(late, Err(fault) if fault.kind() == io::ErrorKind::BrokenPipe));

  let Ok(answer) = fresh(8);
  let new_reply = Reply::Workspace(answer.clone()).line(1)?;
  new_peer.write_all(new_reply.as_bytes())?;
  require_flags(&wake.waiting, LIMIT, Conditions::READABLE)?;
  let Ok(latest) = watch.take();
  assert_eq!(latest, Some(answer));

  let Ok(update) = fresh(9);
  let line = Reply::Workspace(update.clone()).line(0)?;
  let Ok(()) = latch::LocalWakeups::run(latch::drain(&wake.waiting));
  new_peer.write_all(line.as_bytes())?;
  require_flags(&wake.waiting, LIMIT, Conditions::READABLE)?;
  let Ok(published) = watch.take();
  assert_eq!(published, Some(update));
  assert!(matches!(watch.close(), Exit::Failure(Cause::Interrupt)));
  require_flags(&new_peer, Duration::ZERO, Conditions::CLOSED)?;
  Ok(())
}

#[test]
fn a_fatal_workspace_failure_publishes_stale_and_exits_without_retrying() -> Result<(), Failure> {
  let (socket, mut peer) = pair()?;
  let wake = latch::LocalWakeups::run(latch::pipe())?;
  let clock = TestClock::default();
  let readiness = shared_readiness()?;
  let watch = start(wake.saying, &clock, &readiness, sockets([socket]))?;
  next_request(&mut peer)?;
  let reply = Reply::Failure(super::super::ProtocolError::UnsupportedVersion).line(1)?;
  peer.write_all(reply.as_bytes())?;
  require_flags(&wake.waiting, LIMIT, Conditions::READABLE)?;
  assert!(matches!(watch.take(), Ok(Some(Workspace::Stale))));
  let Ok(()) = latch::LocalWakeups::run(latch::drain(&wake.waiting));

  require_flags(&wake.waiting, LIMIT, Conditions::CLOSED)?;
  assert!(matches!(
    watch.close(),
    Exit::Failure(Cause::Fail(Error::Remote(
      super::super::ProtocolError::UnsupportedVersion
    )))
  ));
  Ok(())
}

#[test]
fn interruption_during_backoff_prevents_another_workspace_connection() -> Result<(), Failure> {
  let wake = latch::LocalWakeups::run(latch::pipe())?;
  let clock = TestClock::default();
  let time = clock.clone();
  let (attempt, attempts) = sync_channel(4);
  let readiness = shared_readiness()?;
  let watch = start(wake.saying, &clock, &readiness, move || {
    let _observed = attempt.try_send(time.elapsed());
    Err(Error::Closed)
  })?;
  clock.wait_for_sleepers(1, LIMIT)?;
  let first = attempts.recv_timeout(LIMIT)?;
  assert_eq!(first, Duration::ZERO);
  clock.adjust(FIRST);
  clock.wait_for_sleepers(1, LIMIT)?;
  let second = attempts.recv_timeout(LIMIT)?;
  assert_eq!(second, FIRST);

  assert!(matches!(watch.close(), Exit::Failure(Cause::Interrupt)));
  clock.adjust(LONGEST);
  assert!(matches!(
    attempts.try_recv(),
    Err(std::sync::mpsc::TryRecvError::Disconnected)
  ));
  Ok(())
}

#[test]
#[cfg_attr(
  dylint_lib = "explicit057_no_unbounded_wait",
  expect(
    explicit057_no_unbounded_wait,
    reason = "the test checks for EOF on a nonblocking socket after the scope has joined"
  )
)]
fn interruption_during_acquisition_releases_the_late_socket() -> Result<(), Failure> {
  let wake = latch::LocalWakeups::run(latch::pipe())?;
  let (socket, mut peer) = pair()?;
  let (report, entering) = sync_channel(1);
  let (release, released) = sync_channel(1);
  let gate = Mutex::new(released);
  let open = sockets([socket]);
  let clock = TestClock::default();
  let readiness = shared_readiness()?;
  let mut watch = start(wake.saying, &clock, &readiness, move || {
    report.try_send(()).map_err(io::Error::other)?;
    gate.lock().recv_timeout(LIMIT).map_err(io::Error::other)?;
    open()
  })?;

  entering.recv_timeout(LIMIT)?;
  let Ok(()) = watch.scope.request_interrupt();
  release.try_send(())?;
  assert!(matches!(watch.close(), Exit::Failure(Cause::Interrupt)));
  let mut byte = [0];
  let eof = peer.read(&mut byte).map(|count| count == 0)?;
  assert!(eof);
  let wake_flags = events(&wake.waiting, Duration::ZERO)?;
  assert!(wake_flags & Conditions::CLOSED == Conditions::CLOSED);
  assert!(wake_flags & Conditions::READABLE != Conditions::READABLE);
  Ok(())
}

#[test]
fn the_handshake_deadline_also_covers_a_blocked_write() -> Result<(), Failure> {
  let (socket, peer) = pair()?;
  let filled = (0_u32..1024).find_map(|_| {
    match console_operating_system_descriptors::write_available(&socket, &[0; 4096]) {
      Ok(_) => None,
      Err(fault) => Some(fault),
    }
  });
  assert_eq!(
    filled.map(|fault| fault.kind()),
    Some(io::ErrorKind::WouldBlock)
  );

  let wake = latch::LocalWakeups::run(latch::pipe())?;
  let clock = TestClock::default();
  let readiness = shared_readiness()?;
  let watch = start(wake.saying, &clock, &readiness, sockets([socket]))?;
  clock.wait_for_sleepers(1, LIMIT)?;
  clock.adjust(HANDSHAKE_TIME);
  require_flags(&wake.waiting, LIMIT, Conditions::READABLE)?;
  assert!(matches!(watch.take(), Ok(Some(Workspace::Stale))));
  require_flags(&peer, Duration::ZERO, Conditions::CLOSED)?;
  assert!(matches!(watch.close(), Exit::Failure(Cause::Interrupt)));
  Ok(())
}
