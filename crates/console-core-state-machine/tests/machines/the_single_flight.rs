use console_core_state_machine::identity::Tagged;
use console_core_state_machine::single_flight::{Effect, Request, SingleFlight, State};
use console_core_state_machine::{EffectDependencies, Service, SingleEffectMachine};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Scan;

impl EffectDependencies for Scan {
  fn services(&self) -> Result<&'static [Service], console_core_state_machine::Never> {
    Ok(&[Service::FileSystem])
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
  let unchanged = [idle, busy, stopped];
  let rows = [
    (
      Request::Submit(job),
      [(Running(2), Some(Effect::Start(job))), busy, stopped],
    ),
    (
      Request::Completed(reply(1)),
      [idle, (Idle, Some(Effect::Ready(reply(1)))), stopped],
    ),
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
  let Ok(stale) = finish(&mut turn.state, 1);
  assert_eq!(stale, None);
  assert_eq!(turn.state, State::Running(2));
  let Ok(delivered) = finish(&mut turn.state, 2);
  assert_eq!(delivered, Some(Effect::Ready(answer(2))));
  assert_eq!(
    delivered.as_ref().map(EffectDependencies::services),
    Some(Ok([].as_slice()))
  );
  assert_eq!(turn.state, State::Idle);
  let Ok(duplicate) = finish(&mut turn.state, 2);
  assert_eq!(duplicate, None);
  assert_eq!(turn.state, State::Idle);
}

#[test]
fn the_parent_can_reserve_work_and_release_it_only_once() {
  let mut slot = State::default();
  let Ok(first) = slot.admit(1);
  assert_eq!(first, Some(1));
  let Ok(busy) = slot.admit(2);
  assert_eq!(busy, None);
  let Ok(stale) = slot.complete(2);
  assert_eq!(stale, None);
  let Ok(released) = slot.complete(1);
  assert_eq!(released, Some(1));
  let Ok(duplicate) = slot.complete(1);
  assert_eq!(duplicate, None);
  let Ok(second) = slot.admit(2);
  assert_eq!(second, Some(2));
  let Ok(()) = slot.stop();
  let Ok(late) = slot.complete(2);
  assert_eq!(late, None);
  let Ok(refused) = slot.admit(3);
  assert_eq!(refused, None);
}
