//! One program that stops reading must not stop the others from hearing.
//!
//! The pool tells everyone from one loop, and a write into a socket whose
//! reader has gone to sleep blocks once the kernel's buffer for it is full. On
//! a desktop that is not a slow subscriber, it is every subscriber: the volume
//! stops moving on the bar because a panel behind a picker stopped reading.
//! Nothing in `pool` can be asked about it, because the fault is in the telling
//! rather than in the arithmetic, so this is the serving loop, the real wire
//! and two programs -- one that reads and one that never does.
//!
//! The words are long on purpose and there is more of them than the outbox
//! holds. Two things have to fill before anything is let go -- the socket's own
//! buffer, and then the megabytes the pool is willing to hold for a program
//! that is not reading -- and spelling that much in short lines would be
//! hundreds of thousands of turns of a loop for a test to sit through.

pub mod pool;

use console_core_time::Duration;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::mpsc::{Receiver, TrySendError, sync_channel};

use console_core_never::Never;
use console_core_number_conversion::index;
use console_events_client::subscription::{Received, connect_at};
use console_events_client::wire::{self, Message};
use console_events_service::serving::Publisher;
use console_program_contract::{Change, EventGroup};
use console_waiting::{Outcome, Ready, Schedule, until_handed};
use pool::{BEFORE_LONG, Failure, change, heard_before, serve_at, socket};

const WORDS: u32 = 3_000;

const LONG: u32 = 4096;

const LAST: &str = "the last word";
const PROBE: &str = "while the reader is wedged";
const HEALTHY_LATENCY: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Delivered {
  TheLastWord,
  NothingMore,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Connection {
  Ended,
  StillOpen,
}

fn until_word(heard: &Receiver<Received>, word: &str) -> Result<Delivered, Never> {
  let Ok(ended) = heard_before(heard, BEFORE_LONG, |received| match received {
    Received::Event(change) => (change.text == word).then_some(Delivered::TheLastWord),
    Received::Connected => None,
  });

  Ok(match ended {
    Some(ended_2) => ended_2,
    None => Delivered::NothingMore,
  })
}

fn deaf(at: &Path) -> Result<UnixStream, Failure> {
  let stream = console_operating_system::unix_stream::LocalSocket::run(
    console_operating_system::unix_stream::connect(at),
  )?;
  let asked = wire::encoded(&Message::Subscribe(EventGroup::Sound))?;
  let mut asking = stream.try_clone()?;

  writeln!(asking, "{asked}")?;

  Ok(stream)
}

#[cfg_attr(
  dylint_lib = "explicit057_no_unbounded_wait",
  expect(
    explicit057_no_unbounded_wait,
    reason = "the test sets the socket read timeout immediately before draining the finite buffer of its disconnected peer"
  )
)]
fn read_out(wedged: &mut UnixStream) -> Result<Connection, Never> {
  let mut taken = [0; 4096];

  for _turn in 0..WORDS {
    match wedged.read(&mut taken) {
      Ok(0) => return Ok(Connection::Ended),
      Ok(_some_of_what_it_was_told) => {}
      Err(_it_is_still_open_and_saying_nothing) => return Ok(Connection::StillOpen),
    }
  }

  Ok(Connection::StillOpen)
}

enum Offer {
  Pending(Change),
  Accepted,
  Closed,
}

fn publish(sender: &Publisher, event: Change) -> std::io::Result<()> {
  let Ok(schedule) = Schedule::asking_every(BEFORE_LONG, Duration::from_millis(1));
  let mut pending = Offer::Pending(event);
  let Ok(attempted) =
    console_waiting::clock::LiveClock::run(until_handed(schedule, &mut pending, |state| {
      let next = std::mem::replace(state, Offer::Closed);
      let change = match next {
        Offer::Pending(waiting) => waiting,
        Offer::Accepted | Offer::Closed => return Ok(Ready::Yes),
      };

      Ok(match sender.try_send(change) {
        Ok(()) => {
          *state = Offer::Accepted;

          Ready::Yes
        }
        Err(TrySendError::Full(retry)) => {
          *state = Offer::Pending(retry);

          Ready::NotYet
        }
        Err(TrySendError::Disconnected(_undelivered)) => Ready::Yes,
      })
    }));

  publish_with_attempted(pending, attempted)
}

