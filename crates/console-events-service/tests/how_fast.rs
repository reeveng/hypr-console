//! Not a check. A number, for as long as someone is looking at one.

use console_core_arithmetic::WithinLimitsMultiply;
use console_core_iteration::reject::*;
use console_core_time::ElapsedTime;
pub mod pool;

use console_core_time::Duration;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread::Builder;

use console_core_iteration::{Endless, Step, iterate};
use console_core_never::Never;
use console_core_number_conversion::{Float, fitted};
use console_events_client::subscription::{Received, connect_at};
use console_events_client::wire::{self, Message};
use console_program_contract::{Change, EventGroup};
use console_program_lifetime::threads;
use console_waiting::clock::SystemMonotonicClock;
use console_waiting::{Outcome, Ready, Schedule};
use pool::{BEFORE_LONG, Failure, serve_at, socket};

const SEQUENTIALLY_CONSISTENT: Ordering = Ordering::SeqCst;
const A_WHILE: Duration = Duration::from_secs(120);

const EVERY_SO_OFTEN: Duration = Duration::from_millis(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Subscriber {
  Subscribed,
  BytesOnly,
}

#[derive(Debug, Default)]
struct Counted {
  taken: AtomicU64,
  again: AtomicU64,
}

#[cfg_attr(
  dylint_lib = "explicit026_env_read_once",
  allow(
    explicit026_env_read_once,
    reason = "this is run by hand, and the numbers are what the person running it asks for on the command line"
  )
)]
fn how_many(named: &str, usual: u64) -> Result<u64, Never> {
  Ok(match std::env::var(named) {
    Ok(said) => match said.parse() {
      Ok(many) => many,
      Err(_not_a_number) => usual,
    },
    Err(_not_asked_for) => usual,
  })
}

#[cfg_attr(
  dylint_lib = "explicit055_no_unbounded_loop",
  expect(
    explicit055_no_unbounded_loop,
    reason = "the benchmark listener consumes events for the lifetime of the subscription and stops on channel closure"
  )
)]
fn subscribed(at: &Path, counted: &Counted) -> Result<(), Never> {
  let Ok(subscriber) = console_events_client::subscription::LocalSubscriptions::run(connect_at(
    at,
    &[EventGroup::Sound],
  ));
  let Ok(heard) = subscriber.received();

  for word in heard {
    match word {
      Received::Event(_) => {
        let _ = counted.taken.fetch_add(1, SEQUENTIALLY_CONSISTENT);
      }
      Received::Connected => {
        let _ = counted.again.fetch_add(1, SEQUENTIALLY_CONSISTENT);
      }
    }
  }

  Ok(())
}

fn bytes_only(at: &Path, counted: &Counted) -> Result<(), Failure> {
  let (stream, asked) = bytes_only_stream(at)?;
  let mut asking = stream.try_clone()?;

  asking.write_all(format!("{asked}\n").as_bytes())?;

  let _ = counted.again.fetch_add(1, SEQUENTIALLY_CONSISTENT);
  let read = count_lines(stream, counted);

  match read {
    Ok(read_2) => read_2,
    Err(Endless) => Ok(()),
  }
}

#[cfg_attr(
  dylint_lib = "explicit057_no_unbounded_wait",
  expect(
    explicit057_no_unbounded_wait,
    reason = "the benchmark sets a socket read timeout to its measurement window before reading"
  )
)]
fn count_lines(
  stream: std::os::unix::net::UnixStream,
  counted: &Counted,
) -> Result<Result<(), Failure>, Endless> {
  let buffer = Box::new([0; 1 << 16]);

  iterate((stream, buffer), |(mut stream_2, mut buffer_2)| {
    let got = match stream_2.read(buffer_2.as_mut_slice()) {
      Ok(0) => return Ok(Step::Halt(Ok(()))),
      Ok(read) => match buffer_2.get(..read) {
        Some(got) => got,
        None => {
          return Ok(Step::Halt(Err(Failure::from(
            "read more than the buffer holds",
          ))));
        }
      },
      Err(fault) => return Ok(Step::Halt(Err(Failure::from(fault)))),
    };
    let Ok(lines) = fitted::<_, u64>(got.iter().reject(|byte| **byte != b'\n').count());
    let _ = counted.taken.fetch_add(lines, SEQUENTIALLY_CONSISTENT);

    Ok(Step::Again((stream_2, buffer_2)))
  })
}

