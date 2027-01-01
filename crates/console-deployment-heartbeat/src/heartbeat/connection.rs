//! One descriptor operation is outstanding at a time. Even a zero timeout
//! checks the input first so EOF wins over a heartbeat due on the same wake.

use std::cmp::Ordering;
use std::io;
use console_operating_system_waiting::clock::Instant;

use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use console_core_time::{Duration, DurationArithmetic, ElapsedTime};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Cadence {
  pub last: Instant,
  pub every: Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Attempt {
  First,
  Second,
  Last,
}

#[derive(Debug)]
pub(super) enum Connection {
  Waiting(Cadence),
  Reading(Cadence),
  Writing(Cadence, Attempt),
  Finished(io::Result<()>),
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Work {
  Wait(Cadence),
  Read,
  Write,
}

impl EffectDependencies for Work {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Wait(_) | Self::Read => &[Service::Channels, Service::Clock],
      Self::Write => &[Service::Channels],
    })
  }
}

pub(super) enum Reply {
  Readable,
  Check(Instant),
  Interrupted,
  Closed,
  Written,
}

type Turn = SingleTransition<Connection, Work>;

#[doc = "Owner = heartbeat socket owner"]
#[doc = "Lifetime = 1 connection until EOF or error"]
#[doc = "Cost = 1 socket action per event"]
#[doc = "Failure = End the connection with the IO error"]
#[doc = "Recovery = Reconnect with a new cadence"]
#[doc = "Late events = Finished sockets ignore further events"]
#[doc = "Authorize Initialize by connection owner -> Wait"]
#[doc = "Authorize Err by socket driver -> none"]
#[doc = "Authorize Ok by socket driver -> Wait, Read, Write"]
impl SingleEffectMachine for Connection {
  type State = Self;
  type Input = Cadence;
  type Request = io::Result<Reply>;
  type Effect = Work;

  fn initialize(input: &Cadence, _: Option<Self>) -> Result<Turn, Never> {
    input.wait()
  }

  fn handle(state: Self, reply: Self::Request) -> Result<Turn, Never> {
    match (state, reply) {
      (Self::Finished(result), _) => Self::finish(result),
      (_, Err(error)) => Self::finish(Err(error)),
      (Self::Waiting(cadence), Ok(event)) => cadence.waited(event),
      (Self::Reading(cadence), Ok(event)) => cadence.read(event),
      (Self::Writing(cadence, attempt), Ok(event)) => cadence.wrote(attempt, event),
    }
  }
}

impl Connection {
  fn finish(result: io::Result<()>) -> Result<Turn, Never> {
    Self::Finished(result).silent()
  }

  fn silent(self) -> Result<Turn, Never> {
    Ok(Turn {
      state: self,
      effect: None,
    })
  }
}

impl Cadence {
  pub(super) fn remaining(self, now: Instant) -> Result<Duration, Never> {
    Ok(
      self
        .every
        .within_limits_subtract(now.time_since_or_zero(self.last)),
    )
  }

  fn wait(self) -> Result<Turn, Never> {
    Ok(Turn {
      state: Connection::Waiting(self),
      effect: Some(Work::Wait(self)),
    })
  }

  fn waited(self, reply: Reply) -> Result<Turn, Never> {
    match reply {
      Reply::Readable => Ok(Turn {
        state: Connection::Reading(self),
        effect: Some(Work::Read),
      }),
      Reply::Check(now) => self.check(now),
      Reply::Interrupted => self.wait(),
      Reply::Closed | Reply::Written => Connection::Waiting(self).silent(),
    }
  }

  fn read(self, reply: Reply) -> Result<Turn, Never> {
    match reply {
      Reply::Closed => Connection::finish(Ok(())),
      Reply::Check(now) => self.check(now),
      Reply::Interrupted => self.wait(),
      Reply::Readable | Reply::Written => Connection::Reading(self).silent(),
    }
  }

  fn check(self, now: Instant) -> Result<Turn, Never> {
    match now.time_since_or_zero(self.last).cmp(&self.every) {
      Ordering::Less => self.wait(),
      Ordering::Equal | Ordering::Greater => Self { last: now, ..self }.write(Attempt::First),
    }
  }

  fn write(self, attempt: Attempt) -> Result<Turn, Never> {
    Ok(Turn {
      state: Connection::Writing(self, attempt),
      effect: Some(Work::Write),
    })
  }

