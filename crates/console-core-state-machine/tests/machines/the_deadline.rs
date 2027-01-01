use console_core_state_machine::deadline::{Deadline, Request};
use console_core_state_machine::{EffectDependencies, Service, SingleEffectMachine};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Read(u8);

impl EffectDependencies for Read {
  fn services(&self) -> Result<&'static [Service], console_core_state_machine::Never> {
    Ok(&[Service::FileSystem])
  }
}

type Timer = Deadline<u32, Read>;

#[test]
fn every_request_in_idle_armed_and_stopped() {
  use Deadline::{Armed, Idle, Stopped};
  use Request::{Arm, Cancel, Flush, Poll, Stop};

  let armed = Armed {
    at: 5,
    work: Read(1),
  };
  let later = Armed {
    at: 9,
    work: Read(2),
  };
  let quiet = (Idle, None);
  let waiting = (armed, None);
  let reset = (later, None);
  let fired = (Idle, Some(Read(1)));
  let done = (Stopped, None);
  let rows = [
    (
      Arm {
        at: 9,
        work: Read(2),
      },
      [reset, reset, done],
    ),
    (Poll(4), [quiet, waiting, done]),
    (Poll(5), [quiet, fired, done]),
    (Poll(6), [quiet, fired, done]),
    (Flush, [quiet, fired, done]),
    (Cancel, [quiet, quiet, done]),
    (Stop, [done, done, done]),
  ];

  for (request, expected) in rows {
    for (before, after) in [Idle, armed, Stopped].into_iter().zip(expected) {
      let Ok(turn) = Timer::handle(before, request);
      assert_eq!((turn.state, turn.effect), after, "{before:?} {request:?}");
    }
  }
}

#[test]
fn a_replaced_deadline_survives_an_early_wake_and_fires_once() {
  let Ok(mut timer) = Timer::initialize(&(), None);

  for at in [5, 9] {
    let Ok(armed) = timer.state.observe(Request::Arm { at, work: Read(2) });
    assert_eq!(armed, None);
  }

  let Ok(restored) = Timer::initialize(&(), Some(timer.state));
  assert_eq!(restored.effect, None);
  let mut state = restored.state;
  let Ok(early) = state.observe(Request::Poll(5));
  assert_eq!(early, None);
  assert_eq!(state.due(), Ok(Some(&9)));
  let Ok(due) = state.observe(Request::Poll(9));
  assert_eq!(due, Some(Read(2)));
  assert_eq!(state.due(), Ok(None));
  let Ok(repeated) = state.observe(Request::Poll(9));
  assert_eq!(repeated, None);
}