fn bytes_only_stream(
  at: &Path,
) -> Result<(std::os::unix::net::UnixStream, std::string::String), Failure> {
  let stream = console_operating_system::unix_stream::LocalSocket::run(
    console_operating_system::unix_stream::connect(at),
  )?;

  stream.set_read_timeout(Some(A_WHILE))?;

  let asked = wire::encoded(&Message::Subscribe(EventGroup::Sound))?;
  Ok((stream, asked))
}

fn until_counted(
  count: &AtomicU64,
  (wanted, patience): (u64, Duration),
) -> Result<Outcome, Never> {
  let Ok(schedule) = Schedule::asking_every(patience, EVERY_SO_OFTEN);

  console_waiting::clock::LiveClock::run(console_waiting::until(schedule, || {
    Ok(match count.load(SEQUENTIALLY_CONSISTENT).cmp(&wanted) {
      std::cmp::Ordering::Equal | std::cmp::Ordering::Greater => Ready::Yes,
      std::cmp::Ordering::Less => Ready::NotYet,
    })
  }))
}

#[test]
#[ignore]
fn how_many_words_a_second() -> Result<(), Failure> {
  let Ok(who) = how_many("WHO", 8);
  let Ok(words) = how_many("WORDS", 100_000);
  let Ok(raw) = how_many("RAW", 0);
  let listening = match raw {
    0 => Subscriber::Subscribed,
    _any_other => Subscriber::BytesOnly,
  };
  measure_delivery(Load {
    who,
    listening,
    words,
  })
}

struct Load {
  who: u64,
  listening: Subscriber,
  words: u64,
}

fn measure_delivery(
  Load {
    who,
    listening,
    words,
  }: Load,
) -> Result<(), Failure> {
  let at = socket("how-fast")?;
  let handed = serve_at(&at)?;
  let counted = start_listeners(&at, who, listening)?;
  let saying = handed
    .recv_timeout(BEFORE_LONG)
    .map_err(|_| "the source was never opened")?;
  time_delivery(&counted, saying, (who, words))?;

  console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::remove_file(&at),
  )
  .map_err(Failure::from)
}

fn time_delivery(
  counted: &Counted,
  saying: console_events_service::serving::Publisher,
  (who, words): (u64, u64),
) -> Result<(), Failure> {
  let Ok(_everyone_in) = until_counted(&counted.again, (who, BEFORE_LONG));
  let wanted = who.within_limits_multiply(words);
  let Ok(began) = SystemMonotonicClock::run(console_core_time::monotonic_time());

  for word in 0..words {
    let said = format!("Event 'change' on sink #{word} at 0x7f3a2b4c5d6e volume 0.42");

    saying
      .send(Change {
        event_group: EventGroup::Sound,
        text: said,
      })
      .map_err(|_| "the pool stopped listening")?;
  }

  let Ok(sent_at) = SystemMonotonicClock::run(console_core_time::monotonic_time());
  let sent = sent_at.time_since_or_zero(began);
  let Ok(_all_out) = until_counted(&counted.taken, (wanted, A_WHILE));
  let Ok(done_at) = SystemMonotonicClock::run(console_core_time::monotonic_time());
  let took = done_at.time_since_or_zero(began).as_secs_f64();
  let taken = counted.taken.load(SEQUENTIALLY_CONSISTENT);
  let Ok(words_said) = words.float();
  let Ok(lines_out) = taken.float();

  println!(
    "{who} listeners, {words} words: handed over in {sent:?}, {taken} of {wanted} \
         lines out in {took:.3}s, {} subscriptions made -- {:.0} words/s, {:.0} lines/s",
    counted.again.load(SEQUENTIALLY_CONSISTENT),
    words_said / took,
    lines_out / took
  );
  Ok(())
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the detached benchmark listeners and their reporting thread share one pair of atomic counters"
  )
)]
fn start_listeners(at: &Path, who: u64, listening: Subscriber) -> Result<Arc<Counted>, Failure> {
  let counted = Arc::new(Counted::default());

  for _who in 0..who {
    let mine = at.to_owned();
    let theirs = Arc::clone(&counted);

    let listener =
      threads::LocalThreads::run(threads::spawn(Builder::new(), move || match listening {
        Subscriber::Subscribed => {
          let Ok(()) = subscribed(&mine, &theirs);
        }
        Subscriber::BytesOnly => {
          let _a_listener_that_stopped_is_counted_short = bytes_only(&mine, &theirs);
        }
      }))?;
    let Ok(()) = threads::let_go(listener);
  }

  Ok(counted)
}
