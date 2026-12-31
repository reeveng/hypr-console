//! The line, put on a queue and written by a thread of its own.
//!
//! A stopwatch that costs what it measures measures itself. The line is short
//! and the write is one `write` to a descriptor opened `O_APPEND`, but the rest
//! of it is not: the first line a process writes has to make the directory,
//! open the file and ask how long it already is, and every line after it pays
//! for a `write` on the thread that has just finished drawing a window and is
//! about to draw the next one. On a handheld that is the frame someone sees.
//!
//! Frame observations go to the writer before formatting or reading system context.
//! For other records the caller renders the line, hands
//! it to a queue and goes back to what it was doing; one thread per process,
//! started when the first line is written and never stopped, holds the file
//! open for the life of the process and does the writing.
//!
//! ## When the queue is full
//!
//! The handover is `try_send`, so a thread being timed never waits on the one
//! writing -- and a queue that is full means the disk is behind by four
//! thousand lines, which has never happened and would be worth knowing about.
//! The line is then written here, on the thread that made it, rather than
//! dropped. High-frequency frame observations instead report a loss in the
//! surface summary. A full queue must never force disk writes into drawing.
//!
//! ## When a process is about to go
//!
//! A queued line is in this process and nowhere else, so a program that writes
//! one and exits at once can exit before the thread has written it. Anything
//! whose whole run is one wait -- going to Game Mode, coming back, the desktop
//! starting -- calls `settled` before it returns, which waits for the queue to
//! empty and no longer. A panel does not need to: it writes its opening and
//! then stays up for as long as someone is looking at it.
//!
//! ## When the file is long
//!
//! It is kept. `CAP` is ten gigabytes and the device has the room: what these
//! lines are for is the question *is this getting slower*, which cannot be
//! asked of a file that keeps a week. The rotation that is left is a last stop
//! against a program stuck in a loop, not a retention policy.

use console_core_arithmetic::WithinLimitsAdd;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::mpsc::{Receiver, SendError, SyncSender, TrySendError, sync_channel};

use console_concurrency::{Effect, HostWorkers, Worker, Workers};
use console_core_atomic_writes::{LocalFiles, filesystem};
use console_core_never::Never;
use console_core_number_conversion::{fitted, index};
use console_defaults::LocalDefaults;

use crate::measuring::{self, Measuring};
use crate::where_;

pub const CAP: u64 = 10 << 30;

const QUEUE: u32 = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delivery {
  Accepted,
  Lost,
}

enum Message {
  Frame(crate::frames::FrameRecord),
  Line(String),
  Flush(SyncSender<()>),
}

pub trait Journal {
  fn frame(&mut self, frame: crate::frames::FrameRecord) -> Result<Delivery, Never>
  where
    Self: crate::TimingSources + Sized,
  {
    let Ok(said) = frame.serialize(self);
    let Ok(()) = self.append(&said);
    Ok(Delivery::Accepted)
  }

  fn append(&mut self, said: &str) -> Result<(), Never>;

  fn flush(&mut self) -> Result<(), Never>;
}

pub struct LocalJournal;

impl LocalJournal {
  pub fn run<Value, Error>(effect: impl Effect<Value, Error, Self>) -> Result<Value, Error> {
    effect.provide_service(Self).run(&mut ())
  }
}

impl Journal for LocalJournal {
  fn append(&mut self, said: &str) -> Result<(), Never> {
    queue_line(said)
  }

