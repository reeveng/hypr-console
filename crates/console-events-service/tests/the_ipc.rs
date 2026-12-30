use console_core_arithmetic::WithinLimitsAdd;
use console_core_time::DurationArithmetic;
mod fixture;
pub mod pool;

use console_core_time::Duration;
use console_waiting::clock::Instant;
use std::cell::Cell;
use std::io::{BufReader, Read, Write};
use std::os::fd::AsFd;
use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::path::Path;
use std::sync::mpsc::{TrySendError, sync_channel};

use console_compositor::workspace_snapshot::{QueryPlan, capture_at_with_clock};
use console_core_atomic_writes::{LocalFiles, filesystem};
use console_core_bounded_reads::{Effect, Line, LineEnding};
use console_core_external_programs::command_for;
use console_core_never::Never;
use console_core_time::{MonotonicClock, monotonic_time};
use console_events_client::ipc::{Reply, Trace};
use console_events_service::serving::{self, REQUEST_BYTES};
use console_events_service::sources::Subscribed;
use console_operating_system::latch;
use console_operating_system_descriptors::{Conditions, WatchSource, wait_sources};
use console_program_lifetime::threads::{Cause, Exit, Fiber};
use console_waiting::clock::{SystemMonotonicClock, TestClock};
use pool::{BEFORE_LONG, Failure, change, serve_at, socket, up};

const INVOCATION: &str = "0123456789abcdef0123456789abcdef";

#[test]
fn the_managed_stop_command_waits_for_relay_cleanup() -> Result<(), Failure> {
  let binary = Path::new(env!("CARGO_BIN_EXE_console-events"));
  let runtime = fixture::Runtime::named("relay-stop")?;
  let Ok(directory) = runtime.directory();
  let application = directory.join("console");
  console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::create_directory(&application),
  )?;
  let socket = application.join("events.sock");

  let Ok(mut absent) = command_for(binary);
  let already_gone = console_program_lifetime::Effect::run(
    console_program_lifetime::wait_for_exit(),
    absent.args(["--stop", ""]),
  )?;
  assert!(already_gone.success());
  let Ok(mut managed) = command_for(binary);
  let mut relay = fixture::Process::start(
    managed
      .arg("--managed")
      .env("XDG_RUNTIME_DIR", directory)
      .env("INVOCATION_ID", INVOCATION),
    &socket,
  )?;
  let ready = ping(&socket)?;
  assert_eq!(ready, Reply::Pong);
  stop_managed(directory, &mut relay)
}

#[cfg(test)]
fn stop_managed(directory: &Path, relay: &mut fixture::Process) -> Result<(), Failure> {
  let binary = Path::new(env!("CARGO_BIN_EXE_console-events"));
  let application = directory.join("console");
  let control = application.join("stop");
  let socket = application.join("events.sock");
  let Ok(pid) = relay.pid();
  #[cfg_attr(
    dylint_lib = "explicit086_no_climbing_join",
    expect(
      explicit086_no_climbing_join,
      reason = "the only interpolated value is the numeric PID"
    )
  )]
  let listener = control.join(format!("{INVOCATION}-{pid}.sock"));
  let entry = console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::link_metadata(&listener),
  )?;
  assert!(entry.file_type().is_socket());
  let parent = console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::metadata(&control),
  )?;
  let mode = parent.permissions().mode();
  assert_eq!(mode & 0o777, 0o700);
  let Ok(mut stop) = command_for(binary);
  let stopped = console_program_lifetime::Effect::run(
    console_program_lifetime::wait_for_exit(),
    stop
      .args(["--stop", &pid.to_string()])
      .env("XDG_RUNTIME_DIR", directory)
      .env("INVOCATION_ID", INVOCATION),
  )?;
  assert!(stopped.success());
  let exited = relay.try_wait()?;
  assert!(exited.is_some_and(|status| status.success()));
  assert!(
    matches!(LocalFiles::run(filesystem::link_metadata(&socket)), Err(fault) if fault.kind() == std::io::ErrorKind::NotFound)
  );
  assert!(
    matches!(LocalFiles::run(filesystem::link_metadata(&listener)), Err(fault) if fault.kind() == std::io::ErrorKind::NotFound)
  );

  Ok(())
}

