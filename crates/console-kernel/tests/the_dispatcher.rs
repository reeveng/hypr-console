use console_kernel::events::{Backpressure, EffectCredits, Transitions};
use console_kernel::scheduling::{
  InvalidRunSlot, RunSlot, RunnableSlots,
  continuation::{Core, Handoff, Lease, Phase, Wake},
  dispatcher::{Dispatcher, Initial, Request},
};

type Pair = Dispatcher<2>;
type Turns = Transitions<Pair, Handoff, 2>;

#[derive(Debug)]
enum Failure {
  Slot,
  Admission,
  MissingStart,
  Enqueue,
}

impl From<InvalidRunSlot> for Failure {
  fn from(_: InvalidRunSlot) -> Self {
    Self::Slot
  }
}

impl From<Backpressure> for Failure {
  fn from(_: Backpressure) -> Self {
    Self::Admission
  }
}

struct Tasks {
  first: RunSlot,
  second: RunSlot,
  initial: Initial,
}

impl Tasks {
  fn new() -> Result<Self, Failure> {
    let first = RunSlot::within(0)?;
    let second = RunSlot::within(1)?;
    let Ok(one) = RunnableSlots::EMPTY.wake(second);
    let Ok(both) = one.wake(first);
    Ok(Self {
      first,
      second,
      initial: Initial {
        cursor: first,
        ready: both,
      },
    })
  }

  fn ready(&self) -> Result<Turns, Failure> {
    let mut credits = EffectCredits(2);
    let mut turns = Turns::initialize_multi::<Pair>(&self.initial, None, &mut credits)?;
    let Ok(first) = turns.next_effect();
    let Ok(second) = turns.next_effect();
    let expected = (
      Some(Handoff::Enqueue(self.first)),
      Some(Handoff::Enqueue(self.second)),
      EffectCredits(0),
    );
    ((first, second, credits) == expected)
      .then_some(turns)
      .ok_or(Failure::Enqueue)
  }
}

fn started(turns: &mut Turns, slot: RunSlot, core: Core) -> Result<Lease, Failure> {
  let Ok(effect) = turns.next_effect();

  match effect {
    Some(Handoff::Start(owner)) => {
      let Ok(selected) = owner.slot();
      let Ok(assigned) = owner.core();
      ((selected, assigned) == (slot, core))
        .then_some(owner)
        .ok_or(Failure::MissingStart)
    }
    Some(
      Handoff::Leave(_) | Handoff::Requeue(_) | Handoff::Exhausted(_) | Handoff::Enqueue(_),
    )
    | None => Err(Failure::MissingStart),
  }
}

#[test]
fn yielding_requeues_before_starting_the_next_task_and_ignores_late_returns()
-> Result<(), Failure> {
  let tasks = Tasks::new()?;
  let mut turns = tasks.ready()?;
  let mut credits = EffectCredits(3);
  turns.dispatch_multi::<Pair>(Request::Dispatch(Core(7)), &mut credits)?;
  let original = started(&mut turns, tasks.first, Core(7))?;
  assert_eq!(
    turns.dispatch_multi::<Pair>(Request::Dispatch(Core(7)), &mut credits),
    Ok(())
  );
  assert_eq!(turns.next_effect(), Ok(None));
  assert_eq!(
    turns.dispatch_multi::<Pair>(Request::Yield(original), &mut credits),
    Ok(())
  );
  assert_eq!(turns.next_effect(), Ok(Some(Handoff::Requeue(original))));
  let _second = started(&mut turns, tasks.second, Core(7))?;
  assert_eq!(credits, EffectCredits(0));
  assert_eq!(
    turns.dispatch_multi::<Pair>(Request::Park(original), &mut credits),
    Ok(())
  );
  let Ok(state) = turns.state();
  assert_eq!(state.phase(tasks.first), Ok(Phase::Ready));
  assert_eq!(turns.next_effect(), Ok(None));
  Ok(())
}

#[test]
fn a_rejected_switch_keeps_the_lease_and_selector_for_retry() -> Result<(), Failure> {
  let tasks = Tasks::new()?;
  let mut turns = tasks.ready()?;
  let mut credits = EffectCredits(2);
  turns.dispatch_multi::<Pair>(Request::Dispatch(Core(0)), &mut credits)?;
  let owner = started(&mut turns, tasks.first, Core(0))?;
  let Ok(&before) = turns.state();
  let park = Request::Park(owner);
  assert_eq!(
    turns.dispatch_multi::<Pair>(park, &mut credits),
    Err(Backpressure::Credits)
  );
  assert_eq!(turns.state(), Ok(&before));
  assert_eq!(credits, EffectCredits(1));
  assert_eq!(turns.next_effect(), Ok(None));

  credits = EffectCredits(2);
  assert_eq!(turns.dispatch_multi::<Pair>(park, &mut credits), Ok(()));
  assert_eq!(turns.next_effect(), Ok(Some(Handoff::Leave(owner))));
  let _second = started(&mut turns, tasks.second, Core(0))?;
  assert_eq!(credits, EffectCredits(0));
  Ok(())
}

