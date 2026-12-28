//! A door that cannot open is waited on rather than asked again.
//!
//! A process with no descriptors left is refused by `accept` before the queue
//! is looked at, and the door stays readable for as long as someone is queued
//! at it -- so a loop asleep in `poll` that asks the door again every time it
//! is readable asks it as fast as the machine turns, in the one thread every
//! program on the desktop is told from. What would say so is the time the
//! process spends on the processor while nothing is happening, so that is what
//! is read: a second of a refusing door, and how much of it was spent.
//!
//! The refusal is made here rather than waited for. The limit on descriptors
//! is lowered and spent on `/dev/null` until one is left, and a program queued
//! at the door takes that one on the way in, which is the drought the pool
//! meets. The test is alone in its binary because the limit is the process's,
//! and every other test would be refused beside it; the process's own numbers
//! are opened before the drought, because reading them wants a descriptor too.
//!
//! Then the descriptors are handed back and the program queued all along is
//! let in and told something, because a door that stops spinning by never
//! opening again is the other way to get this wrong.

use console_core_arithmetic::WithinLimitsAdd;
use console_core_time::DurationArithmetic;
pub mod pool;

use console_core_time::Duration;
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom, Write};

use console_events_client::wire::{self, Message};
use console_operating_system_descriptors::limit_open_files;
use console_program_contract::{Change, EventGroup};
use console_waiting::{Ready, Schedule, until};
use pool::{BEFORE_LONG, Failure, serve_at, socket};

const REFUSING: Duration = Duration::from_secs(1);

const SPINNING: Duration = Duration::from_millis(300);

const FEW: u64 = 256;

const A_TICK: Duration = Duration::from_millis(10);

const STAT_LIMIT: u64 = 8 << 10;

#[cfg_attr(
  dylint_lib = "explicit057_no_unbounded_wait",
  expect(
    explicit057_no_unbounded_wait,
    reason = "the process stats are a finite kernel-generated procfs record, read through the fixed STAT_LIMIT byte cap"
  )
)]
fn on_the_processor(stat: &mut File) -> Result<Duration, Failure> {
  let mut said = String::new();

  stat.seek(SeekFrom::Start(0))?;
  stat.take(STAT_LIMIT).read_to_string(&mut said)?;

  let (_, after_the_name) = said.rsplit_once(')').ok_or("a name in brackets")?;
  on_the_processor_with_after_the_name(after_the_name)
}

fn on_the_processor_with_after_the_name(after_the_name: &str) -> Result<Duration, Failure> {
  let mut fields = after_the_name.split_whitespace().skip(11);
  let user = fields.next().ok_or("the time spent as the program")?;
  let system = fields
    .next()
    .ok_or("the time spent as the kernel on its behalf")?;
  let user_2: u32 = user.parse()?;
  let system_2: u32 = system.parse()?;

  Ok(A_TICK.within_limits_multiply(user_2.within_limits_add(system_2)))
}

#[test]
fn a_door_that_cannot_open_is_not_asked_again_as_fast_as_the_machine_turns() -> Result<(), Failure>
{
  let at = socket("door")?;
  let handed = serve_at(&at)?;
  let mut stat = console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::open_read_only("/proc/self/stat"),
  )?;
  let was = limit_open_files(FEW)?;

  let mut spent: Vec<File> = (0..FEW)
    .map_while(|_slot| {
      console_core_atomic_writes::LocalFiles::run(
        console_core_atomic_writes::filesystem::open_read_only("/dev/null"),
      )
      .map_or_else(|_out_of_descriptors| None, Some)
    })
    .collect();

  drop(spent.pop());

  let queued = console_operating_system::unix_stream::LocalSocket::run(
    console_operating_system::unix_stream::connect(at.as_ref()),
  )?;
  let before = on_the_processor(&mut stat)?;
  let Ok(patience) = Schedule::of(REFUSING);
  let Ok(_refused_all_along) =
    console_waiting::clock::LiveClock::run(until(patience, || Ok(Ready::NotYet)));
  let after = on_the_processor(&mut stat)?;
  let spun = after.within_limits_subtract(before);

  drop(spent);
  was.restore()?;

  assert!(
    spun < SPINNING,
    "a door that could not open was asked again as fast as the machine turns: {spun:?} on \
         the processor in {REFUSING:?} of nothing happening"
  );

  let Ok(asked) = wire::encoded(&Message::Subscribe(EventGroup::Sound));
  let mut asking = queued.try_clone()?;

  writeln!(asking, "{asked}")?;

  let saying = handed
    .recv_timeout(BEFORE_LONG)
    .map_err(|_| "the program queued at the door was never let in")?;

  saying
    .send(Change {
      event_group: EventGroup::Sound,
      text: "let in at last".to_string(),
    })
    .map_err(|_| "the pool stopped listening to its own source")?;

  queued.set_read_timeout(Some(BEFORE_LONG))?;
  let limit = u32::try_from(console_events_service::serving::REQUEST_BYTES)?;
  let Ok(mut frame) = console_core_bounded_reads::Line::new(
    limit,
    console_core_bounded_reads::LineEnding::Required,
  );
  let arrived =
    console_core_bounded_reads::Effect::run(frame.read(), &mut BufReader::new(queued))?;
  check_arrived(&at, arrived)
}

#[cfg(test)]
fn check_arrived(at: &std::path::PathBuf, arrived: Option<&[u8]>) -> Result<(), Failure> {
  let bytes = arrived.ok_or("the queued peer closed before publishing")?;
  let told = std::str::from_utf8(bytes)?;

  assert!(
    told.contains("let in at last"),
    "the program let in heard {told:?}"
  );

  console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::remove_file(at),
  )?;

  Ok(())
}
