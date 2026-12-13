//! Polling a child through a supplied clock.

use console_core_time::Duration;
use std::io;
use std::process::ExitStatus;

use console_waiting::{Schedule, clock::Clock, until_some_handed_result};

const EXIT_POLL: Duration = Duration::from_millis(10);

pub fn wait_for_exit<Process>(
  child: &mut Process,
  time: Duration,
  observe: impl Fn(&mut Process) -> io::Result<Option<ExitStatus>>,
  clock: &mut impl Clock,
) -> io::Result<ExitStatus> {
  let Ok(schedule) = Schedule::asking_every(time, EXIT_POLL);
  let status =
    console_waiting::Effect::run(until_some_handed_result(schedule, child, observe), clock)?;

  status.ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "the child exceeded its deadline"))
}
