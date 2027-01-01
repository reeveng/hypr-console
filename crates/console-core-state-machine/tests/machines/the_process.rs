use console_core_state_machine::process::{Effect, Insistence, Interruption, Process, Request};
use console_core_state_machine::{EffectDependencies, Service, SingleEffectMachine};

#[test]
fn each_request_in_every_phase_of_one_launch() {
  use Effect::{Interrupt, Spawn};
  use Insistence::{Ask, Insist};
  use Process::{Escalating, Finished, Idle, Launching, Running, Stopping};
  use Request::{Exited, Start, Started, Stop};

  let idle = (Idle, None);
  let launching = (Launching(Interruption::None), None);
  let pending = (Launching(Interruption::Requested), None);
  let urgent = (Launching(Interruption::Insisting), None);
  let running = (Running(1), None);
  let stopping = (Stopping(1), None);
  let escalating = (Escalating(1), None);
  let done = (Finished, None);
  let spawn = (launching.0, Some(Spawn));
  let ask = (Stopping(2), Some(Interrupt(2, Ask)));
  let insist = (Escalating(2), Some(Interrupt(2, Insist)));
  let interrupt = (Stopping(1), Some(Interrupt(1, Ask)));
  let force = (Escalating(1), Some(Interrupt(1, Insist)));

  let phases = [
    idle, launching, pending, urgent, running, stopping, escalating, done,
  ];
  let rows = [
    (
      Start,
      [
        spawn, launching, pending, urgent, running, stopping, escalating, done,
      ],
    ),
    (
      Started(2),
      [
        idle,
        (Running(2), None),
        ask,
        insist,
        running,
        stopping,
        escalating,
        done,
      ],
    ),
    (
      Stop,
      [idle, pending, urgent, urgent, interrupt, force, force, done],
    ),
    (Exited, [idle, done, done, done, done, done, done, done]),
  ];

  for (request, expected) in rows {
    for ((before, _), after) in phases.into_iter().zip(expected) {
      let Ok(turn) = Process::<u8>::handle(before, request);
      assert_eq!((turn.state, turn.effect), after, "{before:?} {request:?}");
    }
  }
}

#[test]
fn a_pending_stop_survives_resume_and_targets_only_the_first_identity() {
  let Ok(mut launch) = Process::<u8>::initialize(&(), None);
  assert_eq!(launch.effect, None);
  assert_eq!(
    launch.state.observe(Request::Start),
    Ok(Some(Effect::Spawn))
  );
  assert_eq!(launch.state.observe(Request::Stop), Ok(None));
  assert_eq!(launch.state.interruption(), Ok(Interruption::Requested));

  let Ok(restored) = Process::initialize(&(), Some(launch.state));
  assert_eq!(restored.effect, None);
  let mut process = restored.state;
  assert_eq!(
    process.observe(Request::Started(7)),
    Ok(Some(Effect::Interrupt(7, Insistence::Ask)))
  );
  assert_eq!(process.observe(Request::Started(8)), Ok(None));
  assert_eq!(
    process.observe(Request::Stop),
    Ok(Some(Effect::Interrupt(7, Insistence::Insist)))
  );
  assert_eq!(process.interruption(), Ok(Interruption::Insisting));
  assert_eq!(process.observe(Request::Exited), Ok(None));
  assert_eq!(process, Process::Finished);
}

#[test]
fn spawning_and_interrupting_require_only_the_process_service() {
  for effect in [Effect::Spawn, Effect::Interrupt(7u8, Insistence::Ask)] {
    assert_eq!(effect.services(), Ok([Service::Process].as_slice()));
  }
}
