use super::*;
use console_core_time::DurationArithmetic;

use console_core_time::Duration;
use std::collections::VecDeque;
use std::future::pending;
use std::io::{Read, Write};
use std::os::fd::AsFd;
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};

use console_core_atomic_writes::{LocalFiles, filesystem};
use console_core_effect::async_effect::TestClock;
use console_core_effect::{Fiber, StopReason};
use console_core_tracing::{Descriptor, Observation, Phase, SpanId};
use console_operating_system_descriptors::{Conditions, WatchSource, wait_sources};
use console_waiting::until_some_handed_result;

use crate::Unserved;
use crate::ipc::Trace;
use crate::serving;
use crate::sources::{Origin, Subscribed, Workers};
use console_events_transport::FRAME_TIME;
use console_operating_system::{latch, unix_stream};

const LIMIT: Duration = Duration::from_secs(2);
type Relay = Fiber<std::fs::File, (), Unserved>;
type Failure = Box<dyn std::error::Error>;

fn relay(
  socket: PathBuf,
  sources: impl Fn(&EventGroup, Publisher) -> io::Result<Subscribed> + Send + 'static,
) -> Result<(Relay, Receiver<()>, Receiver<Observation>), Failure> {
  let stopped = latch::LocalWakeups::run(latch::pipe())?;
  let (done, joined) = sync_channel(1);
  let (record, traced) = sync_channel(2);
  let relay = console_program_lifetime::threads::LocalThreads::run(Fiber::start(
    stopped.saying,
    move || {
      let ended = serving::scoped(
        &socket,
        sources,
        serving::RelayConfiguration {
          trace: Trace::Disabled,
          clock: &console_core_effect::TestClock::default(),
          stopped: Some(stopped.waiting.as_fd()),
        },
        Some((
          Descriptor {
            name: "relay test",
            id: SpanId(1),
            parent: None,
          },
          |observation| {
            let _recorded = record.try_send(observation);
          },
        )),
        &mut serving::LocalRelay::default(),
      );
      let _recorded = done.try_send(());

      ended
    },
  ))?;

  Ok((relay, joined, traced))
}

fn subscribe(socket: &std::path::Path) -> Result<UnixStream, Failure> {
  let Ok(schedule) = Schedule::asking_every(LIMIT, Duration::from_millis(5));
  let Ok(mut clock) = LiveClock::started();
  let connected = console_waiting::Effect::run(
    until_some_handed_result(schedule, &mut (), |_| {
      match console_operating_system::unix_stream::LocalSocket::run(
        console_operating_system::unix_stream::connect(socket),
      ) {
        Ok(stream) => Ok(Some(stream)),
        Err(fault) => {
          let kind = fault.kind();
          let retry = matches!(
            kind,
            io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
          );

          retry.then_some(None).ok_or(fault)
        }
      }
    }),
    &mut clock,
  )?;
  let mut subscriber = connected.ok_or("the relay did not start listening")?;
  subscriber.write_all(b"subscribe compositor\n")?;

  Ok(subscriber)
}

fn assert_socket_removed(socket: &std::path::Path) -> Result<(), Failure> {
  let entry = LocalFiles::run(filesystem::link_metadata(socket));
  assert!(matches!(entry, Err(fault) if fault.kind() == io::ErrorKind::NotFound));

  Ok(())
}

#[test]
fn stopping_the_relay_joins_a_connected_silent_compositor() -> Result<(), Failure> {
  let directory = console_core_temporary_directories::LocalTemporaryDirectories::run(
    console_core_temporary_directories::private("relay-silent"),
  )?;
  let socket = directory.join("relay");
  let compositor = directory.join("compositor");
  let upstream = console_operating_system::unix_stream::LocalSocket::run(
    console_operating_system::unix_stream::bind(&compositor),
  )?;
  let Ok(clock) = LiveClock::started();
  let (relay, joined, traced) = relay(socket.clone(), move |_, publisher| {
    let path = compositor.clone();
    start(clock, move || Ok::<_, io::Error>(path.clone()), publisher).map(Subscribed::Worker)
  })?;
  let _subscriber = subscribe(&socket)?;
  let peer = accept_silent(&upstream, &traced)?;
  interrupt_silent(relay, joined, peer, &socket, &traced)
}

