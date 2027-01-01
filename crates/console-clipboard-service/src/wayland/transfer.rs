use super::Instant;
use console_core_arithmetic::WithinLimitsAdd;
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum State {
  Reading {
    until: Instant,
    room: u32,
  },
  Writing {
    until: Instant,
    offset: u32,
    length: u32,
  },
  Complete,
  Discarded,
}

pub(super) enum Request {
  Ready(Instant),
  Progress(u32),
  Blocked,
  Failed,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Work {
  Read,
  Write(u32),
}

pub(super) struct Transfer;

impl EffectDependencies for Work {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Clipboard])
  }
}

#[doc = "Owner = clipboard transfer driver"]
#[doc = "Lifetime = 1 transfer deadline"]
#[doc = "Cost = 1 read or write per readiness event"]
#[doc = "Failure = Discard failed or expired transfers"]
#[doc = "Recovery = Start again with a fresh descriptor"]
#[doc = "Late events = Completed and discarded transfers remain terminal"]
#[doc = "Authorize Initialize by clipboard owner -> none"]
#[doc = "Authorize Blocked by transfer driver -> none"]
#[doc = "Authorize Failed by transfer driver -> none"]
#[doc = "Authorize Progress by transfer driver -> none"]
#[doc = "Authorize Ready by descriptor poller -> Read, Write"]
impl SingleEffectMachine for Transfer {
  type Input = State;
  type State = State;
  type Request = Request;
  type Effect = Work;

  fn initialize(
    input: &Self::Input,
    _previous: Option<Self::State>,
  ) -> Result<SingleTransition<Self::State, Self::Effect>, Never> {
    Ok(SingleTransition {
      state: *input,
      effect: None,
    })
  }

  fn handle(
    state: Self::State,
    request: Self::Request,
  ) -> Result<SingleTransition<Self::State, Self::Effect>, Never> {
    let Ok((next, effect)) = match state {
      State::Complete | State::Discarded => Ok((state, None)),
      State::Reading { until, .. } => state.advance(request, until, Work::Read),
      State::Writing { until, offset, .. } => state.advance(request, until, Work::Write(offset)),
    };
    Ok(SingleTransition {
      state: next,
      effect,
    })
  }
}

impl State {
  fn advance(
    self,
    request: Request,
    until: Instant,
    work: Work,
  ) -> Result<(Self, Option<Work>), Never> {
    match request {
      Request::Failed => Ok((Self::Discarded, None)),
      Request::Blocked => Ok((self, None)),
      Request::Ready(now) => self.ready(now, until, work),
      Request::Progress(count) => {
        let Ok(next) = self.progress(count);
        Ok((next, None))
      }
    }
  }

  fn ready(
    self,
    now: Instant,
    until: Instant,
    work: Work,
  ) -> Result<(Self, Option<Work>), Never> {
    Ok(match now.cmp(&until) {
      std::cmp::Ordering::Less => (self, Some(work)),
      std::cmp::Ordering::Equal | std::cmp::Ordering::Greater => (Self::Discarded, None),
    })
  }

  fn progress(self, count: u32) -> Result<Self, Never> {
    match self {
      Self::Reading { until, room } => Self::received(until, count, room.checked_sub(count)),
      Self::Writing {
        until,
        offset,
        length,
      } => Self::sent(until, offset.within_limits_add(count)..length),
      Self::Complete | Self::Discarded => Ok(self),
    }
  }

  fn received(until: Instant, count: u32, remaining: Option<u32>) -> Result<Self, Never> {
    Ok(match (count, remaining) {
      (0, _) => Self::Complete,
      (_, Some(room)) => Self::Reading { until, room },
      (_, None) => Self::Discarded,
    })
  }

  fn sent(until: Instant, pending: std::ops::Range<u32>) -> Result<Self, Never> {
    let std::ops::Range {
      start: offset,
      end: length,
    } = pending;
    Ok(match offset.cmp(&length) {
      std::cmp::Ordering::Equal | std::cmp::Ordering::Greater => Self::Complete,
      std::cmp::Ordering::Less => Self::Writing {
        until,
        offset,
        length,
      },
    })
  }

  pub fn update(&mut self, request: Request) -> Result<Option<Work>, Never> {
    let Ok(turn) = Transfer::handle(*self, request);
    *self = turn.state;
    Ok(turn.effect)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_late_ready_event_cannot_restart_a_completed_transfer() {
    let Ok(now) =
      console_operating_system_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time());
    let mut reading = State::Reading {
      until: now,
      room: 12,
    };
    assert_eq!(reading.update(Request::Progress(0)), Ok(None));
    assert_eq!(reading.update(Request::Failed), Ok(None));
    assert_eq!(reading.update(Request::Ready(now)), Ok(None));
    assert_eq!(reading, State::Complete);
  }

  #[test]
  fn no_io_after_expiry_or_overflow() {
    let Ok(now) =
      console_operating_system_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time());
    let mut reading = State::Reading {
      until: now,
      room: 1,
    };
    assert_eq!(reading.update(Request::Progress(2)), Ok(None));
    assert_eq!(reading, State::Discarded);
    let mut writing = State::Writing {
      until: now,
      offset: 0,
      length: 4,
    };
    let Ok(_) = writing.update(Request::Progress(2));
    let Ok(_) = writing.update(Request::Blocked);
    assert_eq!(writing.update(Request::Ready(now)), Ok(None));
    assert_eq!(writing, State::Discarded);
  }
}
