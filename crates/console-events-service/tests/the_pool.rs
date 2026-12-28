//! The pool, pressed through a real socket rather than read about.
//!
//! `pool`'s own tests ask the arithmetic. What they cannot ask is whether a
//! program that connects, asks for an event group and waits actually hears
//! anything, because that is two threads, a socket and a wire between them --
//! which is exactly where the twenty-five orphaned subscriptions lived. So the
//! source here is one a test can hand words to, and everything else is the real
//! thing: the real serving loop, the real wire, the real client.

pub mod pool;

use console_core_time::Duration;
use std::fs::OpenOptions;
use std::io::{self, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::mpsc::Receiver;
use std::thread::Builder;

use console_core_atomic_writes::{LocalFiles, filesystem};
use console_events_client::subscription::{Received, connect_at};
use console_events_client::wire::{self, Message};
use console_events_service::serving;
use console_events_service::sources;
use console_program_contract::{Change, EventGroup};
use console_program_lifetime::threads;
use console_waiting::{Outcome, Ready, Schedule, until_handed};
use pool::{BEFORE_LONG, Failure, before_long, change, heard_before, serve_at, socket, up};

#[test]
fn a_program_hears_what_the_machine_said_and_whoever_comes_late_hears_it_first()
-> Result<(), Failure> {
  let at = socket("test")?;
  let handed = serve_at(&at)?;

  let Ok(early) = console_events_client::subscription::LocalSubscriptions::run(connect_at(
    &at,
    &[EventGroup::Sound],
  ));
  let Ok(early_2) = early.received();
  let saying = handed
    .recv_timeout(BEFORE_LONG)
    .map_err(|_| "the source was never opened")?;
  let Ok(said) = change("sink 1 at 40%");

  saying
    .send(said.clone())
    .map_err(|_| "the pool stopped listening to its own source")?;

  assert_eq!(
    before_long(early_2),
    Ok(Some(said.clone())),
    "a program that asked for an event group was told nothing when the machine said something"
  );

  let Ok(late) = console_events_client::subscription::LocalSubscriptions::run(connect_at(
    &at,
    &[EventGroup::Sound],
  ));
  let Ok(late_2) = late.received();

  assert_eq!(
    before_long(late_2),
    Ok(Some(said)),
    "a program that opened between two changes was told nothing until the next one"
  );

  let opened_again = handed.recv_timeout(Duration::from_millis(200));

  assert!(
    matches!(
      opened_again,
      Err(std::sync::mpsc::RecvTimeoutError::Timeout)
    ),
    "the pool opened a second subscription for the second program, which is the fault it exists to stop"
  );

  console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::remove_file(&at),
  )?;

  Ok(())
}

#[test]
fn what_lands_anywhere_under_a_watched_folder_is_heard_and_a_program_cannot_speak_for_the_machine()
-> Result<(), Failure> {
  let at = socket("folders")?;
  let books = console_core_temporary_directories::LocalTemporaryDirectories::run(
    console_core_temporary_directories::fresh("events-books"),
  )?;
  let serving = at.clone();
  let relay = threads::LocalThreads::run(threads::spawn(Builder::new(), move || {
    let _the_test_reads_whether_it_came_up =
      serving::LocalRelay::run(serving::serve(&serving, |group, say| {
        sources::LocalSources::run(sources::hold(group, say))
      }));
  }))?;
  let Ok(()) = threads::let_go(relay);

  check_books(&at, books)
}

#[cfg(test)]
fn check_books(at: &std::path::PathBuf, books: std::path::PathBuf) -> Result<(), Failure> {
  up(at)?;

  let watched = EventGroup::Path(books.clone());
  let Ok(listening) = console_events_client::subscription::LocalSubscriptions::run(connect_at(
    at,
    &[watched.clone(), EventGroup::Units],
  ));
  let Ok(heard) = listening.received();

  let Ok(got_in) = prepare_got_in(heard);

  got_in.ok_or("never got in")?;

  let _telling = try_speaking_for_the_machine(at)?;

  let knock = books.join("knock");
  check_knock(&knock, heard, &watched)?;

  let Ok(_stirred_by_the_knock) = heard_before(heard, Duration::from_millis(300), |_| None::<()>);

  check_shelf(at, &books, watched, heard)
}

