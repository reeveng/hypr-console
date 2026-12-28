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
    let (next_state, effect) = match (state, request) {
      (State::Complete | State::Discarded, _) => (state, None),
      (_, Request::Failed) => (State::Discarded, None),
      (_, Request::Blocked) => (state, None),
      (State::Reading { until, .. }, Request::Ready(now)) => match now.cmp(&until) {
        std::cmp::Ordering::Less => (state, Some(Work::Read)),
        std::cmp::Ordering::Equal | std::cmp::Ordering::Greater => (State::Discarded, None),
      },
      (State::Writing { until, offset, .. }, Request::Ready(now)) => match now.cmp(&until) {
        std::cmp::Ordering::Less => (state, Some(Work::Write(offset))),
        std::cmp::Ordering::Equal | std::cmp::Ordering::Greater => (State::Discarded, None),
      },
      (State::Reading { .. }, Request::Progress(0)) => (State::Complete, None),
      (State::Reading { until, room }, Request::Progress(count)) => match room.checked_sub(count)
      {
        Some(room_2) => (
          State::Reading {
            until,
            room: room_2,
          },
          None,
        ),
        None => (State::Discarded, None),
      },
      (
        State::Writing {
          until,
          offset,
          length,
        },
        Request::Progress(count),
      ) => {
        let offset_2 = offset.within_limits_add(count);

        match offset_2.cmp(&length) {
          std::cmp::Ordering::Equal | std::cmp::Ordering::Greater => (State::Complete, None),
          std::cmp::Ordering::Less => (
            State::Writing {
              until,
              offset: offset_2,
              length,
            },
            None,
          ),
        }
      }
    };
    Ok(SingleTransition {
      state: next_state,
      effect,
    })
  }
}

impl State {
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
  fn no_io_after_expiry_or_overflow() {
    let Ok(now) =
      console_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time());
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