#[test]
fn version_zero_subscribers_keep_their_wire_format_on_the_new_server() -> Result<(), Failure> {
  let at = socket("v0-compatible")?;
  let source = serve_at(&at)?;
  let old = prepare_old(&at)?;
  let saying = source.recv_timeout(BEFORE_LONG)?;
  let Ok(said) = change("sink 1 at 40%");
  saying.send(said)?;

  let mut reading = BufReader::new(old);
  check_reading(&at, &mut reading)
}

#[cfg(test)]
fn prepare_old(at: &std::path::PathBuf) -> Result<std::os::unix::net::UnixStream, Failure> {
  let mut old = console_operating_system::unix_stream::LocalSocket::run(
    console_operating_system::unix_stream::connect(at.as_ref()),
  )?;
  old.set_read_timeout(Some(BEFORE_LONG))?;
  old.write_all(b"subscribe sound\n")?;
  Ok(old)
}

#[cfg(test)]
fn check_reading(
  at: &std::path::PathBuf,
  reading: &mut BufReader<std::os::unix::net::UnixStream>,
) -> Result<(), Failure> {
  let limit = u32::try_from(REQUEST_BYTES)?;
  let Ok(mut frame) = Line::new(limit, LineEnding::Required);
  let arrived = frame.read().run(reading)?;
  assert_eq!(arrived, Some(b"publish sound sink 1 at 40%".as_slice()));

  let mut new = console_events_client::ipc::LocalEvents::run(
    console_events_client::ipc::Client::at(at, Trace::Disabled),
  )?;
  let reply = console_events_client::ipc::Effect::run(
    console_events_client::ipc::Client::call(
      console_events_client::ipc::Request::Ping,
      BEFORE_LONG,
    ),
    &mut new,
  )?;
  assert_eq!(reply, Reply::Pong);

  console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::remove_file(at),
  )?;

  Ok(())
}

#[test]
fn fragmented_and_pipelined_requests_are_answered_in_order() -> Result<(), Failure> {
  let at = socket("ipc-fragmented")?;
  let _source = serve_at(&at)?;
  let client = send_fragments(&at)?;
  read_pipeline(client)?;
  LocalFiles::run(filesystem::remove_file(&at))?;
  Ok(())
}

fn send_fragments(at: &Path) -> Result<std::os::unix::net::UnixStream, Failure> {
  let mut client = console_operating_system::unix_stream::LocalSocket::run(
    console_operating_system::unix_stream::connect(at.as_ref()),
  )?;
  client.set_read_timeout(Some(BEFORE_LONG))?;
  client.write_all(b"ipc 1 1 1")?;
  client.write_all(b" -\nipc 4 1 2 -\nipc 1 1 3 -\n")?;

  Ok(client)
}

#[cfg(test)]
fn read_pipeline(client: std::os::unix::net::UnixStream) -> Result<(), Failure> {
  let mut reading = BufReader::new(client);
  let limit = u32::try_from(REQUEST_BYTES)?;
  let Ok(mut frame) = Line::new(limit, LineEnding::Required);

  for expected in [
    "ipc 1 101 1 -",
    "ipc 1 103 2 \"unsupported_version\"",
    "ipc 1 101 3 -",
  ] {
    let arrived = frame.read().run(&mut reading)?;
    assert_eq!(arrived, Some(expected.as_bytes()));
    let Ok(()) = frame.clear();
  }

  Ok(())
}