fn accept_silent(
  upstream: &std::os::unix::net::UnixListener,
  traced: &Receiver<Observation>,
) -> Result<UnixStream, Failure> {
  let mut watched = [WatchSource::from((upstream, Conditions::READABLE))];
  let timeout = LIMIT;
  let count = wait_sources(&mut watched, Some(&timeout))?;
  assert_eq!(count, 1);
  let (peer, _address) = LocalSocket::run(unix_stream::accept(upstream))?;
  peer.set_read_timeout(Some(LIMIT))?;
  let started = traced.recv_timeout(LIMIT)?;
  assert_eq!(started.phase, Phase::Started);

  Ok(peer)
}

fn interrupt_silent(
  mut relay: Relay,
  joined: Receiver<()>,
  mut peer: UnixStream,
  socket: &PathBuf,
  traced: &Receiver<Observation>,
) -> Result<(), Failure> {
  let Ok(()) = relay.request_interrupt();

  match joined.recv_timeout(LIMIT) {
    Ok(()) => {}
    Err(fault) => {
      drop(peer);
      return Err(Failure::from(fault));
    }
  }

  assert!(matches!(relay.join(), Exit::Failure(Cause::Interrupt)));
  #[cfg_attr(
    dylint_lib = "explicit057_no_unbounded_wait",
    expect(
      explicit057_no_unbounded_wait,
      reason = "the test sets the peer's read timeout before asking the relay to stop"
    )
  )]
  let end = peer.read(&mut [0]).map(|bytes| bytes == 0)?;
  assert!(end);
  check_traced(socket, traced)
}

#[cfg(test)]
fn check_traced(socket: &PathBuf, traced: &Receiver<Observation>) -> Result<(), Failure> {
  assert_socket_removed(socket)?;
  let finished = traced.recv_timeout(LIMIT)?;
  assert_eq!(
    finished.phase,
    Phase::Finished {
      duration: Duration::ZERO
    }
  );

  Ok(())
}

#[test]
fn stopping_the_relay_wakes_a_disconnected_compositor_in_backoff() -> Result<(), Failure> {
  let directory = console_core_temporary_directories::LocalTemporaryDirectories::run(
    console_core_temporary_directories::private("relay-backoff"),
  )?;
  let socket = directory.join("relay");
  let missing = directory.join("missing");
  let clock = TestClock::default();
  let waiting = clock.clone();
  let (relay, joined, _) = relay(socket.clone(), move |_, publisher| {
    let place = missing.clone();
    let open = connection(move || Ok::<_, io::Error>(place.clone()));
    let readiness = shared_readiness()?;
    start_with(
      Runtime::from(clock.clone()),
      open,
      publisher,
      readiness,
      report,
    )
    .map(Subscribed::Worker)
  })?;
  let _subscriber = subscribe(&socket)?;
  stop_in_backoff(&socket, waiting, relay, joined)
}

fn stop_in_backoff(
  socket: &std::path::Path,
  waiting: TestClock,
  mut relay: Relay,
  joined: Receiver<()>,
) -> Result<(), Failure> {
  waiting.wait_for_sleepers(1, LIMIT)?;

  let Ok(()) = relay.request_interrupt();
  joined.recv_timeout(LIMIT)?;
  assert!(matches!(relay.join(), Exit::Failure(Cause::Interrupt)));
  assert_socket_removed(socket)
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the test observes the same readiness registration as the scoped worker to coordinate assertions"
  )
)]
fn start_test(
  clock: &TestClock,
  open: Effect<UnixStream, CompositorError>,
  say: Publisher,
  readiness: &Arc<Readiness>,
  observe: impl Fn(WorkerEvent<'_, CompositorError>) -> Result<(), Never> + Send + Sync + 'static,
) -> io::Result<Workers> {
  let worker = start_with(
    Runtime::from(clock.clone()),
    open,
    say,
    Arc::clone(readiness),
    observe,
  )?;
  let Ok(mut workers) = Workers::with_shutdown_budget(LIMIT);
  worker.fork_in(&mut workers, Origin::Group(EventGroup::Compositor))?;
  Ok(workers)
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the test observes the same readiness registration as the scoped worker to coordinate assertions"
  )
)]
fn shared_readiness() -> io::Result<Arc<Readiness>> {
  let readiness = Readiness::new()?;

  Ok(Arc::new(readiness))
}

