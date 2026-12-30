use super::*;
use console_core_time::DurationArithmetic;

use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::os::fd::AsFd;
use std::sync::mpsc::sync_channel;

use console_compositor::workspace_snapshot::Snapshot;
use console_core_effect::async_effect::TestClock;
use console_core_effect::reconnect::{FIRST, LONGEST};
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
struct Subscription {
  watch: Watch,
  waiting: OwnedFd,
  clock: TestClock,
  readiness: Arc<Readiness>,
}

impl Subscription {
  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "the test must wait for the worker's own readiness registration before writing a partial reply"
    )
  )]
  fn start(
    clock: TestClock,
    open: impl Fn() -> Result<UnixStream, Error> + Send + Sync + 'static,
  ) -> Result<Self, Error> {
    let wake = latch::LocalWakeups::run(latch::pipe())?;
    let driver = Readiness::new()?;
    let readiness = Arc::new(driver);
    let watch = Watch::start(
      Runtime::from(clock.clone()),
      wake.saying,
      Trace::Disabled,
      Arc::clone(&readiness),
      open,
    )?;

    Ok(Self {
      watch,
      waiting: wake.waiting,
      clock,
      readiness,
    })
  }

  fn partial_handshake(&self, peer: &mut File) -> io::Result<()> {
    next_request(peer)?;
    let awaiting = self.readiness.wait_until_reading(None, LIMIT)?;
    half_reply(peer, &self.readiness, awaiting)
  }

  fn expire_handshake(&self, peer: &mut File) -> io::Result<()> {
    next_request(peer)?;
    let awaiting = self.readiness.wait_until_reading(None, LIMIT)?;
    let half = HANDSHAKE_TIME / 2;
    let Ok(()) = self.clock.adjust(half);
    half_reply(peer, &self.readiness, awaiting)?;
    let Ok(()) = self
      .clock
      .adjust(HANDSHAKE_TIME.within_limits_subtract(half));
    self.expect_stale()?;
    self.clock.wait_for_sleepers(1, LIMIT)
  }

  fn expect_stale(&self) -> io::Result<()> {
    require_flags(&self.waiting, LIMIT, Conditions::READABLE)?;
    assert!(matches!(self.watch.take(), Ok(Some(Workspace::Stale))));
    let Ok(()) = latch::LocalWakeups::run(latch::drain(&self.waiting));
    Ok(())
  }

  fn expect_fresh(&self, peer: &mut File, serial: u64, answer: Workspace) -> Result<(), Failure> {
    let line = Reply::Workspace(answer.clone()).line(serial)?;
    let Ok(()) = latch::LocalWakeups::run(latch::drain(&self.waiting));
    peer.write_all(line.as_bytes())?;
    require_flags(&self.waiting, LIMIT, Conditions::READABLE)?;
    let Ok(published) = self.watch.take();
    assert_eq!(published, Some(answer));
    Ok(())
  }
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
      focused: None,
      layers: Vec::new(),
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
  let subscription = Subscription::start(TestClock::default(), sockets([socket]))?;
  subscription.partial_handshake(&mut peer)?;
  assert!(matches!(subscription.watch.take(), Ok(None)));

  drop(subscription.watch);

  require_flags(&peer, Duration::ZERO, Conditions::CLOSED)?;
  require_flags(&subscription.waiting, Duration::ZERO, Conditions::CLOSED)?;
  let late = peer.write_all(b"\"stale\"\n");
  assert!(matches!(late, Err(fault) if fault.kind() == io::ErrorKind::BrokenPipe));
  Ok(())
}

#[test]
fn a_timed_out_request_closes_before_reconnect_and_its_late_reply_is_discarded()
-> Result<(), Failure> {
  let (original, mut old_peer) = pair()?;
  let (replacement, mut new_peer) = pair()?;
  let subscription = Subscription::start(TestClock::default(), sockets([original, replacement]))?;
  subscription.expire_handshake(&mut old_peer)?;
  require_flags(&old_peer, Duration::ZERO, Conditions::CLOSED)?;

  let Ok(()) = subscription.clock.adjust(FIRST);
  verify_reconnect(subscription, old_peer, &mut new_peer)
}

fn verify_reconnect(
  subscription: Subscription,
  mut old_peer: File,
  new_peer: &mut File,
) -> Result<(), Failure> {
  next_request(new_peer)?;
  reject_late_reply(&mut old_peer)?;
  let Ok(initial) = fresh(8);
  let Ok(update) = fresh(9);
  subscription.expect_fresh(new_peer, 1, initial)?;
  subscription.expect_fresh(new_peer, 0, update)?;
  assert!(matches!(
    subscription.watch.close(),
    Exit::Failure(Cause::Interrupt)
  ));
  require_flags(new_peer, Duration::ZERO, Conditions::CLOSED)?;
  Ok(())
}

fn reject_late_reply(old_peer: &mut File) -> Result<(), Failure> {
  let Ok(stale) = fresh(7);
  let old_reply = Reply::Workspace(stale).line(1)?;
  let tail = old_reply
    .strip_prefix("ipc 1 102 1 ")
    .ok_or(Error::InvalidReply)?;
  let late = old_peer.write_all(tail.as_bytes());
  assert!(matches!(late, Err(fault) if fault.kind() == io::ErrorKind::BrokenPipe));

  Ok(())
}