#[test]
fn an_oversized_unterminated_request_only_closes_its_own_connection() -> Result<(), Failure> {
  let at = socket("ipc-oversized")?;
  let _source = serve_at(&at)?;
  let mut too_long = console_operating_system::unix_stream::LocalSocket::run(
    console_operating_system::unix_stream::connect(at.as_ref()),
  )?;
  too_long.set_read_timeout(Some(BEFORE_LONG))?;
  let full = [b'x'; 16 << 10];
  let Ok(bytes) = console_core_number_conversion::fixed_index(full.len());
  assert_eq!(bytes, REQUEST_BYTES);
  too_long.write_all(&full)?;
  check_too_long(&at, &mut too_long)
}

#[cfg(test)]
#[cfg_attr(
  dylint_lib = "explicit057_no_unbounded_wait",
  expect(
    explicit057_no_unbounded_wait,
    reason = "the offending socket has a read deadline before the test asserts EOF"
  )
)]
fn check_too_long(
  at: &std::path::Path,
  too_long: &mut std::os::unix::net::UnixStream,
) -> Result<(), Failure> {
  too_long.write_all(b"x")?;
  let read = too_long
    .read(&mut [0; 1])
    .map(console_core_number_conversion::fixed_index)?;
  assert_eq!(read, Ok(0));

  let mut new = console_events_client::ipc::LocalEvents::run(
    console_events_client::ipc::Client::at(at, Trace::Disabled),
  )?;
  let call = console_events_client::ipc::Effect::run(
    console_events_client::ipc::Client::call(
      console_events_client::ipc::Request::Ping,
      BEFORE_LONG,
    ),
    &mut new,
  )?;
  assert_eq!(call, Reply::Pong);

  console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::remove_file(at),
  )?;

  Ok(())
}

#[test]
fn a_partial_request_expires_without_stalling_healthy_peers() -> Result<(), Failure> {
  let at = socket("partial-deadline")?;
  let _source = serve_at(&at)?;
  let (mut partial, _healthy, reply) = ping_beside_partial_request(&at)?;
  assert_eq!(reply, Reply::Pong);
  #[cfg_attr(
    dylint_lib = "explicit057_no_unbounded_wait",
    expect(
      explicit057_no_unbounded_wait,
      reason = "the partial client sets a kernel deadline before reading EOF"
    )
  )]
  let received = partial
    .read(&mut [0; 1])
    .map(console_core_number_conversion::fixed_index)?;
  let Ok(bytes) = received;
  assert_eq!(bytes, 0);

  console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::remove_file(&at),
  )?;

  Ok(())
}

#[cfg(test)]
fn ping_beside_partial_request(
  at: &std::path::Path,
) -> Result<
  (
    std::os::unix::net::UnixStream,
    console_events_client::ipc::Client,
    Reply,
  ),
  Failure,
> {
  let mut partial = console_operating_system::unix_stream::LocalSocket::run(
    console_operating_system::unix_stream::connect(at.as_ref()),
  )?;
  partial.set_read_timeout(Some(BEFORE_LONG))?;
  partial.write_all(b"ipc 1 1 1 ")?;
  let mut healthy = console_events_client::ipc::LocalEvents::run(
    console_events_client::ipc::Client::at(at, Trace::Disabled),
  )?;
  let reply = console_events_client::ipc::Effect::run(
    console_events_client::ipc::Client::call(
      console_events_client::ipc::Request::Ping,
      BEFORE_LONG,
    ),
    &mut healthy,
  )?;
  Ok((partial, healthy, reply))
}

#[test]
fn stopping_with_a_full_queue_closes_publishers_and_releases_the_socket() -> Result<(), Failure> {
  let at = socket("scoped-restart")?;
  let (scope, handed) = blocked_relay(at.clone())?;
  let _subscriber = subscribe_sound(&at)?;
  let publisher = handed.recv_timeout(BEFORE_LONG)?;
  interrupt_queued(scope, publisher)?;
  assert!(
    matches!(LocalFiles::run(filesystem::link_metadata(&at)), Err(fault) if fault.kind() == std::io::ErrorKind::NotFound)
  );
  restart(&at)
}