fn single_connection(socket: UnixStream) -> io::Result<Effect<UnixStream, CompositorError>> {
  socket.set_nonblocking(true)?;
  let pending = Mutex::new(Some(socket));
  Ok(Effect::from_async(move |_| {
    let available = pending.lock().take().ok_or(CompositorError::Closed);
    ready(available)
  }))
}

fn assert_readable(fd: impl AsFd) -> Result<(), Failure> {
  let mut watched = [WatchSource::from((&fd, Conditions::READABLE))];
  let timeout = LIMIT;
  let count = wait_sources(&mut watched, Some(&timeout))?;
  assert_eq!(count, 1);
  Ok(())
}

fn send_bytes(peer: &UnixStream, bytes: &[u8]) -> io::Result<()> {
  let Ok(written) = console_operating_system_descriptors::write_available(peer, bytes)
    .map(console_core_number_conversion::fixed_index)?;
  let Ok(expected) = console_core_number_conversion::fixed_index(bytes.len());
  assert_eq!(written, expected);

  Ok(())
}

fn assert_peer_closed(peer: &UnixStream) -> Result<(), Failure> {
  assert_readable(peer)?;
  let Ok(read) = console_operating_system_descriptors::read_available(peer, &mut [0])
    .map(console_core_number_conversion::fixed_index)?;
  assert_eq!(read, 0);
  Ok(())
}

fn assert_interrupted(workers: Workers) -> Result<(), Never> {
  let Ok(exits) = workers.close();
  assert!(matches!(
    exits.as_slice(),
    [(_, Exit::Failure(Cause::Interrupt))]
  ));

  Ok(())
}

fn connected_pair() -> io::Result<(Effect<UnixStream, CompositorError>, UnixStream)> {
  let (stream, peer) = UnixStream::pair()?;
  let open = single_connection(stream)?;
  Ok((open, peer))
}

#[test]
fn stopping_the_read_closes_the_compositor_stream() -> Result<(), Failure> {
  let (open, peer) = connected_pair()?;
  let wake = latch::LocalWakeups::run(latch::pipe())?;
  let Ok((publisher, _events)) = serving::publication_channel(wake.saying);
  let clock = TestClock::default();
  let readiness = shared_readiness()?;
  let workers = start_test(&clock, open, publisher, &readiness, report)?;

  let _ticket = readiness.wait_until_reading(None, LIMIT)?;
  let Ok(()) = assert_interrupted(workers);
  assert_peer_closed(&peer)
}

struct Released(SyncSender<()>);

impl Drop for Released {
  fn drop(&mut self) {
    let _reported = self.0.try_send(());
  }
}

#[test]
fn stopping_the_relay_interrupts_connection_setup() -> Result<(), Failure> {
  let (enter, entered) = sync_channel(1);
  let (release, released) = sync_channel(1);
  let open = Effect::from_async(move |_| {
    let opened = enter.clone();
    let abandoned = release.clone();
    async move {
      let _opening = Released(abandoned);
      opened
        .try_send(())
        .map_err(|fault| CompositorError::Locating(io::Error::other(fault)))?;
      pending().await
    }
  });
  let wake = latch::LocalWakeups::run(latch::pipe())?;
  let Ok((publisher, _events)) = serving::publication_channel(wake.saying);
  let clock = TestClock::default();
  let readiness = shared_readiness()?;
  let workers = start_test(&clock, open, publisher, &readiness, report)?;
  entered.recv_timeout(LIMIT)?;
  let Ok(()) = assert_interrupted(workers);
  check_released(&released)
}