  fn wrote(self, attempt: Attempt, reply: Reply) -> Result<Turn, Never> {
    match reply {
      Reply::Written => self.wait(),
      Reply::Interrupted => self.retry(attempt),
      Reply::Readable | Reply::Check(_) | Reply::Closed => {
        Connection::Writing(self, attempt).silent()
      }
    }
  }

  fn retry(self, attempt: Attempt) -> Result<Turn, Never> {
    match attempt {
      Attempt::First => self.write(Attempt::Second),
      Attempt::Second => self.write(Attempt::Last),
      Attempt::Last => Connection::finish(Err(io::Error::from(io::ErrorKind::Interrupted))),
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_operating_system_waiting::clock::SystemMonotonicClock;

  fn cadence() -> Result<Cadence, Never> {
    let Ok(last) = SystemMonotonicClock::observe();
    Ok(Cadence {
      last,
      every: super::super::EVERY,
    })
  }

  #[test]
  fn activity_and_interruptions_keep_the_deadline_and_a_late_wake_sends_one_pulse()
  -> Result<(), io::ErrorKind> {
    let Ok(start) = cadence();
    let Ok(mut turn) = Connection::initialize(&start, None);
    assert_eq!(turn.effect, Some(Work::Wait(start)));
    let late = start
      .last
      .checked_add(Duration::from_secs(31))
      .ok_or(io::ErrorKind::Unsupported)?;

    for reply in [
      Reply::Interrupted,
      Reply::Readable,
      Reply::Interrupted,
      Reply::Check(start.last),
    ] {
      let Ok(next) = Connection::handle(turn.state, Ok(reply));
      turn = next;
    }

    assert_eq!(turn.effect, Some(Work::Wait(start)));
    assert_eq!(start.remaining(late), Ok(Duration::ZERO));
    let Ok(write) = Connection::handle(turn.state, Ok(Reply::Check(late)));
    assert_eq!(write.effect, Some(Work::Write));
    let Ok(next) = Connection::handle(write.state, Ok(Reply::Written));
    let resumed = Cadence {
      last: late,
      ..start
    };
    assert_eq!(next.effect, Some(Work::Wait(resumed)));
    assert_eq!(resumed.remaining(late), Ok(start.every));
    Ok(())
  }

  #[test]
  fn eof_wins_over_the_deadline_and_cannot_be_reopened_by_late_wakes() {
    let Ok(start) = cadence();
    let due = Cadence {
      every: Duration::ZERO,
      ..start
    };
    let Ok(read) = Connection::handle(Connection::Waiting(due), Ok(Reply::Readable));
    assert_eq!(read.effect, Some(Work::Read));
    let Ok(closed) = Connection::handle(read.state, Ok(Reply::Closed));
    assert!(matches!(closed.state, Connection::Finished(Ok(()))));
    assert_eq!(closed.effect, None);
    let Ok(late) = Connection::handle(closed.state, Ok(Reply::Check(due.last)));
    assert!(matches!(late.state, Connection::Finished(Ok(()))));
    assert_eq!(late.effect, None);
  }

  #[test]
  fn three_interrupted_writes_exhaust_the_attempts() {
    let Ok(start) = cadence();
    let mut state = Connection::Writing(start, Attempt::First);

    for attempt in [Attempt::Second, Attempt::Last] {
      let Ok(retry) = Connection::handle(state, Ok(Reply::Interrupted));
      assert!(matches!(retry.state, Connection::Writing(_, current) if current == attempt));
      assert_eq!(retry.effect, Some(Work::Write));
      state = retry.state;
    }

    let Ok(done) = Connection::handle(state, Ok(Reply::Interrupted));
    assert!(
      matches!(done.state, Connection::Finished(Err(error)) if error.kind() == io::ErrorKind::Interrupted)
    );
    assert_eq!(done.effect, None);
  }

  #[test]
  fn a_descriptor_failure_ends_every_active_phase() {
    let Ok(start) = cadence();

    for state in [
      Connection::Waiting(start),
      Connection::Reading(start),
      Connection::Writing(start, Attempt::Second),
    ] {
      let failure = io::Error::from(io::ErrorKind::BrokenPipe);
      let Ok(done) = Connection::handle(state, Err(failure));
      assert!(
        matches!(done.state, Connection::Finished(Err(error)) if error.kind() == io::ErrorKind::BrokenPipe)
      );
      assert_eq!(done.effect, None);
    }
  }
}