fn subscribe_sound(at: &Path) -> Result<std::os::unix::net::UnixStream, Failure> {
  up(at)?;
  let mut subscriber = console_operating_system::unix_stream::LocalSocket::run(
    console_operating_system::unix_stream::connect(at.as_ref()),
  )?;
  subscriber.write_all(b"subscribe sound\n")?;
  Ok(subscriber)
}

type Relay = Fiber<std::fs::File, (), console_events_service::Unserved>;

fn blocked_relay(
  endpoint: std::path::PathBuf,
) -> Result<(Relay, std::sync::mpsc::Receiver<serving::Publisher>), Failure> {
  let stop = latch::LocalWakeups::run(latch::pipe())?;
  let (handing, handed) = sync_channel(1);
  let deadline = BEFORE_LONG;
  let scope =
    console_program_lifetime::threads::LocalThreads::run(Fiber::start(stop.saying, move || {
      match serving::LocalRelay::run(serving::serve_until(
        &endpoint,
        |_, publisher| {
          assert!(matches!(handing.try_send(publisher), Ok(())));
          let mut watched = [WatchSource::from((&stop.waiting, Conditions::READABLE))];
          assert!(matches!(wait_sources(&mut watched, Some(&deadline)), Ok(1)));

          Ok(Subscribed::Yes)
        },
        Trace::Disabled,
        &TestClock::default(),
        stop.waiting.as_fd(),
      )) {
        Ok(()) => Exit::Success(()),
        Err(cause) => Exit::Failure(cause),
      }
    }))?;
  Ok((scope, handed))
}

#[cfg(test)]
fn interrupt_queued(scope: Relay, publisher: serving::Publisher) -> Result<(), Failure> {
  let Ok(word) = change("queued before shutdown");

  for _ in 0..256 {
    publisher.try_send(word.clone())?;
  }

  assert!(matches!(
    publisher.try_send(word.clone()),
    Err(TrySendError::Full(_))
  ));
  assert!(matches!(scope.interrupt(), Exit::Failure(Cause::Interrupt)));
  assert!(matches!(
    publisher.try_send(word),
    Err(TrySendError::Disconnected(_))
  ));
  Ok(())
}

#[cfg(test)]
fn restart(at: &Path) -> Result<(), Failure> {
  let restarted = restart_relay(at.to_owned())?;
  up(at)?;
  let reply = ping(at)?;
  assert_eq!(reply, Reply::Pong);
  assert!(matches!(
    restarted.interrupt(),
    Exit::Failure(Cause::Interrupt)
  ));

  Ok(())
}

fn restart_relay(restart_at: std::path::PathBuf) -> Result<Relay, Failure> {
  let new_stop = latch::LocalWakeups::run(latch::pipe())?;

  let restarted = console_program_lifetime::threads::LocalThreads::run(Fiber::start(
    new_stop.saying,
    move || match serving::LocalRelay::run(serving::serve_until(
      &restart_at,
      |_, _| Ok(Subscribed::No),
      Trace::Disabled,
      &TestClock::default(),
      new_stop.waiting.as_fd(),
    )) {
      Ok(()) => Exit::Success(()),
      Err(cause) => Exit::Failure(cause),
    },
  ))?;
  Ok(restarted)
}

fn ping(at: &Path) -> Result<Reply, Failure> {
  let mut client = console_events_client::ipc::LocalEvents::run(
    console_events_client::ipc::Client::at(at, Trace::Disabled),
  )?;
  let reply = console_events_client::ipc::Effect::run(
    console_events_client::ipc::Client::call(
      console_events_client::ipc::Request::Ping,
      BEFORE_LONG,
    ),
    &mut client,
  )?;

  Ok(reply)
}

