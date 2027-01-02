use super::*;
use crate::surface;

#[test]
fn a_tabs_watch_runs_while_the_tab_is_in_front_and_not_after() -> Result<(), Failure> {
  use console_operating_system_waiting::{Outcome, Schedule, clock::LiveClock, until};

  let room = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
    console_operating_system_temporary_directories::fresh("panel-tab-watch"),
  )?;
  let Ok(owner) = fixture_room(room);
  let pid_file = owner.join("pid");
  let (mut watching, at) = selected_watch(&pid_file)?;
  let Ok(patience) = Schedule::of(Duration::from_secs(5));
  let Ok(()) = watching.select(None);
  let Ok(stopped) = LiveClock::run(until(patience, || watch_gone(&at)));

  let Ok(()) = LocalFiles::run(owner.cleanup());
  assert_eq!(stopped, Outcome::Happened);

  Ok(())
}

fn watch_gone(at: &std::path::Path) -> Result<console_operating_system_waiting::Ready, Never> {
  use console_operating_system_waiting::Ready;
  Ok(
    match LocalFiles::run(console_operating_system_atomic_writes::filesystem::metadata(at)) {
      Err(fault) => Ready::from(fault.kind() == std::io::ErrorKind::NotFound),
      Ok(_running) => Ready::NotYet,
    },
  )
}

fn selected_watch(
  pid_file: &std::path::Path,
) -> Result<(crate::watch::Watches, PathBuf), Failure> {
  use console_operating_system_atomic_writes::filesystem;
  use console_operating_system_waiting::{Schedule, clock::LiveClock, until_some};

  let argument = pid_file.to_str().ok_or("the test directory is not UTF-8")?;
  let Ok(watch) = crate::page::Watch::command(&[
    "sh",
    "-c",
    "printf '%s\n' \"$$\" > \"$1\"; exec sleep 60",
    "sh",
    argument,
  ]);
  let mut watching = crate::watch::Watches::default();
  let Ok(()) = watching.select(Some(&watch));
  let Ok(patience) = Schedule::of(Duration::from_secs(5));
  let Ok(process) = LiveClock::run(until_some(patience, || {
    Ok(match LocalFiles::run(filesystem::read_text(pid_file)) {
      Ok(text) => text
        .trim()
        .parse::<u32>()
        .map_or_else(|_writing_pid| None, Some),
      Err(_starting) => None,
    })
  }));
  let id = process.ok_or("the selected watch did not start")?;
  let at = PathBuf::from(format!("/proc/{id}"));
  let _running = LocalFiles::run(filesystem::metadata(&at))?;

  Ok((watching, at))
}

type TestRelay = console_program_lifetime::threads::Fiber<
  std::fs::File,
  (),
  console_device_events_service::Unserved,
>;

fn with_watched_pool(
  folder: &str,
  worth: console_device_events_client::again::Worthwhile,
) -> Result<crate::frames::FrameReceived, Failure> {
  use console_program_lifetime::threads::{Cause, Exit};

  let socket = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
    console_operating_system_temporary_directories::fresh(&format!("panel-{folder}-socket")),
  )?;
  let at = socket.join("panel.sock");
  let into = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
    console_operating_system_temporary_directories::fresh(&format!("panel-{folder}")),
  )?;

  let relay = start_test_relay(at.clone())?;
  let observed = observe_relay(&at, &into, worth);
  let stopped = match relay.interrupt() {
    Exit::Success(()) | Exit::Failure(Cause::Interrupt) => Ok(()),
    Exit::Failure(fault) => Err(Failure::from(fault.to_string())),
  };
  finish_observation(observed, stopped, &into, &socket)
}

