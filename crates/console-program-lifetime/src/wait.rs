//! Polling a child through a supplied clock.

use console_core_time::Duration;
use std::io;
use std::process::ExitStatus;

use console_operating_system_waiting::{Schedule, clock::Clock, until_some_handed_result};

const EXIT_POLL: Duration = Duration::from_millis(10);

pub fn wait_for_exit<Process>(
  child: &mut Process,
  time: Duration,
  observe: impl Fn(&mut Process) -> io::Result<Option<ExitStatus>>,
  clock: &mut impl Clock,
) -> io::Result<ExitStatus> {
  let Ok(schedule) = Schedule::asking_every(time, EXIT_POLL);
  let waiting = until_some_handed_result(schedule, child, |child_2| {
    console_operating_system_processes::exit_observation(observe(child_2))
  });
  let status = console_operating_system_waiting::Effect::run(waiting, clock)?;

  status.ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "the child exceeded its deadline"))
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_operating_system_waiting::clock::TestClock;

  #[test]
  fn interrupted_probes_use_the_original_deadline() {
    let mut clock = TestClock::default();
    let budget = Duration::from_millis(25);
    let result = wait_for_exit(
      &mut (),
      budget,
      |_| Err(io::Error::from(io::ErrorKind::Interrupted)),
      &mut clock,
    );

    assert_eq!(
      result.map_err(|fault| fault.kind()),
      Err(io::ErrorKind::TimedOut)
    );
    assert_eq!(clock.elapsed(), Ok(budget));
  }
}