#[test]
fn a_batch_that_wraps_into_a_full_ring_preserves_older_work() -> Result<(), Failure> {
  let tasks = Tasks::new()?;
  let third = RunSlot::within(2)?;
  let fourth = RunSlot::within(3)?;
  let mut credits = EffectCredits(4);
  let mut turns = Transitions::<Dispatcher<4>, Handoff, 2>::initialize_multi::<Dispatcher<4>>(
    &tasks.initial,
    None,
    &mut credits,
  )?;
  assert_eq!(turns.next_effect(), Ok(Some(Handoff::Enqueue(tasks.first))));
  let Ok(&before) = turns.state();
  let Ok(one) = RunnableSlots::EMPTY.wake(third);
  let Ok(two) = one.wake(fourth);
  let wake = Request::Wake(two);
  assert_eq!(
    turns.dispatch_multi::<Dispatcher<4>>(wake, &mut credits),
    Err(Backpressure::Queue)
  );
  assert_eq!(turns.state(), Ok(&before));
  assert_eq!(credits, EffectCredits(2));
  assert_eq!(
    turns.next_effect(),
    Ok(Some(Handoff::Enqueue(tasks.second)))
  );
  assert_eq!(turns.next_effect(), Ok(None));

  assert_eq!(
    turns.dispatch_multi::<Dispatcher<4>>(wake, &mut credits),
    Ok(())
  );
  assert_eq!(turns.next_effect(), Ok(Some(Handoff::Enqueue(third))));
  assert_eq!(turns.next_effect(), Ok(Some(Handoff::Enqueue(fourth))));
  Ok(())
}

#[test]
fn silent_wakes_survive_a_pause_on_two_busy_cores() -> Result<(), Failure> {
  let tasks = Tasks::new()?;
  let mut turns = tasks.ready()?;
  let mut credits = EffectCredits(2);
  assert_eq!(
    turns.dispatch_multi::<Pair>(Request::Dispatch(Core(0)), &mut credits),
    Ok(())
  );
  assert_eq!(
    turns.dispatch_multi::<Pair>(Request::Dispatch(Core(1)), &mut credits),
    Ok(())
  );
  assert_eq!(
    turns.dispatch_multi::<Pair>(Request::Wake(tasks.initial.ready), &mut credits),
    Ok(())
  );
  let [first, second] = running_pair(&tasks, &mut turns)?;
  let Ok(&saved) = turns.state();
  let mut resumed = Turns::initialize_multi::<Pair>(&tasks.initial, Some(saved), &mut credits)?;
  assert_eq!(resumed.next_effect(), Ok(None));
  assert_eq!(resumed.state(), Ok(&saved));

  for lease in [first, second] {
    credits = EffectCredits(2);
    assert_eq!(
      resumed.dispatch_multi::<Pair>(Request::Park(lease), &mut credits),
      Ok(())
    );
    assert_eq!(resumed.next_effect(), Ok(Some(Handoff::Requeue(lease))));
    let Ok(next) = resumed.next_effect();
    assert!(matches!(next, Some(Handoff::Start(_))));
    assert_ne!(next, Some(Handoff::Start(lease)));
    assert_eq!(
      resumed.dispatch_multi::<Pair>(Request::Yield(lease), &mut credits),
      Ok(())
    );
  }

  let Ok(state) = resumed.state();
  assert_eq!(
    state.phase(tasks.first),
    Ok(Phase::Running {
      core: Core(0),
      wake: Wake::Clear
    })
  );
  assert_eq!(
    state.phase(tasks.second),
    Ok(Phase::Running {
      core: Core(1),
      wake: Wake::Clear
    })
  );
  Ok(())
}

fn running_pair(tasks: &Tasks, turns: &mut Turns) -> Result<[Lease; 2], Failure> {
  let first = started(turns, tasks.first, Core(0))?;
  let second = started(turns, tasks.second, Core(1))?;
  Ok([first, second])
}

#[test]
fn fresh_admission_cannot_publish_half_the_initial_wakes() -> Result<(), Failure> {
  let tasks = Tasks::new()?;
  let mut credits = EffectCredits(1);
  let denied = Turns::initialize_multi::<Pair>(&tasks.initial, None, &mut credits);
  assert!(matches!(denied, Err(Backpressure::Credits)));
  assert_eq!(credits, EffectCredits(1));
  credits = EffectCredits(2);
  let short =
    Transitions::<Pair, Handoff, 1>::initialize_multi::<Pair>(&tasks.initial, None, &mut credits);
  assert!(matches!(short, Err(Backpressure::Queue)));
  assert_eq!(credits, EffectCredits(2));
  Ok(())
}