fn start_test_relay(serving: PathBuf) -> std::io::Result<TestRelay> {
  use console_operating_system::latch;
  use console_program_lifetime::threads::{Exit, Fiber, LocalThreads};
  use std::os::fd::AsFd;

  let stop = latch::LocalWakeups::run(latch::pipe())?;
  LocalThreads::run(Fiber::start(stop.saying, move || {
    let Ok(clock) = console_operating_system_waiting::clock::LiveClock::started();

    match console_device_events_service::serving::LocalRelay::run(
      console_device_events_service::serving::serve_until(
        &serving,
        |group, say| {
          console_device_events_service::sources::LocalSources::run(
            console_device_events_service::sources::hold(group, say),
          )
        },
        console_device_events_client::ipc::Trace::Disabled,
        &clock,
        stop.waiting.as_fd(),
      ),
    ) {
      Ok(()) => Exit::Success(()),
      Err(cause) => Exit::Failure(cause),
    }
  }))
}

fn observe_relay(
  at: &std::path::Path,
  into: &std::path::Path,
  worth: console_device_events_client::again::Worthwhile,
) -> Result<crate::frames::FrameReceived, Failure> {
  let Ok(patience) = console_operating_system_waiting::Schedule::of(Duration::from_secs(5));
  let Ok(ready) =
    console_operating_system_waiting::clock::LiveClock::run(console_operating_system_waiting::until(patience, || {
      Ok(
        match LocalFiles::run(console_operating_system_atomic_writes::filesystem::metadata(at)) {
          Ok(_socket_is_named) => console_operating_system_waiting::Ready::Yes,
          Err(_the_listener_is_starting) => console_operating_system_waiting::Ready::NotYet,
        },
      )
    }));

  match ready {
    console_operating_system_waiting::Outcome::Happened => told_after_writing(at, into, worth),
    console_operating_system_waiting::Outcome::RanOut => Err(Failure::from(
      "the test event relay did not open its socket",
    )),
  }
}

fn finish_observation(
  observed: Result<crate::frames::FrameReceived, Failure>,
  stopped: Result<(), Failure>,
  into: &std::path::Path,
  socket: &std::path::Path,
) -> Result<crate::frames::FrameReceived, Failure> {
  let files =
    LocalFiles::run(console_operating_system_atomic_writes::filesystem::remove_folder_tree(into));
  let listener = LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::remove_folder_tree(socket),
  );

  match (observed, stopped, files, listener) {
    (Ok(told), Ok(()), Ok(()), Ok(())) => Ok(told),
    (Err(fault), _, _, _) | (_, Err(fault), _, _) => Err(fault),
    (_, _, Err(fault), _) | (_, _, _, Err(fault)) => Err(Failure::from(fault)),
  }
}

fn poll_wakes(
  waking: &crate::frames::WakeReceiver,
  within: console_core_time::Duration,
) -> std::io::Result<u32> {
  let Ok(descriptor) = waking.descriptor();
  let mut watch = [console_operating_system_descriptors::WatchSource::from((
    descriptor,
    console_operating_system_descriptors::Conditions::READABLE,
  ))];
  let count = console_operating_system_descriptors::wait_sources(&mut watch, Some(&within))
    .map(u32::try_from)?;
  count.map_err(std::io::Error::other)
}

fn woke_within(
  waking: &crate::frames::WakeReceiver,
  within: console_core_time::Duration,
) -> Result<crate::frames::WakeState, Failure> {
  let _ready = poll_wakes(waking, within)?;
  let Ok(woken) = waking.state();

  Ok(woken)
}

fn woke_at_all(
  waking: &crate::frames::WakeReceiver,
  within: console_core_time::Duration,
) -> Result<crate::frames::FrameReceived, Never> {
  let woke = match poll_wakes(waking, within) {
    Ok(0) => crate::frames::FrameReceived::No,
    Err(_interrupted) => crate::frames::FrameReceived::No,
    Ok(_ready) => crate::frames::FrameReceived::Yes,
  };
  let Ok(_drained) = waking.state();

  Ok(woke)
}

fn write_and_check(
  front: &surface::InFront,
  page: &Page,
  waking: &crate::frames::WakeReceiver,
  into: &std::path::Path,
) -> Result<Option<crate::frames::FrameReceived>, Failure> {
  LocalFiles::run(console_operating_system_atomic_writes::whole(
    &into.join("changed"),
    b"",
  ))?;
  let _woke = woke_within(waking, Duration::new(0, 50_000_000))?;
  let Ok(change) = front.changed(Some(page));

  Ok(match change {
    console_device_events_client::again::Worth::Querying => {
      Some(crate::frames::FrameReceived::Yes)
    }
    console_device_events_client::again::Worth::Ignoring => None,
  })
}

