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
use std::io::{BufReader, Seek, SeekFrom, Write};

use console_device_events_client::wire::{self, Message};
use console_operating_system_descriptors::limit_open_files;
use console_program_contract::{Change, EventGroup};
use console_operating_system_waiting::{Ready, Schedule, until};
use pool::{BEFORE_LONG, Failure, serve_at, socket};

const REFUSING: Duration = Duration::from_secs(1);

const SPINNING: Duration = Duration::from_millis(300);

const FEW: u64 = 256;

const A_TICK: Duration = Duration::from_millis(10);

const STAT_LIMIT: u32 = 8192;
fn on_the_processor(stat: &mut File) -> Result<Duration, Failure> {
  stat.seek(SeekFrom::Start(0))?;
  let said =
    console_core_bounded_reads::Effect::run(console_core_bounded_reads::text(STAT_LIMIT), stat)?;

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
  let queued = exhaust_descriptors(&at)?;
  publish_after_recovery(&queued, &handed)?;
  verify_recovery(&at, queued)
}

#[cfg(test)]
fn exhaust_descriptors(at: &std::path::Path) -> Result<std::os::unix::net::UnixStream, Failure> {
  let mut stat = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::open_read_only("/proc/self/stat"),
  )?;
  let was = limit_open_files(FEW)?;

  let mut spent: Vec<File> = (0..FEW)
    .map_while(|_slot| {
      console_operating_system_atomic_writes::LocalFiles::run(
        console_operating_system_atomic_writes::filesystem::open_read_only("/dev/null"),
      )
      .map_or_else(|_out_of_descriptors| None, Some)
    })
    .collect();

  drop(spent.pop());

  let queued = console_operating_system::unix_stream::LocalSocket::run(
    console_operating_system::unix_stream::connect(at),
  )?;
  let spun = measure_refusal(&mut stat)?;
  drop(spent);
  was.restore()?;

  assert!(
    spun < SPINNING,
    "a door that could not open was asked again as fast as the machine turns: {spun:?} on \
         the processor in {REFUSING:?} of nothing happening"
  );

  Ok(queued)
}

fn measure_refusal(stat: &mut File) -> Result<Duration, Failure> {
  let before = on_the_processor(stat)?;
  let Ok(patience) = Schedule::of(REFUSING);
  let Ok(_refused_all_along) =
    console_operating_system_waiting::clock::LiveClock::run(until(patience, || Ok(Ready::NotYet)));
  let after = on_the_processor(stat)?;
  Ok(after.within_limits_subtract(before))
}

fn publish_after_recovery(
  queued: &std::os::unix::net::UnixStream,
  handed: &std::sync::mpsc::Receiver<console_device_events_service::serving::Publisher>,
) -> Result<(), Failure> {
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

  Ok(())
}

#[cfg(test)]
fn verify_recovery(
  at: &std::path::Path,
  queued: std::os::unix::net::UnixStream,
) -> Result<(), Failure> {
  queued.set_read_timeout(Some(BEFORE_LONG))?;
  let limit = u32::try_from(console_device_events_service::serving::REQUEST_BYTES)?;
  let Ok(mut frame) = console_core_bounded_reads::Line::new(
    limit,
    console_core_bounded_reads::LineEnding::Required,
  );
  let arrived =
    console_core_bounded_reads::Effect::run(frame.read(), &mut BufReader::new(queued))?;
  check_arrived(at, arrived)
}

#[cfg(test)]
fn check_arrived(at: &std::path::Path, arrived: Option<&[u8]>) -> Result<(), Failure> {
  let bytes = arrived.ok_or("the queued peer closed before publishing")?;
  let told = std::str::from_utf8(bytes)?;

  assert!(
    told.contains("let in at last"),
    "the program let in heard {told:?}"
  );

  console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::remove_file(at),
  )?;

  Ok(())
}
