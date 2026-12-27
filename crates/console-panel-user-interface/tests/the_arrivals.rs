//! A card that is open when something lands in a folder she keeps things in
//! is asked for its rows again.
//!
//! Pressed through the real pool on a socket of the test's own, watching a
//! folder of the test's own: a file is written, and the card's rows are woken.

use std::os::fd::AsFd;

use console_core_atomic_writes::{LocalFiles, filesystem};
use console_core_time::Duration;

use console_events_service::{serving, sources};
use console_operating_system::latch;
use console_panel_user_interface::{arrivals, frames};
use console_program_lifetime::threads::{Cause, Exit, Fiber, LocalThreads};
use console_waiting::{Outcome, Ready, Schedule, clock::LiveClock, until};

const BEFORE_LONG: Duration = Duration::from_secs(5);

type Failure = Box<dyn std::error::Error>;

#[test]
fn a_song_landing_in_a_kept_folder_asks_the_open_card_for_its_rows_again() -> Result<(), Failure>
{
  let socket = console_core_temporary_directories::LocalTemporaryDirectories::run(
    console_core_temporary_directories::fresh("panel-arrivals-socket"),
  )?;
  let at = socket.join("panel-arrivals.sock");
  let music = console_core_temporary_directories::LocalTemporaryDirectories::run(
    console_core_temporary_directories::fresh("panel-arrivals"),
  )?;

  let relay_socket = at.clone();
  let stop = latch::LocalWakeups::run(latch::pipe())?;
  let relay = LocalThreads::run(Fiber::start(stop.saying, move || {
    let Ok(clock) = LiveClock::started();

    match serving::LocalRelay::run(serving::serve_until(
      &relay_socket,
      |group, say| sources::LocalSources::run(sources::hold(group, say)),
      console_events_client::ipc::Trace::Disabled,
      &clock,
      stop.waiting.as_fd(),
    )) {
      Ok(()) => Exit::Success(()),
      Err(cause) => Exit::Failure(cause),
    }
  }))?;
  let Ok(patience) = Schedule::of(BEFORE_LONG);
  let Ok(ready) = LiveClock::run(until(patience, || {
    Ok(match LocalFiles::run(filesystem::metadata(&at)) {
      Ok(_socket_is_named) => Ready::Yes,
      Err(_the_listener_is_starting) => Ready::NotYet,
    })
  }));

  match ready {
    Outcome::Happened => {}
    Outcome::RanOut => {
      return Err(Failure::from(
        "the test event relay did not open its socket",
      ));
    }
  }

  let waking = frames::WakeReceiver::open()?;
  let Ok(subscription) = arrivals::follow_at(&at, std::slice::from_ref(&music));

  let song = music.join("Africa [x].opus");
  let woken = console_waiting::clock::LiveClock::run(console_waiting::until(patience, || {
    let written = LocalFiles::run(console_core_atomic_writes::whole(&song, b""));
    let Ok(heard) = waking.state();

    Ok(match (written, heard.rows) {
      (Ok(()), frames::FrameReceived::Yes) => console_waiting::Ready::Yes,
      (Ok(()), frames::FrameReceived::No) => console_waiting::Ready::NotYet,
      (Err(_unwritten), _) => console_waiting::Ready::NotYet,
    })
  }));
  let woken_2 = match woken {
    Ok(console_waiting::Outcome::Happened) => frames::FrameReceived::Yes,
    Ok(console_waiting::Outcome::RanOut) => frames::FrameReceived::No,
  };

  assert_eq!(
    woken_2,
    frames::FrameReceived::Yes,
    "the rows were never asked for again"
  );

  drop(subscription);

  match relay.interrupt() {
    Exit::Success(()) | Exit::Failure(Cause::Interrupt) => {}
    Exit::Failure(fault) => return Err(Failure::from(fault.to_string())),
  }

  LocalFiles::run(filesystem::remove_folder_tree(&music))?;
  LocalFiles::run(filesystem::remove_folder_tree(&socket))?;

  Ok(())
}