fn told_after_writing(
  at: &std::path::Path,
  into: &std::path::Path,
  worth: console_device_events_client::again::Worthwhile,
) -> Result<crate::frames::FrameReceived, Failure> {
  let Ok(mut front) = surface::InFront::on(
    console_device_events_client::subscription::Endpoint::Path(at),
  );
  let Ok(path) = console_operating_system::files::file_paths::encode(into);
  let event_group = console_program_contract::EventGroup::Path(path);
  let Ok(looking) = page("Sound", &["Speakers"]);
  let Ok(looking_2) = looking.with_subscription(event_group, worth);
  let Ok(looking_3) =
    looking_2.with_subscription(console_program_contract::EventGroup::Units, worth);
  let waking = crate::frames::WakeReceiver::open()?;

  let Ok(()) = front.listen(Some(&looking_3));
  let Ok(joined) = woke_at_all(&waking, console_core_time::Duration::new(2, 0));

  assert_eq!(joined, crate::frames::FrameReceived::Yes);
  assert_eq!(
    front.changed(Some(&looking_3)),
    Ok(console_device_events_client::again::Worth::Querying),
    "getting into the pool did not wake the loop to read the tab again"
  );

  let _replayed = woke_within(&waking, console_core_time::Duration::new(0, 100_000_000))?;
  let Ok(patience) = console_operating_system_waiting::Schedule::of(Duration::from_secs(2));
  let told = console_operating_system_waiting::clock::LiveClock::run(console_operating_system_waiting::until_some_handed_result(
    patience,
    &mut (&front, &looking_3, &waking, into),
    |(session, tab, receiver, path)| write_and_check(session, tab, receiver, path),
  ))?;

  Ok(match told {
    Some(received) => received,
    None => crate::frames::FrameReceived::No,
  })
}

#[test]
fn a_subscription_forwards_the_observation_and_invalidates_it_on_reconnect() {
  use console_device_events_client::again::Worth;
  use console_device_events_client::subscription::Received;
  use console_program_contract::{Change, EventGroup};

  let (observed, events) = mpsc::sync_channel(2);
  let gap = observed.clone();
  let Ok(tab) = page("Player", &[]);
  let Ok(tab) = tab.with_subscription(EventGroup::Player, move |line| {
    assert_eq!(observed.try_send(line.to_owned()), Ok(()));
    Ok(Worth::Querying)
  });
  let Ok(tab) = tab.on_subscription_gap(move || {
    assert_eq!(gap.try_send("gap".to_owned()), Ok(()));
    Ok(())
  });
  for (group, wanted) in [
    (EventGroup::Sound, Worth::Ignoring),
    (EventGroup::Player, Worth::Querying),
  ] {
    let event = Received::Event(Change {
      event_group: group,
      text: "track".to_owned(),
    });
    assert_eq!(worth(&event, &tab), Ok(wanted));
  }
  assert_eq!(worth(&Received::Connected, &tab), Ok(Worth::Querying));
  assert!(events.try_iter().eq(["track", "gap"]));
}

#[test]
fn a_tab_in_front_is_read_again_when_the_pool_says_its_event_group_changed() -> Result<(), Failure>
{
  let Ok(_turn) = crate::frames::serial_fixture();
  let told = with_watched_pool("listening", console_device_events_client::again::always)?;

  assert_eq!(
    told,
    crate::frames::FrameReceived::Yes,
    "the pool said the event group changed and the loop was never woken to read the tab again"
  );

  Ok(())
}

#[test]
fn a_change_the_tab_does_not_care_about_does_not_read_it_again() -> Result<(), Failure> {
  fn ignore_all(_line: &str) -> Result<console_device_events_client::again::Worth, Never> {
    Ok(console_device_events_client::again::Worth::Ignoring)
  }

  let Ok(_turn) = crate::frames::serial_fixture();
  let told = with_watched_pool("ignoring", ignore_all)?;

  assert_eq!(
    told,
    crate::frames::FrameReceived::No,
    "a line the tab said was not worth asking after read it again"
  );

  Ok(())
}

