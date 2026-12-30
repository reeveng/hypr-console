use console_core_state_machine::SingleEffectMachine;
use console_kernel::events::{Backpressure, EffectCredits, Transitions};
use console_kernel::scheduling::{
  InvalidRunSlot, RoundRobin, RunSlot, RunnableSlots,
  continuation::{Continuation, Core, Event, Handoff, Lease, Phase, Wake},
};

#[derive(Debug)]
enum Failure {
  Slot,
  MissingHandoff,
}

impl From<InvalidRunSlot> for Failure {
  fn from(_: InvalidRunSlot) -> Self {
    Self::Slot
  }
}

fn claim(task: &mut Continuation, core: Core) -> Result<Lease, Failure> {
  let Ok(effect) = task.observe(Event::Claim(core));

  match effect {
    Some(Handoff::Start(lease)) => Ok(lease),
    Some(
      Handoff::Leave(_) | Handoff::Requeue(_) | Handoff::Enqueue(_) | Handoff::Exhausted(_),
    )
    | None => Err(Failure::MissingHandoff),
  }
}

#[test]
fn the_queue_and_the_running_task_change_owners_together() -> Result<(), Failure> {
  let slot = RunSlot::within(2)?;
  let Ok(mut selector) = RoundRobin::starting_at(slot);
  let Ok(start) = Continuation::initialize(&slot, None);
  let Ok(mut turns) = Transitions::<_, Handoff, 1>::starting_with(start.state);
  let mut credits = EffectCredits(2);
  assert_eq!(turns.dispatch(Event::Wake, &mut credits), Ok(()));
  assert_eq!(
    turns.dispatch(Event::Claim(Core(0)), &mut credits),
    Err(Backpressure::Queue)
  );
  let Ok(ready) = turns.state();
  assert_eq!(ready.phase(), Ok(Phase::Ready));
  let Ok(first) = turns.next_effect();
  let enqueue = first.ok_or(Failure::MissingHandoff)?;
  let Ok(queued) = enqueue.update(RunnableSlots::EMPTY);
  assert_eq!(selector.dispatch(queued), Ok(Some(slot)));

  assert_eq!(turns.dispatch(Event::Claim(Core(0)), &mut credits), Ok(()));
  assert_eq!(turns.dispatch(Event::Wake, &mut credits), Ok(()));
  let Ok(running) = turns.state();
  assert_eq!(
    running.phase(),
    Ok(Phase::Running {
      core: Core(0),
      wake: Wake::Pending
    })
  );
  let Ok(second) = turns.next_effect();
  let start_work = second.ok_or(Failure::MissingHandoff)?;
  let Ok(empty) = start_work.update(queued);
  assert_eq!(selector.dispatch(empty), Ok(None));
  let lease = match start_work {
    Handoff::Start(lease) => lease,
    Handoff::Leave(_) | Handoff::Requeue(_) | Handoff::Enqueue(_) | Handoff::Exhausted(_) => {
      return Err(Failure::MissingHandoff);
    }
  };
  assert_eq!(
    turns.dispatch(Event::Park(lease), &mut credits),
    Err(Backpressure::Credits)
  );
  credits = EffectCredits(1);
  assert_eq!(turns.dispatch(Event::Park(lease), &mut credits), Ok(()));
  assert_eq!(turns.dispatch(Event::Wake, &mut credits), Ok(()));
  assert_eq!(turns.next_effect(), Ok(Some(Handoff::Requeue(lease))));
  assert_eq!(turns.next_effect(), Ok(None));
  Ok(())
}

#[test]
fn neither_another_slot_nor_a_previous_claim_can_park_the_current_owner() -> Result<(), Failure> {
  let left = RunSlot::within(1)?;
  let right = RunSlot::within(2)?;
  let Ok(mut first) = Continuation::initialize(&left, None);
  let Ok(mut second) = Continuation::initialize(&right, None);
  assert_eq!(
    first.state.observe(Event::Wake),
    Ok(Some(Handoff::Enqueue(left)))
  );
  assert_eq!(
    second.state.observe(Event::Wake),
    Ok(Some(Handoff::Enqueue(right)))
  );
  let original = claim(&mut first.state, Core(3))?;
  let other = claim(&mut second.state, Core(3))?;
  assert_eq!(first.state.observe(Event::Park(other)), Ok(None));
  assert_eq!(
    first.state.observe(Event::Yield(original)),
    Ok(Some(Handoff::Requeue(original)))
  );
  let current = claim(&mut first.state, Core(3))?;
  assert_ne!(original, current);
  assert_eq!(first.state.observe(Event::Park(original)), Ok(None));
  assert_eq!(
    first.state.observe(Event::Park(current)),
    Ok(Some(Handoff::Leave(current)))
  );
  assert_eq!(
    second.state.observe(Event::Park(other)),
    Ok(Some(Handoff::Leave(other)))
  );
  Ok(())
}