#[cfg(test)]
fn prepare_got_in(heard: &Receiver<Received>) -> Result<Option<()>, console_core_never::Never> {
  heard_before(heard, BEFORE_LONG, |received| match received {
    Received::Connected => Some(()),
    Received::Event(_) => None,
  })
}

#[cfg(test)]
fn check_shelf(
  at: &std::path::PathBuf,
  books: &std::path::PathBuf,
  watched: EventGroup,
  heard: &Receiver<Received>,
) -> Result<(), Failure> {
  let shelf = books.join("Stoics");
  let book = shelf.join("Meditations [2680].epub");

  console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::create_folders(&shelf),
  )?;

  assert_eq!(
    before_long(heard).map(|change| change.map(|change_2| change_2.text)),
    Ok(Some(shelf.display().to_string())),
    "a new folder went unheard"
  );

  touch(&book)?;

  assert_eq!(
    before_long(heard),
    Ok(Some(Change {
      event_group: watched.clone(),
      text: book.display().to_string()
    })),
    "a book written into a folder made after the watch began went unheard"
  );

  console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::remove_file(&book),
  )?;

  assert_eq!(
    before_long(heard),
    Ok(Some(Change {
      event_group: watched,
      text: book.display().to_string()
    })),
    "a book thrown away went unheard"
  );

  LocalFiles::run(filesystem::remove_folder_tree(books))?;
  LocalFiles::run(filesystem::remove_file(at))?;

  Ok(())
}

fn check_knock(
  at: &Path,
  heard: &Receiver<Received>,
  watched: &EventGroup,
) -> Result<(), Failure> {
  let mut seen: (Option<io::Error>, Option<Change>) = (None, None);
  let Ok(patience) = Schedule::asking_every(BEFORE_LONG, Duration::from_millis(1));
  let Ok(knocked) = console_waiting::clock::LiveClock::run(until_handed(
    patience,
    &mut seen,
    |(unwritten, spoken_for)| {
      match touch(at) {
        Ok(()) => {}
        Err(fault) => *unwritten = Some(fault),
      }

      Ok(match heard.recv_timeout(Duration::from_millis(200)) {
        Ok(Received::Event(change)) => match change.event_group.cmp(watched) {
          std::cmp::Ordering::Equal => Ready::Yes,
          std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
            *spoken_for = Some(change);

            Ready::Yes
          }
        },
        Ok(Received::Connected) => Ready::NotYet,
        Err(_nothing_arrived_yet) => Ready::NotYet,
      })
    },
  ));
  check_knocked(seen, knocked)
}

fn check_knocked(
  seen: (Option<std::io::Error>, Option<Change>),
  knocked: Outcome,
) -> Result<(), Failure> {
  let (unwritten, spoken_for) = seen;

  match (unwritten, spoken_for, knocked) {
    (Some(fault), _, _) => Err(Failure::from(fault)),
    (None, Some(change), _) => Err(Failure::from(format!(
      "somebody spoke for the machine: {change:?}"
    ))),
    (None, None, Outcome::RanOut) => {
      Err(Failure::from("a knock on the watched folder went unheard"))
    }
    (None, None, Outcome::Happened) => Ok(()),
  }
}

#[cfg_attr(
  dylint_lib = "explicit040_no_torn_write",
  expect(
    explicit040_no_torn_write,
    reason = "the watcher fixture creates or empties an empty file under the one name it expects to hear"
  )
)]
fn touch(at: &Path) -> io::Result<()> {
  let mut options = OpenOptions::new();
  options.write(true).create(true).truncate(true);
  let _empty = LocalFiles::run(filesystem::open(at, &options))?;

  Ok(())
}

fn try_speaking_for_the_machine(at: &Path) -> Result<UnixStream, Failure> {
  let mut telling = console_operating_system::unix_stream::LocalSocket::run(
    console_operating_system::unix_stream::connect(at),
  )?;
  let lying = Change {
    event_group: EventGroup::Units,
    text: "everything stopped".to_string(),
  };
  let Ok(spelled) = wire::encoded(&Message::Publish(lying));

  telling.write_all(format!("{spelled}\n").as_bytes())?;

  Ok(telling)
}