#[test]
fn a_panel_told_to_shut_wakes_a_loop_asleep_with_no_timeout() -> Result<(), Failure> {
  let Ok(_turn) = crate::frames::serial_fixture();
  let waking = crate::frames::WakeReceiver::open()?;
  let Ok((close, watch)) = surface::CloseWatch::pair();
  let Ok(()) = close.shut();
  let Ok(woke) = woke_at_all(&waking, console_core_time::Duration::new(0, 0));

  assert!(
    matches!(watch.stop(), Ok(surface::StopRequest::Requested)),
    "shutting did not say so"
  );
  assert_eq!(
    woke,
    crate::frames::FrameReceived::Yes,
    "a panel was told to shut and the loop asleep in poll was never woken to read it"
  );

  Ok(())
}

#[test]
fn a_reading_that_lands_wakes_the_loop_waiting_for_it() -> Result<(), Failure> {
  let Ok(_turn) = crate::frames::serial_fixture();
  let waking = crate::frames::WakeReceiver::open()?;
  let Ok(now) = page("Now", &["one"]);
  let mut reader = surface::RowReader::default();
  let Ok(reading) = reader.read(&now);
  let Ok(woke) = woke_at_all(&waking, console_core_time::Duration::new(5, 0));

  assert_eq!(
    woke,
    crate::frames::FrameReceived::Yes,
    "the rows were read and the loop asleep in poll was never woken to draw them"
  );
  assert_eq!(
    reading.arrived.try_recv().map(|loaded| loaded.rows.len()),
    Ok(1),
    "the loop was woken before the rows it was woken for"
  );

  Ok(())
}

#[derive(Default)]
pub(super) struct TestReader {
  pub(super) replies: Vec<mpsc::SyncSender<crate::page::LoadedRows>>,
}

impl surface::refresh::Reader for TestReader {
  fn read(&mut self, _page: &Page) -> Result<surface::Reading, Never> {
    let (send, arrived) = mpsc::sync_channel(1);
    self.replies.push(send);
    Ok(surface::Reading { arrived })
  }
}

#[test]
fn superseded_rows_cannot_run_their_completion_effects() -> Result<(), Failure> {
  let Ok(computed) = Rows::computed(Vec::new);
  let Ok(empty) = Page::new("Now", computed);
  let mut state = state_of(vec![empty])?;
  let Ok(mut reads) = surface::RowRefresh::new();
  let mut reader = TestReader::default();
  let mut dirty = surface::Dirty::No;
  let (record, callbacks) = mpsc::sync_channel(2);

  for _ in 0..3 {
    let Ok(()) = reads.update(
      &mut state,
      &mut reader,
      &mut surface::Stale::Yes,
      &mut dirty,
    );
  }

  assert_eq!(reader.replies.len(), 1);

  for (name, invalidation) in [
    ("superseded", surface::Stale::Yes),
    ("latest", surface::Stale::No),
  ] {
    let Ok(row) = Row::text(name, Aside(""));
    let Ok(loaded) = crate::page::LoadedRows::new(vec![row]);
    let report = record.clone();
    let Ok(with_completion) = loaded.then(move |_| {
      let _sent = report.try_send(name);
    });
    let send = reader.replies.last().ok_or("missing read")?;
    send
      .try_send(with_completion)
      .map_err(|_| "could not deliver rows")?;
    let mut stale = invalidation;
    let Ok(()) = reads.update(&mut state, &mut reader, &mut stale, &mut dirty);
    assert_eq!(stale, surface::Stale::No);
    assert_eq!(reader.replies.len(), 2);
  }

  let Ok(pending) = reads.pending();
  assert!(pending.is_none());
  assert_eq!(dirty, surface::Dirty::Yes);
  assert_eq!(
    state.rows.first().map(|row| row.says.as_str()),
    Some("latest")
  );
  assert_eq!(callbacks.try_recv(), Ok("latest"));
  assert_eq!(callbacks.try_recv(), Err(mpsc::TryRecvError::Empty));
  Ok(())
}