#[test]
fn a_workspace_watch_gets_stale_then_a_fresh_generation_after_reconnect() -> Result<(), Failure> {
  let binary = Path::new(env!("CARGO_BIN_EXE_console-events"));
  let relay = fixture::Fixture::start(binary, "ipc")?;
  let Ok(pid) = relay.process.pid();
  assert_ne!(pid, 0);
  let (opened, _timing) = console_compositor::LocalCompositor::run(
    console_compositor::workspace_snapshot::capture_at(
      &relay.requests,
      console_compositor::workspace_snapshot::QueryPlan::Batch,
    ),
  )?;
  assert_eq!(opened.front.map(|front| front.id), Some(1));
  let (mut client, upstream, previous) = relay.watch()?;
  let Ok(()) = relay.change_front(2);
  drop(upstream);
  let deadline = {
    let Ok(now) =
      console_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time());
    now
  }
  .checked_add(BEFORE_LONG)
  .ok_or("clock overflow")?;
  let loss = console_events_client::ipc::Effect::run(
    console_events_client::ipc::Client::next_workspace(Some(deadline)),
    &mut client,
  )?;
  assert_eq!(loss, console_events_client::ipc::Workspace::Stale);

  check_reconnected(&relay, &mut client, previous)
}

#[cfg(test)]
fn check_reconnected(
  relay: &crate::fixture::Fixture,
  client: &mut console_events_client::ipc::Client,
  previous: u64,
) -> Result<(), Failure> {
  let _reconnected = relay.source()?;
  let generation = fixture::fresh(client, 2, previous)?;
  assert!(generation > previous);
  let mut reader = console_events_client::ipc::LocalEvents::run(
    console_events_client::ipc::Client::at(&relay.socket, Trace::Disabled),
  )?;
  let request = console_events_client::ipc::Request::GetWorkspace { max_age_ms: 5_000 };
  let current = console_events_client::ipc::Effect::run(
    console_events_client::ipc::Client::call(request, BEFORE_LONG),
    &mut reader,
  )?;
  assert!(matches!(
    current,
    Reply::Workspace(console_events_client::ipc::Workspace::Fresh { generation: source, revision: 1, .. })
      if source == generation
  ));

  Ok(())
}

struct SnapshotClock {
  epoch: Instant,
  samples: Cell<(Duration, Duration)>,
}

impl MonotonicClock for SnapshotClock {
  type Instant = Instant;

  fn now(&self) -> Result<Instant, Never> {
    let (elapsed, gap) = self.samples.get();
    self.samples.set((
      elapsed.within_limits_add(gap),
      gap.within_limits_add(Duration::from_millis(1)),
    ));

    Ok(match self.epoch.checked_add(elapsed) {
      Some(sample) => sample,
      None => self.epoch,
    })
  }
}

#[test]
fn workspace_snapshot_plans_measure_socket_and_decode_time_separately() -> Result<(), Failure> {
  let binary = Path::new(env!("CARGO_BIN_EXE_console-events"));
  let relay = fixture::Fixture::start(binary, "snapshot")?;
  let Ok(epoch) = console_core_time::Effect::run(monotonic_time(), &mut &SystemMonotonicClock);
  let clock = || SnapshotClock {
    epoch,
    samples: Cell::new((Duration::ZERO, Duration::from_millis(1))),
  };

  let (batched, batch) = console_compositor::LocalCompositor::run(capture_at_with_clock(
    &relay.requests,
    QueryPlan::Batch,
    &clock(),
  ))?;
  let (separated, separate) = console_compositor::LocalCompositor::run(capture_at_with_clock(
    &relay.requests,
    QueryPlan::Separate,
    &clock(),
  ))?;

  assert_eq!(batched, separated);
  assert_eq!(batch.requests, 1);
  assert_eq!(batch.socket, Duration::from_millis(1));
  assert_eq!(batch.decode, Duration::from_millis(3));
  assert_eq!(separate.requests, 6);
  assert_eq!(separate.socket, Duration::from_millis(66));
  assert_eq!(separate.decode, Duration::from_millis(78));
  assert_eq!(batch.bytes, separate.bytes.within_limits_add(15));

  Ok(())
}

