use console_core_state_machine::identity::Tagged;
use console_core_state_machine::single_flight::{Effect, Request, SingleFlight, State};
use console_core_state_machine::{
  EffectDependencies, Service, SingleEffectMachine, effect_services,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Scan;

effect_services! {
  Scan {
    Self => [FileSystem],
  }
}

type Worker = SingleFlight<u32, Scan, Result<u8, &'static str>>;

#[test]
fn each_request_in_idle_running_and_stopped() {
  use State::{Idle, Running, Stopped};

  let job = Tagged { id: 2, value: Scan };
  let reply = |id| Tagged {
    id,
    value: Err("offline"),
  };

  let idle = (Idle, None);
  let busy = (Running(1), None);
  let stopped = (Stopped, None);
  let start = (Running(2), Some(Effect::Start(job)));
  let ready = (Idle, Some(Effect::Ready(reply(1))));
  let unchanged = [idle, busy, stopped];
  let rows = [
    (Request::Submit(job), [start, busy, stopped]),
    (Request::Completed(reply(1)), [idle, ready, stopped]),
    (Request::Rejected(1), [idle, idle, stopped]),
    (Request::Completed(reply(2)), unchanged),
    (Request::Rejected(2), unchanged),
    (Request::Stop, [stopped; 3]),
  ];

  for (request, row) in rows {
    for ((before, _), expected) in unchanged.into_iter().zip(row) {
      let Ok(turn) = Worker::handle(before, request);
      assert_eq!(
        (turn.state, turn.effect),
        expected,
        "{before:?} {request:?}"
      );
    }
  }
}

#[test]
fn a_restarted_worker_accepts_only_its_own_reply_once() {
  let Ok(mut turn) = Worker::initialize(&(), Some(State::Running(1)));
  assert_eq!(turn.state, State::Idle);
  assert_eq!(turn.effect, None);
  let job = Tagged { id: 2, value: Scan };
  let Ok(start) = Worker::apply_to(&mut turn.state, Request::Submit(job));
  assert_eq!(
    start.as_ref().map(EffectDependencies::services),
    Some(Ok([Service::FileSystem].as_slice()))
  );
  let answer = |id| Tagged { id, value: Ok(8) };

  let finish =
    |state: &mut State<u32>, id| Worker::apply_to(state, Request::Completed(answer(id)));
  assert_eq!(finish(&mut turn.state, 1), Ok(None));
  assert_eq!(turn.state, State::Running(2));
  let Ok(delivered) = finish(&mut turn.state, 2);
  assert_eq!(delivered, Some(Effect::Ready(answer(2))));
  assert_eq!(
    delivered.as_ref().map(EffectDependencies::services),
    Some(Ok([].as_slice()))
  );
  assert_eq!(turn.state, State::Idle);
  assert_eq!(finish(&mut turn.state, 2), Ok(None));
  assert_eq!(turn.state, State::Idle);
}

#[test]
fn the_parent_can_reserve_work_and_release_it_only_once() {
  let mut slot = State::default();
  assert_eq!(slot.admit(1), Ok(Some(1)));
  assert_eq!(slot.admit(2), Ok(None));
  assert_eq!(slot.complete(2), Ok(None));
  assert_eq!(slot.complete(1), Ok(Some(1)));
  assert_eq!(slot.complete(1), Ok(None));
  assert_eq!(slot.admit(2), Ok(Some(2)));
  assert_eq!(slot.stop(), Ok(()));
  assert_eq!(slot.complete(2), Ok(None));
  assert_eq!(slot.admit(3), Ok(None));
}
