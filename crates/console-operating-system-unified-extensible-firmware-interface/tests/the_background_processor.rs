#[path = "../src/background/policy.rs"]
mod policy;
use console_core_state_machine::SingleEffectMachine;
use policy::{Event, State, Work};

#[test]
fn only_a_live_secondary_can_dispatch_and_cancellation_must_be_reaped() {
  let Ok(start) = State::initialize(&(), None);
  let mut cpu = start.state;

  for (event, expected, work) in [
    (Event::Demand(Some(())), State::Offline, None),
    (Event::Dispatch, State::Offline, None),
    (Event::Online, State::Parked, None),
    (Event::Dispatch, State::Parked, Some(Work::Park)),
    (Event::Demand(Some(())), State::Runnable, None),
    (Event::Dispatch, State::Runnable, Some(Work::Slice)),
    (Event::Reaped, State::Runnable, None),
    (Event::Progress, State::Reporting, None),
    (Event::Dispatch, State::Reporting, Some(Work::Slice)),
    (Event::Demand(Some(())), State::Runnable, Some(Work::Report)),
    (Event::Demand(Some(())), State::Runnable, None),
    (Event::Demand(None), State::Draining, None),
    (Event::Demand(Some(())), State::Draining, None),
    (Event::Dispatch, State::Draining, Some(Work::Stop)),
    (Event::Reaped, State::Parked, None),
    (Event::Fault, State::Failed, None),
    (Event::Online, State::Failed, None),
    (Event::Dispatch, State::Failed, None),
  ] {
    assert_eq!(cpu.observe(event), Ok(work));
    assert_eq!(cpu, expected);
  }
}

#[test]
fn whichever_processor_claims_the_worker_first_remains_its_sole_owner() {
  for fallback in [Event::StartupExpired, Event::Fault] {
    let mut cpu = State::Offline;

    for event in [
      fallback,
      Event::Online,
      Event::Demand(Some(())),
      Event::Dispatch,
      Event::Fault,
    ] {
      assert_eq!(cpu.observe(event), Ok(None));
      assert_eq!(cpu, State::Local);
    }
  }

  let mut cpu = State::Offline;
  assert_eq!(cpu.observe(Event::Online), Ok(None));
  assert_eq!(cpu.observe(Event::StartupExpired), Ok(None));
  assert_eq!(cpu, State::Parked);
  assert_eq!(cpu.observe(Event::Fault), Ok(None));
  assert_eq!(cpu, State::Failed);
}