  fn flush(&mut self) -> Result<(), Never> {
    flush_queue()
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn line<Dependency: Journal>(said: &str) -> impl Effect<(), Never, Dependency> {
  move |journal: &mut Dependency| journal.append(said)
}

#[must_use = "this effect does nothing until it is run"]
pub fn flush<Dependency: Journal>() -> impl Effect<(), Never, Dependency> {
  |journal: &mut Dependency| journal.flush()
}

pub(crate) fn queue_frame(frame: crate::frames::FrameRecord) -> Result<Delivery, Never> {
  let Ok(held) = writer();
  Ok(
    match held.map(|sender| sender.try_send(Message::Frame(frame))) {
      Some(Ok(())) => Delivery::Accepted,
      Some(Err(TrySendError::Full(_) | TrySendError::Disconnected(_))) | None => Delivery::Lost,
    },
  )
}

fn queue_line(said: &str) -> Result<(), Never> {
  let mut whole = String::with_capacity(said.len().within_limits_add(1));
  whole.push_str(said);
  whole.push('\n');

  let Ok(held) = writer();

  let say = match held {
    Some(say) => say,
    None => {
      let Ok(()) = by_hand(&whole);

      return Ok(());
    }
  };

  match say.try_send(Message::Line(whole.clone())) {
    Ok(()) => {}
    Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => {
      let Ok(()) = by_hand(&whole);
    }
  }

  Ok(())
}

fn flush_queue() -> Result<(), Never> {
  let Ok(held) = writer();

  let say = match held {
    Some(say) => say,
    None => return Ok(()),
  };

  flush_writer(say)
}

fn flush_writer(say: &SyncSender<Message>) -> Result<(), Never> {
  let (told, back) = sync_channel(0);

  match say.send(Message::Flush(told)) {
    Ok(()) => {}
    Err(_writer_already_exited) => return Ok(()),
  }

  #[cfg_attr(
    dylint_lib = "explicit057_no_unbounded_wait",
    expect(
      explicit057_no_unbounded_wait,
      reason = "flush is the explicit exit barrier for all preceding journal writes and its private acknowledgment disconnects if the writer exits"
    )
  )]
  let receipt = back.recv();

  match receipt {
    Ok(()) => Ok(()),
    Err(_writer_exited_before_acknowledging) => Ok(()),
  }
}

fn writer() -> Result<Option<&'static SyncSender<Message>>, Never> {
  #[cfg_attr(
    dylint_lib = "explicit044_no_ambient_value",
    allow(
      explicit044_no_ambient_value,
      reason = "one thread per process holds the file open for the life of it, which is what this crate's head argues for: the queue is what every timed thread hands a line to, and a sender held by any one of them would be a sender the next one cannot find"
    )
  )]
  #[cfg_attr(
    dylint_lib = "explicit068_no_global_mutable_state",
    expect(
      explicit068_no_global_mutable_state,
      reason = "one immutable sender points to the single process writer; only that thread owns or modifies the journal file"
    )
  )]
  static WRITER: OnceLock<Option<SyncSender<Message>>> = OnceLock::new();

  let held = WRITER.get_or_init(|| {
    let Ok(started) = start();

    started
  });

  Ok(held.as_ref())
}