#[test]
fn a_repeated_handshake_invalidates_the_snapshot_and_retires_the_connection()
-> Result<(), Failure> {
  let (socket, mut peer) = pair()?;
  let subscription = Subscription::start(TestClock::default(), sockets([socket]))?;
  next_request(&mut peer)?;
  let Ok(first) = fresh(1);
  subscription.expect_fresh(&mut peer, SERIAL, first)?;
  repeat_handshake(subscription, &mut peer)
}

fn repeat_handshake(subscription: Subscription, peer: &mut File) -> Result<(), Failure> {
  let Ok(()) = latch::LocalWakeups::run(latch::drain(&subscription.waiting));

  let Ok(late) = fresh(2);
  let duplicate = Reply::Workspace(late).line(SERIAL)?;
  peer.write_all(duplicate.as_bytes())?;
  subscription.expect_stale()?;
  require_flags(&subscription.waiting, LIMIT, Conditions::CLOSED)?;
  assert!(matches!(
    subscription.watch.close(),
    Exit::Failure(Cause::Fail(Error::InvalidReply))
  ));
  Ok(())
}

#[test]
fn a_fatal_workspace_failure_publishes_stale_and_exits_without_retrying() -> Result<(), Failure> {
  let (socket, mut peer) = pair()?;
  let subscription = Subscription::start(TestClock::default(), sockets([socket]))?;
  reject_version(&mut peer)?;
  subscription.expect_stale()?;
  require_flags(&subscription.waiting, LIMIT, Conditions::CLOSED)?;
  assert!(matches!(
    subscription.watch.close(),
    Exit::Failure(Cause::Fail(Error::Remote(
      super::super::ProtocolError::UnsupportedVersion
    )))
  ));
  Ok(())
}

fn reject_version(peer: &mut File) -> Result<(), Failure> {
  next_request(peer)?;
  let reply = Reply::Failure(super::super::ProtocolError::UnsupportedVersion).line(1)?;
  peer.write_all(reply.as_bytes())?;
  Ok(())
}

fn expect_attempt(
  clock: &TestClock,
  attempts: &std::sync::mpsc::Receiver<Duration>,
  expected: Duration,
) -> Result<(), Failure> {
  clock.wait_for_sleepers(1, LIMIT)?;
  let at = attempts.recv_timeout(LIMIT)?;
  assert_eq!(at, expected);
  Ok(())
}

#[test]
fn interruption_during_backoff_prevents_another_workspace_connection() -> Result<(), Failure> {
  let clock = TestClock::default();
  let time = clock.clone();
  let (attempt, attempts) = sync_channel(4);
  let subscription = Subscription::start(clock, move || {
    let Ok(elapsed) = time.elapsed();
    let _observed = attempt.try_send(elapsed);
    Err(Error::Closed)
  })?;
  expect_attempt(&subscription.clock, &attempts, Duration::ZERO)?;
  let Ok(()) = subscription.clock.adjust(FIRST);
  expect_attempt(&subscription.clock, &attempts, FIRST)?;

  assert!(matches!(
    subscription.watch.close(),
    Exit::Failure(Cause::Interrupt)
  ));
  let Ok(()) = subscription.clock.adjust(LONGEST);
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
  let (socket, mut peer) = pair()?;
  let waiting = interrupt_open(socket)?;
  let mut byte = [0];
  let eof = peer.read(&mut byte).map(|count| count == 0)?;
  assert!(eof);
  let wake_flags = events(&waiting, Duration::ZERO)?;
  assert!(wake_flags & Conditions::CLOSED == Conditions::CLOSED);
  assert!(wake_flags & Conditions::READABLE != Conditions::READABLE);
  Ok(())
}

fn interrupt_open(socket: UnixStream) -> Result<OwnedFd, Failure> {
  let (report, entering) = sync_channel(1);
  let (release, released) = sync_channel(1);
  let gate = Mutex::new(released);
  let open = sockets([socket]);
  let mut subscription = Subscription::start(TestClock::default(), move || {
    report.try_send(()).map_err(io::Error::other)?;
    gate.lock().recv_timeout(LIMIT).map_err(io::Error::other)?;
    open()
  })?;

  entering.recv_timeout(LIMIT)?;
  let Ok(()) = subscription.watch.scope.request_interrupt();
  release.try_send(())?;
  assert!(matches!(
    subscription.watch.close(),
    Exit::Failure(Cause::Interrupt)
  ));
  Ok(subscription.waiting)
}

#[test]
fn the_handshake_deadline_also_covers_a_blocked_write() -> Result<(), Failure> {
  let (socket, peer) = pair()?;
  let Ok(()) = fill_socket(&socket);
  let subscription = Subscription::start(TestClock::default(), sockets([socket]))?;
  subscription.clock.wait_for_sleepers(1, LIMIT)?;
  let Ok(()) = subscription.clock.adjust(HANDSHAKE_TIME);
  require_flags(&subscription.waiting, LIMIT, Conditions::READABLE)?;
  assert!(matches!(
    subscription.watch.take(),
    Ok(Some(Workspace::Stale))
  ));
  require_flags(&peer, Duration::ZERO, Conditions::CLOSED)?;
  assert!(matches!(
    subscription.watch.close(),
    Exit::Failure(Cause::Interrupt)
  ));
  Ok(())
}

fn fill_socket(socket: &UnixStream) -> Result<(), Never> {
  let filled = (0_u32..1024).find_map(|_| {
    match console_operating_system_descriptors::write_available(socket, &[0; 4096]) {
      Ok(_) => None,
      Err(fault) => Some(fault),
    }
  });
  assert_eq!(
    filled.map(|fault| fault.kind()),
    Some(io::ErrorKind::WouldBlock)
  );

  Ok(())
}