#[test]
fn console_subscribers_share_one_validated_desktop_capture() -> Result<(), Failure> {
  use console_events_client::ipc::{Client, LocalEvents, Request, Workspace};
  use console_operating_system::{run_shared, unix_datagram, unix_stream};

  let runtime = fixture::Runtime::named("shared-desktop")?;
  let Ok(directory) = runtime.directory();
  let control = directory.join("custom-endpoint");
  let events =
    unix_stream::LocalSocket::run(unix_stream::bind(control.with_extension("events")))?;
  let requests = unix_datagram::LocalDatagrams::run(unix_datagram::bind(&control))?;
  run_shared(
    unix_datagram::timeouts(unix_datagram::Timeouts {
      receive: BEFORE_LONG,
      send: BEFORE_LONG,
    }),
    &requests,
  )?;
  let socket = directory.join("console/events.sock");
  let Ok(mut command) = command_for(Path::new(env!("CARGO_BIN_EXE_console-events")));
  let _service = fixture::Process::start(
    command
      .env("XDG_RUNTIME_DIR", directory)
      .env(console_compositor::native::CONTROL_ENV, &control),
    &socket,
  )?;
  let watch = || -> Result<Client, Failure> {
    let mut client = LocalEvents::run(Client::at(&socket, Trace::Disabled))?;
    let reply = Client::call(Request::WatchWorkspace, BEFORE_LONG).run(&mut client)?;
    assert_eq!(reply, Reply::Workspace(Workspace::Stale));
    Ok(client)
  };
  let mut first = watch()?;
  let mut second = watch()?;
  let mut incoming = [WatchSource::from((&events, Conditions::READABLE))];
  assert_eq!(wait_sources(&mut incoming, Some(&BEFORE_LONG))?, 1);
  let (mut upstream, _) = unix_stream::LocalSocket::run(unix_stream::accept(&events))?;
  upstream.set_write_timeout(Some(BEFORE_LONG))?;
  upstream.write_all(&[1])?;
  let mut packet = [0; 128];
  let (_, peer) = run_shared(unix_datagram::receive_from(&mut packet), &requests)?;
  let reply = br#"{"version":1,"reply":{"status":"shell","windows":[],"focused":null,"workspaces":[],"outputs":[],"layers":[{"namespace":"calendar-panel","x":0,"y":0,"width":640,"height":480}],"shortcuts":[],"keyboard":null}}"#;
  run_shared(unix_datagram::send_to_address(reply, &peer), &requests)?;
  let Ok(now) = SystemMonotonicClock::run(monotonic_time());
  let until = now.checked_add(BEFORE_LONG).ok_or("clock overflow")?;
  let observed = Client::next_workspace(Some(until)).run(&mut first)?;
  assert!(matches!(
    observed,
    Workspace::Fresh {
      generation: 1,
      revision: 1,
      ..
    }
  ));
  assert_eq!(
    Client::next_workspace(Some(until)).run(&mut second)?,
    observed
  );
  let console_events_client::ipc::DesktopUpdate::Fresh(desktop) = observed.into() else {
    return Err("missing desktop".into());
  };
  assert_eq!(
    desktop
      .state
      .layers
      .first()
      .map(|layer| layer.namespace.as_str()),
    Some("calendar-panel")
  );
  let mut legacy = unix_stream::LocalSocket::run(unix_stream::connect(&socket))?;
  legacy.set_read_timeout(Some(BEFORE_LONG))?;
  legacy.write_all(b"subscribe compositor\n")?;
  let Ok(mut frame) = Line::new(1024, LineEnding::Required);
  let mut reading = BufReader::new(legacy);
  let event = frame
    .read()
    .run(&mut reading)?
    .ok_or("missing compatibility notification")?;
  assert!(event.ends_with(b"workspacev2>>"));
  drop(first);
  upstream.write_all(&[1, 2])?;
  assert_eq!(
    Client::next_workspace(Some(until)).run(&mut second)?,
    Workspace::Stale
  );
  let mut extra = [
    WatchSource::from((&events, Conditions::READABLE)),
    WatchSource::from((&requests, Conditions::READABLE)),
  ];
  assert_eq!(wait_sources(&mut extra, Some(&Duration::ZERO))?, 0);
  Ok(())
}