#[test]
fn leaving_drops_the_old_reply_and_a_disconnected_read_can_be_retried() -> Result<(), Failure> {
  let Ok(computed) = Rows::computed(Vec::new);
  let Ok(empty) = Page::new("Now", computed);
  let mut state = state_of(vec![empty])?;
  let Ok(mut reads) = surface::RowRefresh::new();
  let mut reader = TestReader::default();
  let mut dirty = surface::Dirty::No;
  let Ok(()) = reads.update(
    &mut state,
    &mut reader,
    &mut surface::Stale::Yes,
    &mut dirty,
  );
  let old = reader.replies.pop().ok_or("missing old read")?;
  let Ok(()) = reads.leave();
  let Ok(()) = reads.update(
    &mut state,
    &mut reader,
    &mut surface::Stale::Yes,
    &mut dirty,
  );
  let Ok(late) = crate::page::LoadedRows::new(Vec::new());
  assert!(matches!(
    old.try_send(late),
    Err(mpsc::TrySendError::Disconnected(_))
  ));
  reader.replies.clear();
  let Ok(()) = reads.update(&mut state, &mut reader, &mut surface::Stale::No, &mut dirty);
  let Ok(pending) = reads.pending();
  assert!(pending.is_none());
  assert_eq!(dirty, surface::Dirty::Yes);
  let Ok(()) = reads.update(
    &mut state,
    &mut reader,
    &mut surface::Stale::Yes,
    &mut dirty,
  );
  assert_eq!(reader.replies.len(), 1);
  Ok(())
}

#[test]
fn periodic_reads_arm_only_after_publication_and_stop_on_leave() -> Result<(), Failure> {
  let Ok(computed) = Rows::computed(Vec::new);
  let Ok(empty) = Page::new("Live", computed);
  let Ok(page) = empty.refresh_every(std::num::NonZeroU32::MIN);
  let mut state = state_of(vec![page])?;
  let Ok(mut reads) = surface::RowRefresh::new();
  let mut reader = TestReader::default();
  let mut dirty = surface::Dirty::No;
  let Ok(()) = reads.update(
    &mut state,
    &mut reader,
    &mut surface::Stale::Yes,
    &mut dirty,
  );
  assert_eq!(reads.wait(), Ok(None));
  let Ok(rows) = crate::page::LoadedRows::new(Vec::new());
  let send = reader.replies.pop().ok_or("missing read")?;
  send.try_send(rows).map_err(|_| "could not deliver rows")?;
  let Ok(()) = reads.update(&mut state, &mut reader, &mut surface::Stale::No, &mut dirty);
  let Ok(delay) = reads.wait();
  assert!(delay.is_some_and(|delay| delay <= console_core_time::Duration::from_secs(1)));
  let Ok(()) = reads.leave();
  assert_eq!(reads.wait(), Ok(None));
  Ok(())
}

#[test]
fn a_fixed_first_tab_can_open_without_reading_the_network_tab() -> Result<(), Failure> {
  use super::super::prepared::Identity;

  let Ok(rows) = Rows::computed(Vec::new);
  let Ok(first) = Page::new("Task Manager", rows);
  let Ok(fixed) = first.fixed_opening("two static tabs");
  let (sender, received) = mpsc::sync_channel(1);
  let Ok(network) = Rows::computed(move || {
    let _sent = sender.try_send(());
    Vec::new()
  });
  let Ok(second) = Page::new("Network", network);
  let mut state = state_of(vec![fixed, second])?;
  assert!(matches!(
    opening_identity(&state),
    Ok(Some(Identity::Fixed("two static tabs")))
  ));
  assert_eq!(received.try_recv(), Err(mpsc::TryRecvError::Empty));
  state.here = 1;
  assert!(!matches!(
    opening_identity(&state),
    Ok(Some(Identity::Fixed(_)))
  ));
  Ok(())
}