fn start() -> Result<Option<SyncSender<Message>>, Never> {
  let Ok(queue) = index(QUEUE);
  let (say, heard) = sync_channel(queue);

  let Ok(at) = console_core_places::LocalPlaces::run(where_());

  let at_3 = match at {
    Some(at_2) => at_2,
    None => return Ok(None),
  };

  let started = HostWorkers::run(start_writer(heard, at_3, current_setting));

  match started {
    Ok(worker) => {
      drop(worker);

      Ok(Some(say))
    }
    Err(fault) => {
      console_core_logging::warn!("console-response-times: cannot start journal writer: {fault}");

      Ok(None)
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
fn start_writer<Dependency: Workers>(
  heard: Receiver<Message>,
  at: PathBuf,
  asked: fn() -> Result<Measuring, Never>,
) -> impl Effect<Worker, Dependency::StartError, Dependency> {
  move |workers: &mut Dependency| {
    workers.start("response time journal".to_string(), move || {
      let Ok(()) = keep(&heard, &at, asked);
    })
  }
}

fn keep(
  heard: &Receiver<Message>,
  at: &Path,
  asked: fn() -> Result<Measuring, Never>,
) -> Result<(), Never> {
  let mut store: Option<Store> = None;

  #[cfg_attr(
    dylint_lib = "explicit055_no_unbounded_loop",
    expect(
      explicit055_no_unbounded_loop,
      reason = "the dedicated background writer accepts events for the lifetime of the process and stops when its senders disconnect"
    )
  )]
  for told in heard {
    let Ok(next) = told.apply(store, at, asked);
    store = next;
  }

  Ok(())
}

impl Message {
  fn apply(
    self,
    store: Option<Store>,
    at: &Path,
    asked: fn() -> Result<Measuring, Never>,
  ) -> Result<Option<Store>, Never> {
    match self {
      Self::Frame(frame) => write_when_measuring(store, at, asked, || {
        let Ok(mut line) = frame.serialize(&mut crate::LocalTiming);
        line.push('\n');
        Ok(line)
      }),
      Self::Line(said) => write_when_measuring(store, at, asked, || Ok(said)),
      Self::Flush(receipt) => match receipt.send(()) {
        Ok(()) | Err(SendError(())) => Ok(store),
      },
    }
  }
}

fn write_when_measuring(
  store: Option<Store>,
  at: &Path,
  asked: fn() -> Result<Measuring, Never>,
  format: impl FnOnce() -> Result<String, Never>,
) -> Result<Option<Store>, Never> {
  let Ok(chosen) = asked();

  match chosen {
    Measuring::On => {
      let Ok(line) = format();
      append(store, at, &line)
    }
    Measuring::Off => Ok(None),
  }
}

struct Store {
  file: File,
  long: u64,
}

fn append(store: Option<Store>, at: &Path, said: &str) -> Result<Option<Store>, Never> {
  let Ok(current) = match store {
    Some(held) => Ok(Some(held)),
    None => opened(at),
  };

  match current {
    Some(held) => held.write(at, said),
    None => Ok(None),
  }
}

impl Store {
  fn write(mut self, at: &Path, said: &str) -> Result<Option<Self>, Never> {
    match self.file.write_all(said.as_bytes()) {
      Ok(()) => {}
      Err(fault) => {
        console_core_logging::warn!("console-response-times: {}: {fault}", at.display());

        return Ok(None);
      }
    }

    let Ok(long) = fitted(said.len());

    self.long = self.long.within_limits_add(long);

    match ::core::cmp::PartialOrd::partial_cmp(&(self.long), &(CAP)) {
      Some(::core::cmp::Ordering::Greater | ::core::cmp::Ordering::Equal) => {
        let Ok(()) = set_aside(at);

        Ok(None)
      }
      Some(::core::cmp::Ordering::Less) | None => Ok(Some(self)),
    }
  }
}

fn opened(at: &Path) -> Result<Option<Store>, Never> {
  match at.parent() {
    Some(above) => match LocalFiles::run(filesystem::create_folders(above)) {
      Ok(()) => {}
      Err(fault) => {
        console_core_logging::warn!("console-response-times: {}: {fault}", above.display());

        return Ok(None);
      }
    },
    None => {}
  }

  open_journal(at)
}

fn open_journal(at: &Path) -> Result<Option<Store>, Never> {
  #[cfg_attr(
    dylint_lib = "explicit040_no_torn_write",
    allow(
      explicit040_no_torn_write,
      reason = "a log appended to a line at a time, opened once and held for the life of the process: a rename over it would take away every line the other processes are still appending to"
    )
  )]
  let options = {
    let mut options = OpenOptions::new();
    options.create(true).append(true);
    options
  };
  let file = match LocalFiles::run(filesystem::open(at, &options)) {
    Ok(file) => file,
    Err(fault) => {
      console_core_logging::warn!("console-response-times: {}: {fault}", at.display());

      return Ok(None);
    }
  };
  let long = match console_core_atomic_writes::run_shared(
    console_core_atomic_writes::filesystem::file_metadata(),
    &file,
  ) {
    Ok(about) => about.len(),
    Err(fault) => {
      console_core_logging::warn!(
        "console-response-times: {}: how long it already is would not be said: {fault}. The \
                 ten gigabytes are counted from here instead",
        at.display()
      );

      0
    }
  };

  Ok(Some(Store { file, long }))
}

fn set_aside(at: &Path) -> Result<(), Never> {
  match LocalFiles::run(filesystem::rename(at, &at.with_extension("jsonl.old"))) {
    Ok(()) => {}
    Err(fault) => console_core_logging::warn!(
      "console-response-times: cannot rotate {}: {fault}",
      at.display()
    ),
  }

  Ok(())
}

fn by_hand(said: &str) -> Result<(), Never> {
  let Ok(chosen) = current_setting();

  match chosen {
    Measuring::On => {}
    Measuring::Off => return Ok(()),
  }

  let Ok(at) = console_core_places::LocalPlaces::run(where_());

  let at_3 = match at {
    Some(at_2) => at_2,
    None => return Ok(()),
  };

  by_hand_opened(said, &at_3)
}

fn by_hand_opened(said: &str, at_3: &PathBuf) -> Result<(), Never> {
  let Ok(held) = opened(at_3);

  let mut store = match held {
    Some(store) => store,
    None => return Ok(()),
  };

  match store.file.write_all(said.as_bytes()) {
    Ok(()) => Ok(()),
    Err(fault) => {
      console_core_logging::warn!("console-response-times: {}: {fault}", at_3.display());

      Ok(())
    }
  }
}