#[cfg(test)]
fn check_released(released: &Receiver<()>) -> Result<(), Failure> {
  released.recv_timeout(LIMIT)?;
  Ok(())
}

#[test]
fn stopping_during_backoff_prevents_another_compositor_attempt() -> Result<(), Failure> {
  let (announce, attempts) = sync_channel(4);
  let open = Effect::from_async(move |_| {
    let _announced = announce.try_send(());
    ready(Err(CompositorError::Opening(
      PathBuf::from("compositor"),
      io::Error::from(io::ErrorKind::ConnectionRefused),
    )))
  });
  let wake = latch::LocalWakeups::run(latch::pipe())?;
  let Ok((publisher, _events)) = serving::publication_channel(wake.saying);
  let clock = TestClock::default();
  let readiness = shared_readiness()?;
  let workers = start_test(&clock, open, publisher, &readiness, report)?;

  clock.wait_for_sleepers(1, LIMIT)?;
  let Ok(()) = assert_interrupted(workers);
  let Ok(()) = clock.adjust(LONGEST);
  assert_eq!(attempts.try_iter().count(), 1);
  Ok(())
}

#[test]
fn a_partial_compositor_frame_has_one_deadline_and_closes_before_retry() -> Result<(), Failure> {
  let (open, peer) = connected_pair()?;
  let wake = latch::LocalWakeups::run(latch::pipe())?;
  let Ok((publisher, publications)) = serving::publication_channel(wake.saying);
  let clock = TestClock::default();
  let readiness = shared_readiness()?;
  let workers = start_test(&clock, open, publisher, &readiness, report)?;

  expire_partial(&peer, &clock, &readiness)?;
  check_partial(&peer, &publications, workers, &clock)
}

fn expire_partial(
  peer: &UnixStream,
  clock: &TestClock,
  readiness: &Readiness,
) -> Result<(), Failure> {
  send_bytes(peer, b"workspacev2>>2")?;
  clock.wait_for_sleepers(1, LIMIT)?;
  let first = readiness.wait_until_reading(None, LIMIT)?;
  let half = FRAME_TIME / 2;
  let Ok(()) = clock.adjust(half);
  send_bytes(peer, b",2")?;
  let _rearmed = readiness.wait_until_reading(Some(first), LIMIT)?;
  let Ok(()) = clock.adjust(FRAME_TIME.within_limits_subtract(half));
  Ok(())
}

fn check_partial(
  peer: &UnixStream,
  publications: &serving::Publications,
  workers: Workers,
  clock: &TestClock,
) -> Result<(), Failure> {
  clock.wait_for_sleepers(1, LIMIT)?;
  assert_peer_closed(peer)?;
  assert!(matches!(
    publications.try_recv(),
    Err(std::sync::mpsc::TryRecvError::Empty)
  ));
  let Ok(()) = assert_interrupted(workers);

  Ok(())
}

#[test]
fn the_compositor_disconnects_retries_recovers_and_stops() -> Result<(), Failure> {
  let (open, peer) = recovering_pair()?;
  let wake = latch::LocalWakeups::run(latch::pipe())?;
  let Ok((publisher, publications)) = serving::publication_channel(wake.saying);
  let clock = TestClock::default();
  let readiness = shared_readiness()?;
  let (state, observed) = sync_channel(4);
  let workers = start_test(&clock, open, publisher, &readiness, move |event| {
    record_recovery(&state, event)
  })?;
  assert_recovered(&clock, observed, &readiness)?;
  check_forwarding(&peer, &wake.waiting, &publications, workers)
}

fn recovering_pair() -> io::Result<(Effect<UnixStream, CompositorError>, UnixStream)> {
  let (first, first_peer) = UnixStream::pair()?;
  let (recovered, peer) = UnixStream::pair()?;
  first.set_nonblocking(true)?;
  recovered.set_nonblocking(true)?;
  drop(first_peer);

  let Ok(open) = attempts((first, recovered));
  Ok((open, peer))
}

