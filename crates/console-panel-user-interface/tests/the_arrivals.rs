//! A card that is open when something lands in a folder she keeps things in
//! is asked for its rows again.
//!
//! Pressed through the real pool on a socket of the test's own, watching a
//! folder of the test's own: a file is written, and the card's rows are woken.

use std::os::fd::AsFd;
use std::path::{Path, PathBuf};

use console_operating_system_atomic_writes::{LocalFiles, filesystem};
use console_core_time::Duration;

use console_device_events_service::{serving, sources};
use console_operating_system::latch;
use console_panel_user_interface::{arrivals, frames};
use console_program_lifetime::threads::{Cause, Exit, Fiber, LocalThreads};
use console_operating_system_waiting::{Outcome, Ready, Schedule, clock::LiveClock, until};

const BEFORE_LONG: Duration = Duration::from_secs(5);

type Failure = Box<dyn std::error::Error>;

#[test]
fn a_song_landing_in_a_kept_folder_asks_the_open_card_for_its_rows_again() -> Result<(), Failure>
{
  let socket = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
    console_operating_system_temporary_directories::fresh("panel-arrivals-socket"),
  )?;
  let observed = observe_arrival(&socket);
  let cleanup = LocalFiles::run(filesystem::remove_folder_tree(&socket));
  let woken = observed?;
  cleanup?;

  assert_eq!(
    woken,
    Outcome::Happened,
    "the rows were never asked for again"
  );
  Ok(())
}

fn observe_arrival(socket: &Path) -> Result<Outcome, Failure> {
  let at = socket.join("panel-arrivals.sock");
  let music = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
    console_operating_system_temporary_directories::fresh("panel-arrivals"),
  )?;

  let observed = with_relay(at, &music);
  let cleanup = LocalFiles::run(filesystem::remove_folder_tree(&music));
  cleanup?;
  observed
}

fn with_relay(at: PathBuf, music: &PathBuf) -> Result<Outcome, Failure> {
  let relay = start_relay(at.clone())?;
  let observed = song_arrival(&at, music);

  match relay.interrupt() {
    Exit::Success(()) | Exit::Failure(Cause::Interrupt) => observed,
    Exit::Failure(fault) => Err(Failure::from(fault.to_string())),
  }
}

type Relay = Fiber<std::fs::File, (), console_device_events_service::Unserved>;

fn start_relay(relay_socket: PathBuf) -> std::io::Result<Relay> {
  let stop = latch::LocalWakeups::run(latch::pipe())?;
  LocalThreads::run(Fiber::start(stop.saying, move || {
    let Ok(clock) = LiveClock::started();

    match serving::LocalRelay::run(serving::serve_until(
      &relay_socket,
      |group, say| sources::LocalSources::run(sources::hold(group, say)),
      console_device_events_client::ipc::Trace::Disabled,
      &clock,
      stop.waiting.as_fd(),
    )) {
      Ok(()) => Exit::Success(()),
      Err(cause) => Exit::Failure(cause),
    }
  }))
}

fn wait_for_socket(at: &Path, patience: Schedule) -> Result<(), Failure> {
  let Ok(ready) = LiveClock::run(until(patience, || {
    Ok(match LocalFiles::run(filesystem::metadata(at)) {
      Ok(_socket_is_named) => Ready::Yes,
      Err(_the_listener_is_starting) => Ready::NotYet,
    })
  }));

  match ready {
    Outcome::Happened => Ok(()),
    Outcome::RanOut => Err(Failure::from(
      "the test event relay did not open its socket",
    )),
  }
}

fn song_arrival(at: &Path, music: &PathBuf) -> Result<Outcome, Failure> {
  let Ok(patience) = Schedule::of(BEFORE_LONG);
  wait_for_socket(at, patience)?;

  let mut waking = frames::WakeReceiver::open()?;
  let Ok(_subscription) = arrivals::follow_at(at, std::slice::from_ref(music));

  let song = music.join("Africa [x].opus");
  let observed = LiveClock::run(console_operating_system_waiting::until_some_handed_result(
    patience,
    &mut waking,
    |receiver| write_song(&song, receiver),
  ))?;

  Ok(match observed {
    Some(outcome) => outcome,
    None => Outcome::RanOut,
  })
}

fn write_song(song: &Path, waking: &frames::WakeReceiver) -> Result<Option<Outcome>, Failure> {
  LocalFiles::run(console_operating_system_atomic_writes::whole(song, b""))?;
  let Ok(heard) = waking.state();

  Ok(match heard.rows {
    frames::FrameReceived::Yes => Some(Outcome::Happened),
    frames::FrameReceived::No => None,
  })
}