fn current_setting() -> Result<Measuring, Never> {
  LocalDefaults::run(measuring::current())
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_time::Duration;
  use std::error::Error;
  use std::io::{self, ErrorKind};

  const WAIT_FOR_WRITER: Duration = Duration::from_secs(5);
  const FIXTURE_BYTES: u32 = 128;

  fn joined(writer: Worker) -> io::Result<()> {
    writer
      .join()
      .map_err(|_writer_panicked| io::Error::other("the journal writer panicked"))
  }

  fn somewhere(named: &str) -> Result<PathBuf, Box<dyn Error>> {
    let folder = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh(&format!("waited-{named}")),
    )?;

    Ok(folder.join("waited.jsonl"))
  }

  fn on() -> Result<Measuring, Never> {
    Ok(Measuring::On)
  }

  fn off() -> Result<Measuring, Never> {
    Ok(Measuring::Off)
  }

  #[test]
  fn the_file_is_opened_once_and_held_for_every_line_after_the_first()
  -> Result<(), Box<dyn Error>> {
    let at = somewhere("held")?;
    let Ok(store) = append(None, &at, "one\n");

    let opened = store.ok_or("the first line did not open the file")?;

    let Ok(after_second_line) = append(Some(opened), &at, "two\n");
    let written = LocalFiles::run(console_core_atomic_writes::read_prefix(&at, FIXTURE_BYTES))?;

    let _held = after_second_line.ok_or("the second line let go of the file")?;
    assert_eq!(written, b"one\ntwo\n");

    console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::remove_file(&at),
    )?;

    Ok(())
  }

  #[test]
  fn a_line_written_by_hand_lands_where_the_thread_would_have_put_it()
  -> Result<(), Box<dyn Error>> {
    let at = somewhere("by-hand")?;
    let Ok(store) = append(None, &at, "written on the thread that timed it\n");
    let written = LocalFiles::run(console_core_atomic_writes::read_prefix(&at, FIXTURE_BYTES))?;

    let _held = store.ok_or("the writer closed the store")?;
    assert_eq!(written, b"written on the thread that timed it\n");

    console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::remove_file(&at),
    )?;

    Ok(())
  }

  #[test]
  fn the_thread_writes_what_it_was_given_and_answers_once_the_queue_is_empty()
  -> Result<(), Box<dyn Error>> {
    let at = somewhere("queue")?;
    let (say, heard) = sync_channel(8);
    let worker = HostWorkers::run(start_writer(heard, at.clone(), on))?;
    queue_line_and_flush(&say)?;
    let written = LocalFiles::run(console_core_atomic_writes::read_prefix(&at, FIXTURE_BYTES))?;

    assert_eq!(written, b"one\n");

    drop(say);

    check_worker(&at, worker)
  }

  fn queue_line_and_flush(say: &SyncSender<Message>) -> Result<(), Box<dyn Error>> {
    let (told, back) = sync_channel(0);
    say
      .send(Message::Line("one\n".to_string()))
      .map_err(|_| "the queue had no room in it")?;
    say
      .send(Message::Flush(told))
      .map_err(|_| "the queue had no room in it")?;
    back
      .recv_timeout(WAIT_FOR_WRITER)
      .map_err(|_| "the thread never said it had caught up")?;
    Ok(())
  }

  #[cfg(test)]
  fn check_worker(at: &PathBuf, worker: Worker) -> Result<(), Box<dyn Error>> {
    joined(worker)?;
    console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::remove_file(at),
    )?;

    Ok(())
  }

  #[test]
  fn with_measuring_off_the_thread_writes_nothing_and_still_answers() -> Result<(), Box<dyn Error>>
  {
    let at = somewhere("off")?;
    let (say, heard) = sync_channel(8);
    let worker = HostWorkers::run(start_writer(heard, at.clone(), off))?;
    queue_line_and_flush(&say)?;

    drop(say);
    joined(worker)?;

    let journal = LocalFiles::run(filesystem::metadata(&at))
      .map(|_| ())
      .map_err(|fault| fault.kind());
    assert_eq!(journal, Err(ErrorKind::NotFound));
    Ok(())
  }

  #[test]
  fn waiting_for_a_queue_nothing_was_put_on_returns() {
    let Ok(()) = LocalJournal::run(flush());
    let Ok(()) = LocalJournal::run(flush());
  }
}