fn attempts(
  (first, recovered): (UnixStream, UnixStream),
) -> Result<Effect<UnixStream, CompositorError>, Never> {
  let script = Mutex::new(VecDeque::from([
    Ok(first),
    Err(CompositorError::Opening(
      PathBuf::from("compositor"),
      io::Error::from(io::ErrorKind::ConnectionRefused),
    )),
    Ok(recovered),
  ]));
  let open = Effect::from_async(move |_| {
    let step = script.lock().pop_front();
    ready(match step {
      Some(action) => action,
      None => Err(CompositorError::Locating(io::Error::from(
        io::ErrorKind::InvalidInput,
      ))),
    })
  });
  Ok(open)
}

type RecoveryReport = Receiver<(u64, Duration, Duration)>;

fn record_recovery(
  state: &SyncSender<(u64, Duration, Duration)>,
  event: WorkerEvent<'_, CompositorError>,
) -> Result<(), Never> {
  match event {
    WorkerEvent::Recovered {
      restarts,
      at,
      outage,
    } => {
      let _observed = state.try_send((restarts, at, outage));
    }
    WorkerEvent::Retrying { .. } | WorkerEvent::Stopped { .. } => {}
  }

  Ok(())
}

fn assert_recovered(
  clock: &TestClock,
  observed: RecoveryReport,
  readiness: &Readiness,
) -> Result<(), Failure> {
  clock.wait_for_sleepers(1, LIMIT)?;
  let Ok(()) = clock.adjust(FIRST);
  clock.wait_for_sleepers(1, LIMIT)?;
  let Ok(()) = clock.adjust(FIRST.within_limits_multiply(2));
  let elapsed = FIRST.within_limits_multiply(3);
  let recovering = observed.recv_timeout(LIMIT)?;
  assert_eq!(recovering, (2, elapsed, elapsed));
  let _ticket = readiness.wait_until_reading(None, LIMIT)?;
  Ok(())
}

fn check_forwarding(
  peer: &UnixStream,
  waiting: &std::os::fd::OwnedFd,
  publications: &serving::Publications,
  workers: Workers,
) -> Result<(), Failure> {
  send_bytes(peer, b"workspacev2>>2,2\r\n")?;
  assert_readable(waiting)?;
  let change = publications.try_recv()?;
  assert_eq!(change.event_group, EventGroup::Compositor);
  assert_eq!(change.text, "workspacev2>>2,2");

  let Ok(()) = assert_interrupted(workers);
  assert_peer_closed(peer)
}

#[test]
fn missing_compositor_configuration_stops_without_retrying() -> Result<(), Failure> {
  let wake = latch::LocalWakeups::run(latch::pipe())?;
  let Ok((publisher, _publications)) = serving::publication_channel(wake.saying);
  let clock = TestClock::default();
  let (terminal, stopped) = sync_channel(1);
  let open = connection(|| Err::<PathBuf, _>(io::Error::from(io::ErrorKind::NotFound)));
  let readiness = shared_readiness()?;
  let workers = start_test(&clock, open, publisher, &readiness, move |event| {
    match event {
      WorkerEvent::Stopped {
        restarts, reason, ..
      } => {
        let _reported = terminal.try_send((restarts, reason));
      }
      WorkerEvent::Retrying { .. } | WorkerEvent::Recovered { .. } => {}
    }

    Ok(())
  })?;

  check_fatal(stopped, workers)
}

fn check_fatal(stopped: Receiver<(u64, StopReason)>, workers: Workers) -> Result<(), Failure> {
  let reported = stopped.recv_timeout(LIMIT)?;
  assert_eq!(reported, (0, StopReason::Fatal));
  let Ok(exits) = workers.close();
  let failure = match exits.as_slice() {
    [(_, Exit::Failure(Cause::Sequential(first, last)))] => {
      assert!(matches!(first.as_ref(), Cause::Interrupt));
      last.as_ref()
    }
    [(_, Exit::Failure(cause))] => cause,
    other => {
      return Err(Failure::from(io::Error::other(format!(
        "unexpected compositor exit {other:?}"
      ))));
    }
  };
  assert!(matches!(failure, Cause::Fail(fault) if fault.kind() == io::ErrorKind::InvalidInput));
  Ok(())
}