fn publish_with_attempted(pending: Offer, attempted: Outcome) -> std::io::Result<()> {
  match (attempted, pending) {
    (Outcome::Happened, Offer::Accepted) => Ok(()),
    (Outcome::Happened, Offer::Closed | Offer::Pending(_)) => {
      Err(std::io::Error::from(std::io::ErrorKind::BrokenPipe))
    }
    (Outcome::RanOut, _) => Err(std::io::Error::from(std::io::ErrorKind::TimedOut)),
  }
}

#[test]
fn a_program_that_stopped_reading_does_not_stop_the_words_reaching_anyone_else()
-> Result<(), Failure> {
  let at = socket("wedged")?;
  let handed = serve_at(&at)?;
  let wedged = deaf(&at)?;

  let Ok(subscriber) = console_events_client::subscription::LocalSubscriptions::run(connect_at(
    &at,
    &[EventGroup::Sound],
  ));
  let Ok(heard) = subscriber.received();
  let saying = handed
    .recv_timeout(BEFORE_LONG)
    .map_err(|_| "the source was never opened")?;

  assert_eq!(heard.recv_timeout(BEFORE_LONG), Ok(Received::Connected));

  measure_delivery(saying, heard)?;
  verify_disconnect(wedged, &at)
}

fn measure_delivery(saying: Publisher, heard: &Receiver<Received>) -> Result<(), Failure> {
  let (probed, samples) = sync_channel(2);
  std::thread::scope(|scope| -> Result<(), Failure> {
    let sending = scope.spawn(move || send_burst(&saying, &probed));
    check_latency(heard, &samples)?;
    let sent = console_program_lifetime::threads::join_scoped_within(sending, BEFORE_LONG)
      .map_err(|_| "publication worker panicked")?;
    sent?;
    Ok(())
  })
}

#[cfg(test)]
fn check_latency(
  heard: &Receiver<Received>,
  samples: &Receiver<console_waiting::clock::Instant>,
) -> Result<(), Failure> {
  for marker in [PROBE, LAST] {
    let Ok(delivered) = until_word(heard, marker);
    let began = samples.recv_timeout(BEFORE_LONG)?;
    let Ok(elapsed) = console_waiting::clock::SystemMonotonicClock::elapsed_since(began);
    assert_eq!(
      delivered,
      Delivered::TheLastWord,
      "healthy subscriber missed {marker}"
    );
    assert!(
      elapsed <= HEALTHY_LATENCY,
      "healthy subscriber took {elapsed:?} for {marker}"
    );
  }

  Ok(())
}

fn send_burst(
  saying: &Publisher,
  probed: &std::sync::mpsc::SyncSender<console_waiting::clock::Instant>,
) -> std::io::Result<()> {
  let Ok(length) = index(LONG);
  let long = "a".repeat(length);

  for word in 0..WORDS {
    let Ok(said) = change(&format!("{word} {long}"));
    publish(saying, said)?;

    match word {
      120 => send_marker(saying, probed, PROBE)?,
      _ => {}
    }
  }

  send_marker(saying, probed, LAST)
}

fn send_marker(
  saying: &Publisher,
  probed: &std::sync::mpsc::SyncSender<console_waiting::clock::Instant>,
  marker: &str,
) -> std::io::Result<()> {
  let Ok(word) = change(marker);
  let Ok(now) =
    console_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time());
  probed
    .send(now)
    .map_err(|_closed| std::io::Error::from(std::io::ErrorKind::BrokenPipe))?;
  publish(saying, word)
}

#[cfg(test)]
fn verify_disconnect(mut wedged: UnixStream, at: &Path) -> Result<(), Failure> {
  wedged.set_read_timeout(Some(BEFORE_LONG))?;

  assert_eq!(
    read_out(&mut wedged),
    Ok(Connection::Ended),
    "the program that was let go was left connected and hearing nothing, which it has no \
         way to notice and no way to recover from"
  );

  console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::remove_file(at),
  )?;

  Ok(())
}
