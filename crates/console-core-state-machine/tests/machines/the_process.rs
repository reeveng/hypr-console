use console_core_state_machine::process::{Effect, Insistence, Interruption, Process, Request};
use console_core_state_machine::{EffectDependencies, Service, SingleEffectMachine};

#[test]
fn each_request_in_every_phase_of_one_launch() {
  use Effect::{Interrupt, Spawn};
  use Insistence::{Ask, Insist};
  use Process::{Escalating, Finished, Idle, Launching, Running, Stopping};
  use Request::{Exited, Start, Started, Stop};

  type Turn = (Process<u8>, Option<Effect<u8>>);
  const IDLE: Turn = (Idle, None);
  const LAUNCHING: Turn = (Launching(Interruption::None), None);
  const PENDING: Turn = (Launching(Interruption::Requested), None);
  const URGENT: Turn = (Launching(Interruption::Insisting), None);
  const RUNNING: Turn = (Running(1), None);
  const STOPPING: Turn = (Stopping(1), None);
  const ESCALATING: Turn = (Escalating(1), None);
  const DONE: Turn = (Finished, None);
  const SPAWN: Turn = (LAUNCHING.0, Some(Spawn));
  const ASK: Turn = (Stopping(2), Some(Interrupt(2, Ask)));
  const INSIST: Turn = (Escalating(2), Some(Interrupt(2, Insist)));
  const INTERRUPT: Turn = (Stopping(1), Some(Interrupt(1, Ask)));
  const FORCE: Turn = (Escalating(1), Some(Interrupt(1, Insist)));

  let phases = [
    IDLE, LAUNCHING, PENDING, URGENT, RUNNING, STOPPING, ESCALATING, DONE,
  ];
  let rows = [
    (
      Start,
      [
        SPAWN, LAUNCHING, PENDING, URGENT, RUNNING, STOPPING, ESCALATING, DONE,
      ],
    ),
    (
      Started(2),
      [
        IDLE,
        (Running(2), None),
        ASK,
        INSIST,
        RUNNING,
        STOPPING,
        ESCALATING,
        DONE,
      ],
    ),
    (
      Stop,
      [IDLE, PENDING, URGENT, URGENT, INTERRUPT, FORCE, FORCE, DONE],
    ),
    (Exited, [IDLE, DONE, DONE, DONE, DONE, DONE, DONE, DONE]),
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
  let Ok(spawn) = launch.state.observe(Request::Start);
  assert_eq!(spawn, Some(Effect::Spawn));
  let Ok(stop) = launch.state.observe(Request::Stop);
  assert_eq!(stop, None);
  assert_eq!(launch.state.interruption(), Ok(Interruption::Requested));

  let Ok(restored) = Process::initialize(&(), Some(launch.state));
  assert_eq!(restored.effect, None);
  let mut process = restored.state;
  let Ok(interrupt) = process.observe(Request::Started(7));
  assert_eq!(interrupt, Some(Effect::Interrupt(7, Insistence::Ask)));
  let Ok(duplicate) = process.observe(Request::Started(8));
  assert_eq!(duplicate, None);
  let Ok(escalation) = process.observe(Request::Stop);
  assert_eq!(escalation, Some(Effect::Interrupt(7, Insistence::Insist)));
  assert_eq!(process.interruption(), Ok(Interruption::Insisting));
  let Ok(exited) = process.observe(Request::Exited);
  assert_eq!(exited, None);
  assert_eq!(process, Process::Finished);
}

#[test]
fn spawning_and_interrupting_require_only_the_process_service() {
  for effect in [Effect::Spawn, Effect::Interrupt(7u8, Insistence::Ask)] {
    assert_eq!(effect.services(), Ok([Service::Process].as_slice()));
  }
}
